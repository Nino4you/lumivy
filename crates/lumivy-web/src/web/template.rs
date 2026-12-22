//! Automatic structural `<template>` compiler and batch instantiator.
//!
//! Compiles any eligible HTML [`Element`] tree once into a cached browser
//! `<template>` + fused DOM-walk bytecode, coalesces consecutive identical
//! instantiations into a single `OP_INSTANTIATE_N` loop, and wires
//! zero-externref reactive bindings.

use super::bridge::{
    self, ArenaRef, BridgeState, BRIDGE, OP_INSTANTIATE_N, WALK_FIRST_CHILD, WALK_FIRST_SET_CLICK,
    WALK_FIRST_SET_TEXT, WALK_FIRST_STORE_TEXT, WALK_NEXT_SIBLING, WALK_PARENT, WALK_PARENT_NEXT,
    WALK_SET_ATTR, WALK_SET_CLICK, WALK_SET_TEXT, WALK_STORE_AND_TEXT, WALK_STORE_ID,
};
use super::delegated;
use lumivy_core::{__FastCell, Effect, Scope, Signal};
use lumivy_view::{is_aria_bool_attr, AttrValue, DynamicText, Element, View};
use std::rc::Rc;

const FX_K: u64 = 0x517c_c1b7_2722_0a95;

#[inline]
fn fx_hash(seed: u64, mut bytes: &[u8]) -> u64 {
    let mut h = seed;
    while bytes.len() >= 4 {
        let w = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as u64;
        h = (h.rotate_left(5) ^ w).wrapping_mul(FX_K);
        bytes = &bytes[4..];
    }
    for &b in bytes {
        h = (h.rotate_left(5) ^ (b as u64)).wrapping_mul(FX_K);
    }
    h
}

static VOID_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

static FORBIDDEN_TAGS: &[&str] = &[
    "svg",
    "math",
    "table",
    "select",
    "textarea",
    "dialog",
    "script",
    "style",
    "iframe",
    "html",
    "head",
    "body",
    "option",
    "optgroup",
    "template",
    "noscript",
    "title",
    "xmp",
    "plaintext",
    "foreignObject",
];

static P_BREAKING_TAGS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "details",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "search",
    "section",
    "table",
    "ul",
];

#[inline]
fn list_contains(list: &[&str], tag: &str) -> bool {
    for &t in list {
        if t == tag {
            return true;
        }
    }
    false
}

#[inline]
fn is_void_tag(tag: &str) -> bool {
    tag.len() >= 2 && tag.len() <= 6 && list_contains(VOID_TAGS, tag)
}

#[inline]
fn is_table_container_tag(tag: &str) -> bool {
    matches!(tag, "tbody" | "thead" | "tfoot" | "tr" | "colgroup")
}

#[inline]
fn is_valid_table_child(parent_tag: &str, child_tag: &str) -> bool {
    match parent_tag {
        "tr" => child_tag == "td" || child_tag == "th",
        "tbody" | "thead" | "tfoot" => child_tag == "tr",
        "colgroup" => child_tag == "col",
        _ => true,
    }
}

/// Fast structural eligibility check before emitting any ops into the batch.
pub(super) fn is_template_eligible(e: &Element, in_svg: bool) -> bool {
    if in_svg {
        return false;
    }
    check_element(e, None, false, false, false)
}

