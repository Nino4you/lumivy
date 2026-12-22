//! Computed chains A (signal) -> B (Computed) -> C (Computed).

use lumivy_core::Effect;
use lumivy_core::{signal, Computed};
use std::cell::Cell;
use std::rc::Rc;

#[test]
fn chain_propagates_source_changes_to_end() {
    let a = signal(2);
    let b = Rc::new(Computed::new(move || a.get() * 2));
    let c = Computed::new({
        let b = b.clone();
        move || b.get() + 1
    });

    assert_eq!(b.get(), 4);
    assert_eq!(c.get(), 5);

    a.set(3);
    assert_eq!(b.get(), 6);
    assert_eq!(c.get(), 7);

    a.set(10);
    assert_eq!(b.get(), 20);
    assert_eq!(c.get(), 21);

    a.set(0);
    assert_eq!(b.get(), 0);
    assert_eq!(c.get(), 1);
}

#[test]
fn chain_values_are_never_stale() {
    let a = signal(1);
    let b = Rc::new(Computed::new(move || a.get() * 3));
    let c = Computed::new({
        let b = b.clone();
        move || b.get() + 10
    });

    assert_eq!(b.get(), 3);
    assert_eq!(c.get(), 13);

    // Read downstream first: C must already reflect the new A/B.
    a.set(2);
    assert_eq!(c.get(), 16);
    assert_eq!(b.get(), 6);

    // Burst of changes with no reads in between: only the last
    // value may be visible afterwards.
    a.set(3);
    a.set(4);
    a.set(5);
    assert_eq!(b.get(), 15);
    assert_eq!(c.get(), 25);

    a.set(0);
    assert_eq!(c.get(), 10);
    assert_eq!(b.get(), 0);

    a.set(-1);
    assert_eq!(b.get(), -3);
    assert_eq!(c.get(), 7);
}

#[test]
fn unchanged_intermediate_value_does_not_recompute_downstream() {
    // B is the parity of A, so many A values map to the same B.
    let a = signal(0);
    let b = Rc::new(Computed::new(move || a.get() % 2));
    let c_evals = Rc::new(Cell::new(0usize));
    let c = Computed::new({
        let b = b.clone();
        let c_evals = c_evals.clone();
        move || {
            c_evals.set(c_evals.get() + 1);
            b.get() * 100
        }
    });

    assert_eq!(b.get(), 0);
    assert_eq!(c.get(), 0);
    // Baseline after construction; only deltas are asserted below.
    let after_init = c_evals.get();
    assert!(after_init >= 1);

    // A changes, B (parity) does not: C must not re-evaluate.
    a.set(2);
    assert_eq!(b.get(), 0);
    assert_eq!(c.get(), 0);
    assert_eq!(c_evals.get(), after_init);

    a.set(4);
    assert_eq!(c.get(), 0);
    assert_eq!(c_evals.get(), after_init);

    // A changes B for real: C re-evaluates exactly once.
    a.set(5);
    assert_eq!(b.get(), 1);
    assert_eq!(
        c_evals.get(),
        after_init,
        "computeds run when they are read"
    );
    assert_eq!(c.get(), 100);
    assert_eq!(c_evals.get(), after_init + 1);

    // B unchanged again: no further downstream evaluation.
    a.set(7);
    assert_eq!(b.get(), 1);
    assert_eq!(c.get(), 100);
    assert_eq!(c_evals.get(), after_init + 1);
}

#[test]
fn unchanged_intermediate_value_does_not_notify_downstream_effect() {
    let a = signal(0);
    let b = Rc::new(Computed::new(move || a.get() % 2));
    let c = Rc::new(Computed::new({
        let b = b.clone();
        move || b.get() * 100
    }));

    let seen = signal(-1);
    let runs = signal(0);
    let _effect = Effect::new({
        let c = c.clone();
        move || {
            seen.set(c.get());
            runs.update(|n| *n += 1);
        }
    });

    assert_eq!(seen.get_untracked(), 0);
    assert_eq!(runs.get_untracked(), 1);

    // Parity unchanged: downstream effect does not re-run.
    a.set(2);
    assert_eq!(runs.get_untracked(), 1);
    assert_eq!(seen.get_untracked(), 0);

    // Parity flips: effect re-runs with the new chain value.
    a.set(3);
    assert_eq!(runs.get_untracked(), 2);
    assert_eq!(seen.get_untracked(), 100);

    a.set(5);
    assert_eq!(runs.get_untracked(), 2);
    assert_eq!(seen.get_untracked(), 100);

    a.set(6);
    assert_eq!(runs.get_untracked(), 3);
    assert_eq!(seen.get_untracked(), 0);
    assert_eq!(c.get(), 0);
}
