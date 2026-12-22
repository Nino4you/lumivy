//! Experimental handler-level resumability: bind `<lumivy-handler>` regions
//! lazily from their own chunks instead of hydrating an island component.

use super::bridge;
use crate::Mount;
use lumivy_core::{Scope, Transfer};
use lumivy_view::View;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(inline_js = "
let CB = null;
const PENDING = [];
const BOUND = new WeakSet();
export function h_init(cb) { CB = cb; }
export function h_scan() {
    let n = 0;
    for (const el of document.querySelectorAll('lumivy-handler[data-lumivy-handler]')) {
        if (BOUND.has(el)) continue;
        BOUND.add(el);
        const i = PENDING.length;
        const ev = el.getAttribute('data-lumivy-event') || 'click';
        const fn = (e) => {
            e.preventDefault();
            e.stopImmediatePropagation();
            if (el.hasAttribute('data-lumivy-loading')) return;
            el.setAttribute('data-lumivy-loading', '');
            CB(i);
        };
        PENDING.push({ el, ev, fn });
        el.addEventListener(ev, fn, true);
        n++;
    }
    return n;
}
export function h_take(i) { return PENDING[i] ? PENDING[i].el : undefined; }
export function h_replace(i) {
    const p = PENDING[i];
    if (!p) return;
    p.el.removeEventListener(p.ev, p.fn, true);
    PENDING[i] = null;
    p.el.removeAttribute('data-lumivy-loading');
    p.el.replaceChildren();
}
export function h_fail(i) {
    const p = PENDING[i];
    if (p) p.el.removeAttribute('data-lumivy-loading');
}
export function h_attr(el, name) { const v = el.getAttribute(name); return v === null ? undefined : v; }
export function h_warn(msg) { console.warn(msg); }
")]
extern "C" {
    fn h_init(cb: &JsValue);
    fn h_scan() -> u32;
    fn h_take(i: u32) -> JsValue;
    fn h_replace(i: u32);
    fn h_fail(i: u32);
    fn h_attr(el: &JsValue, name: &str) -> Option<String>;
    fn h_warn(msg: &str);
}

type LazyView = Pin<Box<dyn Future<Output = View>>>;
type HandlerFn = Rc<dyn Fn(&str) -> Option<LazyView>>;

struct InScope {
    scope: Scope,
    fut: LazyView,
}

impl Future for InScope {
    type Output = View;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<View> {
        let InScope { scope, fut } = self.get_mut();
        scope.run(|| fut.as_mut().poll(cx))
    }
}

thread_local! {
    static REGISTRY: RefCell<Vec<(&'static str, HandlerFn)>> = const { RefCell::new(Vec::new()) };
    static STARTED: Cell<bool> = const { Cell::new(false) };
}

/// Registry of experimental click handlers. Mark regions on the server with
/// [`lumivy_view::handler`] and register the matching handler here.
#[must_use = "call .start() to bind handlers"]
pub struct Handlers {
    entries: Vec<(&'static str, HandlerFn)>,
    install: bool,
}

impl Default for Handlers {
    fn default() -> Self {
        Self::new()
    }
}

impl Handlers {
    /// A registry with the full renderer.
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            install: true,
        }
    }

    /// A registry that enables only the renderer parts the handler needs.
    #[doc(hidden)]
    pub fn __lazy() -> Self {
        Self {
            entries: Vec::new(),
            install: false,
        }
    }

    /// Register an async handler factory by name. The future's view replaces
    /// the marker's children when it resolves.
    pub fn add_lazy<P, F, Fut>(mut self, name: &'static str, factory: F) -> Self
    where
        P: Transfer + 'static,
        F: Fn(P) -> Fut + 'static,
        Fut: Future<Output = View> + 'static,
    {
        self.entries.push((
            name,
            Rc::new(move |json: &str| {
                P::from_transfer(json).map(|p| Box::pin(factory(p)) as LazyView)
            }),
        ));
        self
    }

    /// Bind every handler marker on the page. Returns how many were found.
    pub fn start(self) -> usize {
        if self.install {
            super::hooks::install_all();
        } else {
            super::hooks::enable_element();
        }
        REGISTRY.with(|r| r.borrow_mut().extend(self.entries));
        if !STARTED.with(|s| s.replace(true)) {
            let cb = Closure::wrap(Box::new(bind_one) as Box<dyn FnMut(u32)>);
            h_init(cb.as_ref());
            cb.forget();
        }
        h_scan() as usize
    }
}

/// Bind handler markers added since the last scan.
pub fn rescan_handlers() -> usize {
    if STARTED.with(Cell::get) {
        h_scan() as usize
    } else {
        0
    }
}

struct FailGuard {
    index: u32,
    armed: bool,
}

impl Drop for FailGuard {
    fn drop(&mut self) {
        if self.armed {
            h_fail(self.index);
        }
    }
}

fn bind_one(i: u32) {
    let el = h_take(i);
    let Some(name) = h_attr(&el, "data-lumivy-handler") else {
        h_fail(i);
        return;
    };
    let state = h_attr(&el, "data-state").unwrap_or_else(|| "null".to_string());
    let build = REGISTRY.with(|r| {
        r.borrow()
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, f)| f.clone())
    });
    let Some(build) = build else {
        h_warn(&lumivy_core::__concat_string(&[
            "Lumivy: no handler registered as '",
            &name,
            "', the region stays static",
        ]));
        h_fail(i);
        return;
    };
    let Some(fut) = build(&state) else {
        h_warn(&lumivy_core::__concat_string(&[
            "Lumivy: handler '",
            &name,
            "' could not read its state: ",
            &state,
        ]));
        h_fail(i);
        return;
    };
    #[cfg(feature = "lens")]
    super::lens_overlay::watch();
    let root = Mount::root();
    let scope = root.scope;
    let _task = super::stream::spawn_local(async move {
        let mut guard = FailGuard {
            index: i,
            armed: true,
        };
        let view = InScope { scope, fut }.await;
        let container = bridge::intern_node(&el);
        h_replace(i);
        guard.armed = false;
        super::attach_arena_owned(view, &container, scope);
        root.forget();
        #[cfg(feature = "lens")]
        super::lens_overlay::install();
    });
}