fn check_element(
    e: &Element,
    parent_table_tag: Option<&str>,
    in_p: bool,
    in_a: bool,
    in_button: bool,
) -> bool {
    let tag = e.tag.as_str();
    if let Some(pt) = parent_table_tag {
        if !is_valid_table_child(pt, tag) {
            return false;
        }
    }
    if tag.is_empty()
        || (tag.len() >= 3 && list_contains(FORBIDDEN_TAGS, tag))
        || tag
            .bytes()
            .any(|b| !b.is_ascii_lowercase() && !b.is_ascii_digit() && b != b'-')
    {
        return false;
    }
    if in_p && list_contains(P_BREAKING_TAGS, tag) {
        return false;
    }
    if in_a && tag == "a" {
        return false;
    }
    if in_button && (tag == "button" || tag == "a") {
        return false;
    }
    if is_void_tag(tag) && !e.children.is_empty() {
        return false;
    }
    if !e.dyn_styles.is_empty()
        || e.node_ref.is_some()
        || e.on_mount.is_some()
        || e.on_input.is_some()
        || e.on_submit.is_some()
        || e.on_change.is_some()
        || e.on_keydown.is_some()
        || e.on_blur.is_some()
        || e.on_focus.is_some()
        || !e.events.is_empty()
    {
        return false;
    }

    for (name, val) in &e.attrs {
        if name.is_empty()
            || name
                .bytes()
                .any(|b| b.is_ascii_uppercase() || b <= b' ' || b == b'"' || b == b'=' || b == b'>')
        {
            return false;
        }
        if name == "value" || name == "checked" {
            return false;
        }
        // Keep dynamic/bound attribute bindings on `web-sys` to stay tiny in WASM.
        if !matches!(
            val,
            AttrValue::StaticStr(_)
                | AttrValue::Static(_)
                | AttrValue::StaticBool(_)
                | AttrValue::Omitted
        ) {
            return false;
        }
    }

    let table_container = is_table_container_tag(tag).then_some(tag);
    let next_p = in_p || tag == "p";
    let next_a = in_a || tag == "a";
    let next_btn = in_button || tag == "button";
    check_children(&e.children, table_container, next_p, next_a, next_btn)
}

fn check_children(
    children: &[View],
    table_container: Option<&str>,
    in_p: bool,
    in_a: bool,
    in_button: bool,
) -> bool {
    for c in children {
        match c {
            View::Empty => {}
            View::StaticText(_) | View::Text(_) | View::Dynamic(_) | View::DynamicText(_) => {
                if table_container.is_some() {
                    return false;
                }
            }
            View::Fragment(inner) => {
                if !check_children(inner, table_container, in_p, in_a, in_button) {
                    return false;
                }
            }
            View::Element(el) => {
                if !check_element(el, table_container, in_p, in_a, in_button) {
                    return false;
                }
            }
            View::DynamicView(_)
            | View::Show(_)
            | View::KeyedList(_)
            | View::Portal { .. }
            | View::Template(_)
            | View::AsyncSuspense(_) => {
                return false;
            }
            _ => return false,
        }
    }
    true
}

#[inline]
fn element_needs_id(e: &Element, is_root: bool) -> bool {
    is_root || !e.dyn_classes.is_empty()
}

fn element_needs_walk(e: &Element) -> bool {
    if element_needs_id(e, false) || e.on_click.is_some() {
        return true;
    }
    if e.attrs
        .iter()
        .any(|(_, v)| matches!(v, AttrValue::Static(_)))
    {
        return true;
    }
    children_need_walk(&e.children)
}

fn children_need_walk(children: &[View]) -> bool {
    for c in children {
        match c {
            View::Empty | View::StaticText(_) => {}
            View::Text(_) | View::Dynamic(_) | View::DynamicText(_) => return true,
            View::Fragment(inner) if children_need_walk(inner) => return true,
            View::Element(el) if element_needs_walk(el) => return true,
            _ => {}
        }
    }
    false
}

#[inline]
fn is_click_only_leaf(e: &Element) -> bool {
    e.on_click.is_some()
        && !element_needs_id(e, false)
        && !e
            .attrs
            .iter()
            .any(|(_, v)| matches!(v, AttrValue::Static(_)))
        && !children_need_walk(&e.children)
}

fn push_escaped_html(out: &mut String, s: &str, attr: bool) {
    let bytes = s.as_bytes();
    let mut start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let esc = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' if attr => "&quot;",
            _ => continue,
        };
        if start < i {
            // SAFETY: `start` and `i` are next to ASCII characters.
            out.push_str(unsafe { s.get_unchecked(start..i) });
        }
        out.push_str(esc);
        start = i + 1;
    }
    if start < s.len() {
        // SAFETY: `start` is after an ASCII character.
        out.push_str(unsafe { s.get_unchecked(start..) });
    }
}

enum PendingBinding {
    SignalText(ArenaRef, Signal<String>),
    DynamicText(ArenaRef, DynamicText),
    ClassToggle(ArenaRef, Rc<str>, Rc<dyn Fn() -> bool>),
}

