//! Writes the tags of `lumivy_view::head` to `document.head`.

use wasm_bindgen::prelude::*;

// `TAGS` maps a key to its element. `old` is the value a hand-written tag had
// before; it returns when no view sets the tag any more. Tags from SSR carry
// `data-lumivy-head` and, like created ones, are removed then.
#[wasm_bindgen(inline_js = "
const TAGS = new Map();
const VARIANTS = ['media', 'hreflang', 'sizes', 'type'];
const read = (el, attr) => attr ? el.getAttribute(attr) : el.textContent;
const write = (el, attr, v) => {
    if (read(el, attr) === v) return;
    if (attr) el.setAttribute(attr, v); else el.textContent = v;
};
export function lh_set(key, v) {
    const p = key.split('\\0'), tag = p[0];
    const attr = tag === 'link' ? 'href' : tag === 'meta' ? 'content' : '';
    let t = TAGS.get(key);
    if (v === undefined) {
        if (!t) return;
        TAGS.delete(key);
        if (t.old === null) t.el.remove(); else write(t.el, attr, t.old);
        return;
    }
    if (!t) {
        const want = new Map();
        for (let i = 1; i < p.length; i += 2) want.set(p[i], p[i + 1]);
        const names = [...VARIANTS, ...want.keys()];
        const fits = (e) => names.every((n) => e.getAttribute(n) === (want.get(n) ?? null));
        let el = [...document.head.getElementsByTagName(tag)].find((e) => !attr || fits(e));
        let old = null;
        if (!el) {
            el = document.createElement(tag);
            want.forEach((value, name) => el.setAttribute(name, value));
            if (attr) el.setAttribute(attr, v);
            document.head.append(el);
        } else if (!el.hasAttribute('data-lumivy-head')) {
            old = read(el, attr);
        }
        TAGS.set(key, t = { el, old });
    }
    write(t.el, attr, v);
}
")]
extern "C" {
    fn lh_set(key: &str, value: Option<&str>);
}

pub(super) fn set(key: &str, value: Option<&str>) {
    lh_set(key, value);
}
