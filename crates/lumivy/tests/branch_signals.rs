//! Signals created in a control-flow branch or row are freed with it.

use lumivy::task::run_until_stalled;
use lumivy::testing::mount;
use lumivy::{
    computed, dyn_view, for_each, portal, show, signal, spawn_local, text, view, Signal, View,
};
use std::cell::{Cell, RefCell};
use std::future::poll_fn;
use std::rc::Rc;
use std::task::{Poll, Waker};

struct Probe(Rc<Cell<i32>>);

impl Drop for Probe {
    fn drop(&mut self) {
        self.0.set(self.0.get() - 1);
    }
}

fn probe(live: &Rc<Cell<i32>>) -> Signal<Probe> {
    live.set(live.get() + 1);
    signal(Probe(live.clone()))
}

fn live_after_switches(build: impl FnOnce(Signal<u64>, Rc<Cell<i32>>) -> View) -> i32 {
    let live = Rc::new(Cell::new(0));
    let n = signal(0u64);
    let ui = mount(&build(n, live.clone()));
    for i in 1..=30 {
        n.set(i);
    }
    let count = live.get();
    drop(ui);
    count
}

#[test]
fn dyn_view_keeps_only_the_current_branch() {
    let live = live_after_switches(|n, live| {
        dyn_view(move || {
            n.get();
            probe(&live);
            text("x")
        })
    });
    assert_eq!(live, 1);
}

#[test]
fn show_keeps_only_the_current_branch() {
    let live = live_after_switches(|n, live| {
        show(
            move || n.get() % 2 == 0,
            move || {
                probe(&live);
                text("x")
            },
        )
    });
    assert_eq!(live, 1);
}

#[test]
fn for_each_frees_removed_rows() {
    let live = live_after_switches(|n, live| {
        let rows = computed(move || vec![n.get(), n.get() + 1]).as_signal();
        for_each(
            rows,
            |x: &u64| *x,
            move |_| {
                probe(&live);
                text("x")
            },
        )
    });
    assert_eq!(live, 2);
}

#[test]
fn nested_regions_and_portals_are_freed_with_the_branch() {
    let live = live_after_switches(|n, live| {
        dyn_view(move || {
            n.get();
            let (a, b) = (live.clone(), live.clone());
            let inner = dyn_view(move || {
                probe(&a);
                text("inner")
            });
            probe(&b);
            let c = live.clone();
            view! { <div>{inner}{portal("#modal", dyn_view(move || { probe(&c); text("p") }))}</div> }
        })
    });
    assert_eq!(live, 3);
}

#[test]
fn handler_can_close_its_branch_and_still_use_its_signals() {
    let open = signal(true);
    let saved = signal(String::new());
    let stale: Rc<RefCell<Option<Signal<String>>>> = Rc::default();
    let out = stale.clone();
    let ui = mount(&show(
        move || open.get(),
        move || {
            let draft = signal("draft".to_string());
            *out.borrow_mut() = Some(draft);
            view! {
                <button id="save" on:click={move || {
                    open.set(false);
                    saved.set(draft.get_untracked());
                }}>"Save"</button>
            }
        },
    ));
    ui.click("save").unwrap();
    assert_eq!(saved.get_untracked(), "draft");
    let draft = stale.borrow().unwrap();
    assert!(!draft.is_alive());
}

#[test]
fn async_write_after_the_branch_is_gone_is_ignored() {
    let page = signal(0);
    let waker: Rc<RefCell<Option<Waker>>> = Rc::default();
    let alive_after = Rc::new(Cell::new(None));
    let (w, a) = (waker.clone(), alive_after.clone());
    let ui = mount(&dyn_view(move || {
        if page.get() == 0 {
            let data = signal(0);
            let (w, a) = (w.clone(), a.clone());
            spawn_local(async move {
                poll_fn(|cx| match w.replace(Some(cx.waker().clone())) {
                    Some(_) => Poll::Ready(()),
                    None => Poll::Pending,
                })
                .await;
                data.set(7);
                a.set(Some(data.is_alive()));
            });
            view! { <p>{data}</p> }
        } else {
            // Reuses the freed box: the late write must not reach it.
            let other = signal(1);
            view! { <p>{other}</p> }
        }
    }));
    run_until_stalled();
    page.set(1);
    waker.borrow().as_ref().unwrap().wake_by_ref();
    run_until_stalled();
    assert_eq!(alive_after.get(), Some(false));
    assert!(ui.html().contains("<p>1</p>"), "{}", ui.html());
}

#[test]
fn a_plain_read_in_a_row_does_not_subscribe_the_list() {
    let label = signal(0u32);
    let keys = Rc::new(Cell::new(0));
    let counter = keys.clone();
    let rows = signal((0..100u32).collect::<Vec<_>>());
    let ui = mount(&for_each(
        rows,
        move |n: &u32| {
            counter.set(counter.get() + 1);
            *n
        },
        move |n| {
            let snapshot = label.get();
            text(format!("{n}:{snapshot}"))
        },
    ));
    let before = keys.get();
    label.set(1);
    assert_eq!(keys.get(), before);
    drop(ui);
}

#[test]
fn a_region_changed_before_it_is_attached_shows_the_new_content() {
    let open = signal(false);
    let rows = signal(vec![1u32]);
    let page = move || {
        lumivy::fragment([
            show(move || open.get(), || view! { <p>"open"</p> }),
            for_each(rows, |n| *n, |n| view! { <b>{n}</b> }),
            // Builds after its siblings and changes them while mounting.
            dyn_view(move || {
                open.set(true);
                rows.set(vec![2, 3]);
                text("!")
            }),
        ])
    };
    let ui = mount(&page());
    assert_eq!(ui.html(), "<p>open</p><b>2</b><b>3</b>!");
    open.set(false);
    rows.set(vec![3]);
    assert_eq!(ui.html(), "<b>3</b>!");
}
