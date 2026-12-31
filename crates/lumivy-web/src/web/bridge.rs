//! Unified JS-side flat DOM node arena, cached `<template>` cloner, batched
//! binary command buffer, and single-callback event dispatcher.
//! Eliminates per-node `web-sys` FFI crossings and externref churn across the
//! entire browser renderer.

use super::hooks;
use super::template::FastEl;
use lumivy_core::{__Buf, __FastCell};
use std::rc::Rc;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(inline_js = "
const NODES = [null];
const TEMPLATES = [];
const WALKS = [];
const LISTENERS = [null];
const FREE_LISTENERS = [];
const DECODER = new TextDecoder('utf-8');
const SVG = 'http://www.w3.org/2000/svg';
let CUR_EV = null;
let DISPATCH = null;
let ARG = 0;
let clickOn = false;

function resyncSel(e) {
    if (e && e.tagName === 'SELECT') {
        const v = e.getAttribute('value');
        if (v !== null && e.value !== v) e.value = v;
    }
}

function syncVal(e, a, b) {
    if (a === 'value') {
        const t = e.tagName;
        if ((t === 'INPUT' || t === 'TEXTAREA' || t === 'SELECT') && e.value !== b) e.value = b;
    }
}

const pendingDialogs = new Set();
function flushDialogs() {
    if (!pendingDialogs.size) return;
    for (const e of pendingDialogs) {
        if (!e.isConnected) continue;
        pendingDialogs.delete(e);
        if (!e.open) e.showModal();
    }
}
function setDialog(e, b) {
    if (!e || e.tagName !== 'DIALOG') return;
    if (b) {
        if (!e.isConnected) { pendingDialogs.add(e); return; }
        pendingDialogs.delete(e);
        if (!e.open) e.showModal();
    } else {
        pendingDialogs.delete(e);
        if (e.open) e.close();
    }
}

function run_ops(ops, strsBytes, frag) {
    const str = strsBytes.length ? DECODER.decode(strsBytes) : '';
    let ip = 0;
    let sOff = 0;
    const opsLen = ops.length;
    function walk_one(root, walk) {
        let cur = root;
        const wl = walk.length;
        for (let wi = 0; wi < wl; wi++) {
            const w = walk[wi];
            switch (w) {
                case 0: cur = cur.firstChild; break;
                case 1: cur = cur.nextSibling; break;
                case 2: cur = cur.parentNode; break;
                case 3: NODES[ops[ip++]] = cur; break;
                case 4: { const l = ops[ip++]; cur.data = str.slice(sOff, sOff += l); break; }
                case 5: { const id = ops[ip++]; const l = ops[ip++]; NODES[id] = cur; cur.data = str.slice(sOff, sOff += l); break; }
                case 6: cur.__lc = ops[ip++]; break;
                case 7: { const nl = ops[ip++]; const vl = ops[ip++]; cur.setAttribute(str.slice(sOff, sOff += nl), str.slice(sOff, sOff += vl)); break; }
                case 8: { const l = ops[ip++]; cur.firstChild.data = str.slice(sOff, sOff += l); break; }
                case 9: { const id = ops[ip++]; const l = ops[ip++]; const t = cur.firstChild; NODES[id] = t; t.data = str.slice(sOff, sOff += l); break; }
                case 10: cur.firstChild.__lc = ops[ip++]; break;
                case 11: cur = cur.parentNode.nextSibling; break;
                case 12:
                case 14: {
                    const n = w === 14 ? cur.firstChild : cur;
                    const tag = ops[ip++];
                    if (tag === 0) { const l = ops[ip++]; n.data = str.slice(sOff, sOff += l); }
                    else if (tag === 1) { const id = ops[ip++]; const l = ops[ip++]; NODES[id] = n; n.data = str.slice(sOff, sOff += l); }
                    else if (tag === 2) { n.data = ''; }
                    else { NODES[ops[ip++]] = n; }
                    break;
                }
                case 13: wi += 2; cur = cur.nextSibling.nextSibling; break;
            }
        }
    }
    while (ip < opsLen) {
        const op = ops[ip++];
        if (op === 1) {
            const tplId = ops[ip++];
            let count = ops[ip++];
            const tpl = TEMPLATES[tplId];
            const walk = WALKS[tplId];
            while (count-- > 0) {
                const root = tpl.cloneNode(true);
                walk_one(root, walk);
                if (frag) frag.appendChild(root);
            }
        } else if (op === 2) {
            const id = ops[ip++];
            const cl = ops[ip++];
            const on = ops[ip++];
            NODES[id].classList.toggle(str.slice(sOff, sOff += cl), on !== 0);
        } else if (op === 3) {
            const id = ops[ip++];
            const l = ops[ip++];
            NODES[id].data = str.slice(sOff, sOff += l);
        } else if (op === 6) {
            const id = ops[ip++];
            if (frag) frag.appendChild(NODES[id]);
        } else if (op === 7) {
            const tplId = ops[ip++];
            const rc = ops[ip++];
            const root = TEMPLATES[tplId].cloneNode(true);
            const ch = root.childNodes;
            for (let k = 0; k < rc; k++) NODES[ops[ip++]] = ch[k];
            walk_one(root, WALKS[tplId]);
            if (frag) frag.appendChild(root);
        }
    }
}

export function lumivy_init(cb) {
    DISPATCH = cb;
}

export function lumivy_reg_tpl(html, walkOps, svg) {
    const t = document.createElement('template');
    if (svg) {
        t.innerHTML = '<svg>' + html + '</svg>';
        const host = t.content.firstChild;
        const frag = document.createDocumentFragment();
        if (host) {
            while (host.firstChild) frag.appendChild(host.firstChild);
        }
        t.content.textContent = '';
        t.content.appendChild(frag);
    } else {
        t.innerHTML = html;
    }
    const id = TEMPLATES.length;
    TEMPLATES.push(t.content.childNodes.length === 1 ? t.content.firstChild : t.content);
    WALKS.push(walkOps.slice());
    return id;
}

export function lumivy_flush(ops, strsBytes, anchorId, refId) {
    const anchor = anchorId ? NODES[anchorId] : null;
    const frag = anchor ? document.createDocumentFragment() : null;
    if (ops.length) run_ops(ops, strsBytes, frag);
    if (anchor && frag) {
        if (refId === 0xFFFFFFFF) anchor.appendChild(frag);
        else if (anchor.parentNode) anchor.parentNode.insertBefore(frag, (refId ? NODES[refId] : null) || anchor);
        flushDialogs();
    }
}

export function lumivy_slice_op(op, ids) {
    const n = ids.length;
    if (op === 0) {
        for (let i = 0; i < n; i++) {
            if (pendingDialogs.size) pendingDialogs.delete(NODES[ids[i]]);
            NODES[ids[i]] = null;
        }
    } else {
        for (let i = 0; i < n; i++) {
            const node = NODES[ids[i]];
            if (node && node.parentNode) node.parentNode.removeChild(node);
        }
    }
}

export function lumivy_op(op, a, b, c) {
    switch (op) {
        case 0: return (NODES[a] && NODES[a].parentNode) ? 1 : 0;
        case 1: return (NODES[a] && NODES[a].nextSibling === NODES[b]) ? 1 : 0;
        case 2: {
            const anc = NODES[a], first = NODES[b], p = anc && anc.parentNode;
            if (!p) return 1;
            if (p.firstChild === first && anc.nextSibling === null) {
                p.textContent = '';
                p.appendChild(anc);
                flushDialogs();
                return 1;
            }
            return 0;
        }
        case 3: { const n = NODES[a]; if (n && n.parentNode) n.parentNode.removeChild(n); return 0; }
        case 4: { const p = NODES[a], ch = NODES[b]; if (p && ch) { p.appendChild(ch); flushDialogs(); } return 0; }
        case 5: {
            const anc = NODES[a], p = anc && anc.parentNode, n = NODES[b];
            if (p && n) { p.insertBefore(n, (c ? NODES[c] : null) || anc); flushDialogs(); }
            return 0;
        }
        case 6: {
            const p = NODES[a], n = NODES[b];
            if (p && n) { p.insertBefore(n, c ? NODES[c] : null); flushDialogs(); }
            return 0;
        }
        case 7: { const e = NODES[a]; return (e && e.namespaceURI === SVG && e.tagName.toLowerCase() !== 'foreignobject') ? 1 : 0; }
        case 8: { const x = NODES[b] && NODES[b].firstChild; if (!x) return 0; NODES[a] = x; return 1; }
        case 9: { const x = NODES[b] && NODES[b].nextSibling; if (!x) return 0; NODES[a] = x; return 1; }
        case 10: return (NODES[a] && NODES[a].nodeType === 3) ? 1 : 0;
        case 11: {
            const t = NODES[a];
            if (!t || t.nodeType !== 3) return 0;
            const rest = b < t.data.length ? t.splitText(b) : t.nextSibling;
            if (!rest) return 0;
            NODES[c] = rest;
            return 1;
        }
        case 12: { resyncSel(NODES[a]); return 0; }
        case 13: { const n = NODES[a]; if (n) resyncSel(n.parentElement); return 0; }
        case 14: {
            setDialog(NODES[a], b);
            return 0;
        }
        case 15: { const e = NODES[a]; if (e && typeof e.focus === 'function') { e.focus(); return 1; } return 0; }
        case 16: { const n = NODES[a]; if (n) n.__lc = b; return 0; }
        case 17: {
            if (!clickOn) {
                clickOn = true;
                document.addEventListener('click', (ev) => {
                    const ids = [];
                    for (let cur = ev.target; cur; cur = cur.parentNode) {
                        if (cur.__lc > 0) ids.push(cur.__lc);
                    }
                    if (!ids.length || !DISPATCH) return;
                    const prev = CUR_EV;
                    CUR_EV = ev;
                    try {
                        for (let i = 0; i < ids.length; i++) {
                            DISPATCH(0, ids[i]);
                            if (ev.cancelBubble) break;
                        }
                    } finally {
                        CUR_EV = prev;
                    }
                });
            }
            return 0;
        }
        case 18: { ARG = a; return 0; }
        case 19: {
            const rec = LISTENERS[a];
            if (rec) {
                rec[0].removeEventListener(rec[1], rec[2]);
                LISTENERS[a] = null;
                FREE_LISTENERS.push(a);
            }
            return 0;
        }
        case 20: { if (CUR_EV) CUR_EV.preventDefault(); return 0; }
        case 21: { if (CUR_EV) CUR_EV.stopPropagation(); return 0; }
        case 22: {
            const t = CUR_EV && CUR_EV.target;
            if (!t || t.tagName !== 'INPUT') return -1;
            return (t.type === 'checkbox' || t.type === 'radio') ? (t.checked ? 1 : 0) : -1;
        }
        case 23: {
            const e = CUR_EV;
            if (!(e instanceof KeyboardEvent || e instanceof MouseEvent)) return 0;
            return a === 0 ? +!!e.ctrlKey : a === 1 ? +!!e.shiftKey : a === 2 ? +!!e.altKey : +!!e.metaKey;
        }
        case 24: return (CUR_EV instanceof MouseEvent) ? CUR_EV.button : 0;
        case 26: {
            // Clicks that ask for a new tab, window or download stay with the browser.
            const e = CUR_EV, l = e && e.target.closest && e.target.closest('a');
            if (!e) return 1;
            const t = l && l.getAttribute('target');
            if (e.ctrlKey || e.metaKey || e.shiftKey || e.altKey || e.button > 0
                || (t && t !== '_self') || (l && l.hasAttribute('download'))) return 0;
            e.preventDefault();
            return 1;
        }
        case 25: return (NODES[a] && NODES[a] === NODES[b]) ? 1 : 0;
        default: return 0;
    }
}

export function lumivy_f64_op(op) {
    if (!(CUR_EV instanceof MouseEvent)) return 0;
    return op === 0 ? CUR_EV.clientX : CUR_EV.clientY;
}

export function lumivy_str_op(op, id, a, b) {
    if (op === 0) { const n = NODES[id]; if (n) n.data = a; return 0; }
    if (op === 1) { const e = NODES[id]; if (e) { e.setAttribute(a, b); syncVal(e, a, b); } return 1; }
    if (op === 2) {
        const e = NODES[id];
        if (!e) return 0;
        const ch = e.getAttribute(a) !== b;
        if (ch) e.setAttribute(a, b);
        syncVal(e, a, b);
        return ch ? 1 : 0;
    }
    if (op === 3 || op === 4) {
        const e = NODES[id];
        if (!e) return 0;
        const on = b.length > 0, guard = op === 4;
        if (a.length > 5 && a.slice(0, 5).toLowerCase() === 'aria-') {
            const v = on ? 'true' : 'false';
            if (!(guard && e.getAttribute(a) === v)) e.setAttribute(a, v);
            return 0;
        }
        if (on) { if (!(guard && e.getAttribute(a) === '')) e.setAttribute(a, ''); }
        else { if (!(guard && !e.hasAttribute(a))) e.removeAttribute(a); }
        if (a === 'checked' && e.tagName === 'INPUT' && e.checked !== on) e.checked = on;
        return 0;
    }
    if (op === 5) { const e = NODES[id]; if (e) e.classList.toggle(a, b.length > 0); return 0; }
    if (op === 6) { const s = NODES[id] && NODES[id].style; if (s) { if (b) s.setProperty(a, b); else s.removeProperty(a); } return 0; }
    if (op === 7) { NODES[id] = document.createTextNode(a); return 0; }
    if (op === 8) { NODES[id] = document.createElement(a); return 0; }
    if (op === 9) { NODES[id] = document.createElementNS(SVG, a); return 0; }
    if (op === 10) { const e = document.getElementById(a); if (!e) return 0; NODES[id] = e; return 1; }
    if (op === 11) {
        let e = null;
        try { e = document.querySelector(a); } catch (_) {}
        if (!e) e = document.body;
        if (!e) return 0;
        NODES[id] = e;
        return 1;
    }
    if (op === 12) { const n = NODES[id]; if (n && n.data !== a) n.data = a; return 0; }
    if (op === 13) { const e = NODES[id]; return (e && e.hasAttribute(a)) ? 1 : 0; }
    if (op === 14) { const e = NODES[id]; return (e && e.nodeType === 1 && e.tagName.toLowerCase() === a.toLowerCase()) ? 1 : 0; }
    if (op === 15) {
        const t = NODES[id];
        if (!t || t.nodeType !== 3) return 0;
        const d = t.data;
        if (d.length > a.length && d.startsWith(a)) { t.splitText(a.length); return 1; }
        return 0;
    }
    if (op === 16) {
        const e = NODES[id];
        if (!e) return 0;
        const hid = ARG;
        const fn = (ev) => {
            if (!DISPATCH) return;
            const prev = CUR_EV;
            CUR_EV = ev;
            try { DISPATCH(1, hid); } finally { CUR_EV = prev; }
        };
        e.addEventListener(a, fn);
        const lid = FREE_LISTENERS.pop() || LISTENERS.length;
        LISTENERS[lid] = [e, a, fn];
        return lid;
    }
    if (op === 17) {
        if (CUR_EV instanceof DragEvent && CUR_EV.dataTransfer) CUR_EV.dataTransfer.setData(a, b);
        return 0;
    }
    if (op === 18) {
        const e = NODES[id];
        if (!e || !e.hasAttribute(a)) return 0;
        e.removeAttribute(a);
        return 1;
    }
    return 0;
}

export function lumivy_str_get(op, id, arg) {
    if (op === 0) { const t = NODES[id]; return (t && t.nodeType === 3) ? t.data : undefined; }
    if (op === 1) { const e = document.getElementById(arg); return e ? e.textContent : undefined; }
    if (op === 2) { return CUR_EV ? CUR_EV.type : ''; }
    if (op === 3) { return (CUR_EV instanceof KeyboardEvent) ? CUR_EV.key : undefined; }
    if (op === 4) { return (CUR_EV instanceof KeyboardEvent) ? CUR_EV.code : undefined; }
    if (op === 5) {
        const t = CUR_EV && CUR_EV.target;
        if (!t) return undefined;
        const tag = t.tagName;
        return (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT') ? t.value : undefined;
    }
    if (op === 6) {
        return (CUR_EV instanceof DragEvent && CUR_EV.dataTransfer) ? CUR_EV.dataTransfer.getData(arg) : undefined;
    }
    if (op === 7) { const n = NODES[id]; return (n && n.nodeType === 8) ? n.data : undefined; }
    return undefined;
}

export function lumivy_intern(id, node) {
    NODES[id] = node;
}

export function lumivy_get_node(id) {
    return NODES[id];
}

export function lumivy_ev_raw() {
    return CUR_EV || undefined;
}
")]
extern "C" {
    fn lumivy_init(cb: &JsValue);
    fn lumivy_reg_tpl(html: &str, walk_ops: &[u8], svg: bool) -> u32;
    fn lumivy_flush(ops: &[u32], strs: &[u8], anchor_id: u32, ref_id: u32);
    fn lumivy_slice_op(op: u32, ids: &[u32]);
    fn lumivy_op(op: u32, a: u32, b: u32, c: u32) -> i32;
    fn lumivy_f64_op(op: u32) -> f64;
    fn lumivy_str_op(op: u32, id: u32, a: &str, b: &str) -> u32;
    fn lumivy_str_get(op: u32, id: u32, arg: &str) -> Option<String>;
    fn lumivy_intern(id: u32, node: &JsValue);
    #[cfg(feature = "web-sys")]
    fn lumivy_get_node(id: u32) -> JsValue;
    #[cfg(feature = "web-sys")]
    fn lumivy_ev_raw() -> Option<JsValue>;
}

pub(super) const OP_INSTANTIATE_N: u32 = 1;
pub(super) const OP_TOGGLE_CLASS: u32 = 2;
pub(super) const OP_SET_TEXT: u32 = 3;
pub(super) const OP_APPEND_ID: u32 = 6;
pub(super) const OP_INSTANTIATE_MULTI: u32 = 7;

pub(super) const WALK_FIRST_CHILD: u8 = 0;
pub(super) const WALK_NEXT_SIBLING: u8 = 1;
pub(super) const WALK_PARENT: u8 = 2;
pub(super) const WALK_STORE_ID: u8 = 3;
pub(super) const WALK_SET_TEXT: u8 = 4;
pub(super) const WALK_STORE_AND_TEXT: u8 = 5;
pub(super) const WALK_SET_CLICK: u8 = 6;
pub(super) const WALK_SET_ATTR: u8 = 7;
pub(super) const WALK_FIRST_SET_TEXT: u8 = 8;
pub(super) const WALK_FIRST_STORE_TEXT: u8 = 9;
pub(super) const WALK_FIRST_SET_CLICK: u8 = 10;
pub(super) const WALK_PARENT_NEXT: u8 = 11;

pub(super) struct CachedTemplate {
    pub(super) hash: u64,
    pub(super) html: String,
    pub(super) walk: Vec<u8>,
    pub(super) tpl_id: u32,
    pub(super) fast: Option<FastEl>,
}

pub(super) struct BridgeState {
    pub(super) ref_counts: __Buf<u16>,
    pub(super) click_heads: __Buf<u32>,
    free_ids: __Buf<u32>,
    pending_frees: __Buf<u32>,
    batch_depth: u32,
    pub(super) ops: __Buf<u32>,
    pub(super) strs: __Buf<u8>,
    pub(super) last_inst: Option<(u32, usize, usize)>,
    pub(super) templates: Vec<CachedTemplate>,
    pub(super) static_templates: __Buf<(usize, usize, bool, u32)>,
    pub(super) interned_classes: Vec<Rc<str>>,
    pub(super) scratch_html: String,
    pub(super) scratch_walk: Vec<u8>,
}

impl BridgeState {
    const fn new() -> Self {
        Self {
            ref_counts: __Buf::new(),
            click_heads: __Buf::new(),
            free_ids: __Buf::new(),
            pending_frees: __Buf::new(),
            batch_depth: 0,
            ops: __Buf::new(),
            strs: __Buf::new(),
            last_inst: None,
            templates: Vec::new(),
            static_templates: __Buf::new(),
            interned_classes: Vec::new(),
            scratch_html: String::new(),
            scratch_walk: Vec::new(),
        }
    }

    #[inline]
    pub(super) fn push_str_encoded(&mut self, s: &str) -> u32 {
        let bytes = s.as_bytes();
        self.strs.extend_from_slice(bytes);
        if s.is_ascii() {
            return bytes.len() as u32;
        }
        let mut u16_len = 0u32;
        for &b in bytes {
            if (b & 0xC0) != 0x80 {
                u16_len += if b >= 0xF0 { 2 } else { 1 };
            }
        }
        u16_len
    }

    #[inline]
    pub(super) fn alloc_id_ref(&mut self) -> ArenaRef {
        if self.ref_counts.is_empty() {
            self.ref_counts.push(0);
            self.click_heads.push(0);
        }
        let id = if let Some(id) = self.free_ids.pop() {
            // SAFETY: free ids were handed out before, so both tables have them.
            unsafe {
                *self.ref_counts.get_unchecked_mut(id as usize) = 1;
                *self.click_heads.get_unchecked_mut(id as usize) = 0;
            }
            id
        } else {
            let id = self.ref_counts.len() as u32;
            self.ref_counts.push(1);
            self.click_heads.push(0);
            id
        };
        ArenaRef(id)
    }

    #[inline]
    pub(super) fn clone_id_ref(&mut self, r: &ArenaRef) -> ArenaRef {
        // SAFETY: an `ArenaRef` exists only for ids in the table.
        let rc = unsafe { self.ref_counts.get_unchecked_mut(r.0 as usize) };
        *rc = rc.saturating_add(1);
        ArenaRef(r.0)
    }

    pub(super) fn intern_class(&mut self, cls: &str) -> Rc<str> {
        for existing in &self.interned_classes {
            if &**existing == cls {
                return Rc::clone(existing);
            }
        }
        let rc: Rc<str> = Rc::from(cls);
        self.interned_classes.push(Rc::clone(&rc));
        rc
    }

    pub(super) fn lookup_or_register_static_tpl(
        &mut self,
        html: &'static str,
        walk: &'static [u8],
        svg: bool,
    ) -> u32 {
        let hp = html.as_ptr() as usize;
        let wp = walk.as_ptr() as usize;
        for &(eh, ew, es, id) in self.static_templates.as_slice() {
            if eh == hp && ew == wp && es == svg {
                return id;
            }
        }
        let id = lumivy_reg_tpl(html, walk, svg);
        self.static_templates.push((hp, wp, svg, id));
        id
    }

    pub(super) fn lookup_or_register_template(&mut self, hash: u64, fast: Option<FastEl>) -> u32 {
        for c in &self.templates {
            if c.hash == hash && c.html == self.scratch_html && c.walk == self.scratch_walk {
                return c.tpl_id;
            }
        }
        let tpl_id = lumivy_reg_tpl(&self.scratch_html, &self.scratch_walk, false);
        self.templates.push(CachedTemplate {
            hash,
            html: self.scratch_html.clone(),
            walk: self.scratch_walk.clone(),
            tpl_id,
            fast,
        });
        tpl_id
    }

    pub(super) fn set_click_head(&mut self, id: u32, head: u32) {
        if let Some(slot) = self.click_heads.get_mut(id as usize) {
            *slot = head;
        }
    }

    fn flush_pending_frees_inner(&mut self) {
        if self.pending_frees.is_empty() {
            return;
        }
        lumivy_slice_op(0, &self.pending_frees);
        self.free_ids.extend_from_slice(&self.pending_frees);
        self.pending_frees.clear();
    }
}

lumivy_core::__local_storage! {
    pub(super) static BRIDGE: __FastCell<BridgeState> = const { __FastCell::new(BridgeState::new()) };
}

/// 4-byte refcounted handle to a JS DOM node in `NODES`.
/// Zero heap allocations on creation/clone; frees JS slot in batches on drop.
#[repr(transparent)]
pub(crate) struct ArenaRef(u32);

impl ArenaRef {
    #[inline]
    pub(crate) fn id(&self) -> u32 {
        self.0
    }
}

impl Clone for ArenaRef {
    #[inline]
    fn clone(&self) -> Self {
        BRIDGE.with(|b| b.borrow_mut().clone_id_ref(self))
    }
}

impl PartialEq for ArenaRef {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Drop for ArenaRef {
    fn drop(&mut self) {
        let click_head = BRIDGE.with(|b| {
            let mut b = b.borrow_mut();
            let idx = self.0 as usize;
            // SAFETY: an `ArenaRef` exists only for ids in the table.
            let rc = unsafe { b.ref_counts.get_unchecked_mut(idx) };
            if *rc > 1 {
                *rc -= 1;
                return 0;
            }
            *rc = 0;
            // SAFETY: `click_heads` is as long as `ref_counts`.
            let head = unsafe {
                let h = *b.click_heads.get_unchecked(idx);
                *b.click_heads.get_unchecked_mut(idx) = 0;
                h
            };
            b.pending_frees.push(self.0);
            if b.pending_frees.len() >= 1024 && b.batch_depth == 0 {
                b.flush_pending_frees_inner();
            }
            head
        });
        if click_head != 0 {
            hooks::call_release_owned_chain(click_head);
        }
    }
}

pub(super) fn alloc_id() -> ArenaRef {
    BRIDGE.with(|b| b.borrow_mut().alloc_id_ref())
}

pub(super) fn init_dispatcher(cb: &JsValue) {
    lumivy_init(cb);
}

pub(super) fn begin_batch() {
    BRIDGE.with(|b| {
        let mut b = b.borrow_mut();
        if b.batch_depth == 0 {
            b.flush_pending_frees_inner();
        }
        b.batch_depth += 1;
    });
}

pub(super) fn end_batch_commit(anchor_id: u32, ref_id: u32) {
    BRIDGE.with(|b| {
        let mut b = b.borrow_mut();
        b.batch_depth = b.batch_depth.saturating_sub(1);
        if !b.ops.is_empty() {
            lumivy_flush(&b.ops, &b.strs, anchor_id, ref_id);
            b.ops.clear();
            b.strs.clear();
            b.last_inst = None;
        }
        if b.batch_depth == 0 {
            b.flush_pending_frees_inner();
        }
    });
}

pub(super) fn flush_ops_direct(ops: &[u32], strs: &[u8], anchor_id: u32, ref_id: u32) {
    lumivy_flush(ops, strs, anchor_id, ref_id);
}

pub(super) fn flush_pending_frees() {
    BRIDGE.with(|b| {
        let mut b = b.borrow_mut();
        if b.batch_depth == 0 {
            b.flush_pending_frees_inner();
        }
    });
}

pub(super) fn queue_or_set_text(id: u32, text: &str) {
    let queued = BRIDGE.with(|b| {
        let mut b = b.borrow_mut();
        if b.batch_depth > 0 {
            let len = b.push_str_encoded(text);
            b.ops.push(OP_SET_TEXT);
            b.ops.push(id);
            b.ops.push(len);
            b.last_inst = None;
            true
        } else {
            false
        }
    });
    if !queued {
        lumivy_str_op(0, id, text, "");
    }
}

pub(super) fn queue_or_toggle_class(id: u32, cls: &str, active: bool) {
    let queued = BRIDGE.with(|b| {
        let mut b = b.borrow_mut();
        if b.batch_depth > 0 {
            let len = b.push_str_encoded(cls);
            b.ops.push(OP_TOGGLE_CLASS);
            b.ops.push(id);
            b.ops.push(len);
            b.ops.push(u32::from(active));
            b.last_inst = None;
            true
        } else {
            false
        }
    });
    if !queued {
        lumivy_str_op(5, id, cls, if active { "1" } else { "" });
    }
}

pub(super) fn queue_append_id(id: u32) {
    BRIDGE.with(|b| {
        let mut b = b.borrow_mut();
        b.ops.push(OP_APPEND_ID);
        b.ops.push(id);
        b.last_inst = None;
    });
}

// --- Direct arena DOM operations ---

pub(super) fn by_id(id_str: &str) -> Option<ArenaRef> {
    let r = alloc_id();
    if lumivy_str_op(10, r.id(), id_str, "") != 0 {
        Some(r)
    } else {
        None
    }
}

pub(super) fn query_selector_or_body(selector: &str) -> Option<ArenaRef> {
    let r = alloc_id();
    if lumivy_str_op(11, r.id(), selector, "") != 0 {
        Some(r)
    } else {
        None
    }
}

pub(super) fn intern_node(node: &JsValue) -> ArenaRef {
    let r = alloc_id();
    lumivy_intern(r.id(), node);
    r
}

#[cfg(feature = "web-sys")]
pub(crate) fn get_node(id: u32) -> JsValue {
    lumivy_get_node(id)
}

pub(super) fn create_text(text: &str) -> ArenaRef {
    let r = alloc_id();
    lumivy_str_op(7, r.id(), text, "");
    r
}

pub(super) fn create_el(tag: &str, svg: bool) -> ArenaRef {
    let r = alloc_id();
    lumivy_str_op(if svg { 9 } else { 8 }, r.id(), tag, "");
    r
}

#[inline]
pub(super) fn set_text_checked(id: u32, text: &str) {
    lumivy_str_op(12, id, text, "");
}

#[inline]
pub(super) fn set_attr(id: u32, name: &str, val: &str, guard_first: bool) -> bool {
    lumivy_str_op(if guard_first { 2 } else { 1 }, id, name, val) != 0
}

#[inline]
pub(super) fn remove_attr(id: u32, name: &str) -> bool {
    lumivy_str_op(18, id, name, "") != 0
}

#[inline]
pub(super) fn set_bool_attr(id: u32, name: &str, on: bool, guard_first: bool) {
    lumivy_str_op(
        if guard_first { 4 } else { 3 },
        id,
        name,
        if on { "1" } else { "" },
    );
}

#[inline]
pub(super) fn toggle_class(id: u32, cls: &str, active: bool) {
    lumivy_str_op(5, id, cls, if active { "1" } else { "" });
}

#[inline]
pub(super) fn set_style(id: u32, prop: &str, val: &str) {
    lumivy_str_op(6, id, prop, val);
}

#[inline]
pub(super) fn has_attr(id: u32, name: &str) -> bool {
    lumivy_str_op(13, id, name, "") != 0
}

#[inline]
pub(super) fn is_tag(id: u32, tag: &str) -> bool {
    lumivy_str_op(14, id, tag, "") != 0
}

#[inline]
pub(super) fn split_text_if_prefix(id: u32, prefix: &str) -> bool {
    lumivy_str_op(15, id, prefix, "") != 0
}

#[inline]
pub(super) fn listen(node_id: u32, event: &str, handler_id: u32) -> u32 {
    lumivy_op(18, handler_id, 0, 0);
    lumivy_str_op(16, node_id, event, "")
}

#[inline]
pub(super) fn unlisten(listener_id: u32) {
    lumivy_op(19, listener_id, 0, 0);
}

#[inline]
pub(super) fn has_parent(id: u32) -> bool {
    lumivy_op(0, id, 0, 0) != 0
}

#[inline]
pub(super) fn next_sib_eq(a: u32, b: u32) -> bool {
    lumivy_op(1, a, b, 0) != 0
}

#[inline]
pub(super) fn clear_parent_fast(anchor_id: u32, first_id: u32) -> bool {
    lumivy_op(2, anchor_id, first_id, 0) != 0
}

#[inline]
pub(super) fn remove_id(id: u32) {
    lumivy_op(3, id, 0, 0);
}

#[inline]
pub(super) fn append_id(parent_id: u32, child_id: u32) {
    lumivy_op(4, parent_id, child_id, 0);
}

#[inline]
pub(super) fn insert_before_anchor(anchor_id: u32, node_id: u32, ref_id: u32) {
    lumivy_op(5, anchor_id, node_id, ref_id);
}

#[inline]
pub(super) fn insert_before_in_parent(parent_id: u32, node_id: u32, ref_id: u32) {
    lumivy_op(6, parent_id, node_id, ref_id);
}

#[inline]
pub(super) fn is_svg_parent(id: u32) -> bool {
    lumivy_op(7, id, 0, 0) != 0
}

pub(super) fn first_child(parent_id: u32) -> Option<ArenaRef> {
    let r = alloc_id();
    if lumivy_op(8, r.id(), parent_id, 0) != 0 {
        Some(r)
    } else {
        None
    }
}

pub(super) fn next_sibling(node_id: u32) -> Option<ArenaRef> {
    let r = alloc_id();
    if lumivy_op(9, r.id(), node_id, 0) != 0 {
        Some(r)
    } else {
        None
    }
}

#[inline]
pub(super) fn is_text_node(id: u32) -> bool {
    lumivy_op(10, id, 0, 0) != 0
}

pub(super) fn same_node(a: u32, b: u32) -> bool {
    lumivy_op(25, a, b, 0) != 0
}

pub(super) fn comment_data(id: u32) -> Option<String> {
    lumivy_str_get(7, id, "")
}

pub(super) fn split_text_at(node_id: u32, utf16_offset: u32) -> Option<ArenaRef> {
    let r = alloc_id();
    if lumivy_op(11, node_id, utf16_offset, r.id()) != 0 {
        Some(r)
    } else {
        None
    }
}

#[inline]
pub(super) fn resync_select(id: u32) {
    lumivy_op(12, id, 0, 0);
}

#[inline]
pub(super) fn resync_parent_select(anchor_id: u32) {
    lumivy_op(13, anchor_id, 0, 0);
}

#[inline]
pub(super) fn set_dialog_open(id: u32, open: bool) {
    lumivy_op(14, id, u32::from(open), 0);
}

#[inline]
pub(crate) fn focus_id(id: u32) -> bool {
    lumivy_op(15, id, 0, 0) != 0
}

#[inline]
pub(super) fn set_click_id(id: u32, packed: u32) {
    lumivy_op(16, id, packed, 0);
}

#[inline]
pub(super) fn ensure_click_listener() {
    lumivy_op(17, 0, 0, 0);
}

#[inline]
pub(super) fn remove_ids(ids: &[u32]) {
    if !ids.is_empty() {
        lumivy_slice_op(1, ids);
    }
}

#[inline]
pub(super) fn text_data(id: u32) -> Option<String> {
    lumivy_str_get(0, id, "")
}

#[inline]
pub(crate) fn read_ssr_script(id: &str) -> Option<String> {
    lumivy_str_get(1, 0, id)
}

// --- Active DOM event accessors ---

/// Take over a click on a router link. `false`: leave it to the browser.
#[inline]
pub(super) fn ev_take_link() -> bool {
    lumivy_op(26, 0, 0, 0) != 0
}

#[inline]
pub(super) fn ev_prevent_default() {
    lumivy_op(20, 0, 0, 0);
}

#[inline]
pub(super) fn ev_stop_propagation() {
    lumivy_op(21, 0, 0, 0);
}

#[inline]
pub(super) fn ev_target_checked() -> Option<bool> {
    match lumivy_op(22, 0, 0, 0) {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

#[inline]
pub(super) fn ev_modifier(idx: u32) -> bool {
    lumivy_op(23, idx, 0, 0) != 0
}

#[inline]
pub(super) fn ev_button() -> i16 {
    lumivy_op(24, 0, 0, 0) as i16
}

#[inline]
pub(super) fn ev_client_x() -> f64 {
    lumivy_f64_op(0)
}

#[inline]
pub(super) fn ev_client_y() -> f64 {
    lumivy_f64_op(1)
}

#[inline]
pub(super) fn ev_type() -> String {
    lumivy_str_get(2, 0, "").unwrap_or_default()
}

#[inline]
pub(super) fn ev_key() -> Option<String> {
    lumivy_str_get(3, 0, "")
}

#[inline]
pub(super) fn ev_code() -> Option<String> {
    lumivy_str_get(4, 0, "")
}

#[inline]
pub(super) fn ev_target_value() -> Option<String> {
    lumivy_str_get(5, 0, "")
}

#[inline]
pub(super) fn ev_data(format: &str) -> Option<String> {
    lumivy_str_get(6, 0, format)
}

#[inline]
pub(super) fn ev_set_data(format: &str, data: &str) {
    lumivy_str_op(17, 0, format, data);
}

#[cfg(feature = "web-sys")]
#[inline]
pub(super) fn ev_raw() -> Option<JsValue> {
    lumivy_ev_raw()
}
