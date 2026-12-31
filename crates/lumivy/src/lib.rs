#![cfg_attr(doctest, doc = include_str!("../README.md"))]

//! Lumivy — a performance-first Rust web frontend framework.
//!
//! Priorities: (1) performance — fine-grained signals, no VDOM diffing;
//! (2) usability/readability — declarative `view!` macro + `Copy` signals, components as functions;
//! (3) shared tree — SSR string rendering and WASM DOM over one design-agnostic `View` tree.
//!
//! ```rust
//! use lumivy::{render_to_string, signal, view};
//! let count = signal(0);
//! let v = view! { <button>"Count: " {count}</button> };
//! assert_eq!(render_to_string(&v), "<button>Count: 0</button>");
//! ```

#[cfg(feature = "a11y")]
pub use lumivy_a11y as a11y;
pub use lumivy_core::task;
pub use lumivy_core::transfer;
pub use lumivy_core::{
    batch, computed, create_hydrated_resource, create_hydrated_transfer_resource, create_resource,
    create_resource_with_initial, current_scope, effect, provide_context, provide_ssr_data,
    resumable_signal, signal, untrack, use_context, use_ssr_data, with_ssr_scope, Computed, Effect,
    Resource, ResourceSetter, ResourceState, Scope, Signal, SsrData, TaskHandle, Transfer,
    SSR_DATA_SCRIPT_ID,
};
pub use lumivy_i18n as i18n;
#[cfg(not(target_arch = "wasm32"))]
pub use lumivy_view::head;
/// Page title, meta and link tags set from views. See `docs/head.md`.
#[cfg(target_arch = "wasm32")]
pub mod head {
    use lumivy_view::{head, AttrValue};
    use lumivy_web::__hooks::enable_head;

    pub use head::to_html;

    pub fn title(text: impl Into<AttrValue>) {
        enable_head();
        head::title(text);
    }

    pub fn meta(name: &str, content: impl Into<AttrValue>) {
        enable_head();
        head::meta(name, content);
    }

    pub fn property(property: &str, content: impl Into<AttrValue>) {
        enable_head();
        head::property(property, content);
    }

    pub fn link(rel: &str, href: impl Into<AttrValue>) {
        enable_head();
        head::link(rel, href);
    }

