//! Browser side of islands: find `<lumivy-island>` markers, wait for their
//! strategy and hydrate each one under its own root scope.

use super::bridge;
use crate::Mount;
use lumivy_core::{__ResumeState, Scope, TaskHandle, Transfer};
use lumivy_view::View;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(inline_js = "
let CB = null;
let FORGET = null;
let OBS = null;
const PENDING = [];
const REPLAY = ['click', 'dblclick', 'input', 'change', 'keydown', 'keyup', 'submit'];
const HELD = new Map();
const CANCEL = new Map();
function hold(el, i) {
    const s = { el, q: [], h: null, warned: false };
    s.h = (e) => capture(s, e);
    for (const t of REPLAY) el.addEventListener(t, s.h, true);
    HELD.set(i, s);
    return s;
}
function nativeInput(el) {
    return el && el.tagName === 'INPUT' &&
        (el.type === 'checkbox' || el.type === 'radio' || el.type === 'file');
}
function nativeClick(e) {
    if (e.type !== 'click') return false;
    const t = e.target;
    if (!t || !t.tagName) return false;
    if (t.tagName === 'INPUT') return nativeInput(t);
    if (!t.closest) return false;
    if ((e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) && t.closest('a[href]')) return true;
    const label = t.closest('label');
    return !!(label && nativeInput(label.control));
}
function capture(s, e) {
    if (!REPLAY.includes(e.type)) return;
    // Checkbox/radio/file clicks (including via labels) keep their native
    // behaviour; the following change event is held with the new state.
    if (nativeClick(e)) return;
    if (s.q.length >= 64) {
        s.q.shift();
        if (!s.warned) {
            s.warned = true;
            console.warn('Lumivy: more than 64 events while an island loads; dropping the oldest');
        }
    }
    const t = e.target;
    const isFile = t && t.tagName === 'INPUT' && t.type === 'file';
    const value = t && !isFile && 'value' in t ? t.value : undefined;
    const checked = t && 'checked' in t ? t.checked : undefined;
    const selected = t && t.tagName === 'SELECT' ? Array.from(t.options, (o) => o.selected) : undefined;
    s.q.push({ e, target: t, value, checked, selected });
    if (e.type === 'click' || e.type === 'dblclick' || e.type === 'submit') e.preventDefault();
    e.stopImmediatePropagation();
}
function unlisten(s) {
    for (const t of REPLAY) s.el.removeEventListener(t, s.h, true);
}
function schedule(el, i) {
    // CB: 0 failed, 1 hydrated, 2 loading (finishes with li_done),
    // 3 unknown name: a later scan may find it registered.
    let cancel = null;
    const arm = (c) => {
        cancel = c;
        if (PENDING[i]) CANCEL.set(i, c);
        else { cancel = null; c(); }
    };
    const run = () => {
        if (!PENDING[i]) return null;
        const r = CB(i);
        if (r === 1) el.setAttribute('data-hydrated', '');
        if (r === 3) delete el.__lumivyIsland;
        return r === 2 ? hold(el, i) : null;
    };
    const mode = el.getAttribute('data-hydrate');
    if (mode === 'idle') {
        if (self.requestIdleCallback) {
            const id = self.requestIdleCallback(() => {
                cancel = null;
                CANCEL.delete(i);
                run();
            });
            arm(() => { if (self.cancelIdleCallback) self.cancelIdleCallback(id); });
        } else {
            const id = setTimeout(() => {
                cancel = null;
                CANCEL.delete(i);
                run();
            }, 1);
            arm(() => clearTimeout(id));
        }
    } else if (mode === 'visible' && self.IntersectionObserver && el.children.length) {
        const io = new IntersectionObserver((es) => {
            if (es.some((e) => e.isIntersecting)) {
                io.disconnect();
                cancel = null;
                CANCEL.delete(i);
                run();
            }
        }, { rootMargin: '200px' });
        arm(() => io.disconnect());
        for (const c of el.children) io.observe(c);
    } else if (mode === 'interaction') {
        const evs = ['pointerdown', 'focusin', 'keydown', 'input', 'click', 'touchstart'];
        const h = (e) => {
            for (const t of evs) el.removeEventListener(t, h, true);
            cancel = null;
            CANCEL.delete(i);
            const s = run();
            if (s) capture(s, e);
        };
        for (const t of evs) el.addEventListener(t, h, { capture: true });
        arm(() => {
            for (const t of evs) el.removeEventListener(t, h, true);
        });
    } else {
        run();
    }
}
export function li_scan() {
    let n = 0;
    for (const el of document.querySelectorAll('lumivy-island')) {
        if (el.__lumivyIsland !== undefined) continue;
        const p = el.parentElement;
        if (p && p.closest('lumivy-island')) continue;
        const i = PENDING.length;
        PENDING.push(el);
        el.__lumivyIsland = i;
        n++;
        schedule(el, i);
    }
    return n;
}
export function li_take(i) { const el = PENDING[i]; PENDING[i] = null; return el; }
function finish(i) {
    const s = HELD.get(i);
    if (!s) return;
    HELD.delete(i);
    unlisten(s);
    return s;
}
export function li_done(i) {
    const s = finish(i);
    if (!s) return;
    s.el.setAttribute('data-hydrated', '');
    for (const r of s.q) {
        const t = r.target;
        if (!t || !t.isConnected) continue;
        if (r.selected && t.tagName === 'SELECT' && t.options &&
            r.selected.length === t.options.length) {
            for (let k = 0; k < t.options.length; k++) t.options[k].selected = r.selected[k];
        } else if (r.value !== undefined && 'value' in t &&
            !(t.tagName === 'INPUT' && t.type === 'file')) {
            t.value = r.value;
        }
        if (r.checked !== undefined && 'checked' in t) t.checked = r.checked;
        t.dispatchEvent(new r.e.constructor(r.e.type, r.e));
    }
    s.q.length = 0;
}
function drop_el(el) {
    const i = el.__lumivyIsland;
    if (i === undefined) return;
    delete el.__lumivyIsland;
    PENDING[i] = null;
    const cancel = CANCEL.get(i);
    if (cancel) {
        CANCEL.delete(i);
        cancel();
    }
    const s = finish(i);
    if (s) s.q.length = 0;
    if (FORGET) FORGET(i);
}
function removed(nodes) {
    for (const n of nodes) {
        if (!n || n.nodeType !== 1 || n.isConnected) continue;
        if (n.__lumivyIsland !== undefined) drop_el(n);
        if (n.querySelectorAll) {
            for (const el of n.querySelectorAll('lumivy-island')) {
                if (!el.isConnected && el.__lumivyIsland !== undefined) drop_el(el);
            }
        }
    }
}
export function li_fail(i) {
    const s = finish(i);
    if (s) s.q.length = 0;
    const el = s ? s.el : PENDING[i];
    if (!el) return;
    PENDING[i] = null;
    delete el.__lumivyIsland;
    if (!el.isConnected) return;
    // Interaction islands retry on the next input event; other strategies
    // can be picked up again by rescan_islands.
    if (el.getAttribute('data-hydrate') === 'interaction') {
        PENDING[i] = el;
        el.__lumivyIsland = i;
        schedule(el, i);
    }
}
export function li_init(cb, forget) {
    CB = cb;
    FORGET = forget;
    if (!OBS && typeof MutationObserver !== 'undefined') {
        OBS = new MutationObserver((ms) => {
            for (const m of ms) removed(m.removedNodes);
        });
        OBS.observe(document.documentElement, { childList: true, subtree: true });
    }
}
export function li_attr(el, name) { const v = el.getAttribute(name); return v === null ? undefined : v; }
export function li_warn(msg) { console.warn(msg); }
")]
extern "C" {
    fn li_init(cb: &JsValue, forget: &JsValue);
    fn li_scan() -> u32;
    fn li_take(i: u32) -> JsValue;
    fn li_done(i: u32);
    fn li_fail(i: u32);
    fn li_attr(el: &JsValue, name: &str) -> Option<String>;
    fn li_warn(msg: &str);
}

type LazyView = Pin<Box<dyn Future<Output = View>>>;
type BuildNow = dyn Fn(&str) -> Option<View>;
type BuildLater = dyn Fn(&str) -> Option<LazyView>;

#[derive(Clone)]
enum IslandFn {
    Now(Rc<BuildNow>),
    Later(Rc<BuildLater>),
}

const FAILED: u32 = 0;
const HYDRATED: u32 = 1;
const LOADING: u32 = 2;
const UNKNOWN: u32 = 3;

/// Polls the island's future inside its root scope, so signals and
/// effects created while it runs belong to the island.
struct InScope {
    scope: Scope,
    fut: LazyView,
    state: __ResumeState,
}

impl Future for InScope {
    type Output = View;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<View> {
        let InScope { scope, fut, state } = self.get_mut();
        scope.run(|| state.run(|| fut.as_mut().poll(cx)))
    }
}

/// Releases held events when a lazy island future is dropped before hydration.
struct HeldEvents {
    i: u32,
    armed: bool,
}

impl Drop for HeldEvents {
    fn drop(&mut self) {
        if self.armed {
            li_fail(self.i);
        }
    }
}

struct ActiveIsland {
    mount: Option<Mount>,
    task: Option<TaskHandle>,
}

fn ensure_active(slots: &mut Vec<Option<ActiveIsland>>, i: u32) -> &mut Option<ActiveIsland> {
    let idx = i as usize;
    if slots.len() <= idx {
        slots.resize_with(idx + 1, || None);
    }
    &mut slots[idx]
}

fn store_mount(i: u32, mount: Mount) {
    ACTIVE.with(|slots| {
        let mut slots = slots.borrow_mut();
        let slot = ensure_active(&mut slots, i);
        *slot = Some(ActiveIsland {
            mount: Some(mount),
            task: None,
        });
    });
}

fn drop_island(i: u32) {
    let slot = ACTIVE.with(|slots| ensure_active(&mut slots.borrow_mut(), i).take());
    if let Some(mut slot) = slot {
        if let Some(task) = slot.task.take() {
            task.abort();
        }
        drop(slot.mount.take());
    }
}

thread_local! {
    static REGISTRY: RefCell<Vec<(&'static str, IslandFn)>> = const { RefCell::new(Vec::new()) };
    static STARTED: Cell<bool> = const { Cell::new(false) };
    static ACTIVE: RefCell<Vec<Option<ActiveIsland>>> = const { RefCell::new(Vec::new()) };
}

/// The islands a page can hydrate, by name. Register every component the
/// server renders with `island`, then call [`Islands::start`].
///
/// Only registered components end up in the bundle: the static page
/// around the islands never runs in the browser.
#[must_use = "call .start() to hydrate the islands"]
pub struct Islands {
    entries: Vec<(&'static str, IslandFn)>,
    install: bool,
}

impl Default for Islands {
    fn default() -> Self {
        Self::new()
    }
}

impl Islands {
    /// A registry with the full renderer, like [`crate::hydrate`].
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            install: true,
        }
    }

    /// A registry that enables only the renderer parts the islands' views
    /// use (what the `lumivy` facade hands out).
    #[doc(hidden)]
    pub fn __lazy() -> Self {
        Self {
            entries: Vec::new(),
            install: false,
        }
    }

    /// Register `component` under `name`. Props arrive as the `Transfer`
    /// value the server passed to `island`.
    pub fn add<P: Transfer + 'static>(
        mut self,
        name: &'static str,
        component: impl Fn(P) -> View + 'static,
    ) -> Self {
        self.entries.push((
            name,
            IslandFn::Now(Rc::new(move |json: &str| {
                P::from_transfer(json).map(&component)
            })),
        ));
        self
    }

    /// Register an island whose view arrives later, for example a
    /// `#[lumivy::lazy]` component whose code loads on first use. Events
    /// inside the island while it loads are held and replayed once it is
    /// hydrated; clicks and submits do not run their default action twice.
    pub fn add_lazy<P, F, Fut>(mut self, name: &'static str, factory: F) -> Self
    where
        P: Transfer + 'static,
        F: Fn(P) -> Fut + 'static,
        Fut: Future<Output = View> + 'static,
    {
        self.entries.push((
            name,
            IslandFn::Later(Rc::new(move |json: &str| {
                P::from_transfer(json).map(|p| Box::pin(factory(p)) as LazyView)
            })),
        ));
        self
    }

    /// Hydrate every island on the page by its strategy. Returns how many
    /// markers were found. Calling it again (or [`rescan_islands`]) picks
    /// up markers added later, for example by streamed chunks.
    pub fn start(self) -> usize {
        if self.install {
            super::hooks::install_all();
        } else {
            super::hooks::enable_element();
        }
        REGISTRY.with(|r| r.borrow_mut().extend(self.entries));
        if !STARTED.with(|s| s.replace(true)) {
            let cb = Closure::wrap(Box::new(hydrate_one) as Box<dyn FnMut(u32) -> u32>);
            let forget = Closure::wrap(Box::new(drop_island) as Box<dyn FnMut(u32)>);
            li_init(cb.as_ref(), forget.as_ref());
            cb.forget();
            forget.forget();
        }
        li_scan() as usize
    }
}

/// Hydrate island markers added since the last scan. Does nothing before
/// [`Islands::start`].
pub fn rescan_islands() -> usize {
    if STARTED.with(Cell::get) {
        li_scan() as usize
    } else {
        0
    }
}

fn hydrate_one(i: u32) -> u32 {
    let el = li_take(i);
    let Some(name) = li_attr(&el, "data-island") else {
        return FAILED;
    };
    let props = li_attr(&el, "data-props");
    let props = props.as_deref().unwrap_or("null");
    let state = match li_attr(&el, "data-state") {
        Some(json) => match __ResumeState::from_json(&json) {
            Some(state) => state,
            None => {
                li_warn(&lumivy_core::__concat_string(&[
                    "Lumivy: island '",
                    &name,
                    "' has malformed data-state, starting from initial signals",
                ]));
                __ResumeState::empty()
            }
        },
        // No state still installs an empty context so an outer island's
        // cursor can never be consumed by a nested marker.
        None => __ResumeState::empty(),
    };
    let build = REGISTRY.with(|r| {
        r.borrow()
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, f)| f.clone())
    });
    let Some(build) = build else {
        li_warn(&lumivy_core::__concat_string(&[
            "Lumivy: no island registered as '",
            &name,
            "', it stays static HTML until one is",
        ]));
        return UNKNOWN;
    };
    #[cfg(feature = "lens")]
    super::lens_overlay::watch();
    let root = Mount::root();
    let bad_props = || {
        li_warn(&lumivy_core::__concat_string(&[
            "Lumivy: island '",
            &name,
            "' could not read its props: ",
            props,
        ]));
        FAILED
    };
    match build {
        IslandFn::Now(f) => {
            let view = root
                .scope
                .run(|| state.run(|| lumivy_core::__building(|| f(props))));
            let Some(view) = view else {
                return bad_props();
            };
            attach(&view, &el, &root);
            store_mount(i, root);
            HYDRATED
        }
        IslandFn::Later(f) => {
            let fut = root
                .scope
                .run(|| state.run(|| lumivy_core::__building(|| f(props))));
            let Some(fut) = fut else {
                return bad_props();
            };
            let scope = root.scope;
            let task = super::stream::spawn_local(async move {
                let mut held = HeldEvents { i, armed: true };
                let view = InScope { scope, fut, state }.await;
                attach(&view, &el, &root);
                held.armed = false;
                li_done(i);
                store_mount(i, root);
            });
            ACTIVE.with(|slots| {
                let mut slots = slots.borrow_mut();
                let slot = ensure_active(&mut slots, i);
                // The local future may already have completed synchronously.
                if slot.as_ref().map_or(true, |s| s.mount.is_none()) {
                    *slot = Some(ActiveIsland {
                        mount: None,
                        task: Some(task),
                    });
                }
            });
            LOADING
        }
    }
}

fn attach(view: &View, el: &JsValue, root: &Mount) {
    let container = bridge::intern_node(el);
    super::attach_arena::<true>(view, &container, root.scope);
    #[cfg(feature = "lens")]
    super::lens_overlay::install();
}
