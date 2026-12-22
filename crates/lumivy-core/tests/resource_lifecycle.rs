//! Resource lifetime and cancellation behaviour across owning scopes.

use lumivy_core::{
    create_resource, effect, signal, with_ssr_scope, Computed, Effect, ResourceSetter,
    ResourceState, Scope,
};
use std::cell::Cell;
use std::rc::Rc;

#[test]
fn escaped_setter_after_scope_dispose_all_is_stale_without_touching_freed_signals() {
    let escaped: Rc<std::cell::RefCell<Option<ResourceSetter<i64, ()>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let slot = Rc::clone(&escaped);
    with_ssr_scope(|| {
        let _res = create_resource(
            || (),
            move |_, setter: ResourceSetter<i64, ()>| {
                *slot.borrow_mut() = Some(setter);
            },
        );
    });
    let setter = escaped.borrow().unwrap();
    assert!(setter.is_stale());
    setter.resolve(10);
    setter.reject(());
    let ran = Rc::new(Cell::new(false));
    let ran_cb = Rc::clone(&ran);
    setter.on_cancel(move || ran_cb.set(true));
    assert!(ran.get());
}

#[test]
fn cancel_callback_writing_source_does_not_start_fetch_after_dispose() {
    let source = signal(1i64);
    let fetches = Rc::new(Cell::new(0usize));
    let count = Rc::clone(&fetches);
    let res = create_resource(
        move || source.get(),
        move |_value, setter: ResourceSetter<i64, ()>| {
            let n = count.get() + 1;
            count.set(n);
            if n == 1 {
                let source = source;
                setter.on_cancel(move || source.set(2));
            }
        },
    );
    assert_eq!(fetches.get(), 1);
    res.dispose();
    assert_eq!(fetches.get(), 1);
    assert_eq!(res.state(), ResourceState::Loading);
}

#[test]
fn nested_resource_is_disposed_with_its_effect_run_scope() {
    let dep = signal(0i64);
    let source = signal(0i64);
    let setters: Rc<std::cell::RefCell<Vec<ResourceSetter<i64, ()>>>> =
        Rc::new(std::cell::RefCell::new(Vec::new()));
    let cancels = Rc::new(Cell::new(0usize));
    let setters_effect = Rc::clone(&setters);
    let cancels_effect = Rc::clone(&cancels);
    let handle = effect(move || {
        let _ = dep.get();
        let setters_cb = Rc::clone(&setters_effect);
        let cancels_cb = Rc::clone(&cancels_effect);
        let _resource = create_resource(
            move || source.get(),
            move |_, setter: ResourceSetter<i64, ()>| {
                let count = Rc::clone(&cancels_cb);
                setter.on_cancel(move || count.set(count.get() + 1));
                setters_cb.borrow_mut().push(setter);
            },
        );
    });
    assert_eq!(setters.borrow().len(), 1);
    let first = setters.borrow()[0];
    assert!(!first.is_stale());

    dep.set(1);
    assert_eq!(setters.borrow().len(), 2);
    assert!(first.is_stale());
    assert_eq!(cancels.get(), 1);
    let second = setters.borrow()[1];
    assert!(!second.is_stale());

    drop(handle);
    assert!(second.is_stale());
    assert_eq!(cancels.get(), 2);
}

#[test]
fn resource_created_in_ssr_fetcher_is_invalidated_on_scope_dispose() {
    let inner: Rc<std::cell::RefCell<Option<ResourceSetter<i64, ()>>>> =
        Rc::new(std::cell::RefCell::new(None));
    let slot = Rc::clone(&inner);
    with_ssr_scope(|| {
        let _outer = create_resource(
            || (),
            move |_, setter: ResourceSetter<i64, ()>| {
                setter.resolve(1);
                let slot = Rc::clone(&slot);
                let _inner = create_resource(
                    move || (),
                    move |_, inner_setter: ResourceSetter<i64, ()>| {
                        *slot.borrow_mut() = Some(inner_setter);
                    },
                );
            },
        );
    });
    let setter = inner.borrow().unwrap();
    assert!(setter.is_stale());
    setter.resolve(10);
    setter.reject(());
    let ran = Rc::new(Cell::new(false));
    let ran_cb = Rc::clone(&ran);
    setter.on_cancel(move || ran_cb.set(true));
    assert!(ran.get());
}

#[test]
fn cancel_callback_disposing_owner_stops_superseded_fetch() {
    use lumivy_core::Scope;

    let scope = Scope::new();
    let source = signal(1i64);
    let res = scope.run(|| {
        create_resource(
            move || source.get(),
            move |_, setter: ResourceSetter<i64, ()>| {
                setter.on_cancel(move || scope.dispose_all());
            },
        )
    });
    source.set(2);
    res.set(5);
    res.refetch();
    res.dispose();
}

