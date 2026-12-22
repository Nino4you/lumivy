use crate::View;
use lumivy_core::{__building, current_scope, untrack, Resource, ResourceState, Scope, Signal};
use std::fmt;
use std::rc::Rc;

/// Stable identity key for [`for_each`] and [`keyed_list`].
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum Key {
    U64(u64),
    Str(String),
}

macro_rules! int_key {
    ($($t:ty),*) => {$(
        impl From<$t> for Key {
            #[inline]
            fn from(v: $t) -> Self {
                Self::U64(v as u64)
            }
        }
    )*};
}
int_key!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize);

impl From<String> for Key {
    #[inline]
    fn from(s: String) -> Self {
        Self::Str(s)
    }
}
impl From<&str> for Key {
    #[inline]
    fn from(s: &str) -> Self {
        Self::Str(s.to_string())
    }
}

#[inline]
fn with_owner<R>(owner: Option<Scope>, f: impl FnOnce() -> R) -> R {
    if current_scope().is_none() {
        if let Some(sc) = owner.filter(|s| !s.is_disposed()) {
            return sc.run(f);
        }
    }
    f()
}

struct ShowInner {
    owner: Option<Scope>,
    cond: Box<dyn Fn() -> bool>,
    when_true: Box<dyn Fn() -> View>,
    when_false: Option<Box<dyn Fn() -> View>>,
}

/// Reactive conditional view created by [`show`] or [`show_or`].
#[derive(Clone)]
pub struct ShowView {
    inner: Rc<ShowInner>,
}

impl ShowView {
    /// Evaluate condition with tracking (for live DOM updates).
    #[inline]
    pub fn eval_cond_tracked(&self) -> bool {
        (self.inner.cond)()
    }

    /// Evaluate condition without subscribing (for SSR).
    #[inline]
    pub fn eval_cond_untracked(&self) -> bool {
        untrack(&self.inner.cond)
    }

    /// Build the selected branch's `View`. Signals read while building do not
    /// subscribe the condition's effect.
    #[inline]
    pub fn build_branch(&self, branch: bool) -> View {
        with_owner(self.inner.owner, || {
            if branch {
                untrack(|| __building(&self.inner.when_true))
            } else if let Some(ref f) = self.inner.when_false {
                untrack(|| __building(f))
            } else {
                View::Empty
            }
        })
    }
}

/// Reactive conditional: mounts `render()` when `cond()` becomes true and
/// disposes its subtree scope when `cond()` becomes false.
pub fn show(cond: impl Fn() -> bool + 'static, render: impl Fn() -> View + 'static) -> View {
    View::Show(ShowView {
        inner: Rc::new(ShowInner {
            owner: current_scope(),
            cond: Box::new(cond),
            when_true: Box::new(render),
            when_false: None,
        }),
    })
}

/// Like [`show`], with an `else` branch.
pub fn show_or(
    cond: impl Fn() -> bool + 'static,
    when_true: impl Fn() -> View + 'static,
    when_false: impl Fn() -> View + 'static,
) -> View {
    View::Show(ShowView {
        inner: Rc::new(ShowInner {
            owner: current_scope(),
            cond: Box::new(cond),
            when_true: Box::new(when_true),
            when_false: Some(Box::new(when_false)),
        }),
    })
}

pub type KeyedRowBuilder = Box<dyn FnOnce() -> View>;

trait KeyedListSource {
    fn snapshot_tracked(&self) -> Vec<(Key, KeyedRowBuilder)>;
    fn keys_tracked(&self, out: &mut Vec<Key>);
    fn build_row_at(&self, index: usize) -> View;
    fn for_each_ssr(&self, f: &mut dyn FnMut(View));
    fn len_untracked(&self) -> usize;
    #[cfg(feature = "lens")]
    fn lens_unchanged(&self, rows: usize);
}

/// Type-erased reactive keyed list created by [`for_each`] or [`keyed_list`].
#[derive(Clone)]
pub struct KeyedListView(Rc<dyn KeyedListSource>);

