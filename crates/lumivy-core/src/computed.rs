use crate::runtime::{FirstRun, ScopeKey, NONE_KEY, RT};
use crate::scope::{untrack, Scope};
use crate::signal::{signal_with_owner, Signal};

struct EvalPin<T>(Signal<T>);

impl<T> EvalPin<T> {
    #[inline]
    fn new(signal: Signal<T>) -> Self {
        signal.pin();
        Self(signal)
    }
}

impl<T> Drop for EvalPin<T> {
    #[inline]
    fn drop(&mut self) {
        self.0.unpin();
    }
}

/// A derived value. `Copy` handle. After a dependency changed it recomputes
/// when it is read, at most once, and never sees other computeds half-updated.
/// Its readers run again only if the value changed. Without readers it does
/// not run, so keep side effects in an [`Effect`](crate::Effect).
///
/// After its owner is disposed it keeps the last computed value.
pub struct Computed<T> {
    inner: Signal<T>,
}

impl<T> Copy for Computed<T> {}

impl<T> Clone for Computed<T> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Clone + PartialEq + 'static> Computed<T> {
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn new(f: impl FnMut() -> T + 'static) -> Self {
        Self::create_with_owner(None, f)
    }

    /// Create a computed explicitly owned by `scope`.
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn new_in(scope: Scope, f: impl FnMut() -> T + 'static) -> Self {
        Self::create_with_owner(Some(scope.key), f)
    }

    #[cfg_attr(feature = "lens", track_caller)]
    fn create_with_owner(explicit_owner: Option<ScopeKey>, f: impl FnMut() -> T + 'static) -> Self {
        #[cfg(target_arch = "wasm32")]
        {
            crate::runtime::enable_run_scope_dispose_hook();
            crate::runtime::enable_comp_disposed_hook();
        }
        #[cfg(not(feature = "lens"))]
        let mut f = f;
        #[cfg(feature = "lens")]
        let mut f = crate::lens::wrap_run(
            crate::lens::RunKind::Computed,
            std::panic::Location::caller(),
            None,
            f,
        );
        RT.with(|rt| {
            let (key, signal_owner) = rt.alloc_computed(explicit_owner);
            let Some(key) = key else {
                // The owner is gone: a plain value.
                return Self {
                    inner: signal_with_owner(untrack(f), Some(NONE_KEY)),
                };
            };
            let run = FirstRun::new(rt, key);
            let initial = f();
            let inner = signal_with_owner(initial, Some(signal_owner));
            rt.set_computed_body(key, inner.header(), move || {
                let _pin = EvalPin::new(inner);
                let value = f();
                if !inner.is_detached() {
                    inner.store(value);
                }
            });
            run.finish();
            Self { inner }
        })
    }

    #[inline]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn get(&self) -> T {
        self.inner.get()
    }

    /// Read without subscribing (use in event handlers).
    #[inline]
    pub fn get_untracked(&self) -> T {
        self.inner.get_untracked()
    }

    /// Borrowed tracked read, like [`Signal::with`].
    #[inline]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        self.inner.with(f)
    }

    /// Borrowed read without subscribing, like [`Signal::with_untracked`].
    #[inline]
    pub fn with_untracked<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        self.inner.with_untracked(f)
    }

    /// The inner signal: bind a `Computed` wherever a `Signal<T>` is
    /// expected. A value written through it lasts until the next
    /// recomputation.
    #[inline]
    pub fn as_signal(&self) -> Signal<T> {
        self.inner
    }
}

/// Create a derived computed signal: `let doubled = computed(move || count.get() * 2);`
#[inline]
#[cfg_attr(feature = "lens", track_caller)]
pub fn computed<T: Clone + PartialEq + 'static>(f: impl FnMut() -> T + 'static) -> Computed<T> {
    Computed::new(f)
}
