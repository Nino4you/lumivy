//! Computeds never see a half-updated graph, run at most once per change, and
//! are up to date whenever they are read.

use lumivy_core::{batch, computed, effect, signal, untrack, Computed, Scope, Signal};
use std::cell::{Cell, RefCell};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;

fn counter() -> Rc<Cell<usize>> {
    Rc::new(Cell::new(0))
}

fn bump(c: &Cell<usize>) {
    c.set(c.get() + 1);
}

#[test]
fn a_computed_never_sees_a_mix_of_old_and_new() {
    let a = signal(1);
    let left = computed(move || a.get() * 10);
    let right = computed(move || a.get() * 10);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    let both = computed(move || {
        let pair = (left.get(), right.get());
        log.borrow_mut().push(pair);
        pair
    });
    let _e = effect(move || {
        both.get();
    });
    a.set(2);
    batch(|| a.set(3));
    assert_eq!(*seen.borrow(), [(10, 10), (20, 20), (30, 30)]);
}

#[test]
fn stacked_diamonds_run_every_node_once() {
    let a = signal(1u64);
    let runs = counter();
    let mut top: Computed<u64> = computed(move || a.get());
    let mut nodes = 0;
    for _ in 0..40 {
        let node = |add: u64| {
            let runs = runs.clone();
            computed(move || {
                bump(&runs);
                top.get() / 2 + add
            })
        };
        let (l, r) = (node(0), node(1));
        let runs = runs.clone();
        top = computed(move || {
            bump(&runs);
            l.get().wrapping_add(r.get())
        });
        nodes += 3;
    }
    let _e = effect(move || {
        top.get();
    });
    assert_eq!(runs.get(), nodes);
    a.set(1 << 60);
    assert!(runs.get() <= 2 * nodes, "{} runs", runs.get());
}

#[test]
fn reads_in_a_batch_are_fresh() {
    let a = signal(1);
    let double = computed(move || a.get() * 2);
    let quad = computed(move || double.get() * 2);
    batch(|| {
        a.set(5);
        assert_eq!(quad.get(), 20);
        assert_eq!(double.get_untracked(), 10);
        a.set(6);
        assert_eq!(quad.with(|v| *v), 24);
        assert_eq!(quad.as_signal().get(), 24);
    });
    assert_eq!(quad.get(), 24);
}

#[test]
fn a_computed_runs_once_at_creation_and_only_for_readers() {
    let a = signal(1);
    let runs = counter();
    let n = runs.clone();
    let c = computed(move || {
        bump(&n);
        a.get()
    });
    assert_eq!(runs.get(), 1);
    a.set(2);
    a.set(3);
    assert_eq!(runs.get(), 1);
    assert_eq!((c.get(), c.get()), (3, 3));
    assert_eq!(runs.get(), 2);
}

#[test]
fn sources_that_are_no_longer_read_are_dropped() {
    let on = signal(true);
    let a = signal(0);
    let runs = counter();
    let n = runs.clone();
    let _e = effect(move || {
        bump(&n);
        if on.get() {
            a.get();
        }
    });
    a.set(1);
    assert_eq!(runs.get(), 2);
    on.set(false);
    assert_eq!(runs.get(), 3);
    for i in 2..50 {
        a.set(i);
    }
    assert_eq!(runs.get(), 3);
    on.set(true);
    a.set(100);
    assert_eq!(runs.get(), 5);
}

#[test]
fn a_changed_condition_wins_over_a_stale_source() {
    let some = signal(Some(1));
    let has = computed(move || some.with(Option::is_some));
    let value = computed(move || some.get().expect("read only while there is a value"));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    let _e = effect(move || {
        let v = if has.get() { value.get() } else { 0 };
        log.borrow_mut().push(v);
    });
    some.set(Some(2));
    some.set(None);
    some.set(Some(3));
    assert_eq!(*seen.borrow(), [1, 2, 0, 3]);
}

#[test]
fn an_effect_that_writes_behind_its_own_computed_stays_subscribed() {
    let a = signal(1);
    let half = computed(move || a.get() / 2);
    let quarter = computed(move || half.get() / 2);
    let runs = counter();
    let n = runs.clone();
    let _e = effect(move || {
        bump(&n);
        if quarter.get() > 10 {
            a.set(0);
        }
    });
    a.set(100);
    assert_eq!((runs.get(), quarter.get()), (2, 0));
    a.set(20);
    assert_eq!((runs.get(), quarter.get()), (3, 5));
}

#[test]
fn a_panicking_computed_recovers_with_the_next_change() {
    let a = signal(1);
    let c = computed(move || {
        let v = a.get();
        assert_ne!(v, 2, "boom");
        v
    });
    let next = computed(move || c.get() * 10);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    let _e = effect(move || log.borrow_mut().push(next.get()));
    assert!(catch_unwind(AssertUnwindSafe(|| a.set(2))).is_err());
    a.set(3);
    assert_eq!(*seen.borrow(), [10, 30]);
    assert_eq!(next.get(), 30);

    // A panic in the very first run leaves nothing behind.
    let broken = catch_unwind(AssertUnwindSafe(|| {
        computed(move || {
            a.get();
            panic!("first run");
        })
        .get()
    }));
    assert!(broken.is_err());
    a.set(4);
    assert_eq!(seen.borrow().last(), Some(&40));
}