impl KeyedListView {
    /// Tracked snapshot of `(key, lazy_row_builder)` pairs for DOM reconciliation.
    pub fn snapshot_tracked(&self) -> Vec<(Key, KeyedRowBuilder)> {
        self.0.snapshot_tracked()
    }

    /// Tracked scan filling `out` with the list's keys in order without
    /// cloning items or boxing row builders.
    pub fn keys_tracked(&self, out: &mut Vec<Key>) {
        self.0.keys_tracked(out);
    }

    /// Build the row `View` at `index` (read untracked from backing list).
    pub fn build_row_at(&self, index: usize) -> View {
        self.0.build_row_at(index)
    }

    /// Untracked iteration of rendered row views for SSR.
    pub fn for_each_ssr(&self, f: &mut dyn FnMut(View)) {
        self.0.for_each_ssr(f);
    }

    /// Tell Lens that all `rows` keys were compared and none changed.
    #[cfg(feature = "lens")]
    #[doc(hidden)]
    pub fn __lens_unchanged(&self, rows: usize) {
        self.0.lens_unchanged(rows);
    }

    #[inline]
    pub(crate) fn len_untracked(&self) -> usize {
        self.0.len_untracked()
    }
}

struct ForEachSource<T, K, KF, RF> {
    owner: Option<Scope>,
    items: Signal<Vec<T>>,
    #[cfg(feature = "lens")]
    origin: lumivy_core::lens::Origin,
    key: KF,
    render: Rc<RF>,
    _phantom: std::marker::PhantomData<K>,
}

impl<T, K, KF, RF> KeyedListSource for ForEachSource<T, K, KF, RF>
where
    T: Clone + 'static,
    K: Into<Key> + 'static,
    KF: Fn(&T) -> K + 'static,
    RF: Fn(T) -> View + 'static,
{
    fn snapshot_tracked(&self) -> Vec<(Key, KeyedRowBuilder)> {
        self.items.with(|vec| {
            vec.iter()
                .map(|item| {
                    let k = untrack(|| (self.key)(item).into());
                    let item = item.clone();
                    let r = self.render.clone();
                    (k, Box::new(move || r(item)) as KeyedRowBuilder)
                })
                .collect()
        })
    }

    fn keys_tracked(&self, out: &mut Vec<Key>) {
        out.clear();
        self.items.with(|vec| {
            out.reserve(vec.len());
            untrack(|| {
                for item in vec {
                    out.push((self.key)(item).into());
                }
            });
        });
    }

    fn build_row_at(&self, index: usize) -> View {
        let item = self.items.with_untracked(|vec| vec[index].clone());
        // A plain read in a row must not subscribe the whole list.
        untrack(|| __building(|| (self.render)(item)))
    }

    fn for_each_ssr(&self, f: &mut dyn FnMut(View)) {
        with_owner(self.owner, || {
            self.items.with_untracked(|vec| {
                for item in vec {
                    f(untrack(|| (self.render)(item.clone())));
                }
            });
        });
    }

    fn len_untracked(&self) -> usize {
        self.items.with_untracked(Vec::len)
    }

    #[cfg(feature = "lens")]
    fn lens_unchanged(&self, rows: usize) {
        lumivy_core::lens::record_unchanged_list(self.origin, rows, true);
    }
}

/// Reactive keyed list over `Signal<Vec<T>>`. Only newly added keys invoke
/// `render`; removed keys dispose their subtree scope; reorders move DOM nodes.
#[cfg_attr(feature = "lens", track_caller)]
pub fn for_each<T: Clone + 'static, K: Into<Key> + 'static>(
    items: Signal<Vec<T>>,
    key: impl Fn(&T) -> K + 'static,
    render: impl Fn(T) -> View + 'static,
) -> View {
    View::KeyedList(KeyedListView(Rc::new(ForEachSource {
        owner: current_scope(),
        items,
        #[cfg(feature = "lens")]
        origin: lumivy_core::lens::Origin::caller(),
        key,
        render: Rc::new(render),
        _phantom: std::marker::PhantomData,
    })))
}