    pub fn link_with(rel: &str, href: impl Into<AttrValue>, attrs: &[(&'static str, &str)]) {
        enable_head();
        head::link_with(rel, href, attrs);
    }
}
#[cfg(not(target_arch = "wasm32"))]
pub use lumivy_router as router;
#[cfg(target_arch = "wasm32")]
pub mod router {
    pub use lumivy_router::*;

    pub fn nav_link(
        router: &Router,
        to: &str,
        active_class: &str,
        label: impl Into<lumivy_view::View>,
    ) -> lumivy_view::View {
        lumivy_web::__hooks::enable_rich_bindings();
        lumivy_router::nav_link(router, to, active_class, label)
    }

    pub fn nav_link_prefix(
        router: &Router,
        to: &str,
        active_class: &str,
        label: impl Into<lumivy_view::View>,
    ) -> lumivy_view::View {
        lumivy_web::__hooks::enable_rich_bindings();
        lumivy_router::nav_link_prefix(router, to, active_class, label)
    }

    pub fn router_view(
        router: &Router,
        render: impl Fn(Option<(String, Params)>) -> lumivy_view::View + 'static,
    ) -> lumivy_view::View {
        lumivy_web::__hooks::enable_dyn_view();
        lumivy_router::router_view(router, render)
    }

    pub fn routes_view(router: &Router, routes: &Routes) -> lumivy_view::View {
        lumivy_web::__hooks::enable_dyn_view();
        if routes.has_lazy() {
            lumivy_web::__hooks::enable_async();
        }
        lumivy_router::routes_view(router, routes)
    }
}

pub use lumivy_view::{
    bound_text, dyn_computed, dyn_text, each, html, interpolate, reactive, render_into_buf,
    render_page_to_async_writer, render_to_async_writer, render_to_async_writer_with,
    render_to_string, render_to_writer, static_text, text, try_view, virtual_range, when,
    AsyncSuspenseView, AsyncWrite, AttrOutput, AttrValue, DynamicText, DynamicView, Element,
    ElementBuilder, ErrorBoundaryOutput, Event, EventSource, HydrateOn, Key, KeyedListView,
    NodeRef, ShowView, StreamOptions, TextPart, View, ViewThunk, VirtualRange, HANDLER_TAG,
    ISLAND_TAG, STREAM_SWAP_JS,
};
#[cfg(not(target_arch = "wasm32"))]
pub use lumivy_view::{
    current_event, dyn_view, el, error_boundary, for_each, fragment, handler, handler_on, island,
    island_with, keyed_list, portal, show, show_or, suspense, suspense_future, suspense_resource,
    suspense_stream, virtual_list,
};

#[cfg(not(target_arch = "wasm32"))]
#[allow(deprecated)]
pub use lumivy_view::error_boundary_reactive;

#[doc(hidden)]
pub use lumivy_view as __view_crate;
#[doc(inline)]
pub use lumivy_view::__lazy_attr as lazy;
#[doc(hidden)]
pub use lumivy_view::__view_impl;
#[doc(inline)]
pub use lumivy_view::component;

/// Expansion target of [`lazy`]: calls the body directly. Builds with the
/// `split` feature on `wasm32` load the body's chunk first.
#[cfg(not(all(feature = "split", target_arch = "wasm32")))]
#[doc(hidden)]
#[macro_export]
macro_rules! __lazy {
    ($chunk:literal, $name:ident, $body:ident, ($($arg:ident,)*), ($($ty:tt,)*), $ret:tt) => {
        $body($($arg),*)
    };
}

/// Split build: the body is exported as `__lumivy_lazy#<chunk>#<path>`, the
/// splitter moves it into `chunks/<chunk>.wasm`, and the first call loads it
/// and calls it through the function table. Arguments and result pass
/// through memory, so any Rust types work.
#[cfg(all(feature = "split", target_arch = "wasm32"))]
#[doc(hidden)]
#[macro_export]
macro_rules! __lazy {
    ($chunk:literal, $name:ident, $body:ident, ($($arg:ident,)*), ($($ty:tt,)*), $ret:tt) => {{
        #[export_name = concat!("__lumivy_lazy#", $chunk, "#", module_path!(), "::", stringify!($name))]
        unsafe extern "C" fn __lumivy_lazy_entry(args: *mut u8, out: *mut u8) {
            // SAFETY: the caller passes its argument tuple, which it no
            // longer drops, and room for the result.
            let ($($arg,)*) = unsafe { ::core::ptr::read(args as *mut ($($ty,)*)) };
            unsafe { ::core::ptr::write(out as *mut $ret, $body($($arg),*)) };
        }
        static __LUMIVY_LAZY_INDEX: ::core::sync::atomic::AtomicU32 =
            ::core::sync::atomic::AtomicU32::new(0);
        let mut index = __LUMIVY_LAZY_INDEX.load(::core::sync::atomic::Ordering::Relaxed);
        if index == 0 {
            let entry = concat!("__lumivy_lazy#", $chunk, "#", module_path!(), "::", stringify!($name));
            index = $crate::__split::load_or_throw($chunk, entry).await;
            __LUMIVY_LAZY_INDEX.store(index, ::core::sync::atomic::Ordering::Relaxed);
        }
        // SAFETY: on wasm32 a function pointer is a table index, and
        // `index` holds `__lumivy_lazy_entry` or its copy in the chunk.
        let entry: unsafe extern "C" fn(*mut u8, *mut u8) =
            unsafe { ::core::mem::transmute::<usize, _>(index as usize) };
        let mut args = ::core::mem::ManuallyDrop::new(($($arg,)*));
        let mut out = ::core::mem::MaybeUninit::<$ret>::uninit();
        unsafe {
            entry(
                &mut *args as *mut ($($ty,)*) as *mut u8,
                out.as_mut_ptr() as *mut u8,
            );
            out.assume_init()
        }
    }};
}

#[cfg(target_arch = "wasm32")]
#[doc(hidden)]
pub use lumivy_web::__hooks as __web_hooks;
#[cfg(all(feature = "split", target_arch = "wasm32"))]
#[doc(hidden)]
pub use lumivy_web::__split;

/// Declarative HTML-like syntax expanding directly to [`View`] trees.
#[cfg(target_arch = "wasm32")]
#[macro_export]
macro_rules! view {
    ($($tt:tt)*) => {
        $crate::__view_impl! { @crate ($crate::__view_crate) @hooks ($crate::__web_hooks) $($tt)* }
    };
}

/// Declarative HTML-like syntax expanding directly to [`View`] trees.
#[cfg(not(target_arch = "wasm32"))]
#[macro_export]
macro_rules! view {
    ($($tt:tt)*) => {
        $crate::__view_impl! { @crate ($crate::__view_crate) $($tt)* }
    };
}

#[cfg(target_arch = "wasm32")]
mod wasm_facade {
    use lumivy_core::{Resource, Signal};
    use lumivy_view::{ElementBuilder, Event, Key, View};
    use lumivy_web::__hooks;

    #[inline]
    pub fn current_event() -> Option<Event> {
        __hooks::enable_current_event();
        lumivy_view::current_event()
    }

    #[inline]
    pub fn handler<P: lumivy_core::Transfer>(name: &'static str, state: P, child: View) -> View {
        __hooks::enable_element();
        lumivy_view::handler(name, state, child)
    }

    #[inline]
    pub fn handler_on<P: lumivy_core::Transfer>(
        name: &'static str,
        event: &'static str,
        state: P,
        child: View,
    ) -> View {
        __hooks::enable_element();
        lumivy_view::handler_on(name, event, state, child)
    }

    #[inline]
    pub fn island<P: lumivy_core::Transfer>(
        name: &'static str,
        props: P,
        component: impl FnOnce(P) -> View,
    ) -> View {
        __hooks::enable_element();
        lumivy_view::island(name, props, component)
    }

    #[inline]
    pub fn island_with<P: lumivy_core::Transfer>(
        name: &'static str,
        props: P,
        when: lumivy_view::HydrateOn,
        component: impl FnOnce(P) -> View,
    ) -> View {
        __hooks::enable_element();
        lumivy_view::island_with(name, props, when, component)
    }

    #[inline]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn el(tag: &str) -> ElementBuilder {
        __hooks::enable_element();
        __hooks::enable_rich_bindings();
        __hooks::enable_direct_events();
        lumivy_view::el(tag)
    }

    #[inline]
    pub fn fragment(children: impl IntoIterator<Item = View>) -> View {
        __hooks::enable_element();
        lumivy_view::fragment(children)
    }

    #[inline]
    pub fn show(cond: impl Fn() -> bool + 'static, render: impl Fn() -> View + 'static) -> View {
        __hooks::enable_show();
        lumivy_view::show(cond, render)
    }

    #[inline]
    pub fn show_or(
        cond: impl Fn() -> bool + 'static,
        when_true: impl Fn() -> View + 'static,
        when_false: impl Fn() -> View + 'static,
    ) -> View {
        __hooks::enable_show();
        lumivy_view::show_or(cond, when_true, when_false)
    }

    #[inline]
    pub fn suspense(
        is_loading: impl Fn() -> bool + 'static,
        fallback: impl Fn() -> View + 'static,
        content: impl Fn() -> View + 'static,
    ) -> View {
        __hooks::enable_show();
        lumivy_view::suspense(is_loading, fallback, content)
    }

    #[inline]
    pub fn suspense_resource<T: Clone + 'static, E: Clone + 'static>(
        res: Resource<T, E>,
        fallback: impl Fn() -> View + 'static,
        on_error: impl Fn(E) -> View + 'static,
        content: impl Fn(T) -> View + 'static,
    ) -> View {
        __hooks::enable_dyn_view();
        lumivy_view::suspense_resource(res, fallback, on_error, content)
    }

    #[inline]
    pub fn error_boundary<R: lumivy_view::ErrorBoundaryOutput>(
        render: impl Fn() -> R + 'static,
        fallback: impl Fn(String) -> View + 'static,
    ) -> View {
        __hooks::enable_dyn_view();
        lumivy_view::error_boundary(render, fallback)
    }

    #[inline]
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

    #[inline]
    pub fn dyn_view(f: impl Fn() -> View + 'static) -> View {
        __hooks::enable_dyn_view();
        lumivy_view::dyn_view(f)
    }

    #[inline]
    pub fn portal(target: impl Into<String>, child: View) -> View {
        __hooks::enable_portal();
        lumivy_view::portal(target, child)
    }

    #[inline]
    pub fn suspense_future<F>(future: F, fallback: impl Fn() -> View + 'static) -> View
    where
        F: std::future::Future<Output = View> + 'static,
    {
        __hooks::enable_async();
        lumivy_view::suspense_future(future, fallback)
    }

    #[inline]
    pub fn suspense_stream<T, F>(
        key: impl AsRef<str>,
        load: F,
        fallback: impl Fn() -> View + 'static,
        view: impl Fn(T) -> View + 'static,
    ) -> View
    where
        T: lumivy_core::Transfer + 'static,
        F: std::future::Future<Output = T> + 'static,
    {
        __hooks::enable_async();
        lumivy_view::suspense_stream(key, load, fallback, view)
    }

    #[inline]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn for_each<T: Clone + 'static, K: Into<Key> + 'static>(
        items: Signal<Vec<T>>,
        key: impl Fn(&T) -> K + 'static,
        render: impl Fn(T) -> View + 'static,
    ) -> View {
        __hooks::enable_keyed_list();
        lumivy_view::for_each(items, key, render)
    }

    #[inline]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn keyed_list<T: 'static, K: Into<Key> + 'static>(
        source: Signal<Vec<Signal<T>>>,
        key: impl Fn(&T) -> K + 'static,
        row: impl Fn(Signal<T>) -> View + 'static,
    ) -> View {
        __hooks::enable_keyed_list();
        lumivy_view::keyed_list(source, key, row)
    }

