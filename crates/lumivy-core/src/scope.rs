use crate::runtime::{unpack_key, CompKey, Runtime, ScopeKey, NONE_KEY, RT};
use std::any::{Any, TypeId};
use std::rc::Rc;

/// Hierarchical owner for effects, computeds, and cleanup callbacks.
/// Disposing a `Scope` stops all computations under it and runs its
/// `on_cleanup` hooks in reverse order.
#[derive(Clone, Copy)]
pub struct Scope {
    pub(crate) key: ScopeKey,
}

impl Default for Scope {
    fn default() -> Self {
        Self::new()
    }
}

impl Scope {
    /// Create a detached root scope.
    pub fn new() -> Self {
        let key = RT.with(|rt| rt.alloc_scope());
        Self { key }
    }

    /// Create a child scope that is disposed when `self` is disposed.
    pub fn child(&self) -> Self {
        RT.with(|rt| {
            let (idx, gen) = unpack_key(self.key);
            let mut scopes = rt.scopes.borrow_mut();
            let alive = self.key != NONE_KEY && scopes.get(idx).is_some_and(|s| s.gen == gen);
            if !alive {
                drop(scopes);
                let dead = rt.alloc_scope();
                rt.dispose_scope::<false>(dead);
                return Self { key: dead };
            }
            let child_key = rt.alloc_scope_locked(&mut scopes);
            let (child_idx, _) = unpack_key(child_key);
            scopes[child_idx].parent = self.key;
            let parent = &mut scopes[idx];
            if parent.children.len() == parent.children.capacity() && parent.children.len() >= 16 {
                let mut existing = std::mem::take(&mut parent.children);
                let mut write = 0;
                for read in 0..existing.len() {
                    let c = existing[read];
                    let (ci, cg) = unpack_key(c);
                    if scopes.get(ci).is_some_and(|s| s.gen == cg) {
                        existing[write] = c;
                        write += 1;
                    }
                }
                existing.truncate(write);
                scopes[idx].children = existing;
            }
            scopes[idx].children.push(child_key);
            Self { key: child_key }
        })
    }

    /// Run `f` with this scope installed as the current owner.
    pub fn run<R>(&self, f: impl FnOnce() -> R) -> R {
        struct RestoreScope(ScopeKey);
        impl Drop for RestoreScope {
            fn drop(&mut self) {
                let _ = RT.try_with(|rt| rt.current_scope.set(self.0));
            }
        }
        let prev = RT.with(|rt| rt.current_scope.replace(self.key));
        let _guard = RestoreScope(prev);
        f()
    }

    /// Register a cleanup callback to run once when this scope is disposed.
    pub fn on_cleanup(&self, f: impl FnOnce() + 'static) {
        let cb: Box<dyn FnOnce()> = Box::new(f);
        let _ = RT.try_with(|rt| rt.push_scope_cleanup(self.key, cb));
    }

    /// Dispose this scope, child scopes, owned effects/computeds, and cleanups.
    /// Idempotent. Signals created inside remain readable.
    pub fn dispose(&self) {
        #[cfg(target_arch = "wasm32")]
        crate::runtime::enable_comp_disposed_hook();
        let _ = RT.try_with(|rt| rt.dispose_scope::<false>(self.key));
    }

    /// Dispose this scope and also free all `Signal` allocations created
    /// while this scope (or `with_ssr_scope`) was active. Handles to them
    /// become stale: writes do nothing, reads panic. Inside an event handler
    /// or a [`spawn_local`](crate::spawn_local) poll the values go when it returns.
    pub fn dispose_all(&self) {
        #[cfg(target_arch = "wasm32")]
        crate::runtime::enable_comp_disposed_hook();
        let _ = RT.try_with(|rt| rt.dispose_scope::<true>(self.key));
    }

    #[inline]
    pub fn is_disposed(&self) -> bool {
        RT.try_with(|rt| !rt.is_scope_alive(self.key))
            .unwrap_or(true)
    }

