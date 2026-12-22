//! Diamond: `a` feeds computeds `b` and `c`; an effect reads `b + c`.
//!
//! Fixed semantics (propagation in `lumivy-core`):
//! - A set only marks computeds as stale; each recomputes once, when it is
//!   read or when an effect behind it asks for changes.
//! - Effects are queued (deduped) and flushed once, so they never observe
//!   new `b` + stale `c`.
//! - Repeated sets in one `batch` coalesce.

use lumivy_core::{batch, signal, Computed, Effect, Signal};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Build the diamond, run `update` on `a`, return every sum the effect
/// observed plus how often each computed's closure ran.
/// `b = a * 2`, `c = a * 100`, so a=1 -> 102, a=2 -> 204, a=3 -> 306.
fn run(update: impl FnOnce(&Signal<i32>)) -> (Vec<i32>, usize, usize) {
    let a = signal(1);
    let b_runs = Rc::new(Cell::new(0usize));
    let c_runs = Rc::new(Cell::new(0usize));
    let b = Computed::new({
        let b_runs = b_runs.clone();
        move || {
            b_runs.set(b_runs.get() + 1);
            a.get() * 2
        }
    });
    let c = Computed::new({
        let c_runs = c_runs.clone();
        move || {
            c_runs.set(c_runs.get() + 1);
            a.get() * 100
        }
    });
    let seen: Rc<RefCell<Vec<i32>>> = Rc::new(RefCell::new(Vec::new()));
    // Effect owns `b`/`c` (Computed is not Clone); keeping `_effect`
    // alive keeps the whole graph subscribed.
    let _effect = Effect::new({
        let seen = seen.clone();
        move || seen.borrow_mut().push(b.get() + c.get())
    });

    update(&a);

    let out = (seen.borrow().clone(), b_runs.get(), c_runs.get());
    out
}

#[test]
fn diamond_without_batch_is_glitch_free() {
    let (seen, b_runs, c_runs) = run(|a| a.set(2));

    // The effect runs once and pulls both computeds up to date:
    // 102 = initial (2 + 100), 204 = consistent new sum (4 + 200).
    // No intermediate 104 (new b + stale c) is ever observed.
    assert_eq!(seen, vec![102, 204]);
    assert_eq!(seen.len(), 2, "initial run + one consistent run");
    assert_eq!(seen.last(), Some(&204), "final value is consistent");
    // Each computed ran once at creation and once for the `a` change.
    assert_eq!(b_runs, 2);
    assert_eq!(c_runs, 2);
}

#[test]
fn diamond_with_batch_is_glitch_free() {
    let (seen, b_runs, c_runs) = run(|a| batch(|| a.set(2)));

    // The deduped effect flushes once after the batch.
    assert_eq!(seen, vec![102, 204]);
    assert_eq!(seen.len(), 2, "initial run + one consistent run");
    assert_eq!(seen.last(), Some(&204), "final value is consistent");
    assert_eq!(b_runs, 2);
    assert_eq!(c_runs, 2);
}

#[test]
fn diamond_batched_multiple_sets_coalesce_to_one_recompute() {
    let (seen, b_runs, c_runs) = run(|a| {
        batch(|| {
            a.set(2);
            a.set(3);
        })
    });

    // Each computed recomputes once for a=3 (not once per set), and the
    // effect flushes once, observing only the consistent 306.
    assert_eq!(seen, vec![102, 306]);
    assert_eq!(seen.len(), 2, "initial run + one consistent run");
    assert_eq!(seen.last(), Some(&306), "final value is consistent");
    assert_eq!(b_runs, 2);
    assert_eq!(c_runs, 2);
}