    #[inline]
    pub fn virtual_list<T: 'static>(
        items: impl IntoIterator<Item = T>,
        scroll_offset: Signal<f64>,
        row_height: f64,
        viewport_height: f64,
        overscan: usize,
        row: impl Fn(usize, &T) -> View + 'static,
    ) -> View {
        __hooks::enable_element();
        __hooks::enable_keyed_list();
        __hooks::enable_rich_bindings();
        lumivy_view::virtual_list(
            items,
            scroll_offset,
            row_height,
            viewport_height,
            overscan,
            row,
        )
    }
}

#[cfg(target_arch = "wasm32")]
#[allow(deprecated)]
pub use wasm_facade::error_boundary_reactive;
#[cfg(target_arch = "wasm32")]
pub use wasm_facade::{
    current_event, dyn_view, el, error_boundary, for_each, fragment, handler, handler_on, island,
    island_with, keyed_list, portal, show, show_or, suspense, suspense_future, suspense_resource,
    suspense_stream, virtual_list,
};

pub mod form;
mod hot;
mod lazy;
mod mutation;
pub mod server;
pub use hot::hot_signal;
pub use lazy::{lazy_view, preload_chunk};
pub use mutation::{mutation, optimistic, Mutation, Optimistic, OptimisticSource};
#[cfg(not(target_arch = "wasm32"))]
pub mod testing;