    /// Provide a typed context value on this scope for descendant scopes and computations.
    /// Providing the same type again on the same scope replaces the previous value.
    pub fn provide_context<T: 'static>(&self, val: T) {
        #[cfg(target_arch = "wasm32")]
        crate::runtime::enable_context_hook();
        let tid = TypeId::of::<T>();
        let boxed: Rc<dyn Any> = Rc::new(val);
        let key = self.key;
        let old = RT
            .try_with(|rt| {
                let (idx, gen) = unpack_key(key);
                let mut scopes = rt.scopes.borrow_mut();
                let slot = scopes
                    .get_mut(idx)
                    .filter(|s| key != NONE_KEY && s.gen == gen)?;
                let mut all = rt.contexts.borrow_mut();
                let mut cur = slot.ctx_head;
                while cur != 0 {
                    let e = &mut all[cur as usize - 1];
                    if e.tid == tid {
                        return e.val.replace(boxed);
                    }
                    cur = e.next;
                }
                slot.ctx_head =
                    Runtime::alloc_context(&mut all, &rt.free_context, tid, boxed, slot.ctx_head);
                None
            })
            .ok()
            .flatten();
        drop(old);
    }

    /// Look up a context value on this scope or any ancestor scope.
    pub fn use_context<T: Clone + 'static>(&self) -> Option<T> {
        let tid = TypeId::of::<T>();
        let found: Option<Rc<dyn Any>> = RT
            .try_with(|rt| {
                let all = rt.contexts.borrow();
                if all.is_empty() {
                    return None;
                }
                let scopes = rt.scopes.borrow();
                let mut key = self.key;
                while key != NONE_KEY {
                    let (idx, gen) = unpack_key(key);
                    let slot = scopes.get(idx).filter(|s| s.gen == gen)?;
                    let mut cur = slot.ctx_head;
                    while cur != 0 {
                        let e = &all[cur as usize - 1];
                        if e.tid == tid {
                            return e.val.clone();
                        }
                        cur = e.next;
                    }
                    key = slot.parent;
                }
                None
            })
            .ok()
            .flatten();
        found.and_then(|rc| rc.downcast_ref::<T>().cloned())
    }
}

/// Return the active [`Scope`] if currently inside `scope.run(...)`, or the
/// owning scope of the currently executing effect/computed, if any.
pub fn current_scope() -> Option<Scope> {
    RT.try_with(|rt| {
        let sc = rt.current_scope.get();
        if sc != NONE_KEY {
            return rt.is_scope_alive(sc).then_some(Scope { key: sc });
        }
        let comp = rt.current_comp.get();
        if comp != NONE_KEY {
            let (idx, gen) = unpack_key(comp);
            // SAFETY: no other reference into the arena lives here; the index is checked.
            let owner = unsafe {
                let comps = &*rt.comps.get();
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let meta = &*rt.comp_meta.get();
                    comps
                        .get(idx)
                        .filter(|s| s.gen == gen)
                        .map(|_| meta[idx].owner_scope)
                        .unwrap_or(NONE_KEY)
                }
                #[cfg(target_arch = "wasm32")]
                {
                    comps
                        .get(idx)
                        .filter(|s| s.gen == gen)
                        .map(|s| s.owner_scope)
                        .unwrap_or(NONE_KEY)
                }
            };
            return (owner != NONE_KEY && rt.is_scope_alive(owner)).then_some(Scope { key: owner });
        }
        None
    })
    .ok()
    .flatten()
}

/// Owner scope for a newly created computation or resource: explicit current
/// scope first, then the running effect's per-run scope (created if needed).
pub(crate) fn resolved_owner_scope() -> Option<Scope> {
    crate::runtime::RT
        .try_with(|rt| {
            let current = rt.current_scope.get();
            let key = if current != NONE_KEY && rt.is_scope_alive(current) {
                current
            } else {
                let ssr = rt.ssr_scope.get();
                if ssr != NONE_KEY && rt.is_scope_alive(ssr) {
                    ssr
                } else {
                    rt.resolve_owner_scope()?
                }
            };
            Some(Scope { key })
        })
        .ok()
        .flatten()
}

/// The scope that owns what is created right now, for cleanups of library code.
#[doc(hidden)]
pub fn __owner_scope() -> Option<Scope> {
    resolved_owner_scope()
}

/// The root scope of the running [`with_ssr_scope`], if any.
#[doc(hidden)]
pub fn __ssr_scope() -> Option<Scope> {
    RT.try_with(|rt| rt.ssr_scope.get())
        .ok()
        .filter(|&key| key != NONE_KEY)
        .map(|key| Scope { key })
}

/// Provide a typed context value in the currently active [`Scope`]. Inside an
/// effect or computed without an active scope, the value lasts until the next
/// run and is visible to everything created in this run.
/// No-op outside any owner.
pub fn provide_context<T: 'static>(val: T) {
    #[cfg(target_arch = "wasm32")]
    crate::runtime::enable_run_scope_dispose_hook();
    if let Some(key) = RT.with(|rt| rt.resolve_owner_scope()) {
        Scope { key }.provide_context(val);
    }
}

