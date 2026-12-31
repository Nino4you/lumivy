//! The observer behind [`doctor`](super::doctor). The runtime reports reads,
//! writes, runs, updates and turns; the rules are decided here. Everything but
//! [`FROZEN`] is recorded only while a session is open.

use super::doctor::{Code, Finding, Report, Severity};
use super::{is_internal, origin_of, Origin, RunKind};
use crate::runtime::{ScopeKey, NONE_KEY, RT};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

/// So many runs of one effect in one update are an endless loop.
const ENDLESS: u32 = 10_000;
/// Longest list of related places per role.
const MAX_RELATED: usize = 4;

#[derive(Default)]
struct Watch {
    sessions: Vec<(u32, Vec<Finding>)>,
    next_session: u32,
    /// Running effects and computeds, innermost last.
    frames: Vec<Frame>,
    /// Number of the running update; 0 outside of one.
    update: u32,
    next_update: u32,
    /// Orders runs and writes within an update.
    clock: u32,
    /// What ran in this update.
    ran: HashMap<u32, Ran>,
    /// Writes by effects in this update.
    writes: Vec<Write>,
    /// The last write that no effect made.
    last_write: Option<Origin>,
    turns: u32,
    /// The write behind each update of this turn.
    turn_updates: Vec<Option<Origin>>,
    turn_runs: HashMap<u32, TurnRun>,
    /// The resource whose value is being delivered.
    resolving: Option<usize>,
}

struct Frame {
    id: u32,
    kind: RunKind,
    reads: Vec<(usize, Origin)>,
}

struct Ran {
    runs: u32,
    clock: u32,
    reads: Vec<usize>,
}

#[derive(Clone, Copy)]
struct Write {
    clock: u32,
    signal: usize,
    site: Origin,
    writer: u32,
}

struct TurnRun {
    origin: Origin,
    /// Indexes into `turn_updates`.
    updates: Vec<usize>,
}

struct Frozen {
    scope: ScopeKey,
    site: Origin,
}

thread_local! {
    static ON: Cell<bool> = const { Cell::new(false) };
    static WATCH: RefCell<Watch> = RefCell::new(Watch::default());
    static SINK: Cell<Option<fn(&Finding)>> = const { Cell::new(None) };
    /// A component, row or branch body is running.
    static BUILDING: Cell<bool> = const { Cell::new(false) };
    static UNTRACKED: Cell<u32> = const { Cell::new(0) };
    static FETCHING: Cell<u32> = const { Cell::new(0) };
    /// Signal address -> where a body read it without subscribing anything.
    static FROZEN: RefCell<HashMap<usize, Vec<Frozen>>> = RefCell::new(HashMap::new());
}

fn on() -> bool {
    ON.with(Cell::get)
}

fn watch<R>(f: impl FnOnce(&mut Watch) -> R) -> R {
    WATCH.with(|w| f(&mut w.borrow_mut()))
}

/// Forget an update that a wasm panic abandoned before its guards ran.
#[cfg(all(target_arch = "wasm32", not(panic = "unwind")))]
pub(crate) fn reset_after_panic() {
    let _ = WATCH.try_with(|w| {
        if let Ok(mut w) = w.try_borrow_mut() {
            w.frames.clear();
            w.update = 0;
            w.turns = 0;
            w.ran.clear();
            w.writes.clear();
            w.turn_updates.clear();
            w.turn_runs.clear();
            w.resolving = None;
        }
    });
}

/// Restores a cell when dropped.
pub(crate) struct Reset<T: Copy + 'static>(&'static std::thread::LocalKey<Cell<T>>, T);

impl<T: Copy> Reset<T> {
    pub(super) fn set(key: &'static std::thread::LocalKey<Cell<T>>, value: T) -> Self {
        Self(key, key.with(|c| c.replace(value)))
    }
}

impl<T: Copy> Drop for Reset<T> {
    fn drop(&mut self) {
        let _ = self.0.try_with(|c| c.set(self.1));
    }
}

// --- Sessions ---