lumivy_core::__local_storage! {
    static SCRATCH_BINDINGS: __FastCell<Vec<PendingBinding>> = const { __FastCell::new(Vec::new()) };
}

struct CompileCtx {
    scope: Scope,
    row_owned_clicks: bool,
    click_head: u32,
    bindings: Vec<PendingBinding>,
}

#[inline]
fn push_walk(walk: &mut Vec<u8>, op: u8) {
    if op == WALK_NEXT_SIBLING && walk.last() == Some(&WALK_PARENT) {
        *walk.last_mut().unwrap() = WALK_PARENT_NEXT;
    } else {
        walk.push(op);
    }
}

fn move_cursor(cur_child: &mut Option<usize>, target: usize, walk: &mut Vec<u8>) {
    match *cur_child {
        None => {
            push_walk(walk, WALK_FIRST_CHILD);
            for _ in 0..target {
                push_walk(walk, WALK_NEXT_SIBLING);
            }
            *cur_child = Some(target);
        }
        Some(c) => {
            for _ in c..target {
                push_walk(walk, WALK_NEXT_SIBLING);
            }
            *cur_child = Some(target);
        }
    }
}

fn emit_static_element_html(e: &Element, html: &mut String) {
    html.push('<');
    html.push_str(&e.tag);
    for (name, val) in &e.attrs {
        match val {
            AttrValue::StaticStr(s) => {
                html.push(' ');
                html.push_str(name);
                html.push_str("=\"");
                push_escaped_html(html, s, true);
                html.push('"');
            }
            AttrValue::StaticBool(on) => {
                if is_aria_bool_attr(name) {
                    html.push(' ');
                    html.push_str(name);
                    html.push_str(if *on { "=\"true\"" } else { "=\"false\"" });
                } else if *on {
                    html.push(' ');
                    html.push_str(name);
                }
            }
            _ => {}
        }
    }
    html.push('>');
    if !is_void_tag(&e.tag) {
        emit_static_children_html(&e.children, html);
        html.push_str("</");
        html.push_str(&e.tag);
        html.push('>');
    }
}

fn emit_static_children_html(children: &[View], html: &mut String) {
    for c in children {
        match c {
            View::Empty => {}
            View::StaticText(s) => {
                if !s.is_empty() {
                    push_escaped_html(html, s, false);
                }
            }
            View::Fragment(inner) => emit_static_children_html(inner, html),
            View::Element(el) => emit_static_element_html(el, html),
            _ => {}
        }
    }
}

fn register_click(ctx: &mut CompileCtx, is_spa_link: bool, handler: &Rc<dyn Fn()>) -> u32 {
    if ctx.row_owned_clicks {
        let (packed, idx) =
            delegated::register_owned(ctx.scope, is_spa_link, Rc::clone(handler), ctx.click_head);
        ctx.click_head = idx;
        packed
    } else {
        delegated::register_scoped_id(ctx.scope, is_spa_link, Rc::clone(handler))
    }
}