/// Look up a typed context value from the active [`Scope`] (or owning effect's scope)
/// walking up the parent chain.
pub fn use_context<T: Clone + 'static>() -> Option<T> {
    let key = RT.try_with(|rt| rt.context_scope()).ok()?;
    Scope { key }.use_context::<T>()
}

/// Run `f` inside a temporary root scope and reclaim all signals, effects,
/// computeds, and cleanups created during `f` when it returns.
/// Ideal for per-request SSR rendering on long-lived servers.
pub fn with_ssr_scope<R>(f: impl FnOnce() -> R) -> R {
    let scope = Scope::new();
    struct SsrGuard {
        scope: Scope,
        prev_ssr: ScopeKey,
    }
    impl Drop for SsrGuard {
        fn drop(&mut self) {
            let _ = RT.try_with(|rt| rt.ssr_scope.set(self.prev_ssr));
            self.scope.dispose_all();
        }
    }
    let prev_ssr = RT.with(|rt| rt.ssr_scope.replace(scope.key));
    let _guard = SsrGuard { scope, prev_ssr };
    scope.run(f)
}

/// Run `f` as one event or task turn: signals freed by a branch swap inside
/// `f` stay readable until `f` returns, so a handler can close its own view
/// and still use its state. For renderers and executors.
#[doc(hidden)]
pub fn __turn<R>(f: impl FnOnce() -> R) -> R {
    struct TurnGuard;
    impl Drop for TurnGuard {
        fn drop(&mut self) {
            let _ = RT.try_with(|rt| {
                let depth = rt.turn_depth.get() - 1;
                rt.turn_depth.set(depth);
                if depth == 0 && !rt.retired.borrow().is_empty() {
                    rt.drain_retired();
                }
            });
            #[cfg(feature = "lens")]
            crate::lens::watch::turn_end();
        }
    }
    #[cfg(all(target_arch = "wasm32", not(panic = "unwind")))]
    crate::runtime::ensure_panic_hook();
    RT.with(|rt| rt.turn_depth.set(rt.turn_depth.get() + 1));
    let _guard = TurnGuard;
    #[cfg(feature = "lens")]
    crate::lens::watch::turn_start();
    f()
}

/// `false` while this thread shuts down and its signals are gone. For futures
/// that write signals when they are dropped.
#[doc(hidden)]
pub fn __runtime_alive() -> bool {
    RT.try_with(|_| ()).is_ok()
}

/// Run `f` with effect re-runs held back until it returns. For renderers: a region that changes while its nodes are not
/// attached yet would lose the new ones.
#[doc(hidden)]
pub fn __hold_effects<R>(f: impl FnOnce() -> R) -> R {
    RT.with(|rt| {
        let _hold = rt.hold();
        f()
    })
}

/// Run `f`, holding back all effects until it returns.
/// Coalesces bursts (e.g. a store update touching many signals) into
/// one run per effect. Computeds read inside `f` are up to date.
/// Returns the result of `f`.
pub fn batch<R>(f: impl FnOnce() -> R) -> R {
    __hold_effects(f)
}

/// Nobody subscribes until this drops; see [`untrack`].
struct Untracked(CompKey, CompKey);

impl Untracked {
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn new() -> Self {
        RT.with(|rt| {
            let prev = rt.current_comp.replace(NONE_KEY);
            let prev_owner = rt.owner_comp.get();
            if prev != NONE_KEY {
                rt.owner_comp.set(prev);
            }
            Self(prev, prev_owner)
        })
    }
}

impl Drop for Untracked {
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn drop(&mut self) {
        let _ = RT.try_with(|rt| {
            rt.current_comp.set(self.0);
            rt.owner_comp.set(self.1);
        });
    }
}

/// Run `f` without subscribing any enclosing [`Effect`](crate::Effect) or
/// [`Computed`](crate::Computed) to signals read inside `f`.
pub fn untrack<R>(f: impl FnOnce() -> R) -> R {
    let _guard = Untracked::new();
    #[cfg(feature = "lens")]
    let _meant = crate::lens::watch::untracked();
    f()
}

/// Run the body of a component, list row or branch. For renderers: lets Lens
/// tell its plain reads from `untrack` by the app. Does nothing without `lens`.
#[doc(hidden)]
#[inline(always)]
pub fn __building<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(feature = "lens")]
    let _building = crate::lens::building();
    f()
}
