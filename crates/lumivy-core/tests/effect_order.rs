//! An effect always runs before, and can dispose, the effects it created.

use lumivy_core::{batch, computed, signal, Effect, Scope, Signal};
use std::cell::Cell;
use std::rc::Rc;

/// Parent shows a child only while `opt` is set; the child unwraps it.
fn guarded_child(opt: Signal<Option<u32>>, other: Signal<u32>, seen: Rc<Cell<u32>>) {
    let is_some = move || opt.with(Option::is_some);
    let _ = Effect::new_in(Scope::new(), move || {
        if is_some() {
            let seen = seen.clone();
            std::mem::forget(Effect::new(move || {
                other.get();
                seen.set(opt.get().expect("child ran before its parent"));
            }));
        }
    });
}

#[test]
fn freed_subscriber_places_do_not_reorder_effects() {
    let opt = signal(Some(1u32));
    let open = signal(false);
    // Disposed subscribers in front of the parent.
    let early: Vec<_> = (0..4)
        .map(|_| {
            Effect::new(move || {
                opt.get();
            })
        })
        .collect();
    let _ = Effect::new_in(Scope::new(), move || {
        if opt.with(Option::is_some) && open.get() {
            std::mem::forget(Effect::new(move || {
                opt.get().expect("child ran before its parent");
            }));
        }
    });
    drop(early);
    open.set(true);
    opt.set(None);
}

#[test]
fn a_batch_runs_the_parent_first_whatever_was_written_first() {
    let opt = signal(Some(1u32));
    let other = signal(0);
    guarded_child(opt, other, Rc::new(Cell::new(0)));
    batch(|| {
        other.set(1);
        opt.set(None);
    });
}

#[test]
fn a_parent_behind_a_computed_still_runs_first() {
    let opt = signal(Some(1u32));
    let shown = computed(move || opt.with(Option::is_some));
    let _ = Effect::new_in(Scope::new(), move || {
        if shown.get() {
            std::mem::forget(Effect::new(move || {
                opt.get().expect("child ran before its parent");
            }));
        }
    });
    opt.set(Some(2));
    opt.set(None);
}

#[test]
fn an_owner_woken_during_a_flush_goes_first() {
    let opt = signal(Some(1u32));
    let trigger = signal(0);
    let _closer = Effect::new(move || {
        if trigger.get() == 1 {
            opt.set(None);
        }
    });
    guarded_child(opt, trigger, Rc::new(Cell::new(0)));
    trigger.set(1);
    trigger.set(2);
}

#[test]
fn many_owners_queued_backwards_run_before_their_children() {
    let gates: Vec<_> = (0..200)
        .map(|_| {
            let opt = signal(Some(1u32));
            let other = signal(0);
            guarded_child(opt, other, Rc::new(Cell::new(0)));
            (opt, other)
        })
        .collect();
    batch(|| {
        for (_, other) in gates.iter().rev() {
            other.set(1);
        }
        for (opt, _) in gates.iter().rev() {
            opt.set(None);
        }
    });
}

#[test]
fn an_older_effect_that_collects_results_still_runs_once() {
    let total = signal(0u32);
    let runs = Rc::new(Cell::new(0));
    let r = runs.clone();
    let _collector = Effect::new(move || {
        total.get();
        r.set(r.get() + 1);
    });
    let source = signal(1u32);
    let _workers: Vec<_> = (0..300)
        .map(|_| Effect::new(move || total.set(total.get_untracked() + source.get())))
        .collect();
    let before = runs.get();
    source.set(2);
    assert_eq!(runs.get(), before + 1);
}