#[test]
fn nested_resource_computation_is_dropped_with_ssr_scope() {
    struct Mark(Rc<Cell<bool>>);
    impl Drop for Mark {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }
    let dropped = Rc::new(Cell::new(false));
    let inner_dropped = Rc::clone(&dropped);
    with_ssr_scope(|| {
        let _outer = create_resource(
            || (),
            move |_, setter: ResourceSetter<i64, ()>| {
                setter.resolve(1);
                let mark = Mark(Rc::clone(&inner_dropped));
                let _inner = create_resource(
                    move || {
                        let _keep = &mark;
                    },
                    move |_, _setter: ResourceSetter<i64, ()>| {},
                );
            },
        );
    });
    assert!(
        dropped.get(),
        "nested resource computation outlived its SSR scope"
    );
}

#[test]
fn nested_resource_is_disposed_when_outer_resource_refetches() {
    use lumivy_core::Scope;

    let scope = Scope::new();
    let source = signal(0i64);
    let cancels = Rc::new(Cell::new(0usize));
    let counts = Rc::clone(&cancels);
    let res = scope.run(|| {
        create_resource(
            move || source.get(),
            move |value, _setter: ResourceSetter<i64, ()>| {
                let counter = Rc::clone(&counts);
                let _inner = create_resource(
                    move || value,
                    move |_, setter: ResourceSetter<i64, ()>| {
                        let counter = Rc::clone(&counter);
                        setter.on_cancel(move || counter.set(counter.get() + 1));
                    },
                );
            },
        )
    });
    assert_eq!(cancels.get(), 0);
    res.refetch();
    assert_eq!(cancels.get(), 1);
    scope.dispose_all();
    assert_eq!(cancels.get(), 2);
}

#[test]
fn cancel_disposing_owner_does_not_rerun_disposed_fetcher() {
    use lumivy_core::{batch, Scope};

    for batched in [false, true] {
        let scope = Scope::new();
        let source = signal(0i64);
        let calls = Rc::new(Cell::new(0usize));
        let count = Rc::clone(&calls);
        let _res = scope.run(|| {
            create_resource(
                move || {
                    count.set(count.get() + 1);
                    source.get()
                },
                move |_, _setter: ResourceSetter<i64, ()>| {
                    let _inner = create_resource(
                        || (),
                        move |_, inner: ResourceSetter<i64, ()>| {
                            inner.on_cancel(move || scope.dispose());
                        },
                    );
                },
            )
        });
        assert_eq!(calls.get(), 1);
        if batched {
            batch(|| source.set(2));
        } else {
            source.set(2);
        }
        assert!(scope.is_disposed());
        assert_eq!(calls.get(), 1, "batched={batched}");
    }
}

#[test]
fn cancel_disposing_owner_with_spilled_subscribers_does_not_rerun_fetcher() {
    use lumivy_core::{batch, Scope};

    for batched in [false, true] {
        let scope = Scope::new();
        let source = signal(0i64);
        let _e1 = scope.run(|| {
            effect(move || {
                let _ = source.get();
            })
        });
        let _e2 = scope.run(|| {
            effect(move || {
                let _ = source.get();
            })
        });
        let calls = Rc::new(Cell::new(0usize));
        let count = Rc::clone(&calls);
        let _res = scope.run(|| {
            create_resource(
                move || {
                    count.set(count.get() + 1);
                    source.get()
                },
                move |_, _setter: ResourceSetter<i64, ()>| {
                    let _inner = create_resource(
                        || (),
                        move |_, inner: ResourceSetter<i64, ()>| {
                            inner.on_cancel(move || scope.dispose());
                        },
                    );
                },
            )
        });
        assert_eq!(calls.get(), 1);
        if batched {
            batch(|| source.set(2));
        } else {
            source.set(2);
        }
        assert!(scope.is_disposed());
        assert_eq!(calls.get(), 1, "batched={batched}");
    }
}