pub(super) fn open() -> u32 {
    let id = watch(|w| {
        if w.sessions.is_empty() {
            // Forget what an earlier session left half done.
            *w = Watch {
                next_session: w.next_session,
                ..Watch::default()
            };
        }
        w.next_session += 1;
        w.sessions.push((w.next_session, Vec::new()));
        w.next_session
    });
    ON.with(|c| c.set(true));
    id
}

pub(super) fn close(id: u32) {
    let _ = WATCH.try_with(|w| {
        let mut w = w.borrow_mut();
        w.sessions.retain(|(s, _)| *s != id);
        let _ = ON.try_with(|c| c.set(!w.sessions.is_empty()));
    });
}

pub(super) fn report_of(id: u32) -> Report {
    let findings = watch(|w| {
        let session = w.sessions.iter().find(|(s, _)| *s == id);
        session.map_or_else(Vec::new, |(_, findings)| findings.clone())
    });
    Report { findings }
}

/// `true` the first time.
pub(super) fn set_sink(sink: fn(&Finding)) -> bool {
    SINK.with(|s| s.replace(Some(sink))).is_none()
}

/// File a finding, unless its place is inside Lumivy: nobody could fix it.
fn report(finding: Finding) {
    if is_internal(finding.origin.file()) {
        return;
    }
    let mut new = false;
    watch(|w| {
        for (_, all) in &mut w.sessions {
            let same = |f: &&mut Finding| f.code == finding.code && f.origin == finding.origin;
            match all.iter_mut().find(same) {
                Some(known) => known.count += 1,
                None => {
                    all.push(finding.clone());
                    new = true;
                }
            }
        }
    });
    if new {
        if let Some(sink) = SINK.with(Cell::get) {
            sink(&finding);
        }
    }
}