/// Lumivy Lens: origins and traces of reactive work. Needs the `lens`
/// feature; see [`lens::trace`] and [`lens::doctor`].
#[cfg(feature = "lens")]
pub use lumivy_core::lens;

/// Assert the DOM operations one interaction causes on a
/// [`testing::mount`] handle. Name the expected counters of
/// [`testing::DomOps`]; every counter not named must be 0.
///
/// ```rust
/// use lumivy::{assert_updates, signal, testing, view};
///
/// let on = signal(false);
/// let ui = testing::mount(&view! {
///     <button id="t" class:active={on} on:click={move || on.update(|v| *v = !*v)}>"T"</button>
/// });
/// assert_updates!(ui, ui.click("t").unwrap(), class_writes = 1);
/// ```
#[cfg(not(target_arch = "wasm32"))]
#[macro_export]
macro_rules! assert_updates {
    ($mount:expr, $action:expr $(, $field:ident = $n:expr)* $(,)?) => {{
        #[allow(unused_mut)]
        let mut __expected = $crate::testing::DomOps::default();
        $(__expected.$field = $n;)*
        $crate::testing::__assert_updates(&$mount, stringify!($action), __expected, || {
            $action;
        });
    }};
}

/// Run an expression and panic if [`lens::doctor`] finds a mistake in the
/// reactivity it sets off. Hints do not count. Returns the value of the
/// expression. Needs the `lens` feature.
///
/// ```rust
/// use lumivy::{assert_healthy, signal, testing, view};
///
/// let count = signal(0);
/// let ui = testing::mount(&view! {
///     <button id="inc" on:click={move || count.update(|n| *n += 1)}>"+"</button>
///     <p>{count}</p>
/// });
/// assert_healthy!(ui.click("inc")).unwrap();
/// ```
#[cfg(feature = "lens")]
#[macro_export]
macro_rules! assert_healthy {
    ($action:expr $(,)?) => {{
        let (__out, __report) = $crate::lens::doctor::check(|| $action);
        if __report.warnings().next().is_some() {
            panic!(
                "lens doctor found mistakes in `{}`:\n{}",
                stringify!($action),
                __report
            );
        }
        __out
    }};
}

