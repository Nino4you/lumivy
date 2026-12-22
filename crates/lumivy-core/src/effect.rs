use crate::runtime::{unpack_key, CompKey, FLAG_SCOPE_OWNED, NONE_KEY, RT};
use crate::scope::Scope;

/// A running side-effect. Keeps the computation alive (unless owned by a
/// [`Scope`], which takes over lifetime); dropping a detached handle
/// stops future runs.
pub struct Effect {
    key: CompKey,
}

impl Effect {
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn new(f: impl FnMut() + 'static) -> Self {
        #[cfg(feature = "lens")]
        let f = crate::lens::wrap_run(
            crate::lens::RunKind::Effect,
            std::panic::Location::caller(),
            None,
            f,
        );
        #[cfg(target_arch = "wasm32")]
        {
            crate::runtime::enable_run_scope_dispose_hook();
            crate::runtime::enable_comp_disposed_hook();
        }
        let key = RT.with(|rt| rt.create_effect_auto(f));
        Self { key }
    }

    /// Create an effect explicitly owned by `scope`.
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn new_in(scope: Scope, f: impl FnMut() + 'static) -> Self {
        #[cfg(feature = "lens")]
        let f = crate::lens::wrap_run(
            crate::lens::RunKind::Effect,
            std::panic::Location::caller(),
            None,
            f,
        );
        #[cfg(target_arch = "wasm32")]
        {
            crate::runtime::enable_run_scope_dispose_hook();
            crate::runtime::enable_comp_disposed_hook();
        }
        let key = RT.with(|rt| rt.create_effect_in_scope(scope.key, f));
        Self { key }
    }

    /// Spawn an effect owned by `scope` without returning a droppable handle.
    /// Avoids pulling `Effect::drop` / `dispose_comp` into `wasm32` binaries
    /// that never manually dispose effects.
    #[doc(hidden)]
    #[inline]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn __spawn_in(scope: Scope, f: impl FnMut() + 'static) {
        #[cfg(feature = "lens")]
        let f = crate::lens::wrap_run(
            crate::lens::RunKind::Effect,
            std::panic::Location::caller(),
            None,
            f,
        );
        #[cfg(target_arch = "wasm32")]
        {
            crate::runtime::enable_run_scope_dispose_hook();
            crate::runtime::enable_comp_disposed_hook();
        }
        RT.with(|rt| {
            let _ = rt.create_effect_in_scope(scope.key, f);
        });
    }

    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    pub(crate) fn from_raw_key(key: CompKey) -> Self {
        Self { key }
    }

    /// Stop this effect from ever running again.
    pub fn dispose(&self) {
        #[cfg(target_arch = "wasm32")]
        crate::runtime::enable_comp_disposed_hook();
        if self.key != NONE_KEY {
            let _ = RT.try_with(|rt| rt.dispose_comp(self.key));
        }
    }
}

impl Drop for Effect {
    fn drop(&mut self) {
        if self.key == NONE_KEY {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        crate::runtime::enable_comp_disposed_hook();
        let _ = RT.try_with(|rt| {
            let (idx, gen) = unpack_key(self.key);
            // SAFETY: no other reference into the arena lives here; the index is checked.
            let should_dispose = unsafe {
                let comps = &*rt.comps.get();
                comps
                    .get(idx)
                    .is_some_and(|s| s.gen == gen && (s.flags & FLAG_SCOPE_OWNED) == 0)
            };
            if should_dispose {
                rt.dispose_comp(self.key);
            }
        });
    }
}

/// Create and run an effect: `let _e = effect(move || ...);`
#[inline]
#[cfg_attr(feature = "lens", track_caller)]
pub fn effect(f: impl FnMut() + 'static) -> Effect {
    Effect::new(f)
}

#[cfg_attr(feature = "lens", track_caller)]
pub(crate) fn spawn_computation_key(f: impl FnMut() + 'static) -> CompKey {
    let eff = match crate::scope::resolved_owner_scope() {
        Some(scope) => Effect::new_in(scope, f),
        None => Effect::new(f),
    };
    let key = eff.key;
    std::mem::forget(eff);
    key
}

pub(crate) fn dispose_comp_key(key: CompKey) {
    if key != NONE_KEY {
        let _ = RT.try_with(|rt| rt.dispose_comp(key));
    }
}
