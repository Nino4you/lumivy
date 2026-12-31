SOURCE = r"""
use lumivy::{signal, view};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn start() {
    let open = signal(false);
    let mount = lumivy::mount_app("app", move || view! {
        <button on:click={move || open.update(|v| *v = !*v)}>"toggle"</button>
        <p>{move || open.get().to_string()}</p>
        <dialog open={open}>"Hello"</dialog>
    });
    std::mem::forget(mount.unwrap());
}
"""


def check(page):
    page.locator("button").click()
    page.keyboard.press("Escape")
    page.wait_for_function("document.querySelector('p').textContent === 'false'")
    page.evaluate("""() => {
        const button = document.querySelector('button');
        button.click();
        window.closedOnce = false;
        document.querySelector('dialog').addEventListener('close', () => window.closedOnce = true);
        button.click();
        button.click();
    }""")
    page.wait_for_function("window.closedOnce")
    assert page.locator("dialog:modal").count() == 1

