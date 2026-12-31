#![cfg_attr(doctest, doc = include_str!("../README.md"))]

//! DOM renderer. Mounts or hydrates a `View` once inside a [`Scope`];
//! afterwards only signal-bound text nodes, attributes, dynamic classes/styles,
//! [`Show`](View::Show) regions, [`DynamicView`](View::DynamicView) outlets, and
//! [`KeyedList`](View::KeyedList) rows are touched.
//! On native targets `mount` and `hydrate` fall back to
//! [`lumivy_view::render_to_string`] so the same code path is testable without a browser.

#![warn(clippy::undocumented_unsafe_blocks)]

// Native builds use the renderer only through `__native` (no hydration),
// so the hydration half and the test helpers are unused there.
#[cfg_attr(all(not(target_arch = "wasm32"), not(test)), allow(dead_code))]
mod async_region;
#[cfg_attr(all(not(target_arch = "wasm32"), not(test)), allow(dead_code))]
mod backend;
#[cfg_attr(all(not(target_arch = "wasm32"), not(test)), allow(dead_code))]
mod hydrate;
#[cfg(not(target_arch = "wasm32"))]
#[cfg_attr(not(test), allow(dead_code))]
mod native_dom;
#[cfg_attr(all(not(target_arch = "wasm32"), not(test)), allow(dead_code))]
mod origin;
mod reconcile;
#[cfg_attr(all(not(target_arch = "wasm32"), not(test)), allow(dead_code))]
mod region;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
#[cfg(any(
    all(
        target_arch = "wasm32",
        not(target_feature = "atomics"),
        feature = "wasm-alloc"
    ),
    all(test, not(target_arch = "wasm32"))
))]
mod wasm_alloc;
#[cfg(target_arch = "wasm32")]
mod web;

use lumivy_core::Scope;
#[cfg(not(target_arch = "wasm32"))]
use lumivy_view::render_to_string;
use lumivy_view::View;
#[cfg(all(target_arch = "wasm32", feature = "web-sys"))]
use wasm_bindgen::JsCast;

/// Handle kept alive for the mounted tree's lifetime. Dropping the
/// returned `Mount` disposes its root [`Scope`], which stops all binding
/// effects, child scopes, portals, and (on wasm32) removes every DOM event listener.
#[must_use = "dropping Mount stops updates. Keep the handle or call .forget() for a page root"]
pub struct Mount {
    pub(crate) scope: Scope,
}

