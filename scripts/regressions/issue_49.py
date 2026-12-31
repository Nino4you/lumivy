SOURCE = r"""
use lumivy::{signal, view};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn start() {
    let open = signal(true);
    let mount = lumivy::mount_app("app", move || view! {
        <p>"mounted"</p>
        <dialog open={open}>"Hello"</dialog>
    });
    std::mem::forget(mount.unwrap());
}
"""


def check(page):
    assert page.locator("dialog:modal").count() == 1

