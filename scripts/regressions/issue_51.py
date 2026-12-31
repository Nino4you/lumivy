SOURCE = r"""
use lumivy::view;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn start() {
    let mount = lumivy::mount_app("app", move || view! {
        <div><svg id="root" viewBox="0 0 24 24" width="24" height="24">
            <path id="p" d="M2 2h20v20H2z"></path>
            <svg id="nested"><circle id="circle" r="2"></circle></svg>
            <foreignObject><div id="html">"text"</div></foreignObject>
        </svg></div>
    });
    std::mem::forget(mount.unwrap());
}
"""


def check(page):
    for selector in ("#p", "#nested", "#circle"):
        assert page.locator(selector).evaluate("e => e.namespaceURI") == "http://www.w3.org/2000/svg"
    assert page.locator("#html").evaluate("e => e.namespaceURI") == "http://www.w3.org/1999/xhtml"

