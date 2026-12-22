//! Browser integration (WASM only): history entries, scrolling and focus.
//! Uses a tiny inline JS shim instead of `web-sys`, so routed apps do not
//! link `js-sys`.

use crate::guard::NavOutcome;
use crate::router::Router;
use wasm_bindgen::prelude::*;

// Every entry carries its position as `history.state.lumivy`. That gives the
// direction of a popstate (to undo a blocked one) and the key of the scroll
// position in `POS`. `drop` forgets entries that a new one replaces. An entry
// without a position comes from a plain `#hash` link. After a reload the
// browser restores the position, but a page built here can be too short then,
// so `lr_listen` repeats it. `lr_settle` waits for batched updates.
#[wasm_bindgen(inline_js = "
const POS = new Map();
const KEY = 'lumivy-scroll';
let ON = false, SCROLL = true, FOCUS = '', SKIP = false;
let IDX = 0, FROM = 0, X = 0, Y = 0, PAGE = '';
function tag() {
    const s = history.state;
    return Object.assign({}, s && typeof s === 'object' ? s : null, { lumivy: IDX });
}
function index() {
    const s = history.state;
    return s && typeof s.lumivy === 'number' ? s.lumivy : -1;
}
function mode(m) { if (SCROLL) history.scrollRestoration = m; }
function drop() { for (const k of POS.keys()) if (k >= IDX) POS.delete(k); }
function init() {
    if (ON) return;
    ON = true;
    PAGE = location.pathname;
    let last = -1;
    try {
        const s = JSON.parse(sessionStorage.getItem(KEY));
        last = s[0];
        for (const [k, v] of s[1]) POS.set(k, v);
    } catch (_) {}
    IDX = index();
    if (IDX < 0) { IDX = last + 1; drop(); history.replaceState(tag(), ''); }
    X = scrollX;
    Y = scrollY;
    addEventListener('scroll', () => { X = scrollX; Y = scrollY; }, { passive: true });
    addEventListener('pagehide', () => {
        mode('auto');
        POS.set(IDX, [X, Y]);
        try { sessionStorage.setItem(KEY, JSON.stringify([IDX, [...POS]])); } catch (_) {}
    });
    addEventListener('pageshow', () => mode('manual'));
    mode('manual');
}
function target() {
    let id = location.hash.slice(1);
    if (!id) return null;
    try { id = decodeURIComponent(id); } catch (_) {}
    return document.getElementById(id) || document.getElementsByName(id)[0];
}
function scroll(back) {
    const p = back && POS.get(IDX), t = !p && target();
    if (t) t.scrollIntoView();
    else scrollTo({ left: p ? p[0] : 0, top: p ? p[1] : 0, behavior: 'instant' });
    X = scrollX;
    Y = scrollY;
}
function settle(back) {
    if (SCROLL) scroll(back);
    if (PAGE === location.pathname) return;
    PAGE = location.pathname;
    const e = FOCUS && document.querySelector(FOCUS);
    if (!e) return;
    e.focus({ preventScroll: true });
    if (document.activeElement !== e) {
        e.setAttribute('tabindex', '-1');
        e.focus({ preventScroll: true });
    }
}
export function lr_path() { return location.pathname + location.search + location.hash; }
export function lr_go(replace, url) {
    init();
    if (replace || new URL(url, location.href).href === location.href) {
        history.replaceState(tag(), '', url);
        return;
    }
    POS.set(IDX, [scrollX, scrollY]);
    IDX++;
    drop();
    history.pushState({ lumivy: IDX }, '', url);
}
export function lr_pop() {
    if (SKIP) { SKIP = false; return false; }
    POS.set(IDX, [X, Y]);
    FROM = IDX;
    IDX = index();
    if (IDX < 0) { IDX = FROM + 1; history.replaceState(tag(), ''); }
    return true;
}
export function lr_undo() {
    const d = FROM - IDX;
    IDX = FROM;
    if (d) { SKIP = true; history.go(d); }
}
export function lr_settle(back) { queueMicrotask(() => settle(back)); }
export function lr_listen(on, cb) {
    if (!on) { removeEventListener('popstate', cb); return; }
    init();
    addEventListener('popstate', cb);
    queueMicrotask(() => { if (SCROLL && !scrollY) scroll(true); });
}
export function lr_scroll(on) {
    if (!on) mode('auto');
    SCROLL = on;
    if (ON) mode('manual');
}
export function lr_focus(sel) { FOCUS = sel; }
export function lr_warn(msg) { console.error(msg); }
")]
extern "C" {
    fn lr_path() -> String;
    fn lr_go(replace: bool, url: &str);
    fn lr_pop() -> bool;
    fn lr_undo();
    fn lr_settle(back: bool);
    fn lr_listen(on: bool, cb: &JsValue);
    fn lr_scroll(on: bool);
    fn lr_focus(selector: &str);
    fn lr_warn(msg: &str);
}

/// Path, query and hash of the address bar, the start path of
/// [`Router::new`].
pub fn current_path() -> String {
    lr_path()
}

pub(crate) fn listen(on: bool, cb: &JsValue) {
    lr_listen(on, cb);
}

pub(crate) fn replace_url(url: &str) {
    lr_go(true, url);
}

pub(crate) fn set_scroll(on: bool) {
    lr_scroll(on);
}

pub(crate) fn set_focus(selector: &str) {
    lr_focus(selector);
}

pub(crate) fn warn(msg: &str) {
    lr_warn(msg);
}

pub fn navigate_browser(router: &Router, path: &str) {
    if let NavOutcome::Allowed(final_path) = router.plan_navigate(path) {
        lr_go(false, &final_path);
        router.set_path(final_path);
        lr_settle(false);
    }
}

pub fn on_popstate(router: Router) -> Closure<dyn FnMut()> {
    let cb = Closure::wrap(Box::new(move || {
        if !lr_pop() {
            return;
        }
        let p = lr_path();
        match router.plan_navigate(&p) {
            NavOutcome::Allowed(final_path) => {
                if final_path != p {
                    lr_go(true, &final_path);
                }
                router.set_path(final_path);
                lr_settle(true);
            }
            _ => lr_undo(),
        }
    }) as Box<dyn FnMut()>);
    lr_listen(true, cb.as_ref());
    cb // keep alive at the call site
}
