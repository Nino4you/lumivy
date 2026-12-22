// Lumivy Lens: origins and traces. Run with `--features lens`.
#![cfg(all(feature = "lens", not(target_arch = "wasm32")))]

use lumivy::lens::{self, RunKind, TraceEvent};
use lumivy::{assert_updates, batch, computed, effect, signal, testing, view};

#[test]
fn trace_names_the_signal_and_effect_sites() {
    let (sig_line, count) = (line!(), signal(0));
    let (eff_line, _e) = (
        line!(),
        effect(move || {
            let _ = count.get();
        }),
    );
    let ((), trace) = lens::trace(|| count.set(1));
    let sets: Vec<_> = trace.sets().collect();
    assert_eq!(sets.len(), 1);
    let set = sets[0].expect("signal origin");
    assert!(set.file().ends_with("lens_trace.rs"), "{set}");
    assert_eq!(set.line(), sig_line);
    let runs: Vec<_> = trace.runs().collect();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].0, RunKind::Effect);
    assert_eq!(runs[0].1.line(), eff_line + 1);
}

#[test]
fn equal_write_records_nothing() {
    let n = signal(3);
    let _e = effect(move || {
        let _ = n.get();
    });
    let ((), trace) = lens::trace(|| n.set(3));
    assert!(trace.events().is_empty(), "{trace}");
}

#[test]
fn batch_shows_two_sets_and_one_run() {
    let a = signal(1);
    let b = signal(2);
    let _e = effect(move || {
        let _ = a.get() + b.get();
    });
    let ((), trace) = lens::trace(|| {
        batch(|| {
            a.set(10);
            b.set(20);
        })
    });
    assert_eq!(trace.sets().count(), 2, "{trace}");
    assert_eq!(trace.runs().count(), 1, "{trace}");
}

#[test]
fn computed_runs_are_marked() {
    let a = signal(1);
    let doubled = computed(move || a.get() * 2);
    let _e = effect(move || {
        let _ = doubled.get();
    });
    let ((), trace) = lens::trace(|| a.set(2));
    let kinds: Vec<_> = trace.runs().map(|(k, _)| k).collect();
    assert_eq!(kinds, [RunKind::Computed, RunKind::Effect], "{trace}");
}

#[test]
fn json_is_stable() {
    let n = signal(0);
    let _e = effect(move || {
        let _ = n.get();
    });
    let ((), trace) = lens::trace(|| n.set(1));
    let json = trace.to_json();
    assert!(json.starts_with("{\"lens\":1,\"events\":[{\"event\":\"set\",\"origin\":\""));
    assert!(json.contains("lens_trace.rs:"), "{json}");
    assert!(json.contains("{\"event\":\"run\",\"kind\":\"effect\",\"origin\":\""));
    assert!(json.ends_with("]}"));
}

#[test]
fn nested_trace_records_into_the_outer_one() {
    let n = signal(0);
    let ((), outer) = lens::trace(|| {
        let ((), inner) = lens::trace(|| n.set(1));
        assert!(inner.events().is_empty());
    });
    assert_eq!(outer.events().len(), 1);
    assert!(matches!(outer.events()[0], TraceEvent::Set { .. }));
}

#[test]
fn mount_trace_combines_dom_ops_and_reactive_work() {
    let count = signal(0);
    let ui = testing::mount(&view! {
        <button id="inc" on:click={move || count.update(|n| *n += 1)}>"+"</button>
        <p>{count}</p>
    });
    let (ops, trace) = ui.trace(|| ui.click("inc").unwrap());
    assert_eq!(ops.text_writes, 1);
    assert_eq!(trace.sets().count(), 1);
    assert_eq!(trace.runs().count(), 1, "{trace}");
    assert_eq!(trace.runs().next().unwrap().0, RunKind::Binding);
}

#[test]
fn bindings_report_their_tag_line() {
    let count = signal(0);
    let p_line = line!() + 4;
    let ui = testing::mount(&view! {
        <div>
            <button id="inc" on:click={move || count.update(|n| *n += 1)}>"+"</button>
            <p class:odd={move || count.get() % 2 == 1}>{count}</p>
        </div>
    });
    let (_, trace) = ui.trace(|| ui.click("inc").unwrap());
    let runs: Vec<_> = trace.runs().collect();
    assert_eq!(runs.len(), 2, "{trace}");
    for (kind, origin) in runs {
        assert_eq!(kind, RunKind::Binding);
        assert!(origin.file().ends_with("lens_trace.rs"), "{origin}");
        assert_eq!(origin.line(), p_line, "{trace}");
    }
}

#[test]
fn builder_elements_report_the_el_call() {
    let count = signal(0);
    let (el_line, ui) = (
        line!(),
        testing::mount(&lumivy::el("span").child(count).build()),
    );
    let (_, trace) = ui.trace(|| count.set(1));
    let runs: Vec<_> = trace.runs().collect();
    assert_eq!(runs.len(), 1, "{trace}");
    assert_eq!(runs[0].0, RunKind::Binding);
    assert_eq!(runs[0].1.line(), el_line + 1, "{trace}");
}

#[test]
#[should_panic(expected = "reactive work (lens):\nset  signal")]
fn broken_contract_shows_the_trace() {
    let count = signal(0);
    let ui = testing::mount(&view! {
        <button id="inc" on:click={move || count.update(|n| *n += 1)}>"+"</button>
        <p>{count}</p>
    });
    assert_updates!(ui, ui.click("inc").unwrap());
}

#[test]
fn elements_in_a_component_tag_report_their_line() {
    #[lumivy::component]
    fn Frame(children: lumivy::View) -> lumivy::View {
        view! { <section>{children}</section> }
    }
    let n = signal(0);
    let p_line = line!() + 3;
    let ui = view! {
        <Frame>
            <p>{n}</p>
        </Frame>
    };
    let page = testing::mount(&ui);
    let (_, trace) = lens::trace(|| n.set(1));
    let runs: Vec<_> = trace.runs().collect();
    assert_eq!(runs.len(), 1, "{trace}");
    assert_eq!(runs[0].1.line(), p_line, "{trace}");
    drop(page);
}