fn compile_element(
    e: &Element,
    is_root: bool,
    ctx: &mut CompileCtx,
    b: &mut BridgeState,
) -> Option<ArenaRef> {
    let mut root_ret: Option<ArenaRef> = None;
    let el_ref = if element_needs_id(e, is_root) {
        let r = b.alloc_id_ref();
        b.scratch_walk.push(WALK_STORE_ID);
        b.ops.push(r.id());
        if is_root {
            root_ret = Some(b.clone_id_ref(&r));
        }
        Some(r)
    } else {
        None
    };

    b.scratch_html.push('<');
    b.scratch_html.push_str(&e.tag);

    let mut is_spa_link = false;
    for (name, val) in &e.attrs {
        if name == "data-lumivy-link" {
            is_spa_link = true;
        }
        match val {
            AttrValue::StaticStr(s) => {
                b.scratch_html.push(' ');
                b.scratch_html.push_str(name);
                b.scratch_html.push_str("=\"");
                push_escaped_html(&mut b.scratch_html, s, true);
                b.scratch_html.push('"');
            }
            AttrValue::StaticBool(on) => {
                if is_aria_bool_attr(name) {
                    b.scratch_html.push(' ');
                    b.scratch_html.push_str(name);
                    b.scratch_html
                        .push_str(if *on { "=\"true\"" } else { "=\"false\"" });
                } else if *on {
                    b.scratch_html.push(' ');
                    b.scratch_html.push_str(name);
                }
            }
            AttrValue::Static(s) => {
                b.scratch_walk.push(WALK_SET_ATTR);
                let nl = b.push_str_encoded(name);
                let vl = b.push_str_encoded(s);
                b.ops.push(nl);
                b.ops.push(vl);
            }
            _ => {}
        }
    }
    b.scratch_html.push('>');

    for (cls, cond) in &e.dyn_classes {
        let r = b.clone_id_ref(el_ref.as_ref().expect("element_needs_id"));
        let cls_rc = b.intern_class(cls);
        ctx.bindings
            .push(PendingBinding::ClassToggle(r, cls_rc, cond.clone()));
    }

    if let Some(handler) = &e.on_click {
        let packed = register_click(ctx, is_spa_link, handler);
        b.scratch_walk.push(WALK_SET_CLICK);
        b.ops.push(packed);
    }

    if let Some(r) = el_ref {
        let id = r.id() as usize;
        std::mem::forget(r);
        b.ref_counts[id] -= 1;
    }

    if !is_void_tag(&e.tag) {
        let mut dom_child_idx = 0usize;
        let mut cur_child: Option<usize> = None;
        let mut prev_was_text = false;
        compile_children(
            &e.children,
            ctx,
            b,
            &mut dom_child_idx,
            &mut cur_child,
            &mut prev_was_text,
        );
        if !is_root && cur_child.is_some() {
            b.scratch_walk.push(WALK_PARENT);
        }
        b.scratch_html.push_str("</");
        b.scratch_html.push_str(&e.tag);
        b.scratch_html.push('>');
    }

    root_ret
}

fn compile_children(
    children: &[View],
    ctx: &mut CompileCtx,
    b: &mut BridgeState,
    dom_child_idx: &mut usize,
    cur_child: &mut Option<usize>,
    prev_was_text: &mut bool,
) {
    for c in children {
        match c {
            View::Empty => {}
            View::StaticText(s) => {
                if s.is_empty() {
                    continue;
                }
                if *prev_was_text {
                    b.scratch_html.push_str("<!---->");
                    *dom_child_idx += 1;
                }
                push_escaped_html(&mut b.scratch_html, s, false);
                *dom_child_idx += 1;
                *prev_was_text = true;
            }
            View::Text(s) => {
                if *prev_was_text {
                    b.scratch_html.push_str("<!---->");
                    *dom_child_idx += 1;
                }
                let idx = *dom_child_idx;
                b.scratch_html.push('.');
                *dom_child_idx += 1;
                *prev_was_text = true;
                if idx == 0 && cur_child.is_none() {
                    b.scratch_walk.push(WALK_FIRST_SET_TEXT);
                } else {
                    move_cursor(cur_child, idx, &mut b.scratch_walk);
                    b.scratch_walk.push(WALK_SET_TEXT);
                }
                let len = b.push_str_encoded(s);
                b.ops.push(len);
            }
            View::Dynamic(sig) => {
                if *prev_was_text {
                    b.scratch_html.push_str("<!---->");
                    *dom_child_idx += 1;
                }
                let idx = *dom_child_idx;
                b.scratch_html.push('.');
                *dom_child_idx += 1;
                *prev_was_text = true;
                let text_ref = b.alloc_id_ref();
                if idx == 0 && cur_child.is_none() {
                    b.scratch_walk.push(WALK_FIRST_STORE_TEXT);
                } else {
                    move_cursor(cur_child, idx, &mut b.scratch_walk);
                    b.scratch_walk.push(WALK_STORE_AND_TEXT);
                }
                b.ops.push(text_ref.id());
                sig.with_untracked(|s| {
                    let len = b.push_str_encoded(s);
                    b.ops.push(len);
                });
                ctx.bindings
                    .push(PendingBinding::SignalText(text_ref, *sig));
            }
            View::DynamicText(dt) => {
                if *prev_was_text {
                    b.scratch_html.push_str("<!---->");
                    *dom_child_idx += 1;
                }
                let idx = *dom_child_idx;
                b.scratch_html.push('.');
                *dom_child_idx += 1;
                *prev_was_text = true;
                move_cursor(cur_child, idx, &mut b.scratch_walk);
                let text_ref = b.alloc_id_ref();
                b.scratch_walk.push(WALK_STORE_ID);
                b.ops.push(text_ref.id());
                ctx.bindings
                    .push(PendingBinding::DynamicText(text_ref, dt.clone()));
            }
            View::Fragment(inner) => {
                compile_children(inner, ctx, b, dom_child_idx, cur_child, prev_was_text);
            }
            View::Element(child_el) => {
                *prev_was_text = false;
                let idx = *dom_child_idx;
                *dom_child_idx += 1;
                if idx == 0 && cur_child.is_none() && is_click_only_leaf(child_el) {
                    emit_static_element_html(child_el, &mut b.scratch_html);
                    let is_spa = child_el.attrs.iter().any(|(n, _)| n == "data-lumivy-link");
                    let packed = register_click(
                        ctx,
                        is_spa,
                        child_el.on_click.as_ref().expect("click leaf"),
                    );
                    b.scratch_walk.push(WALK_FIRST_SET_CLICK);
                    b.ops.push(packed);
                } else if element_needs_walk(child_el) {
                    move_cursor(cur_child, idx, &mut b.scratch_walk);
                    compile_element(child_el, false, ctx, b);
                } else {
                    emit_static_element_html(child_el, &mut b.scratch_html);
                }
            }
            _ => {}
        }
    }
}

