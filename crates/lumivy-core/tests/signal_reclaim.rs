//! Freed signals: stale handles are inert and boxes are reused safely.

use lumivy_core::{effect, signal, Scope, Signal};
use std::cell::Cell;
use std::rc::Rc;

fn freed(value: u32) -> Signal<u32> {
    let scope = Scope::new();
    let s = scope.run(|| signal(value));
    scope.dispose_all();
    s
}

#[test]
fn writes_to_a_freed_signal_do_nothing() {
    let old = freed(1);
    assert!(!old.is_alive());
    // Same layout: takes over the freed box.
    let new = signal(5u32);
    let runs = Rc::new(Cell::new(0));
    let r = runs.clone();
    let _e = effect(move || {
        new.get();
        r.set(r.get() + 1);
    });
    old.set(9);
    old.set_always(9);
    old.update(|_| panic!("must not run"));
    let _inert = old.on_change_in(Scope::new(), || panic!("must not run"));
    assert_eq!(new.get_untracked(), 5);
    assert_eq!(runs.get(), 1);
    new.set(6);
    assert_eq!(runs.get(), 2);
}

#[test]
#[should_panic(expected = "signal read after the view branch or scope")]
fn reading_a_freed_signal_panics() {
    freed(1).get();
}

#[test]
fn dispose_still_keeps_signals_readable() {
    let scope = Scope::new();
    let s = scope.run(|| signal(3));
    scope.dispose();
    assert!(s.is_alive());
    assert_eq!(s.get(), 3);
}

#[test]
fn freeing_a_borrowed_signal_waits_for_the_borrow() {
    let scope = Scope::new();
    let s = scope.run(|| signal(String::from("value")));
    s.with(|v| {
        scope.dispose_all();
        let other = signal(String::from("other"));
        assert_eq!(v, "value");
        assert_eq!(other.get(), "other");
    });
    // The next release also frees signals that were borrowed before.
    let next = Scope::new();
    next.run(|| signal(0));
    next.dispose_all();
    assert!(!s.is_alive());
}

#[test]
fn a_signal_can_free_itself_while_notifying() {
    let scope = Scope::new();
    let s = scope.run(|| signal(0));
    let seen = Rc::new(Cell::new(0));
    let effects = Scope::new();
    for _ in 0..3 {
        let seen = seen.clone();
        effects.run(|| {
            let _ = effect(move || {
                if s.is_alive() && s.get() == 1 {
                    scope.dispose_all();
                    let reused = signal(40);
                    seen.set(seen.get() + reused.get_untracked());
                }
            });
        });
    }
    s.set(1);
    assert_eq!(seen.get(), 40);
    s.set(1);
    assert_eq!(seen.get(), 40);
}

#[test]
fn boxes_are_reused_across_types_of_one_layout() {
    for i in 0..100u64 {
        let scope = Scope::new();
        let (a, b) = scope.run(|| (signal(i), signal(i as f64)));
        assert_eq!(a.get(), i);
        assert_eq!(b.get(), i as f64);
        scope.dispose_all();
        let (c, d) = (signal(i as f64), signal(!i));
        assert!(!a.is_alive() && !b.is_alive());
        assert_eq!((c.get(), d.get()), (i as f64, !i));
    }
}

#[test]
fn a_computed_that_drops_its_own_scope_keeps_a_borrowed_value() {
    struct Loud(u32, Rc<Cell<u32>>);
    impl Clone for Loud {
        fn clone(&self) -> Self {
            Loud(self.0, self.1.clone())
        }
    }
    impl PartialEq for Loud {
        fn eq(&self, other: &Self) -> bool {
            self.0 == other.0
        }
    }
    impl Drop for Loud {
        fn drop(&mut self) {
            if self.0 == 1 {
                self.1.set(self.1.get() + 1);
            }
        }
    }
    let drops = Rc::new(Cell::new(0));
    let trigger = signal(1u32);
    let scope = Scope::new();
    let d = drops.clone();
    let c = scope.run(|| {
        lumivy_core::computed(move || {
            let n = trigger.get();
            if n == 2 {
                scope.dispose_all();
            }
            Loud(n, d.clone())
        })
    });
    // A computed runs only for a reader.
    let _reader = effect(move || c.with(|_| ()));
    let before = drops.get();
    c.with_untracked(|v| {
        trigger.set(2);
        assert_eq!(drops.get(), before, "value freed under a live borrow");
        assert_eq!(v.0, 1);
    });
    // The next release also frees what waited for the borrow.
    freed(1);
    assert_eq!(drops.get(), before + 1);
    assert!(!c.as_signal().is_alive());
}
