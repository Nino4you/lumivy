SOURCE = r"""
use lumivy::{signal, view};
use wasm_bindgen::{prelude::*, JsCast};

#[wasm_bindgen]
pub fn start() {
    let n = signal(0);
    let mount = lumivy::mount_app("app", move || view! {
        <input id="field" on:focus={move || n.update(|n| *n += 1)} />
        <button on:click={move || {
            let el = web_sys::window().unwrap().document().unwrap()
                .get_element_by_id("field").unwrap();
            let _ = el.unchecked_into::<web_sys::HtmlElement>().focus();
        }}>"focus field"</button>
        <p>{move || n.get().to_string()}</p>
    });
    std::mem::forget(mount.unwrap());
}
"""


def check(page):
    page.locator("button").click()
    assert page.locator("p").inner_text() == "1"

