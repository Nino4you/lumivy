//! Lumivy Lens: where reactive work comes from. Only with the `lens`
//! feature; without it this module does not exist and nothing else in the
//! runtime changes.
//!
//! With `lens`, [`signal`](crate::signal), [`Effect`](crate::Effect) and
//! [`Computed`](crate::Computed) remember the source location that created
//! them. [`trace`] records which signals changed and which effects and
//! computeds ran while a closure executes. [`doctor`] looks at the
//! same work and reports mistakes. Outside of both, the cost is a few
//! thread-local flag checks per read, write and run.
//!
//! ```rust
//! use lumivy_core::{effect, lens, signal};
//!
//! let count = signal(0);
//! let _e = effect(move || {
//!     let _ = count.get();
//! });
//! let ((), trace) = lens::trace(|| count.set(1));
//! assert_eq!(trace.sets().count(), 1);
//! assert_eq!(trace.runs().count(), 1);
//! assert!(trace.to_json().contains("\"kind\":\"effect\""));
//! ```
//!
//! [`doctor`] goes one step further and tells what is wrong with that work.

pub mod doctor;
pub(crate) mod watch;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::panic::Location;

/// Source location that created a signal, effect or computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Origin {
    file: &'static str,
    line: u32,
    column: u32,
}

impl Origin {
    /// An origin from `file!()`, `line!()` and `column!()`.
    pub const fn new(file: &'static str, line: u32, column: u32) -> Origin {
        Origin { file, line, column }
    }

    /// The location of the caller, through `#[track_caller]` functions.
    #[track_caller]
    pub fn caller() -> Origin {
        Origin::from(Location::caller())
    }

    /// File path as the compiler saw it.
    pub fn file(&self) -> &'static str {
        self.file
    }

    /// Line, counted from 1.
    pub fn line(&self) -> u32 {
        self.line
    }

    /// Column, counted from 1.
    pub fn column(&self) -> u32 {
        self.column
    }
}

impl From<&'static Location<'static>> for Origin {
    fn from(l: &'static Location<'static>) -> Origin {
        Origin::new(l.file(), l.line(), l.column())
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.file(), self.line(), self.column())
    }
}

/// What ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RunKind {
    /// An [`Effect`](crate::Effect) created by app code.
    Effect,
    /// A [`Computed`](crate::Computed) recomputing its value.
    Computed,
    /// A renderer effect that keeps a DOM node in sync. Its origin is the
    /// `view!` (or `el`) call that created the element.
    Binding,
}

impl RunKind {
    fn as_str(self) -> &'static str {
        match self {
            RunKind::Effect => "effect",
            RunKind::Computed => "computed",
            RunKind::Binding => "binding",
        }
    }
}

/// One step of a [`Trace`], in the order it happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TraceEvent {
    /// A signal changed and notified its readers. `origin` is `None` for
    /// a signal created before [`trace`] could see it (never with `lens`
    /// on from the start).
    Set { origin: Option<Origin> },
    /// An effect or computed ran.
    Run { kind: RunKind, origin: Origin },
}

/// Reactive work recorded by [`trace`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trace {
    events: Vec<TraceEvent>,
}

impl Trace {
    /// All events in order.
    pub fn events(&self) -> &[TraceEvent] {
        &self.events
    }

    /// Origins of the signals that changed, in order.
    pub fn sets(&self) -> impl Iterator<Item = Option<Origin>> + '_ {
        self.events.iter().filter_map(|e| match e {
            TraceEvent::Set { origin } => Some(*origin),
            TraceEvent::Run { .. } => None,
        })
    }

    /// Effects and computeds that ran, in order.
    pub fn runs(&self) -> impl Iterator<Item = (RunKind, Origin)> + '_ {
        self.events.iter().filter_map(|e| match e {
            TraceEvent::Run { kind, origin } => Some((*kind, *origin)),
            TraceEvent::Set { .. } => None,
        })
    }

    /// Stable JSON for tools and coding agents:
    /// `{"lens":1,"events":[{"event":"set","origin":"src/lib.rs:4:17"},
    /// {"event":"run","kind":"effect","origin":"src/lib.rs:5:14"}]}`.
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"lens\":1,\"events\":[");
        for (i, e) in self.events.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            match e {
                TraceEvent::Set { origin } => {
                    out.push_str("{\"event\":\"set\",\"origin\":");
                    push_origin(&mut out, *origin);
                    out.push('}');
                }
                TraceEvent::Run { kind, origin } => {
                    out.push_str("{\"event\":\"run\",\"kind\":\"");
                    out.push_str(kind.as_str());
                    out.push_str("\",\"origin\":");
                    push_origin(&mut out, Some(*origin));
                    out.push('}');
                }
            }
        }
        out.push_str("]}");
        out
    }
}

