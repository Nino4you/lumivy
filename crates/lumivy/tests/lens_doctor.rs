// Lens Doctor: every rule fires where it should, and only there. Run with
// `--features lens`.
#![cfg(all(feature = "lens", not(target_arch = "wasm32")))]

use lumivy::lens::doctor::{check, Code, Report, Severity};
use lumivy::{
    assert_healthy, batch, computed, create_resource, dyn_view, effect, for_each, keyed_list, show,
    signal, spawn_local, suspense_resource, testing, untrack, view, Resource, ResourceSetter,
    Signal, View,
};
use std::cell::RefCell;
use std::rc::Rc;

fn codes(report: &Report) -> Vec<Code> {
    report.findings().iter().map(|f| f.code()).collect()
}

/// The only finding is `code` on `line` of this file.
#[track_caller]
fn assert_only(report: &Report, code: Code, line: u32) {
    assert_eq!(codes(report), [code], "{report}");
    let at = report.findings()[0].origin();
    assert!(at.file().ends_with("lens_doctor.rs"), "{report}");
    assert_eq!(at.line(), line, "{report}");
}

#[test]
fn normal_updates_are_healthy() {
    let rows = signal(vec![signal(100), signal(200)]);
    let open = signal(false);
    let total = computed(move || rows.with(|r| r.iter().map(|s| s.get()).sum::<i32>()));
    let ui = testing::mount(&view! {
        <button id="add" on:click={move || rows.update(|r| { let n = r.len() as i32; r.push(signal(n)) })}>"add"</button>
        <button id="inc" on:click={move || rows.with(|r| r[0]).update(|n| *n += 1)}>"inc"</button>
        <button id="open" on:click={move || open.update(|o| *o = !*o)}>"open"</button>
        <p>{total}</p>
        <ul>{keyed_list(rows, |n| *n, |n| view! { <li>{n}</li> })}</ul>
        {show(move || open.get(), move || view! { <b>{move || total.get() + 1}</b> })}
    });
    let ((), report) = check(|| {
        for id in ["add", "inc", "open", "add", "open", "open"] {
            ui.click(id).unwrap();
        }
    });
    assert!(report.is_empty(), "{report}");
    assert_eq!(report.to_json(), r#"{"lens":1,"findings":[]}"#);
}

#[test]
fn an_effect_that_writes_makes_readers_run_again() {
    let net = signal(100);
    let gross = signal(119);
    let label = signal(String::new());
    let _shown = effect(move || label.set(format!("{} / {}", net.get(), gross.get())));
    let line = line!() + 1;
    let _sync = effect(move || gross.set(net.get() * 119 / 100));
    let ((), report) = check(|| net.set(200));
    assert_only(&report, Code::WriteDuringUpdate, line);
    let related: Vec<_> = report.findings()[0].related().map(|r| r.0).collect();
    assert_eq!(related, ["runs again", "signal created at"], "{report}");

    // The advice works.
    let net = signal(100);
    let gross = computed(move || net.get() * 119 / 100);
    let _shown = effect(move || label.set(format!("{} / {}", net.get(), gross.get())));
    assert_healthy!(net.set(200));
}

#[test]
fn the_write_is_found_through_a_computed() {
    let a = signal(1);
    let b = signal(1);
    let unrelated = signal(0);
    let sum = computed(move || a.get() + b.get());
    let _reader = effect(move || {
        sum.get();
    });
    let line = line!() + 2;
    let _writer = effect(move || {
        b.set(a.get() * 10);
    });
    let _other = effect(move || {
        unrelated.get();
    });
    let ((), report) = check(|| a.set(2));
    assert_only(&report, Code::WriteDuringUpdate, line);
}

#[test]
#[should_panic(expected = "warning[LUM001]: effects trigger each other without end")]
fn an_endless_loop_panics_with_the_finding() {
    let a = signal(0u32);
    let b = signal(0u32);
    let on = signal(false);
    let _x = effect(move || {
        if on.get() {
            b.set(a.get().wrapping_add(1));
        }
    });
    let _y = effect(move || {
        if on.get() {
            a.set(b.get().wrapping_add(1));
        }
    });
    let _ = check(|| on.set(true));
}

#[test]
fn an_effect_that_writes_what_it_read() {
    let n = signal(1);
    let line = line!() + 3;
    let _clamp = effect(move || {
        if n.get() > 10 {
            n.set(10);
        }
    });
    let ((), report) = check(|| n.set(50));
    assert_only(&report, Code::OwnWrite, line);

    // Counting without a tracked read is fine.
    let runs = signal(0);
    let _count = effect(move || {
        n.get();
        runs.update(|r| *r += 1);
        runs.set(runs.get_untracked() + 1);
    });
    assert_healthy!(n.set(3));
}

#[test]
fn writes_in_a_row_need_a_batch() {
    let first = signal("Ada".to_string());
    let last = signal("Lovelace".to_string());
    let line = line!() + 4;
    let ui = testing::mount(&view! {
        <p>{move || format!("{} {}", first.get(), last.get())}</p>
        <button id="set" on:click={move || {
            first.set("Alan".into());
            last.set("Turing".into());
        }}>"set"</button>
        <button id="batched" on:click={move || batch(|| {
            first.set("Grace".into());
            last.set("Hopper".into());
        })}>"set"</button>
    });
    let ((), report) = check(|| ui.click("set").unwrap());
    assert_only(&report, Code::MissingBatch, line);
    let finding = &report.findings()[0];
    assert!(finding.message().starts_with("2 writes"), "{report}");
    let also: Vec<_> = finding
        .related()
        .filter(|r| r.0 == "also written at")
        .map(|r| r.1.line())
        .collect();
    assert_eq!(also, [line + 1], "{report}");

    assert_healthy!(ui.click("batched").unwrap());
    // Two interactions are two updates.
    let one = signal(0);
    let _reader = effect(move || {
        one.get();
    });
    assert_healthy!({
        one.set(1);
        one.set(2);
    });
}

#[derive(Clone)]
struct Todo {
    id: u32,
    done: bool,
}

#[test]
fn a_list_without_changed_keys() {
    let todos = signal(vec![
        Todo { id: 1, done: false },
        Todo { id: 2, done: false },
    ]);
    let line = line!() + 2;
    let ui = testing::mount(&view! {
        <ul>{for_each(todos, |t| t.id, |t| view! { <li>{if t.done { "done" } else { "open" }}</li> })}</ul>
    });
    let ((), report) = check(|| todos.update(|t| t[0].done = true));
    assert_only(&report, Code::UnchangedList, line);
    assert_eq!(report.findings()[0].severity(), Severity::Warning);
    assert!(!ui.html().contains("done"), "the row is really stale");

    let ((), report) = check(|| todos.update(|t| t.truncate(1)));
    assert!(report.is_empty(), "{report}");

    // `keyed_list` rows update on their own: only wasted work.
    let rows = signal(vec![signal(1)]);
    let line = line!() + 1;
    let ui = testing::mount(&keyed_list(rows, |n| *n, |n| view! { <li>{n}</li> }));
    let ((), report) = check(|| rows.update(|_| {}));
    assert_only(&report, Code::UnchangedList, line);
    assert_eq!(report.findings()[0].severity(), Severity::Hint);
    assert_healthy!(rows.update(|_| {}));
    drop(ui);
}

type Pending = Rc<RefCell<Vec<(u32, ResourceSetter<u32>)>>>;

fn load(id: u32, pending: &Pending) -> impl Fn(u32, ResourceSetter<u32>) {
    let pending = pending.clone();
    move |_, setter| pending.borrow_mut().push((id, setter))
}

fn deliver(id: u32, pending: &Pending) {
    let mut all = pending.borrow_mut();
    let at = all.iter().position(|p| p.0 == id).expect("requested");
    let setter = all.remove(at).1;
    drop(all);
    setter.resolve(id);
}

#[test]
fn a_resource_that_waits_for_another() {
    let pending = Pending::default();
    let user: Resource<u32> = create_resource(|| 0, load(1, &pending));
    let inner = pending.clone();
    let line = line!() + 6;
    let page = suspense_resource(
        user,
        || view! { <p>"loading"</p> },
        |e| view! { <p>{e}</p> },
        move |_| {
            let news: Resource<u32> = create_resource(|| 0, load(2, &inner));
            view! { <p>{move || news.ready().unwrap_or(0).to_string()}</p> }
        },
    );
    let ui = testing::mount(&page);
    let ((), report) = check(|| deliver(1, &pending));
    assert_only(&report, Code::Waterfall, line);
    assert_eq!(report.findings()[0].severity(), Severity::Hint);
    let ((), report) = check(|| deliver(2, &pending));
    assert!(report.is_empty(), "{report}");
    assert!(ui.html().contains('2'));
}

#[test]
fn a_resource_that_uses_the_other_one_has_to_wait() {
    let pending = Pending::default();
    let user: Resource<u32> = create_resource(|| 0, load(1, &pending));
    let inner = pending.clone();
    let ui = testing::mount(&dyn_view(move || {
        if user.loading() {
            return View::Empty;
        }
        let posts: Resource<u32> =
            create_resource(move || user.ready().unwrap_or(0), load(2, &inner));
        view! { <p>{move || posts.ready().unwrap_or(0).to_string()}</p> }
    }));
    let ((), report) = check(|| deliver(1, &pending));
    assert!(report.is_empty(), "{report}");
    drop(ui);
}

#[test]
fn a_value_that_was_read_only_once() {
    let theme = signal("light");
    let items = signal(vec![1, 2, 3]);
    let line = line!() + 5;
    let ui = testing::mount(&for_each(
        items,
        |n| *n,
        move |n| {
            let now = theme.get();
            let _snapshot = theme.get_untracked();
            let _meant = untrack(|| theme.get());
            let live = move || theme.get();
            view! { <li class={now}>{n} {live}</li> }
        },
    ));
    let ((), report) = check(|| theme.set("dark"));
    assert_only(&report, Code::FrozenRead, line);
    let changed = report.findings()[0].related().next().unwrap();
    assert_eq!(changed.0, "changed at");

    // Nobody shows the old value any more.
    items.set(Vec::new());
    assert_healthy!(theme.set("blue"));
    drop(ui);
}

#[test]
fn reads_in_handlers_and_dyn_view_are_not_frozen() {
    let open = signal(true);
    let n = signal(0);
    let ui = testing::mount(&show(
        move || open.get(),
        move || {
            view! {
                <button id="b" on:click={move || n.set(n.get() + 1)}>"b"</button>
                {dyn_view(move || { let now = n.get(); view! { <i>{now}</i> } })}
            }
        },
    ));
    assert_healthy!({
        ui.click("b").unwrap();
        ui.click("b").unwrap();
    });
    assert!(ui.html().contains("<i>2</i>"));
}

#[test]
fn findings_are_counted_and_nested_checks_see_them() {
    let n: Signal<i32> = signal(1);
    let _e = effect(move || {
        if n.get() > 10 {
            n.set(10);
        }
    });
    let (inner, outer) = check(|| {
        n.set(20);
        check(|| n.set(30)).1
    });
    assert_eq!(inner.findings()[0].count(), 1);
    assert_eq!(outer.findings()[0].count(), 2);
    let ((), after) = check(|| ());
    assert!(after.is_empty());
}

#[test]
fn text_and_json_name_the_place_and_the_fix() {
    let n = signal(1);
    let (line, _e) = (
        line!() + 2,
        effect(move || {
            n.set(n.get().min(10));
        }),
    );
    let ((), report) = check(|| n.set(50));
    let text = report.to_string();
    let first = text.lines().next().unwrap();
    assert!(first.contains(&format!("lens_doctor.rs:{line}:")), "{text}");
    assert!(
        first.ends_with(": warning[LUM002]: effect writes a signal it has read"),
        "{text}"
    );
    assert!(text.contains("\n  fix: "), "{text}");
    let json = report.to_json();
    assert!(json.contains(&format!("\"line\":{line},")), "{json}");
    assert!(
        json.contains("\"level\":\"warning\",\"code\":\"LUM002\""),
        "{json}"
    );
    assert!(
        json.contains("\"related\":[{\"label\":\"read at\",\"file\":"),
        "{json}"
    );
}

#[test]
fn a_task_poll_is_one_turn() {
    let a = signal(0);
    let b = signal(0);
    let _r = effect(move || {
        let _ = a.get() + b.get();
    });
    spawn_local(async move {
        a.set(1);
        b.set(1);
    });
    let (_, report) = check(lumivy_core::task::run_until_stalled);
    assert_eq!(codes(&report), [Code::MissingBatch], "{report}");
}

#[test]
#[should_panic(expected = "lens doctor found mistakes in `n.set(50)`")]
fn assert_healthy_panics() {
    let n = signal(1);
    let _e = effect(move || n.set(n.get().min(10)));
    assert_healthy!(n.set(50));
}