impl Mount {
    #[cfg(any(not(target_arch = "wasm32"), feature = "web-sys"))]
    pub(crate) fn new() -> Self {
        Self {
            scope: lumivy_core::current_scope()
                .map(|s| s.child())
                .unwrap_or_default(),
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn root() -> Self {
        Self {
            scope: Scope::new(),
        }
    }

    /// Keep a page root live for its parent's lifetime, or until page unload
    /// if it has no parent. Keep the handle instead for removable widgets.
    pub fn forget(self) {
        std::mem::forget(self);
    }
}

impl Drop for Mount {
    fn drop(&mut self) {
        self.scope.dispose();
    }
}

#[cfg(all(target_arch = "wasm32", feature = "web-sys"))]
pub fn node_ref_element(nr: &lumivy_view::NodeRef) -> Option<web_sys::Element> {
    let any = nr.get_raw()?;
    if let Some(el) = any.downcast_ref::<web_sys::Element>() {
        return Some(el.clone());
    }
    any.downcast_ref::<web::bridge::ArenaRef>().and_then(|r| {
        web::bridge::get_node(r.id())
            .dyn_into::<web_sys::Element>()
            .ok()
    })
}

#[cfg(target_arch = "wasm32")]
pub fn node_ref_focus(nr: &lumivy_view::NodeRef) -> bool {
    let Some(any) = nr.get_raw() else {
        return false;
    };
    if let Some(r) = any.downcast_ref::<web::bridge::ArenaRef>() {
        return web::bridge::focus_id(r.id());
    }
    #[cfg(feature = "web-sys")]
    {
        any.downcast_ref::<web_sys::Element>()
            .cloned()
            .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
            .map(|html| html.focus().is_ok())
            .unwrap_or(false)
    }
    #[cfg(not(feature = "web-sys"))]
    false
}

#[cfg(target_arch = "wasm32")]
#[doc(hidden)]
pub use web::hooks as __hooks;

/// Native DOM for `lumivy::testing::mount`. Not part of the stable API.
#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub mod __native {
    pub use crate::native_dom::{DomOps, NativeMount};
}

/// Mount an existing view into a browser element. Keep the returned handle alive.
#[cfg(all(target_arch = "wasm32", feature = "web-sys"))]
pub fn mount(view: &View, container: &web_sys::Element) -> Mount {
    web::hooks::install_all();
    __mount_lazy(view, container)
}

#[cfg(all(target_arch = "wasm32", feature = "web-sys"))]
#[doc(hidden)]
pub fn __mount_lazy(view: &View, container: &web_sys::Element) -> Mount {
    let root = Mount::new();
    web::attach::<false>(view, container, root.scope);
    root
}

/// Native fallback that exercises SSR. Use `render_to_string` to obtain the HTML.
#[cfg(not(target_arch = "wasm32"))]
pub fn mount(view: &View, _container_selector: &str) -> Mount {
    let _ = render_to_string(view);
    Mount::new()
}

/// Attach bindings to existing SSR DOM, reusing matching nodes.
#[cfg(all(target_arch = "wasm32", feature = "web-sys"))]
pub fn hydrate(view: &View, container: &web_sys::Element) -> Mount {
    web::hooks::install_all();
    __hydrate_lazy(view, container)
}

#[cfg(all(target_arch = "wasm32", feature = "web-sys"))]
#[doc(hidden)]
pub fn __hydrate_lazy(view: &View, container: &web_sys::Element) -> Mount {
    let root = Mount::new();
    web::attach::<true>(view, container, root.scope);
    root
}

/// Native fallback for hydration.
#[cfg(not(target_arch = "wasm32"))]
pub fn hydrate(view: &View, container_selector: &str) -> Mount {
    mount(view, container_selector)
}

/// Build and mount an app under one scope. Pass an HTML id without `#`.
/// Context and effects created by `build` belong to the returned [`Mount`].
/// For a page root, call `mount_app("app", app).unwrap().forget()`.
#[cfg(target_arch = "wasm32")]
pub fn mount_app(id: &str, build: impl FnOnce() -> View) -> Result<Mount, String> {
    web::hooks::install_all();
    __mount_app_lazy(id, build)
}

#[cfg(target_arch = "wasm32")]
#[doc(hidden)]
pub fn __mount_app_lazy(id: &str, build: impl FnOnce() -> View) -> Result<Mount, String> {
    web::attach_app::<false>(id, build)
}

/// Like [`mount_app`], reusing matching SSR nodes. The builder should return
/// the same initial tree as the server. Provide any transferred data inside it.
#[cfg(target_arch = "wasm32")]
pub fn hydrate_app(id: &str, build: impl FnOnce() -> View) -> Result<Mount, String> {
    web::hooks::install_all();
    __hydrate_app_lazy(id, build)
}

#[cfg(target_arch = "wasm32")]
#[doc(hidden)]
pub fn __hydrate_app_lazy(id: &str, build: impl FnOnce() -> View) -> Result<Mount, String> {
    web::attach_app::<true>(id, build)
}

/// Like [`hydrate_app`], waiting for split chunks required by SSR lazy-route
/// markers before building the view. Returns the root immediately and finishes
/// hydration in a spawned task; a failed chunk load throws asynchronously and
/// leaves the server HTML unhydrated.
#[cfg(target_arch = "wasm32")]
pub fn hydrate_app_auto(id: &str, build: impl FnOnce() -> View + 'static) -> Result<Mount, String> {
    web::hooks::install_all();
    web::attach_app_auto(id, build)
}

/// Spawn a `!Send` future. In the browser it runs on the microtask queue;
/// on native targets call [`lumivy_core::task::run_until_stalled`] to drive it.
#[cfg(target_arch = "wasm32")]
pub fn spawn_local(
    fut: impl std::future::Future<Output = ()> + 'static,
) -> lumivy_core::TaskHandle {
    web::stream::spawn_local(fut)
}

/// Native fallback for [`spawn_local`]: queues on the thread's executor.
#[cfg(not(target_arch = "wasm32"))]
pub fn spawn_local(
    fut: impl std::future::Future<Output = ()> + 'static,
) -> lumivy_core::TaskHandle {
    lumivy_core::spawn_local(fut)
}

/// Call `f` every `ms` milliseconds until the current scope ends.
///
/// Call it while a view is built or inside an effect. The timer stops when
/// that view is removed or the effect runs again. Without an active scope,
/// such as in an event handler, no timer starts and the browser console shows
/// a warning. Signals read in `f` are not tracked. On native targets, such as
/// during SSR, this does nothing.
///
/// ```rust
/// use lumivy_core::{signal, Scope};
///
/// let seconds = signal(0);
/// Scope::new().run(|| {
///     lumivy_web::set_interval(1_000, move || seconds.update(|n| *n += 1));
/// });
/// assert_eq!(seconds.get(), 0);
/// ```
pub fn set_interval(ms: u32, f: impl FnMut() + 'static) {
    #[cfg(target_arch = "wasm32")]
    web::interval::set_interval(ms, f);
    #[cfg(not(target_arch = "wasm32"))]
    let _ = (ms, f);
}

#[cfg(target_arch = "wasm32")]
pub use web::fetch::{fetch_text, FetchResponse};
#[cfg(target_arch = "wasm32")]
pub use web::handlers::{rescan_handlers, Handlers};
#[cfg(target_arch = "wasm32")]
pub use web::islands::{rescan_islands, Islands};
#[cfg(all(target_arch = "wasm32", feature = "split"))]
#[doc(hidden)]
pub use web::split as __split;

/// Native stand-in for the browser island registry: islands only hydrate
/// in the browser, so `start` finds nothing.
#[cfg(not(target_arch = "wasm32"))]
#[must_use = "call .start() to hydrate the islands"]
#[derive(Default)]
pub struct Islands {
    _private: (),
}

#[cfg(not(target_arch = "wasm32"))]
impl Islands {
    pub fn new() -> Self {
        Self::default()
    }