/// Add places under `label`: each once, none inside Lumivy, not too many.
fn relate(
    related: &mut Vec<(&'static str, Origin)>,
    label: &'static str,
    places: impl IntoIterator<Item = Origin>,
) {
    let mut left = MAX_RELATED;
    for at in places {
        if left == 0 {
            return;
        }
        if !is_internal(at.file()) && !related.contains(&(label, at)) {
            related.push((label, at));
            left -= 1;
        }
    }
}

// --- What the runtime reports ---

/// Run the body of a component, row or branch: a signal it reads without a
/// closure is shown once and never again.
pub(crate) fn building() -> (Reset<bool>, Reset<u32>) {
    (Reset::set(&BUILDING, true), Reset::set(&UNTRACKED, 0))
}

/// Reads until the guard drops are meant not to subscribe.
pub(crate) fn untracked() -> Reset<u32> {
    Reset::set(&UNTRACKED, UNTRACKED.with(Cell::get) + 1)
}

pub(super) fn signal_created(signal: usize) {
    // The address may have belonged to a freed signal.
    FROZEN.with(|f| f.borrow_mut().remove(&signal));
}

/// A subscribing read. `tracked` tells whether anyone runs who can subscribe.
pub(crate) fn read(signal: usize, site: Origin, tracked: bool, scope: ScopeKey) {
    if tracked {
        if on() {
            watch(|w| {
                if let Some(frame) = w.frames.last_mut() {
                    frame.reads.push((signal, site));
                }
            });
        }
    } else if scope != NONE_KEY
        && BUILDING.with(Cell::get)
        && UNTRACKED.with(Cell::get) == 0
        && !is_internal(site.file())
    {
        FROZEN.with(|f| {
            let mut all = f.borrow_mut();
            let reads = all.entry(signal).or_default();
            if reads
                .last()
                .is_some_and(|r| r.scope == scope && r.site == site)
            {
                return;
            }
            // Rows come and go: drop the dead ones each time the list doubles.
            if reads.len() >= 64 && reads.len().is_power_of_two() {
                reads.retain(|r| alive(r.scope));
            }
            reads.push(Frozen { scope, site });
        });
    }
}

fn alive(scope: ScopeKey) -> bool {
    RT.try_with(|rt| rt.is_scope_alive(scope)).unwrap_or(false)
}

/// A signal changed. `site` is `None` for the value of a computed.
pub(super) fn write(signal: usize, site: Option<Origin>) {
    if !on() {
        return;
    }
    frozen(signal, site);
    let Some(site) = site else { return };
    let own_read = watch(|w| {
        let Some(frame) = w.frames.last() else {
            w.last_write = Some(site);
            return None;
        };
        if w.update != 0 {
            w.clock += 1;
            let write = Write {
                clock: w.clock,
                signal,
                site,
                writer: frame.id,
            };
            w.writes.push(write);
        }
        let read = frame.reads.iter().find(|(s, _)| *s == signal);
        read.filter(|_| frame.kind == RunKind::Effect).map(|r| r.1)
    });
    if let Some(read) = own_read {
        let mut related = Vec::new();
        relate(&mut related, "read at", [read]);
        relate(&mut related, "signal created at", origin_of(signal));
        report(Finding {
            code: Code::OwnWrite,
            severity: Severity::Warning,
            origin: site,
            message: "effect writes a signal it has read".into(),
            detail: "An effect does not run again for its own writes, so everything it did \
                     with the value it read is out of date."
                .into(),
            fix: "derive the value with `computed`, or read it with `get_untracked` if the \
                  effect should not react to it",
            related,
            count: 1,
        });
    }
}

fn frozen(signal: usize, written: Option<Origin>) {
    let sites: Vec<Origin> = FROZEN.with(|f| {
        let all = f.borrow();
        let mut sites = Vec::new();
        for read in all.get(&signal).into_iter().flatten() {
            if !sites.contains(&read.site) && alive(read.scope) {
                sites.push(read.site);
            }
        }
        sites
    });
    for site in sites {
        let mut related = Vec::new();
        relate(&mut related, "changed at", written);
        relate(&mut related, "signal created at", origin_of(signal));
        report(Finding {
            code: Code::FrozenRead,
            severity: Severity::Warning,
            origin: site,
            message: "signal changed, but the view read it only once".into(),
            detail: "The component, row or branch was built with the old value and still \
                     shows it."
                .into(),
            fix: "pass the signal itself or read it inside a closure such as \
                  `{move || value.get()}`; use `get_untracked` if one snapshot is intended",
            related,
            count: 1,
        });
    }
}

/// Ends the run it was created for.
pub(super) struct Run(bool);

impl Drop for Run {
    fn drop(&mut self) {
        if !self.0 {
            return;
        }
        let _ = WATCH.try_with(|w| {
            let w = &mut *w.borrow_mut();
            let Some(frame) = w.frames.pop() else { return };
            if let Some(ran) = w.ran.get_mut(&frame.id) {
                ran.reads.extend(frame.reads.iter().map(|r| r.0));
            }
        });
    }
}

/// An effect or computed starts. `source` is the signal it is bound to
/// without reading it.
pub(super) fn run(id: u32, kind: RunKind, origin: Origin, source: Option<usize>) -> Run {
    if !on() {
        return Run(false);
    }
    let again = watch(|w| {
        let again = if w.update == 0 {
            None
        } else {
            w.note_turn_run(id, origin);
            w.note_run(id, source)
        };
        w.frames.push(Frame {
            id,
            kind,
            reads: Vec::new(),
        });
        again.filter(|_| kind != RunKind::Computed)
    });
    let run = Run(true);
    if let Some((write, runs)) = again {
        ran_again(write, runs, origin);
    }
    run
}

impl Watch {
    /// The write that made `id` run again in this update, and its run count.
    fn note_run(&mut self, id: u32, source: Option<usize>) -> Option<(Option<Write>, u32)> {
        self.clock += 1;
        let clock = self.clock;
        let ran = self.ran.entry(id).or_insert(Ran {
            runs: 0,
            clock,
            reads: Vec::new(),
        });
        ran.runs += 1;
        let since = std::mem::replace(&mut ran.clock, clock);
        let mut reads = std::mem::take(&mut ran.reads);
        reads.extend(source);
        if ran.runs == 1 {
            return None;
        }
        let mut writes = self.writes.iter().rev();
        let mut newer = writes
            .by_ref()
            .take_while(|w| w.clock > since)
            .filter(|w| w.writer != id);
        // Without a direct read it was read through a computed: take the last.
        let last = newer.next();
        let direct = last.filter(|w| reads.contains(&w.signal));
        let write = direct
            .or_else(|| newer.find(|w| reads.contains(&w.signal)))
            .or(last);
        Some((write.copied(), ran.runs))
    }

    fn note_turn_run(&mut self, id: u32, origin: Origin) {
        if self.turns == 0 || self.turn_updates.is_empty() {
            return;
        }
        let update = self.turn_updates.len() - 1;
        let run = self.turn_runs.entry(id).or_insert(TurnRun {
            origin,
            updates: Vec::new(),
        });
        if run.updates.last() != Some(&update) {
            run.updates.push(update);
        }
    }
}

fn ran_again(write: Option<Write>, runs: u32, reader: Origin) {
    let Some(write) = write else { return };
    let mut related = Vec::new();
    relate(&mut related, "runs again", [reader]);
    relate(&mut related, "signal created at", origin_of(write.signal));
    let endless = runs >= ENDLESS;
    let finding = Finding {
        code: Code::WriteDuringUpdate,
        severity: Severity::Warning,
        origin: write.site,
        message: if endless {
            "effects trigger each other without end".into()
        } else {
            "write inside an effect makes others run again".into()
        },
        detail: format!(
            "A reader of this signal has already run in the same update and has to run once \
             more{}.",
            if endless {
                format!(", {runs} times so far")
            } else {
                String::new()
            }
        ),
        fix: "derive the value with `computed`, or write it where the change starts, in one \
              `batch`",
        related,
        count: 1,
    };
    if endless {
        // The page would hang here without a word.
        let text = finding.to_string();
        report(finding);
        panic!("{text}");
    }
    report(finding);
}

/// An update starts: queued effects run now.
pub(crate) fn update_start() {
    if on() {
        watch(|w| {
            w.next_update += 1;
            w.update = w.next_update;
            let write = w.last_write.take();
            if w.turns > 0 {
                w.turn_updates.push(write);
            }
        });
    }
}

pub(crate) fn update_end() {
    if on() {
        watch(|w| {
            w.update = 0;
            w.ran.clear();
            w.writes.clear();
        });
    }
}

pub(crate) fn turn_start() {
    if on() {
        watch(|w| w.turns += 1);
    }
}

pub(crate) fn turn_end() {
    if !on() {
        return;
    }
    let done = watch(|w| {
        w.turns = w.turns.saturating_sub(1);
        (w.turns == 0).then(|| {
            (
                std::mem::take(&mut w.turn_updates),
                std::mem::take(&mut w.turn_runs),
            )
        })
    });
    if let Some((updates, runs)) = done {
        missing_batch(&updates, runs);
    }
}

fn missing_batch(updates: &[Option<Origin>], runs: HashMap<u32, TurnRun>) {
    let mut involved = Vec::new();
    let mut readers = Vec::new();
    let mut extra = 0;
    for mut run in runs.into_values() {
        run.updates
            .retain(|&u| updates[u].is_some_and(|at| !is_internal(at.file())));
        if run.updates.len() < 2 {
            continue;
        }
        extra += run.updates.len() - 1;
        readers.push(run.origin);
        involved.extend(run.updates);
    }
    involved.sort_unstable();
    involved.dedup();
    let mut sites = involved.iter().filter_map(|&u| updates[u]);
    let Some(first) = sites.next() else { return };
    readers.sort_unstable_by_key(|at| (at.file(), at.line(), at.column()));
    let mut related = Vec::new();
    relate(
        &mut related,
        "also written at",
        sites.filter(|s| *s != first),
    );
    relate(&mut related, "runs again", readers);
    report(Finding {
        code: Code::MissingBatch,
        severity: Severity::Warning,
        origin: first,
        message: format!("{} writes in a row update the same readers", involved.len()),
        detail: format!(
            "Each write updated the page on its own, which took {extra} unnecessary run{}.",
            if extra == 1 { "" } else { "s" }
        ),
        fix: "put the writes into one `batch(|| { .. })`",
        related,
        count: 1,
    });
}

/// A list was checked and all `rows` keys are where they were. `cloned` tells
/// that its rows hold a copy of their item (`for_each`).
pub(super) fn list_unchanged(list: Origin, rows: usize, cloned: bool) {
    if !on() {
        return;
    }
    let keys = if rows == 1 { "key was" } else { "keys were" };
    let (severity, detail, fix) = if cloned {
        (
            Severity::Warning,
            format!(
                "{rows} {keys} compared and no row was touched. Rows of `for_each` keep the item \
                 they were built with, so a changed item still shows its old content."
            ),
            "use `keyed_list` with one signal per item to update rows in place, or make the \
             changed field part of the key; if nothing changed, do not write the list",
        )
    } else {
        (
            Severity::Hint,
            format!("{rows} {keys} compared for nothing."),
            "write the signal of the row instead of the list, and do not write the list if \
             nothing changed",
        )
    };
    let written = watch(|w| match w.writes.last() {
        Some(write) => Some(write.site),
        None => w.turn_updates.last().copied().flatten(),
    });
    let mut related = Vec::new();
    relate(&mut related, "last write at", written);
    report(Finding {
        code: Code::UnchangedList,
        severity,
        origin: list,
        message: "list changed, but none of its keys did".into(),
        detail,
        fix,
        related,
        count: 1,
    });
}

/// Around the call of a fetcher: a value it delivers at once is no waterfall.
pub(crate) fn fetching() -> Reset<u32> {
    Reset::set(&FETCHING, FETCHING.with(Cell::get) + 1)
}

/// Deliver the value of the resource with this state signal.
pub(crate) fn resolving<R>(state: usize, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<usize>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = WATCH.try_with(|w| w.borrow_mut().resolving = self.0);
        }
    }
    if !on() || FETCHING.with(Cell::get) > 0 {
        return f();
    }
    let _restore = Restore(watch(|w| w.resolving.replace(state)));
    f()
}