struct KeyedSignalListSource<T, K, KF, RF> {
    owner: Option<Scope>,
    source: Signal<Vec<Signal<T>>>,
    #[cfg(feature = "lens")]
    origin: lumivy_core::lens::Origin,
    key: KF,
    row: Rc<RF>,
    _phantom: std::marker::PhantomData<K>,
}

impl<T, K, KF, RF> KeyedListSource for KeyedSignalListSource<T, K, KF, RF>
where
    T: 'static,
    K: Into<Key> + 'static,
    KF: Fn(&T) -> K + 'static,
    RF: Fn(Signal<T>) -> View + 'static,
{
    fn snapshot_tracked(&self) -> Vec<(Key, KeyedRowBuilder)> {
        self.source.with(|vec| {
            vec.iter()
                .map(|&row_sig| {
                    let k = row_sig.with_untracked(|t| untrack(|| (self.key)(t).into()));
                    let r = self.row.clone();
                    (k, Box::new(move || r(row_sig)) as KeyedRowBuilder)
                })
                .collect()
        })
    }

    fn keys_tracked(&self, out: &mut Vec<Key>) {
        out.clear();
        self.source.with(|vec| {
            out.reserve(vec.len());
            untrack(|| {
                for &row_sig in vec {
                    out.push(row_sig.with_untracked(|t| (self.key)(t).into()));
                }
            });
        });
    }

    fn build_row_at(&self, index: usize) -> View {
        let row_sig = self.source.with_untracked(|vec| vec[index]);
        untrack(|| __building(|| (self.row)(row_sig)))
    }

    fn for_each_ssr(&self, f: &mut dyn FnMut(View)) {
        with_owner(self.owner, || {
            self.source.with_untracked(|vec| {
                for &row_sig in vec {
                    f(untrack(|| (self.row)(row_sig)));
                }
            });
        });
    }

    fn len_untracked(&self) -> usize {
        self.source.with_untracked(Vec::len)
    }

    #[cfg(feature = "lens")]
    fn lens_unchanged(&self, rows: usize) {
        lumivy_core::lens::record_unchanged_list(self.origin, rows, false);
    }
}

/// Reactive keyed list over `Signal<Vec<Signal<T>>>` (signal-per-row pattern):
/// mutating a row's inner fields updates only that row's bindings without
/// re-running the list reconciler.
#[cfg_attr(feature = "lens", track_caller)]
pub fn keyed_list<T: 'static, K: Into<Key> + 'static>(
    source: Signal<Vec<Signal<T>>>,
    key: impl Fn(&T) -> K + 'static,
    row: impl Fn(Signal<T>) -> View + 'static,
) -> View {
    View::KeyedList(KeyedListView(Rc::new(KeyedSignalListSource {
        owner: current_scope(),
        source,
        #[cfg(feature = "lens")]
        origin: lumivy_core::lens::Origin::caller(),
        key,
        row: Rc::new(row),
        _phantom: std::marker::PhantomData,
    })))
}

/// Reactive arbitrary view switcher created by [`dyn_view`] or used by
/// [`router_view`](https://docs.rs/lumivy-router) / [`error_boundary`].
#[derive(Clone)]
pub struct DynamicView {
    owner: Option<Scope>,
    f: Rc<dyn Fn() -> View>,
}

impl DynamicView {
    /// Evaluate view closure with tracking (for live DOM updates).
    #[inline]
    pub fn build(&self) -> View {
        with_owner(self.owner, || __building(&*self.f))
    }

    /// Evaluate view closure without subscribing (for SSR).
    #[inline]
    pub fn build_untracked(&self) -> View {
        with_owner(self.owner, || untrack(&*self.f))
    }
}

/// Mount a dynamically computed [`View`] whose subtree is replaced and whose
/// [`Scope`] is disposed whenever read signals change.
pub fn dyn_view(f: impl Fn() -> View + 'static) -> View {
    View::DynamicView(DynamicView {
        owner: current_scope(),
        f: Rc::new(f),
    })
}

/// Mount `child` into an external DOM target matching CSS selector `target`
/// (e.g. `"#modal-root"` or `"body"`). On SSR renders `child` inline.
pub fn portal(target: impl Into<String>, child: View) -> View {
    View::Portal {
        target: target.into(),
        child: Box::new(child),
    }
}

