//! Repeating browser timers owned by a scope.

use wasm_bindgen::prelude::*;

#[wasm_bindgen(inline_js = "
export function lt_set(cb, ms) { return setInterval(cb, ms); }
export function lt_clear(id) { clearInterval(id); }
export function lt_warn(msg) { console.warn(msg); }
")]
extern "C" {
    // f64: fake clocks in browser tests hand out ids above 32 bits.
    fn lt_set(cb: &JsValue, ms: i32) -> f64;
    fn lt_clear(id: f64);
    fn lt_warn(msg: &str);
}

pub(crate) fn set_interval(ms: u32, mut f: impl FnMut() + 'static) {
    let Some(scope) = lumivy_core::__owner_scope() else {
        lt_warn("Lumivy: set_interval needs an active scope; no timer was started");
        return;
    };
    // A turn keeps signals readable when a tick removes its own view.
    let cb = Closure::wrap(Box::new(move || lumivy_core::__turn(&mut f)) as Box<dyn FnMut()>);
    // Browsers store the delay as i32; a larger one would wrap around.
    let id = lt_set(cb.as_ref(), ms.min(i32::MAX as u32) as i32);
    scope.on_cleanup(move || {
        lt_clear(id);
        drop(cb);
    });
}