/// A new resource starts its first load.
pub(crate) fn first_fetch(state: usize) {
    if !on() {
        return;
    }
    let before = watch(|w| {
        let before = w.resolving.filter(|&s| s != state)?;
        let uses_it = w.frames.last()?.reads.iter().any(|r| r.0 == before);
        (!uses_it).then_some(before)
    });
    let Some(origin) = origin_of(state).filter(|_| before.is_some()) else {
        return;
    };
    let mut related = Vec::new();
    relate(&mut related, "waited for", before.and_then(origin_of));
    report(Finding {
        code: Code::Waterfall,
        severity: Severity::Hint,
        origin,
        message: "resource starts loading only after another one is done".into(),
        detail: "The two requests run one after the other, so the page is ready later than \
                 it could be."
            .into(),
        fix: "if it does not need the other value, create it next to the other resource so \
              both load at once",
        related,
        count: 1,
    });
}

/// Hydration expected `what` and could not use what is there.
pub(super) fn hydration(at: Origin, what: &str, found_other: bool) {
    if !on() {
        return;
    }
    report(Finding {
        code: Code::HydrationMismatch,
        severity: Severity::Warning,
        origin: at,
        message: if found_other {
            format!("hydration found something else instead of {what}")
        } else {
            format!("hydration found nothing where {what} belongs")
        },
        detail: "The browser had to build it again, although the server had rendered the page."
            .into(),
        fix: "render the same on server and client: no time, random values or `cfg` for the \
              target in the view, and valid HTML, because browsers move misplaced tags such \
              as a `<tr>` without `<tbody>`",
        related: Vec::new(),
        count: 1,
    });
}

pub(super) fn signal_not_restored(at: Origin) {
    if !on() {
        return;
    }
    report(Finding {
        code: Code::HydrationMismatch,
        severity: Severity::Warning,
        origin: at,
        message: "resumable signal was not restored".into(),
        detail: "The page has no matching saved value, so the signal starts with its fallback."
            .into(),
        fix: "create the same resumable signals in the same order on server and client, with \
              the same types",
        related: Vec::new(),
        count: 1,
    });
}