/// Suspense boundary over a loading flag: renders `fallback` while `is_loading()`
/// is true, and `content` otherwise.
pub fn suspense(
    is_loading: impl Fn() -> bool + 'static,
    fallback: impl Fn() -> View + 'static,
    content: impl Fn() -> View + 'static,
) -> View {
    show_or(is_loading, fallback, content)
}

/// Suspense boundary driven directly by a [`Resource`].
pub fn suspense_resource<T: Clone + 'static, E: Clone + 'static>(
    res: Resource<T, E>,
    fallback: impl Fn() -> View + 'static,
    on_error: impl Fn(E) -> View + 'static,
    content: impl Fn(T) -> View + 'static,
) -> View {
    dyn_view(move || match res.state() {
        ResourceState::Loading => fallback(),
        ResourceState::Error(e) => on_error(e),
        ResourceState::Ready(v) => content(v),
        _ => fallback(),
    })
}

/// Render `res` or pass the formatted error string to `fallback`.
pub fn try_view<E: fmt::Display>(
    res: Result<View, E>,
    fallback: impl FnOnce(String) -> View,
) -> View {
    match res {
        Ok(v) => v,
        Err(e) => fallback(e.to_string()),
    }
}

/// Value an [`error_boundary`] render closure may return: a plain [`View`]
/// or a `Result<View, E>` whose error is shown through the fallback.
pub trait ErrorBoundaryOutput {
    /// Convert into the view to render or the error message for the fallback.
    fn into_boundary_result(self) -> Result<View, String>;
}

impl ErrorBoundaryOutput for View {
    #[inline]
    fn into_boundary_result(self) -> Result<View, String> {
        Ok(self)
    }
}

impl<E: fmt::Display> ErrorBoundaryOutput for Result<View, E> {
    #[inline]
    fn into_boundary_result(self) -> Result<View, String> {
        self.map_err(|e| e.to_string())
    }
}

/// Error boundary: renders `render()` or, on failure, `fallback(message)`.
///
/// `render` may return a [`View`] or a `Result<View, E: Display>`; an `Err`
/// is shown through `fallback` on every target. On unwinding targets
/// (native/SSR) a panic inside `render` is caught as well. On `wasm32`, which
/// is usually built with `panic = "abort"`, return a `Result` instead.
///
/// The boundary is reactive: signals read inside `render` re-run it and swap
/// between content and fallback, like [`dyn_view`].
pub fn error_boundary<R: ErrorBoundaryOutput>(
    render: impl Fn() -> R + 'static,
    fallback: impl Fn(String) -> View + 'static,
) -> View {
    dyn_view(move || match run_boundary(&render) {
        Ok(v) => v,
        Err(e) => fallback(e),
    })
}

#[cfg(not(target_arch = "wasm32"))]
#[inline]
fn run_boundary<R: ErrorBoundaryOutput>(render: &impl Fn() -> R) -> Result<View, String> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        render().into_boundary_result()
    })) {
        Ok(res) => res,
        Err(payload) => Err(if let Some(s) = payload.downcast_ref::<&str>() {
            (*s).to_string()
        } else if let Some(s) = payload.downcast_ref::<String>() {
            s.clone()
        } else {
            "unexpected error in error_boundary".to_string()
        }),
    }
}

#[cfg(target_arch = "wasm32")]
#[inline]
fn run_boundary<R: ErrorBoundaryOutput>(render: &impl Fn() -> R) -> Result<View, String> {
    render().into_boundary_result()
}

/// Reactive error boundary over a `Result`-returning view closure.
#[deprecated(
    since = "0.4.0",
    note = "use `error_boundary`, which accepts `Result`-returning closures and is reactive"
)]
pub fn error_boundary_reactive(
    render: impl Fn() -> Result<View, String> + 'static,
    fallback: impl Fn(String) -> View + 'static,
) -> View {
    error_boundary(render, fallback)
}

/// `when(cond, || view)` — readability helper for conditional UI.
pub fn when(cond: bool, f: impl FnOnce() -> View) -> Option<View> {
    cond.then(f)
}