impl fmt::Display for Trace {
    /// One line per event, for test failure messages.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for e in &self.events {
            match e {
                TraceEvent::Set { origin: Some(o) } => writeln!(f, "set  signal   {o}")?,
                TraceEvent::Set { origin: None } => writeln!(f, "set  signal   (unknown)")?,
                TraceEvent::Run { kind, origin } => {
                    writeln!(f, "run  {:<8} {origin}", kind.as_str())?
                }
            }
        }
        Ok(())
    }
}

fn push_origin(out: &mut String, origin: Option<Origin>) {
    let Some(o) = origin else {
        out.push_str("null");
        return;
    };
    out.push('"');
    push_escaped(out, o.file());
    out.push_str(&format!(":{}:{}\"", o.line(), o.column()));
}

/// `text` as the inside of a JSON string.
fn push_escaped(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
}

/// Whether `file` belongs to a Lumivy crate, in a checkout or a registry.
fn is_internal(file: &str) -> bool {
    own_crate(file).is_some()
}

/// Folder name of the Lumivy crate whose source `file` is.
fn own_crate(file: &str) -> Option<&str> {
    const HERE: &str = file!();
    let crates = HERE.get(..HERE.rfind("lumivy-core")?)?;
    let mut parts = file.strip_prefix(crates)?.split(['/', '\\']);
    let dir = parts.next()?;
    let ours = dir == "lumivy" || dir.starts_with("lumivy-");
    (ours && parts.next() == Some("src")).then_some(dir)
}

/// Creation site of the signal stored at `addr`.
fn origin_of(addr: usize) -> Option<Origin> {
    SIGNALS.with(|s| s.borrow().get(&addr).copied())
}

/// Diagnostics collected while hydrating a page.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HydrationReport {
    /// Nodes reused from the server-rendered DOM.
    pub reused: usize,
    /// Matching slots with a different node that had to be replaced.
    pub replaced: usize,
    /// Nodes created where the server DOM had nothing.
    pub unexpected: usize,
    /// Restored signals that were missing or did not decode, as `file:line:col`.
    pub signal_mismatches: Vec<String>,
}

impl HydrationReport {
    /// Number of restored signal mismatches.
    pub fn mismatched_signals(&self) -> usize {
        self.signal_mismatches.len()
    }

    /// One-line summary for the Lens overlay and test assertions.
    pub fn summary(&self) -> String {
        let total = self.reused + self.replaced + self.unexpected + self.mismatched_signals();
        if total == 0 {
            return String::new();
        }
        let mut out = format!(
            "{} reused, {} replaced, {} unexpected, {} signal mismatch{}",
            self.reused,
            self.replaced,
            self.unexpected,
            self.signal_mismatches.len(),
            if self.signal_mismatches.len() == 1 {
                ""
            } else {
                "es"
            }
        );
        if let Some(first) = self.signal_mismatches.first() {
            out.push_str(" (");
            out.push_str(first);
            out.push(')');
        }
        out
    }
}

thread_local! {
    static HYDRATION: RefCell<HydrationReport> = RefCell::new(HydrationReport::default());
}

/// Snapshot of the hydration diagnostics collected since the last reset.
pub fn hydration_report() -> HydrationReport {
    HYDRATION.with(|report| report.borrow().clone())
}

/// Clear the hydration diagnostics before a new hydration pass.
pub fn reset_hydration_report() {
    HYDRATION.with(|report| *report.borrow_mut() = HydrationReport::default());
}

#[doc(hidden)]
pub fn record_hydration_reused() {
    HYDRATION.with(|report| report.borrow_mut().reused += 1);
}

#[doc(hidden)]
pub fn record_hydration_replaced() {
    HYDRATION.with(|report| report.borrow_mut().replaced += 1);
}

#[doc(hidden)]
pub fn record_hydration_unexpected() {
    HYDRATION.with(|report| report.borrow_mut().unexpected += 1);
}

#[doc(hidden)]
pub fn record_hydration_signal_mismatch(origin: Origin) {
    watch::signal_not_restored(origin);
    let text = origin.to_string();
    HYDRATION.with(|report| {
        let mut report = report.borrow_mut();
        if report.signal_mismatches.last() != Some(&text) {
            report.signal_mismatches.push(text);
        }
    });
}

/// Hydration could not adopt a node for `what`. Without an origin of its own
/// it is reported at the enclosing element.
#[doc(hidden)]
pub fn record_hydration_miss(origin: Option<Origin>, what: &str, found_other: bool) {
    if found_other {
        record_hydration_replaced();
    } else {
        record_hydration_unexpected();
    }
    if let Some(at) = origin.or_else(|| BINDING.with(Cell::get)) {
        watch::hydration(at, what, found_other);
    }
}