#[test]
fn refetch_disposing_scope_all_keeps_replacement_subscriptions() {
    use lumivy_core::{effect, Effect, Scope, Signal};
    use std::cell::RefCell;

    let scope = Scope::new();
    let replacements: Rc<RefCell<Vec<Signal<i64>>>> = Rc::new(RefCell::new(Vec::new()));
    let replacement_effects: Rc<RefCell<Vec<Effect>>> = Rc::new(RefCell::new(Vec::new()));
    let runs = Rc::new(Cell::new(0usize));
    let outer_res = scope.run(|| {
        let signals = Rc::clone(&replacements);
        let effects = Rc::clone(&replacement_effects);
        let run_slot = Rc::clone(&runs);
        create_resource(
            || (),
            move |_, _setter: ResourceSetter<i64, ()>| {
                let signals = Rc::clone(&signals);
                let effects = Rc::clone(&effects);
                let run_slot = Rc::clone(&run_slot);
                let _inner = create_resource(
                    || (),
                    move |_, inner: ResourceSetter<i64, ()>| {
                        let signals = Rc::clone(&signals);
                        let effects = Rc::clone(&effects);
                        let run_slot = Rc::clone(&run_slot);
                        inner.on_cancel(move || {
                            scope.dispose_all();
                            for _ in 0..64 {
                                let sig = signal(0i64);
                                let count = Rc::clone(&run_slot);
                                let eff = effect(move || {
                                    let _ = sig.get();
                                    count.set(count.get() + 1);
                                });
                                signals.borrow_mut().push(sig);
                                effects.borrow_mut().push(eff);
                            }
                        });
                    },
                );
                let _ = &_inner;
            },
        )
    });
    outer_res.refetch();
    assert!(scope.is_disposed());
    let signals = replacements.borrow().clone();
    let initial = runs.get();
    assert_eq!(initial, 64);
    for (i, sig) in signals.iter().enumerate() {
        sig.set(i as i64 + 1);
        assert_eq!(runs.get(), initial + i + 1, "signal {i}");
    }
    assert_eq!(replacement_effects.borrow().len(), signals.len());
}

#[test]
fn cancel_disposing_owner_with_dispose_all_does_not_touch_freed_fetcher_signals() {
    use lumivy_core::{batch, Scope};

    for batched in [false, true] {
        let scope = Scope::new();
        let source = signal(0i64);
        let calls = Rc::new(Cell::new(0usize));
        let count = Rc::clone(&calls);
        let res = scope.run(|| {
            create_resource(
                move || {
                    count.set(count.get() + 1);
                    source.get()
                },
                move |_, _setter: ResourceSetter<i64, ()>| {
                    let _inner = create_resource(
                        || (),
                        move |_, inner: ResourceSetter<i64, ()>| {
                            inner.on_cancel(move || scope.dispose_all());
                        },
                    );
                },
            )
        });
        assert_eq!(calls.get(), 1);
        if batched {
            batch(|| source.set(2));
        } else {
            source.set(2);
        }
        assert!(scope.is_disposed());
        assert_eq!(calls.get(), 1, "batched={batched}");
        res.set(3);
        res.refetch();
        res.dispose();
    }
}

#[test]
fn source_disposing_scope_all_skips_fetch() {
    use lumivy_core::Scope;
    let scope = Scope::new();
    let fetches = Rc::new(Cell::new(0usize));
    let count = Rc::clone(&fetches);
    let _res = scope.run(|| {
        create_resource(
            move || {
                scope.dispose_all();
                1i64
            },
            move |_, _: ResourceSetter<i64, ()>| count.set(count.get() + 1),
        )
    });
    assert!(scope.is_disposed());
    assert_eq!(fetches.get(), 0);
}

#[test]
fn loading_observer_disposing_scope_all_stops_the_resource() {
    use lumivy_core::{computed, Scope};
    let scope = Scope::new();
    let source = signal(0i64);
    let fetches = Rc::new(Cell::new(0usize));
    let count = Rc::clone(&fetches);
    let res = scope.run(|| {
        create_resource(
            move || source.get(),
            move |_, _: ResourceSetter<i64, ()>| count.set(count.get() + 1),
        )
    });
    assert_eq!(fetches.get(), 1);
    let armed = Rc::new(Cell::new(false));
    let flag = Rc::clone(&armed);
    let observer = scope.run(|| {
        computed(move || {
            let state = res.state();
            if flag.get() && matches!(state, ResourceState::Loading) {
                scope.dispose_all();
            }
            state
        })
    });
    // A computed runs only for a reader.
    let _reader = Effect::new(move || {
        let _ = observer.get();
    });
    armed.set(true);
    source.set(2);
    assert!(scope.is_disposed());
    // Observers run after the resource effect, so this fetch had started.
    assert_eq!(fetches.get(), 2);
    source.set(3);
    assert_eq!(fetches.get(), 2);
}