#[cfg(target_arch = "wasm32")]
pub use lumivy_web::{
    __hydrate_app_lazy as hydrate_app, __mount_app_lazy as mount_app, hydrate_app_auto,
    node_ref_focus,
};
#[cfg(all(target_arch = "wasm32", feature = "web-sys"))]
pub use lumivy_web::{__hydrate_lazy as hydrate, __mount_lazy as mount, node_ref_element};
pub use lumivy_web::{
    fetch_text, read_ssr_data, rescan_handlers, rescan_islands, set_interval, spawn_local,
    FetchResponse, Handlers, Islands, Mount,
};

/// The island registry for a page rendered with [`island`]: register each
/// component by name, then call [`Islands::start`]. Enables only the
/// renderer parts the islands use. See `docs/islands.md`.
///
/// ```rust
/// use lumivy::{island, islands, render_to_string, signal, view, View};
///
/// fn counter(start: i32) -> View {
///     let n = signal(start);
///     view! { <button on:click={move || n.update(|v| *v += 1)}>{n}</button> }
/// }
///
/// // Server: the page is static HTML with one interactive island.
/// let html = render_to_string(&view! { <main><h1>"Docs"</h1>{island("counter", 2, counter)}</main> });
/// assert!(html.contains("data-island=\"counter\" data-props=\"2\""));
///
/// // Browser (wasm32): hydrate only the islands. Native builds find none.
/// assert_eq!(islands().add("counter", counter).start(), 0);
/// ```
pub fn islands() -> Islands {
    Islands::__lazy()
}

/// The experimental handler registry for regions rendered with [`handler`]:
/// register each name with [`Handlers::add_lazy`], then call `start()`.
pub fn handlers() -> Handlers {
    Handlers::__lazy()
}
#[cfg(not(target_arch = "wasm32"))]
pub use lumivy_web::{hydrate, mount};

/// Build and render an app inside a fresh SSR scope. The returned HTML
/// outlives the signals, contexts and effects created during rendering.
///
/// ```rust
/// use lumivy::{render_app, signal, view, View};
/// fn app() -> View {
///     let count = signal(0);
///     view! { <p>{count}</p> }
/// }
/// assert_eq!(render_app(app), "<p>0</p>");
/// ```
pub fn render_app(build: impl FnOnce() -> View) -> String {
    with_ssr_scope(|| render_to_string(&build()))
}

/// A page rendered by [`render_page`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RenderedPage {
    /// `<title>`, `<meta>` and `<link>` tags for the document's `<head>`.
    pub head: String,
    /// HTML of the view.
    pub body: String,
}

/// Like [`render_app`], and also return the [`head`] tags the views set.
///
/// ```rust
/// use lumivy::{head, render_page, view, View};
/// fn app() -> View {
///     head::title("Tea & Co");
///     head::meta("description", "Loose leaf tea");
///     view! { <h1>"Tea"</h1> }
/// }
/// let page = render_page(app);
/// let html = format!(
///     "<!DOCTYPE html><html><head><meta charset=\"utf-8\">{}</head><body>{}</body></html>",
///     page.head, page.body,
/// );
/// assert!(html.contains(">Tea &amp; Co</title>"));
/// ```
pub fn render_page(build: impl FnOnce() -> View) -> RenderedPage {
    with_ssr_scope(|| {
        // Branches set their tags while they render, so the body comes first.
        let body = render_to_string(&build());
        RenderedPage {
            head: head::to_html(),
            body,
        }
    })
}