/// A list compared all its keys and found no difference. `cloned` tells that
/// its rows hold copies of the items.
#[doc(hidden)]
pub fn record_unchanged_list(list: Origin, rows: usize, cloned: bool) {
    watch::list_unchanged(list, rows, cloned);
}

/// Guard for [`__building`](crate::__building). Effects created by app code
/// inside a view are its own, not bindings of the element around it.
pub(crate) fn building() -> impl Drop {
    struct Building {
        _binding: watch::Reset<Option<Origin>>,
        _reads: (watch::Reset<bool>, watch::Reset<u32>),
    }
    impl Drop for Building {
        fn drop(&mut self) {}
    }
    Building {
        _binding: watch::Reset::set(&BINDING, None),
        _reads: watch::building(),
    }
}

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static EVENTS: RefCell<Vec<TraceEvent>> = const { RefCell::new(Vec::new()) };
    // Signal box address -> creation site. An address reused after a
    // signal is freed is overwritten by the next `signal()` there.
    static SIGNALS: RefCell<HashMap<usize, Origin>> = RefCell::new(HashMap::new());
    // Element origin while a renderer wires that element's bindings.
    static BINDING: Cell<Option<Origin>> = const { Cell::new(None) };
    static NEXT_RUN: Cell<u32> = const { Cell::new(0) };
}

/// Run `f` with `origin` as the origin of every effect it creates, which
/// are then reported as [`RunKind::Binding`]. For renderers: wrap the
/// wiring of one element and its children. `None` keeps the outer one.
pub fn with_binding_origin<R>(origin: Option<Origin>, f: impl FnOnce() -> R) -> R {
    let Some(origin) = origin else {
        return f();
    };
    let _restore = watch::Reset::set(&BINDING, Some(origin));
    f()
}

/// Run `f` and record the reactive work it causes. Nested calls record
/// into the outermost trace and return an empty inner one.
pub fn trace<R>(f: impl FnOnce() -> R) -> (R, Trace) {
    if ACTIVE.with(Cell::get) {
        return (f(), Trace::default());
    }
    struct Stop;
    impl Drop for Stop {
        fn drop(&mut self) {
            ACTIVE.with(|a| a.set(false));
        }
    }
    EVENTS.with(|e| e.borrow_mut().clear());
    ACTIVE.with(|a| a.set(true));
    let stop = Stop;
    let out = f();
    drop(stop);
    let events = EVENTS.with(|e| std::mem::take(&mut *e.borrow_mut()));
    (out, Trace { events })
}

/// Creation site of the signal stored at `addr`, if `lens` saw it.
pub(crate) fn signal_created(addr: usize, at: &'static Location<'static>) {
    SIGNALS.with(|s| s.borrow_mut().insert(addr, Origin::from(at)));
    watch::signal_created(addr);
}

/// The signal at `addr` changed. `site` is `None` for the value of a computed.
#[inline]
pub(crate) fn signal_set(addr: usize, site: Option<&'static Location<'static>>) {
    if ACTIVE.with(Cell::get) {
        let origin = origin_of(addr);
        EVENTS.with(|e| e.borrow_mut().push(TraceEvent::Set { origin }));
    }
    watch::write(addr, site.map(Origin::from));
}

/// Wrap an effect or computed body so each run is recorded. `source` is the
/// signal it is bound to without reading it.
pub(crate) fn wrap_run<R>(
    kind: RunKind,
    at: &'static Location<'static>,
    source: Option<usize>,
    mut f: impl FnMut() -> R,
) -> impl FnMut() -> R {
    let (kind, origin) = match BINDING.with(Cell::get) {
        Some(o) if kind == RunKind::Effect => (RunKind::Binding, o),
        // Created by a renderer outside of any element.
        None if kind == RunKind::Effect
            && own_crate(at.file()).is_some_and(|c| c.starts_with("lumivy-web")) =>
        {
            (RunKind::Binding, Origin::from(at))
        }
        _ => (kind, Origin::from(at)),
    };
    let binding = (kind == RunKind::Binding).then_some(origin);
    let id = NEXT_RUN.with(|n| n.replace(n.get().wrapping_add(1)));
    move || {
        let _run = watch::run(id, kind, origin, source);
        if ACTIVE.with(Cell::get) {
            EVENTS.with(|e| e.borrow_mut().push(TraceEvent::Run { kind, origin }));
        }
        // What a region builds later still belongs to its element.
        with_binding_origin(binding, &mut f)
    }
}
