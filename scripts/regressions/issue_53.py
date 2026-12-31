SOURCE = r"""
use lumivy::{show, signal, view};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn start() {
    let on = signal(false);
    let app = move || view! {
        <button id="t" on:click={move || on.update(|v| *v = !*v)}>"t"</button>
        {show(move || on.get(), || view! { <section>"branch"</section> })}
    };
    lumivy::mount_app("app", app).unwrap().forget();
}
"""


def check(page):
    page.evaluate("""() => {
        const button = document.querySelector('#t');
        window.seen = [];
        for (let i = 0; i < 300; i++) {
            button.click();
            seen.push(new WeakRef(document.querySelector('section')));
            button.click();
        }
    }""")
    session = page.context.new_cdp_session(page)
    session.send("HeapProfiler.collectGarbage")
    assert page.evaluate("seen.filter(ref => ref.deref()).length") == 0

