//! Tests for hierarchical `Scope`, `on_cleanup`, per-run frames,
//! and leak-free `with_ssr_scope`.

use lumivy_core::{computed, effect, signal, with_ssr_scope, Computed, Effect, Scope};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[test]
fn scope_dispose_stops_effects_and_computeds_while_detached_continues() {
    let s = signal(0);
    let scoped_runs = Rc::new(Cell::new(0usize));
    let detached_runs = Rc::new(Cell::new(0usize));

    let _detached = effect({
        let dr = detached_runs.clone();
        move || {
            let _ = s.get();
            dr.set(dr.get() + 1);
        }
    });

    let scope = Scope::new();
    let derived = scope.run(|| {
        let c = computed(move || s.get() * 10);
        let sr = scoped_runs.clone();
        // Discarded handle stays alive because scope owns it!
        let _ = effect(move || {
            let _ = c.get();
            sr.set(sr.get() + 1);
        });
        c
    });

    assert_eq!(scoped_runs.get(), 1);
    assert_eq!(detached_runs.get(), 1);
    assert_eq!(derived.get_untracked(), 0);

    s.set(1);
    assert_eq!(scoped_runs.get(), 2);
    assert_eq!(detached_runs.get(), 2);
    assert_eq!(derived.get_untracked(), 10);

    scope.dispose();
    assert!(scope.is_disposed());

    s.set(2);
    assert_eq!(scoped_runs.get(), 2);
    assert_eq!(detached_runs.get(), 3);
    // Frozen computed retains its last cached value and signal stays readable.
    assert_eq!(derived.get_untracked(), 10);
    assert_eq!(s.get_untracked(), 2);
}

#[test]
fn discarded_detached_effect_dies_immediately_while_scoped_lives() {
    let s = signal(0);
    let detached_runs = Rc::new(Cell::new(0usize));
    let scoped_runs = Rc::new(Cell::new(0usize));

    {
        let dr = detached_runs.clone();
        let _ = effect(move || {
            let _ = s.get();
            dr.set(dr.get() + 1);
        });
    }

    let scope = Scope::new();
    scope.run(|| {
        let sr = scoped_runs.clone();
        let _ = effect(move || {
            let _ = s.get();
            sr.set(sr.get() + 1);
        });
    });

    s.set(1);
    assert_eq!(detached_runs.get(), 1);
    assert_eq!(scoped_runs.get(), 2);
    scope.dispose();
}

#[test]
fn child_scope_cascades_and_double_dispose_is_safe() {
    let s = signal(0);
    let parent_runs = Rc::new(Cell::new(0usize));
    let child_a_runs = Rc::new(Cell::new(0usize));
    let child_b_runs = Rc::new(Cell::new(0usize));

    let parent = Scope::new();
    let child_a = parent.child();
    let child_b = parent.child();

    parent.run(|| {
        let pr = parent_runs.clone();
        let _ = effect(move || {
            let _ = s.get();
            pr.set(pr.get() + 1);
        });
    });
    child_a.run(|| {
        let cr = child_a_runs.clone();
        let _ = effect(move || {
            let _ = s.get();
            cr.set(cr.get() + 1);
        });
    });
    child_b.run(|| {
        let cr = child_b_runs.clone();
        let _ = effect(move || {
            let _ = s.get();
            cr.set(cr.get() + 1);
        });
    });

    child_a.dispose();
    s.set(1);
    assert_eq!(child_a_runs.get(), 1);
    assert_eq!(child_b_runs.get(), 2);
    assert_eq!(parent_runs.get(), 2);

    parent.dispose();
    parent.dispose();
    child_a.dispose();
    s.set(2);
    assert_eq!(child_b_runs.get(), 2);
    assert_eq!(parent_runs.get(), 2);
}

#[test]
fn on_cleanup_runs_in_reverse_order() {
    let order = Rc::new(RefCell::new(Vec::new()));
    let scope = Scope::new();
    let child = scope.child();

    scope.on_cleanup({
        let o = order.clone();
        move || o.borrow_mut().push("parent-1")
    });
    scope.on_cleanup({
        let o = order.clone();
        move || o.borrow_mut().push("parent-2")
    });
    child.on_cleanup({
        let o = order.clone();
        move || o.borrow_mut().push("child-1")
    });

    scope.dispose();
    assert_eq!(*order.borrow(), vec!["child-1", "parent-2", "parent-1"]);
}