    #[doc(hidden)]
    pub fn __lazy() -> Self {
        Self::default()
    }

    /// Register `component` under `name`.
    pub fn add<P: lumivy_core::Transfer + 'static>(
        self,
        _name: &'static str,
        _component: impl Fn(P) -> View + 'static,
    ) -> Self {
        self
    }

    /// Register an island whose view arrives later.
    pub fn add_lazy<P, F, Fut>(self, _name: &'static str, _factory: F) -> Self
    where
        P: lumivy_core::Transfer + 'static,
        F: Fn(P) -> Fut + 'static,
        Fut: std::future::Future<Output = View> + 'static,
    {
        self
    }

    /// Always 0 outside the browser.
    pub fn start(self) -> usize {
        0
    }
}

/// Native stand-in for the experimental browser handler registry.
#[cfg(not(target_arch = "wasm32"))]
#[must_use = "call .start() to bind handlers"]
#[derive(Default)]
pub struct Handlers {
    _private: (),
}

#[cfg(not(target_arch = "wasm32"))]
impl Handlers {
    pub fn new() -> Self {
        Self::default()
    }

    #[doc(hidden)]
    pub fn __lazy() -> Self {
        Self::default()
    }

    pub fn add_lazy<P, F, Fut>(self, _name: &'static str, _factory: F) -> Self
    where
        P: lumivy_core::Transfer + 'static,
        F: Fn(P) -> Fut + 'static,
        Fut: std::future::Future<Output = View> + 'static,
    {
        self
    }

    pub fn start(self) -> usize {
        0
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn rescan_handlers() -> usize {
    0
}

/// Native fallback for `rescan_islands`: always 0.
#[cfg(not(target_arch = "wasm32"))]
pub fn rescan_islands() -> usize {
    0
}
#[cfg(target_arch = "wasm32")]
#[doc(hidden)]
pub use web::hot as __hot;

/// A finished HTTP response.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchResponse {
    pub status: u16,
    pub body: String,
}

/// Native fallback for the browser `fetch`: always an error.
#[cfg(not(target_arch = "wasm32"))]
pub fn fetch_text(
    _method: &str,
    url: &str,
    _body: Option<String>,
    _content_type: &str,
) -> impl std::future::Future<Output = Result<FetchResponse, String>> {
    let err = format!("fetch_text({url}) is only available in the browser");
    async move { Err(err) }
}

/// Read serialized SSR transfer data embedded by [`lumivy_core::SsrData::to_script_tag`].
/// Falls back to an empty store when absent or invalid.
#[cfg(target_arch = "wasm32")]
pub fn read_ssr_data() -> lumivy_core::SsrData {
    web::bridge::read_ssr_script(lumivy_core::SSR_DATA_SCRIPT_ID)
        .and_then(|json| lumivy_core::SsrData::from_json(&json).ok())
        .unwrap_or_default()
}

/// Native fallback for [`read_ssr_data`].
#[cfg(not(target_arch = "wasm32"))]
pub fn read_ssr_data() -> lumivy_core::SsrData {
    lumivy_core::SsrData::new()
}