#[test]
fn many_subscribers_keep_their_order_and_leave_cleanly() {
    let a = signal(0);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let mut effects: Vec<_> = (0..200)
        .map(|i| {
            let seen = seen.clone();
            effect(move || {
                a.get();
                seen.borrow_mut().push(i);
            })
        })
        .collect();
    let mut keep = 0;
    effects.retain(|_| {
        keep += 1;
        keep % 3 == 1
    });
    seen.borrow_mut().clear();
    a.set(1);
    let want: Vec<_> = (0..200).step_by(3).collect();
    assert_eq!(*seen.borrow(), want);
    effects.clear();
    seen.borrow_mut().clear();
    a.set(2);
    assert!(seen.borrow().is_empty());
}

#[test]
fn on_change_keeps_its_signal_and_works_behind_a_stale_computed() {
    let a = signal(1);
    let c = computed(move || a.get() * 2);
    a.set(2);
    let scope = Scope::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    let _e = c
        .as_signal()
        .on_change_in(scope, move || log.borrow_mut().push(c.get_untracked()));
    a.set(3);
    a.set(4);
    assert_eq!(*seen.borrow(), [6, 8]);
    scope.dispose_all();
    a.set(5);
    assert_eq!(seen.borrow().len(), 2);
}

#[test]
fn a_disposed_computed_keeps_its_value() {
    let a = signal(1);
    let scope = Scope::new();
    let c = Computed::new_in(scope, move || a.get());
    a.set(2);
    assert_eq!(c.get(), 2);
    scope.dispose();
    a.set(3);
    assert_eq!(c.get(), 2);
}

#[test]
fn writes_while_the_thread_ends_do_no_harm() {
    struct SetOnDrop(Signal<i32>);
    impl Drop for SetOnDrop {
        fn drop(&mut self) {
            self.0.set(7);
        }
    }
    std::thread::spawn(|| {
        let a = signal(1);
        let double = computed(move || a.get() * 2);
        let guard = SetOnDrop(a);
        std::mem::forget(effect(move || {
            let _ = (&guard, double.get());
        }));
        std::mem::forget(effect(move || {
            a.get();
        }));
        Scope::new().on_cleanup(move || a.update(|v| *v += 1));
    })
    .join()
    .unwrap();
}

/// Compare against recomputing everything by hand, with random graphs,
/// dynamic sources and batches.
#[test]
fn random_graphs_match_a_naive_model() {
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut rnd = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    type Node = (usize, usize, usize);
    fn eval(inputs: &[i64], nodes: &[Node]) -> Vec<i64> {
        let mut all = inputs.to_vec();
        for &(cond, x, y) in nodes {
            let v = if all[cond] % 2 == 0 {
                all[x]
            } else {
                all[y] / 2
            };
            all.push(v + 1);
        }
        all
    }
    for _ in 0..if cfg!(miri) { 5 } else { 200 } {
        let inputs: Vec<Signal<i64>> = (0..4).map(signal).collect();
        let mut all = inputs.clone();
        let mut nodes: Vec<Node> = Vec::new();
        let runs = counter();
        for _ in 0..1 + rnd(12) {
            let node = (rnd(all.len()), rnd(all.len()), rnd(all.len()));
            let (c, x, y) = (all[node.0], all[node.1], all[node.2]);
            let n = runs.clone();
            let f = move || {
                bump(&n);
                let v = if c.get() % 2 == 0 {
                    x.get()
                } else {
                    y.get() / 2
                };
                v + 1
            };
            all.push(computed(f).as_signal());
            nodes.push(node);
        }
        let watched = all[4 + rnd(nodes.len())];
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        let _e = effect(move || log.borrow_mut().push(watched.get()));
        for _ in 0..12 {
            let before = runs.get();
            let many = 1 + rnd(3);
            batch(|| {
                for _ in 0..many {
                    inputs[rnd(4)].set(rnd(8) as i64);
                }
            });
            assert!(runs.get() - before <= nodes.len(), "a node ran twice");
            assert_eq!(
                *seen.borrow().last().unwrap(),
                watched.get_untracked(),
                "the effect saw an old value"
            );
            if rnd(2) == 0 {
                let now: Vec<i64> = untrack(|| all.iter().map(|s| s.get()).collect());
                let values: Vec<i64> = inputs.iter().map(|s| s.get()).collect();
                assert_eq!(now, eval(&values, &nodes));
            }
        }
        let seen = seen.borrow();
        assert!(seen.windows(2).all(|w| w[0] != w[1]), "needless run");
    }
}
