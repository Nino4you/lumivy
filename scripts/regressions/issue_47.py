PROFILE = "release"

SOURCE = r"""
use lumivy::{signal, Effect, Signal};
use std::cell::Cell;
use wasm_bindgen::prelude::*;

thread_local! {
    static S: Cell<Option<(Signal<i32>, Signal<i32>)>> = const { Cell::new(None) };
}

#[wasm_bindgen(inline_js = "export function log(n) { window.lastValue = n; }")]
extern "C" { fn log(n: i32); }

#[wasm_bindgen]
pub fn start() {
    let (a, b) = (signal(0), signal(0));
    S.set(Some((a, b)));
    std::mem::forget(Effect::new(move || log(a.get())));
    std::mem::forget(Effect::new(move || {
        if b.get() == 1 {
            panic!("boom")
        }
    }));
}

#[wasm_bindgen]
pub fn set_a(v: i32) {
    S.get().unwrap().0.set(v)
}

#[wasm_bindgen]
pub fn set_b(v: i32) {
    S.get().unwrap().1.set(v)
}
"""


def check(page):
    page.evaluate("""() => {
        let trapped = false;
        try { api.set_b(1) } catch (e) { trapped = e instanceof WebAssembly.RuntimeError }
        if (!trapped) throw Error('expected panic');
        api.set_a(42);
    }""")
    assert page.evaluate("window.lastValue") == 42