#[test]
fn computed_evaluator_disposing_scope_skips_backing_write() {
    use lumivy_core::{computed, Scope};
    struct Probe(Rc<Cell<usize>>);
    impl Clone for Probe {
        fn clone(&self) -> Self {
            Self(Rc::clone(&self.0))
        }
    }
    impl PartialEq for Probe {
        fn eq(&self, _: &Self) -> bool {
            self.0.set(self.0.get() + 1);
            true
        }
    }
    let trigger = signal(0i64);
    let scope = Scope::new();
    let armed = Rc::new(Cell::new(false));
    let flag = Rc::clone(&armed);
    let compares = Rc::new(Cell::new(0usize));
    let counter = Rc::clone(&compares);
    let observer = scope.run(|| {
        computed(move || {
            let _ = trigger.get();
            if flag.get() {
                scope.dispose_all();
            }
            Probe(Rc::clone(&counter))
        })
    });
    // A computed runs only for a reader.
    let _reader = Effect::new(move || observer.with(|_| ()));
    compares.set(0);
    armed.set(true);
    trigger.set(1);
    assert!(scope.is_disposed());
    assert_eq!(compares.get(), 0);
}

#[test]
fn computed_backing_signals_follow_owner_past_ssr_teardown() {
    #[derive(Clone, PartialEq)]
    struct Tracked {
        value: i64,
        drops: Rc<Cell<usize>>,
    }
    impl Drop for Tracked {
        fn drop(&mut self) {
            self.drops.set(self.drops.get() + 1);
        }
    }
    let owner = Scope::new();
    let trigger = signal(0i64);
    let explicit_drops = Rc::new(Cell::new(0usize));
    let explicit_before = Rc::new(Cell::new(0usize));
    let explicit = with_ssr_scope(|| {
        let drops = Rc::clone(&explicit_drops);
        let computed = Computed::new_in(owner, move || Tracked {
            value: trigger.get() * 2,
            drops: Rc::clone(&drops),
        });
        explicit_before.set(explicit_drops.get());
        computed
    });
    let implicit_drops = Rc::new(Cell::new(0usize));
    let implicit_before = Rc::new(Cell::new(0usize));
    let slot: Rc<Cell<Option<Computed<Tracked>>>> = Rc::new(Cell::new(None));
    with_ssr_scope(|| {
        let drops = Rc::clone(&implicit_drops);
        let slot = Rc::clone(&slot);
        let _eff = Effect::new_in(owner, move || {
            let drops = Rc::clone(&drops);
            slot.set(Some(lumivy_core::computed(move || Tracked {
                value: trigger.get() * 2,
                drops: Rc::clone(&drops),
            })));
        });
        implicit_before.set(implicit_drops.get());
    });
    assert_eq!(explicit_drops.get(), explicit_before.get());
    assert_eq!(implicit_drops.get(), implicit_before.get());
    trigger.set(2);
    assert_eq!(explicit.get().value, 4);
    assert_eq!(slot.get().unwrap().get().value, 4);
    owner.dispose();
}

#[test]
fn ssr_effect_computed_signals_reclaimed_after_rerun_and_teardown() {
    #[derive(Clone, PartialEq)]
    struct Tracked {
        value: i64,
        drops: Rc<Cell<usize>>,
    }
    impl Drop for Tracked {
        fn drop(&mut self) {
            self.drops.set(self.drops.get() + 1);
        }
    }
    let trigger = signal(0i64);
    let drops = Rc::new(Cell::new(0usize));
    let runs = Rc::new(Cell::new(0usize));
    let before = with_ssr_scope(|| {
        let d = Rc::clone(&drops);
        let r = Rc::clone(&runs);
        let _eff = effect(move || {
            r.set(r.get() + 1);
            let _ = trigger.get();
            let d = Rc::clone(&d);
            let _c = lumivy_core::computed(move || Tracked {
                value: trigger.get(),
                drops: Rc::clone(&d),
            });
        });
        assert_eq!(runs.get(), 1);
        trigger.set(1);
        assert_eq!(runs.get(), 2);
        drops.get()
    });
    assert_eq!(drops.get(), before + 2);
}

#[test]
fn ssr_effect_resource_is_cancelled_when_ssr_scope_ends() {
    let cancels = Rc::new(Cell::new(0usize));
    let c = Rc::clone(&cancels);
    let owner = Scope::new();
    let trigger = signal(0i64);
    with_ssr_scope(|| {
        let _eff = Effect::new_in(owner, move || {
            let _ = trigger.get();
            let c = Rc::clone(&c);
            create_resource(
                move || trigger.get(),
                move |_, setter: ResourceSetter<i64, ()>| {
                    let c = Rc::clone(&c);
                    setter.on_cancel(move || c.set(c.get() + 1));
                },
            );
        });
    });
    assert_eq!(cancels.get(), 1);
    assert!(!owner.is_disposed());
    owner.dispose();
}