pub(super) struct FastEl {
    tag: String,
    static_attrs: Vec<(String, &'static str)>,
    dyn_classes: Vec<Rc<str>>,
    has_click: bool,
    is_spa_link: bool,
    needs_id: bool,
    children: Vec<FastChild>,
}

enum FastChild {
    El(FastEl),
    StaticText(&'static str),
    Text,
    DynSignal,
}

fn build_fast_el(e: &Element, is_root: bool, b: &mut BridgeState) -> Option<FastEl> {
    let mut static_attrs = Vec::with_capacity(e.attrs.len());
    let mut is_spa_link = false;
    for (n, v) in &e.attrs {
        if n == "data-lumivy-link" {
            is_spa_link = true;
        }
        match v {
            AttrValue::StaticStr(s) => static_attrs.push((n.clone(), *s)),
            _ => return None,
        }
    }
    let dyn_classes: Vec<Rc<str>> = e
        .dyn_classes
        .iter()
        .map(|(cls, _)| b.intern_class(cls))
        .collect();
    let mut children = Vec::with_capacity(e.children.len());
    let mut prev_text = false;
    for c in &e.children {
        match c {
            View::StaticText(s) => {
                if s.is_empty() || prev_text {
                    return None;
                }
                prev_text = true;
                children.push(FastChild::StaticText(s));
            }
            View::Text(_) => {
                if prev_text {
                    return None;
                }
                prev_text = true;
                children.push(FastChild::Text);
            }
            View::Dynamic(_) => {
                if prev_text {
                    return None;
                }
                prev_text = true;
                children.push(FastChild::DynSignal);
            }
            View::Element(sub) => {
                prev_text = false;
                children.push(FastChild::El(build_fast_el(sub, false, b)?));
            }
            _ => return None,
        }
    }
    Some(FastEl {
        tag: e.tag.clone(),
        static_attrs,
        dyn_classes,
        has_click: e.on_click.is_some(),
        is_spa_link,
        needs_id: element_needs_id(e, is_root),
        children,
    })
}

fn verify_fast_el(plan: &FastEl, e: &Element) -> bool {
    if e.tag.as_str() != &*plan.tag
        || e.attrs.len() != plan.static_attrs.len()
        || e.dyn_classes.len() != plan.dyn_classes.len()
        || e.on_click.is_some() != plan.has_click
        || e.children.len() != plan.children.len()
        || !e.dyn_styles.is_empty()
        || e.node_ref.is_some()
        || e.on_mount.is_some()
        || e.on_input.is_some()
        || e.on_submit.is_some()
        || e.on_change.is_some()
        || e.on_keydown.is_some()
        || e.on_blur.is_some()
        || e.on_focus.is_some()
        || !e.events.is_empty()
    {
        return false;
    }
    for ((n, v), (pn, pv)) in e.attrs.iter().zip(plan.static_attrs.iter()) {
        match v {
            AttrValue::StaticStr(s) if n.as_str() == &**pn && (*s == *pv) => {}
            _ => return false,
        }
    }
    for ((cls, _), pcls) in e.dyn_classes.iter().zip(plan.dyn_classes.iter()) {
        if cls.as_str() != &**pcls {
            return false;
        }
    }
    for (c, pc) in e.children.iter().zip(plan.children.iter()) {
        match (c, pc) {
            (View::Element(sub), FastChild::El(psub)) => {
                if !verify_fast_el(psub, sub) {
                    return false;
                }
            }
            (View::StaticText(s), FastChild::StaticText(ps)) => {
                if *s != *ps {
                    return false;
                }
            }
            (View::Text(_), FastChild::Text) | (View::Dynamic(_), FastChild::DynSignal) => {}
            _ => return false,
        }
    }
    true
}

fn emit_fast_el(
    plan: &FastEl,
    e: &Element,
    is_root: bool,
    ctx: &mut CompileCtx,
    b: &mut BridgeState,
) -> Option<ArenaRef> {
    let mut root_ret = None;
    let el_ref = if plan.needs_id {
        let r = b.alloc_id_ref();
        b.ops.push(r.id());
        if is_root {
            root_ret = Some(b.clone_id_ref(&r));
        }
        Some(r)
    } else {
        None
    };
    for ((_, cond), pcls) in e.dyn_classes.iter().zip(plan.dyn_classes.iter()) {
        let r = b.clone_id_ref(el_ref.as_ref().expect("needs_id"));
        ctx.bindings.push(PendingBinding::ClassToggle(
            r,
            Rc::clone(pcls),
            cond.clone(),
        ));
    }
    if let Some(handler) = &e.on_click {
        let packed = register_click(ctx, plan.is_spa_link, handler);
        b.ops.push(packed);
    }
    if let Some(r) = el_ref {
        let id = r.id() as usize;
        std::mem::forget(r);
        b.ref_counts[id] -= 1;
    }
    for (c, pc) in e.children.iter().zip(plan.children.iter()) {
        match (c, pc) {
            (View::Text(s), FastChild::Text) => {
                let len = b.push_str_encoded(s);
                b.ops.push(len);
            }
            (View::Dynamic(sig), FastChild::DynSignal) => {
                let text_ref = b.alloc_id_ref();
                b.ops.push(text_ref.id());
                sig.with_untracked(|s| {
                    let len = b.push_str_encoded(s);
                    b.ops.push(len);
                });
                ctx.bindings
                    .push(PendingBinding::SignalText(text_ref, *sig));
            }
            (View::Element(sub), FastChild::El(psub)) => {
                emit_fast_el(psub, sub, false, ctx, b);
            }
            _ => {}
        }
    }
    root_ret
}

/// Try to instantiate `e` in the active batch (fast-matching the previous
/// template shape first, else checking eligibility and compiling once).
/// Returns `None` if `e` is not template-eligible (caller falls back to `web-sys`).
pub(super) fn try_instantiate_in_batch(
    e: &Element,
    in_svg: bool,
    scope: Scope,
    row_owned_clicks: bool,
) -> Option<ArenaRef> {
    if in_svg {
        return None;
    }
    let mut bindings = SCRATCH_BINDINGS.with(|v| std::mem::take(&mut *v.borrow_mut()));
    bindings.clear();
    let mut ctx = CompileCtx {
        scope,
        row_owned_clicks,
        click_head: 0,
        bindings,
    };

    // Fast path: match against the last-used template without rebuilding HTML or walking twice.
    let fast_root = BRIDGE.with(|cell| {
        let mut b = cell.borrow_mut();
        let (tpl_id, count_pos, can_coalesce) = match b.last_inst {
            Some((tid, cpos, prev_end)) => (tid, cpos, prev_end == b.ops.len()),
            None => match b.templates.last() {
                Some(t) => (t.tpl_id, 0, false),
                None => return None,
            },
        };
        let tpl = b.templates.get(tpl_id as usize)?;
        let plan = tpl.fast.as_ref()?;
        if !verify_fast_el(plan, e) {
            return None;
        }
        // Temporarily detach `plan` pointer safely via raw ptr? No: borrow split!
        // `b.templates` is never mutated during `emit_fast_el`, so take `fast` out briefly.
        let plan = b.templates[tpl_id as usize].fast.take().unwrap();
        let (cpos, root_ref) = if can_coalesce {
            let r = emit_fast_el(&plan, e, true, &mut ctx, &mut b)
                .expect("root element always allocates an ArenaRef");
            b.ops[count_pos] += 1;
            (count_pos, r)
        } else {
            let op_pos = b.ops.len();
            b.ops.push(OP_INSTANTIATE_N);
            b.ops.push(tpl_id);
            b.ops.push(1);
            let r = emit_fast_el(&plan, e, true, &mut ctx, &mut b)
                .expect("root element always allocates an ArenaRef");
            (op_pos + 2, r)
        };
        b.templates[tpl_id as usize].fast = Some(plan);
        let new_end = b.ops.len();
        b.last_inst = Some((tpl_id, cpos, new_end));
        if row_owned_clicks && ctx.click_head != 0 {
            b.click_heads[root_ref.id() as usize] = ctx.click_head;
        }
        Some(root_ref)
    });

    let root_ref = if let Some(r) = fast_root {
        r
    } else {
        if !is_template_eligible(e, in_svg) {
            SCRATCH_BINDINGS.with(|v| *v.borrow_mut() = ctx.bindings);
            return None;
        }
        BRIDGE.with(|cell| {
            let mut b = cell.borrow_mut();
            b.scratch_html.clear();
            b.scratch_walk.clear();

            let op_pos = b.ops.len();
            b.ops.push(OP_INSTANTIATE_N);
            b.ops.push(0);
            b.ops.push(1);

            let root_ref = compile_element(e, true, &mut ctx, &mut b)
                .expect("root element always allocates an ArenaRef");

            while b.scratch_walk.last() == Some(&WALK_PARENT) {
                b.scratch_walk.pop();
            }

            let mut hash = fx_hash(b.scratch_html.len() as u64, b.scratch_html.as_bytes());
            hash = fx_hash(hash ^ 0x9e37_79b9_7f4a_7c15, &b.scratch_walk);
            let fast = build_fast_el(e, true, &mut b);
            let tpl_id = b.lookup_or_register_template(hash, fast);

            let new_end = b.ops.len();
            if let Some((prev_tpl, count_pos, prev_end)) = b.last_inst {
                if prev_tpl == tpl_id && prev_end == op_pos {
                    b.ops.copy_within(op_pos + 3..new_end, op_pos);
                    b.ops.truncate(new_end - 3);
                    b.ops[count_pos] += 1;
                    b.last_inst = Some((tpl_id, count_pos, new_end - 3));
                } else {
                    b.ops[op_pos + 1] = tpl_id;
                    b.last_inst = Some((tpl_id, op_pos + 2, new_end));
                }
            } else {
                b.ops[op_pos + 1] = tpl_id;
                b.last_inst = Some((tpl_id, op_pos + 2, new_end));
            }

            if row_owned_clicks && ctx.click_head != 0 {
                b.click_heads[root_ref.id() as usize] = ctx.click_head;
            }
            root_ref
        })
    };

    for binding in ctx.bindings.drain(..) {
        match binding {
            PendingBinding::SignalText(node_ref, sig) => {
                let _ = sig.on_change_in(scope, move || {
                    let id = node_ref.id();
                    sig.with_untracked(|s| bridge::queue_or_set_text(id, s));
                });
            }
            PendingBinding::DynamicText(node_ref, dt) => {
                let mut buf = String::new();
                let _ = Effect::new_in(scope, move || {
                    buf.clear();
                    dt.fmt_tracked(&mut buf);
                    bridge::queue_or_set_text(node_ref.id(), &buf);
                });
            }
            PendingBinding::ClassToggle(node_ref, cls, cond) => {
                let mut prev = false;
                let _ = Effect::new_in(scope, move || {
                    let active = cond();
                    if active != prev {
                        prev = active;
                        bridge::queue_or_toggle_class(node_ref.id(), &cls, active);
                    }
                });
            }
        }
    }

    SCRATCH_BINDINGS.with(|v| *v.borrow_mut() = ctx.bindings);
    Some(root_ref)
}