#[test]
fn per_run_frame_disposes_inner_effects_before_rerun() {
    let outer_sig = signal(0);
    let inner_sig = signal(0);
    let inner_runs = Rc::new(Cell::new(0usize));

    let scope = Scope::new();
    scope.run(|| {
        let ir = inner_runs.clone();
        let _ = effect(move || {
            let _ = outer_sig.get();
            let ir = ir.clone();
            let _ = effect(move || {
                let _ = inner_sig.get();
                ir.set(ir.get() + 1);
            });
        });
    });

    assert_eq!(inner_runs.get(), 1);
    outer_sig.set(1);
    assert_eq!(inner_runs.get(), 2);
    outer_sig.set(2);
    assert_eq!(inner_runs.get(), 3);

    // Only ONE inner effect is still alive, not three!
    inner_sig.set(1);
    assert_eq!(inner_runs.get(), 4);

    scope.dispose();
    inner_sig.set(2);
    assert_eq!(inner_runs.get(), 4);
}

#[test]
fn creation_under_disposed_scope_is_inert() {
    let s = signal(1);
    let scope = Scope::new();
    scope.dispose();

    let ran = Rc::new(Cell::new(false));
    let r2 = ran.clone();
    let e = Effect::new_in(scope, move || {
        let _ = s.get();
        r2.set(true);
    });
    let c = Computed::new_in(scope, move || s.get() * 5);
    s.set(10);
    assert!(!ran.get());
    assert_eq!(c.get(), 5);
    drop(e);
}

#[test]
fn with_ssr_scope_reclaims_signals_and_effects() {
    struct DropCounter(Rc<Cell<usize>>);
    impl Drop for DropCounter {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    let drops = Rc::new(Cell::new(0usize));
    let n = if cfg!(miri) { 50 } else { 500 };
    for i in 0..n {
        let d = drops.clone();
        let out = with_ssr_scope(move || {
            let sig = signal(DropCounter(d));
            let n = signal(i);
            let _e = effect(move || {
                let _ = n.get();
            });
            sig.with_untracked(|_| n.get_untracked() * 2)
        });
        assert_eq!(out, i * 2);
    }
    assert_eq!(drops.get(), n);
}

#[test]
fn on_change_in_skips_initial_run_and_disposes_with_scope() {
    let s = signal(10u32);
    let scope = Scope::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let seen_a = seen.clone();
    let seen_b = seen.clone();

    let _e1 = s.on_change_in(scope, move || seen_a.borrow_mut().push(s.get_untracked()));
    let _e2 = s.on_change_in(scope, move || {
        seen_b.borrow_mut().push(s.get_untracked() * 10);
    });
    assert!(seen.borrow().is_empty());

    s.set(20);
    assert_eq!(*seen.borrow(), vec![20, 200]);

    scope.dispose();
    s.set(30);
    assert_eq!(*seen.borrow(), vec![20, 200]);
}

#[test]
fn a_panicking_cleanup_does_not_skip_the_rest() {
    use lumivy_core::{signal, Effect, Scope};
    use std::cell::{Cell, RefCell};
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::rc::Rc;

    let log = Rc::new(RefCell::new(Vec::new()));
    let push = |name: &'static str| {
        let log = log.clone();
        move || log.borrow_mut().push(name)
    };
    let scope = Scope::new();
    let child = scope.child();
    scope.on_cleanup(push("first"));
    scope.on_cleanup(|| panic!("second"));
    scope.on_cleanup(push("third"));
    child.on_cleanup(|| panic!("child"));
    child.on_cleanup(push("child"));
    let source = signal(0);
    let runs = Rc::new(Cell::new(0));
    let r = runs.clone();
    let _e = Effect::new_in(scope, move || {
        source.get();
        r.set(r.get() + 1);
    });
    let owned = scope.run(|| signal(1));

    let err = catch_unwind(AssertUnwindSafe(|| scope.dispose_all())).unwrap_err();
    assert_eq!(err.downcast_ref::<&str>(), Some(&"child"), "first panic");
    assert_eq!(*log.borrow(), ["child", "third", "first"]);
    source.set(1);
    assert_eq!(runs.get(), 1);
    assert!(!owned.is_alive());
}
