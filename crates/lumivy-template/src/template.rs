//! Compile-time static HTML template & walk-bytecode emitter for `wasm32`.
//!
//! Compiles eligible `view!` element subtrees into a single static HTML string
//! plus a compact walk bytecode array and a flat list of dynamic holes
//! (`TemplateHole::Slot`, `Click`, `ClassToggle`).

use crate::ast::{AttrKind, ElementNode, Node};
use crate::codegen::{
    emit_autoref_wrap, emit_mut_ref_ident, emit_node, emit_view_convert_call, push_std_path,
};
use crate::cursor::literal_string_exact;
use crate::tok::{Delimiter, Group, Ident, Literal, Punct, Spacing, Span, TokenStream, TokenTree};
use std::cell::{Cell, RefCell};

/// Kind of one dynamic hole of a compiled template, in walk order. Together
/// with the root count this is what generated code relies on, so an edit
/// that changes it needs a real rebuild.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HoleKind {
    /// Child expression slot.
    Slot,
    /// Delegated click handler; `true` for SPA links.
    Click(bool),
    /// `class:name={cond}` toggle.
    Class(String),
}

/// One template compiled by a `view!` invocation, as `lumivy dev` needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompiledTemplate {
    /// Position among the invocation's templates (the key's last part).
    pub index: u32,
    pub html: String,
    pub walk: Vec<u8>,
    pub first_tag: String,
    pub root_count: u8,
    pub holes: Vec<HoleKind>,
}

thread_local! {
    /// Templates emitted by the running expansion, in emission order.
    static EMITTED: RefCell<Vec<CompiledTemplate>> = const { RefCell::new(Vec::new()) };
    /// Skeleton mode: leave template contents and native branches out of the
    /// output, so two bodies that differ only in template markup expand alike.
    static SKELETON: Cell<bool> = const { Cell::new(false) };
    /// Inside a `not(wasm32)` branch: templates there never run, so they get
    /// no key and do not count.
    static NATIVE_DEPTH: Cell<u32> = const { Cell::new(0) };
}

/// Runs `f` for code that only `not(wasm32)` builds compile.
pub(crate) fn in_native<T>(f: impl FnOnce() -> T) -> T {
    NATIVE_DEPTH.with(|d| d.set(d.get() + 1));
    let out = f();
    NATIVE_DEPTH.with(|d| d.set(d.get() - 1));
    out
}

fn in_native_branch() -> bool {
    NATIVE_DEPTH.with(|d| d.get() > 0)
}

pub(crate) fn set_skeleton(on: bool) {
    SKELETON.with(|s| s.set(on));
}

pub(crate) fn skeleton() -> bool {
    SKELETON.with(|s| s.get())
}

/// Starts a new expansion: template indexes count from 0 again.
pub(crate) fn reset_emitted() {
    EMITTED.with(|e| e.borrow_mut().clear());
}

/// Takes the templates emitted since [`reset_emitted`].
pub(crate) fn take_emitted() -> Vec<CompiledTemplate> {
    EMITTED.with(|e| std::mem::take(&mut *e.borrow_mut()))
}

/// Number of templates emitted since [`reset_emitted`].
pub(crate) fn emitted_count() -> usize {
    EMITTED.with(|e| e.borrow().len())
}

fn record_emitted(first_tag: &str, root_count: u8, compiled: &CompileOut) -> Option<u32> {
    if in_native_branch() {
        return None;
    }
    Some(EMITTED.with(|e| {
        let mut e = e.borrow_mut();
        let index = e.len() as u32;
        e.push(CompiledTemplate {
            index,
            html: compiled.html.clone(),
            walk: compiled.walk.clone(),
            first_tag: first_tag.to_owned(),
            root_count,
            holes: compiled
                .holes
                .iter()
                .map(|h| match h {
                    CompiledHole::Slot(_) => HoleKind::Slot,
                    CompiledHole::Click(spa, _) => HoleKind::Click(*spa),
                    CompiledHole::ClassToggle(cls, _) => HoleKind::Class(cls.clone()),
                })
                .collect(),
        });
        index
    }))
}

/// `name!()` with call-site span.
fn emit_builtin_macro(name: &str) -> TokenStream {
    let s = Span::call_site();
    vec![
        TokenTree::Ident(Ident::new(name, s)),
        TokenTree::Punct(Punct::new('!', Spacing::Alone)),
        TokenTree::Group(Group::new(Delimiter::Parenthesis, TokenStream::new())),
    ]
    .into_iter()
    .collect()
}

/// `#[cfg(debug_assertions)] { hot } #[cfg(not(debug_assertions))] { plain }`
/// as one block expression.
fn emit_debug_cfg_pair(hot: TokenStream, plain: TokenStream) -> TokenStream {
    let s = Span::call_site();
    let cfg = |negated: bool| -> Vec<TokenTree> {
        let flag = TokenTree::Ident(Ident::new("debug_assertions", s));
        let inner: TokenStream = if negated {
            vec![
                TokenTree::Ident(Ident::new("not", s)),
                TokenTree::Group(Group::new(Delimiter::Parenthesis, TokenStream::from(flag))),
            ]
            .into_iter()
            .collect()
        } else {
            TokenStream::from(flag)
        };
        vec![
            TokenTree::Punct(Punct::new('#', Spacing::Alone)),
            TokenTree::Group(Group::new(
                Delimiter::Bracket,
                vec![
                    TokenTree::Ident(Ident::new("cfg", s)),
                    TokenTree::Group(Group::new(Delimiter::Parenthesis, inner)),
                ]
                .into_iter()
                .collect(),
            )),
        ]
    };
    let mut out = cfg(false);
    out.push(TokenTree::Group(Group::new(Delimiter::Brace, hot)));
    out.extend(cfg(true));
    out.push(TokenTree::Group(Group::new(Delimiter::Brace, plain)));
    TokenStream::from(TokenTree::Group(Group::new(
        Delimiter::Brace,
        out.into_iter().collect(),
    )))
}

/// The final `tpl_view(..)` call: in debug builds `tpl_view_hot(file!(),
/// line!(), column!(), index, ..)` so `lumivy dev` can swap HTML and walk.
fn emit_tpl_view_call(
    krate: &[TokenTree],
    index: Option<u32>,
    html: &str,
    walk: &[u8],
    first_tag: &str,
    root_count: u8,
    holes: TokenStream,
) -> TokenStream {
    let args = |holes: TokenStream| -> Vec<TokenStream> {
        vec![
            TokenStream::from(TokenTree::Literal(Literal::string(html))),
            emit_byte_slice(walk),
            TokenStream::from(TokenTree::Literal(Literal::string(first_tag))),
            TokenStream::from(TokenTree::Literal(Literal::u8_unsuffixed(root_count))),
            holes,
        ]
    };
    let Some(index) = index else {
        return emit_view_convert_call(krate, "tpl_view", args(holes));
    };
    if skeleton() {
        // Only the index and the holes are code; the rest may change freely.
        return emit_view_convert_call(
            krate,
            "tpl_view_hot",
            vec![
                TokenStream::from(TokenTree::Literal(Literal::from_source(
                    &index.to_string(),
                    Span::call_site(),
                ))),
                holes,
            ],
        );
    }
    let mut hot_args = vec![
        emit_builtin_macro("file"),
        emit_builtin_macro("line"),
        emit_builtin_macro("column"),
        TokenStream::from(TokenTree::Literal(Literal::from_source(
            &index.to_string(),
            Span::call_site(),
        ))),
    ];
    hot_args.extend(args(holes.clone()));
    emit_debug_cfg_pair(
        emit_view_convert_call(krate, "tpl_view_hot", hot_args),
        emit_view_convert_call(krate, "tpl_view", args(holes)),
    )
}

const WALK_FIRST_CHILD: u8 = 0;
const WALK_NEXT_SIBLING: u8 = 1;
const WALK_PARENT: u8 = 2;
const WALK_STORE_ID: u8 = 3;
const WALK_SET_CLICK: u8 = 6;
const WALK_FIRST_SET_CLICK: u8 = 10;
const WALK_PARENT_NEXT: u8 = 11;
const WALK_SLOT: u8 = 12;
const WALK_SKIP_SEP: u8 = 13;
const WALK_FIRST_SLOT: u8 = 14;

const VOID_TAGS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

const FORBIDDEN_TAGS: &[&str] = &[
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

const P_BREAKING_TAGS: &[&str] = &[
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

fn is_void_tag(tag: &str) -> bool {
    VOID_TAGS.contains(&tag)
}

fn is_table_container_tag(tag: &str) -> bool {
    matches!(tag, "tbody" | "thead" | "tfoot" | "tr" | "colgroup")
}

fn is_valid_table_child(parent_tag: &str, child_tag: &str) -> bool {
    match parent_tag {
        "tr" => child_tag == "td" || child_tag == "th",
        "tbody" | "thead" | "tfoot" => child_tag == "tr",
        "colgroup" => child_tag == "col",
        _ => true,
    }
}

fn is_el_shell_eligible(
    el: &ElementNode,
    parent_table_tag: Option<&str>,
    in_p: bool,
    in_a: bool,
    in_button: bool,
) -> bool {
    let tag = el.tag.as_str();
    if let Some(pt) = parent_table_tag {
        if !is_valid_table_child(pt, tag) {
            return false;
        }
    }
    if tag.is_empty()
        || FORBIDDEN_TAGS.contains(&tag)
        || tag
            .bytes()
            .any(|b| !b.is_ascii_lowercase() && !b.is_ascii_digit() && b != b'-')
    {
        return false;
    }
    if in_p && P_BREAKING_TAGS.contains(&tag) {
        return false;
    }
    if in_a && tag == "a" {
        return false;
    }
    if in_button && (tag == "button" || tag == "a") {
        return false;
    }
    if is_void_tag(tag) && !el.children.is_empty() {
        return false;
    }
    if !el.dyn_styles.is_empty()
        || el.node_ref.is_some()
        || el.on_mount.is_some()
        || el.on_input.is_some()
        || el.on_submit.is_some()
        || el.on_change.is_some()
        || el.on_keydown.is_some()
        || el.on_blur.is_some()
        || el.on_focus.is_some()
        || !el.events.is_empty()
        || el.bind_value.is_some()
        || el.bind_checked.is_some()
    {
        return false;
    }
    for lit in &el.class_lits {
        if literal_string_exact(lit).is_none() {
            return false;
        }
    }
    for attr in &el.attrs {
        let name = attr.name.as_str();
        if name.is_empty()
            || name
                .bytes()
                .any(|b| b.is_ascii_uppercase() || b <= b' ' || b == b'"' || b == b'=' || b == b'>')
            || name == "value"
            || name == "checked"
        {
            return false;
        }
        match &attr.value {
            AttrKind::StaticLit(lit) => {
                if literal_string_exact(lit).is_none() {
                    return false;
                }
            }
            AttrKind::StaticEmpty => {}
            _ => return false,
        }
    }
    true
}

/// Flattened child stream of an element after unfolding `Node::Fragment`
/// and coalescing consecutive `Node::TextLit` tokens.
enum FlatChild<'a> {
    StaticText(String),
    StaticEl(&'a ElementNode),
    Slot(&'a Node),
}

fn flatten_children<'a>(
    nodes: &'a [Node],
    table_container: Option<&str>,
    in_p: bool,
    in_a: bool,
    in_button: bool,
    out: &mut Vec<FlatChild<'a>>,
) -> bool {
    for n in nodes {
        match n {
            Node::Fragment(inner) => {
                if !flatten_children(inner, table_container, in_p, in_a, in_button, out) {
                    return false;
                }
            }
            Node::TextLit(lit) => {
                if table_container.is_some() {
                    return false;
                }
                let Some(s) = literal_string_exact(lit) else {
                    return false;
                };
                if s.is_empty() {
                    continue;
                }
                if let Some(FlatChild::StaticText(prev)) = out.last_mut() {
                    prev.push_str(&s);
                } else {
                    out.push(FlatChild::StaticText(s));
                }
            }
            Node::Element(sub) => {
                if is_el_tree_eligible(sub, table_container, in_p, in_a, in_button) {
                    out.push(FlatChild::StaticEl(sub));
                } else {
                    if table_container.is_some() {
                        return false;
                    }
                    out.push(FlatChild::Slot(n));
                }
            }
            Node::Expr(_) | Node::Component { .. } => {
                if table_container.is_some() {
                    return false;
                }
                out.push(FlatChild::Slot(n));
            }
        }
    }
    true
}

/// Whether `el` (and its children) can compile cleanly into a template that is
/// 100% hydration-safe: any `Slot` child must be the last non-empty child of
/// its parent, and any preceding static text fits in a 16-bit UTF-16 length.
fn is_el_tree_eligible(
    el: &ElementNode,
    parent_table_tag: Option<&str>,
    in_p: bool,
    in_a: bool,
    in_button: bool,
) -> bool {
    if !is_el_shell_eligible(el, parent_table_tag, in_p, in_a, in_button) {
        return false;
    }
    let tag = el.tag.as_str();
    let table_container = is_table_container_tag(tag).then_some(tag);
    let next_p = in_p || tag == "p";
    let next_a = in_a || tag == "a";
    let next_btn = in_button || tag == "button";
    let mut flat = Vec::new();
    if !flatten_children(
        &el.children,
        table_container,
        next_p,
        next_a,
        next_btn,
        &mut flat,
    ) {
        return false;
    }
    for (idx, child) in flat.iter().enumerate() {
        if matches!(child, FlatChild::Slot(_)) {
            if idx + 1 != flat.len() {
                return false;
            }
            if let Some(FlatChild::StaticText(prev)) = idx.checked_sub(1).and_then(|p| flat.get(p))
            {
                if prev.encode_utf16().count() > u16::MAX as usize {
                    return false;
                }
            }
        }
    }
    true
}

fn push_escaped_html(out: &mut String, s: &str, attr: bool) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
}

/// The HTML parser drops one newline right after `<pre>`.
fn push_pre_newline(tag: &str, children: &[FlatChild], html: &mut String) {
    if tag == "pre"
        && matches!(children.first(), Some(FlatChild::StaticText(s)) if s.starts_with('\n'))
    {
        html.push('\n');
    }
}

fn flat_el_needs_walk(
    el: &ElementNode,
    _parent_table_tag: Option<&str>,
    in_p: bool,
    in_a: bool,
    in_button: bool,
) -> bool {
    if !el.dyn_classes.is_empty() || el.on_click.is_some() {
        return true;
    }
    let tag = el.tag.as_str();
    let tc = is_table_container_tag(tag).then_some(tag);
    let next_p = in_p || tag == "p";
    let next_a = in_a || tag == "a";
    let next_btn = in_button || tag == "button";
    let mut flat = Vec::new();
    let _ = flatten_children(&el.children, tc, next_p, next_a, next_btn, &mut flat);
    flat.iter().any(|c| match c {
        FlatChild::Slot(_) => true,
        FlatChild::StaticEl(sub) => flat_el_needs_walk(sub, tc, next_p, next_a, next_btn),
        FlatChild::StaticText(_) => false,
    })
}

fn is_click_only_leaf(
    el: &ElementNode,
    _parent_table_tag: Option<&str>,
    in_p: bool,
    in_a: bool,
    in_button: bool,
) -> bool {
    if el.on_click.is_none() || !el.dyn_classes.is_empty() {
        return false;
    }
    let tag = el.tag.as_str();
    let tc = is_table_container_tag(tag).then_some(tag);
    let next_p = in_p || tag == "p";
    let next_a = in_a || tag == "a";
    let next_btn = in_button || tag == "button";
    let mut flat = Vec::new();
    let _ = flatten_children(&el.children, tc, next_p, next_a, next_btn, &mut flat);
    !flat.iter().any(|c| match c {
        FlatChild::Slot(_) => true,
        FlatChild::StaticEl(sub) => flat_el_needs_walk(sub, tc, next_p, next_a, next_btn),
        FlatChild::StaticText(_) => false,
    })
}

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

enum CompiledHole {
    Slot(Box<Node>),
    Click(bool, TokenStream),
    ClassToggle(String, TokenStream),
}

struct CompileOut {
    html: String,
    walk: Vec<u8>,
    holes: Vec<CompiledHole>,
}

fn emit_static_open_tag(el: &ElementNode, html: &mut String) -> bool {
    html.push('<');
    html.push_str(&el.tag);
    if !el.class_lits.is_empty() {
        html.push_str(" class=\"");
        for (i, lit) in el.class_lits.iter().enumerate() {
            if i > 0 {
                html.push(' ');
            }
            let s = literal_string_exact(lit).expect("checked static lit");
            push_escaped_html(html, &s, true);
        }
        html.push('"');
    }
    let mut is_spa_link = false;
    for attr in &el.attrs {
        if attr.name == "data-lumivy-link" {
            is_spa_link = true;
        }
        html.push(' ');
        html.push_str(&attr.name);
        html.push_str("=\"");
        match &attr.value {
            AttrKind::StaticLit(lit) => {
                let s = literal_string_exact(lit).expect("checked static lit");
                push_escaped_html(html, &s, true);
            }
            AttrKind::StaticEmpty => {}
            _ => unreachable!("checked static attr"),
        }
        html.push('"');
    }
    html.push('>');
    is_spa_link
}

fn emit_static_element_html(
    el: &ElementNode,
    _parent_table_tag: Option<&str>,
    in_p: bool,
    in_a: bool,
    in_button: bool,
    html: &mut String,
) {
    let _ = emit_static_open_tag(el, html);
    if !is_void_tag(&el.tag) {
        let tag = el.tag.as_str();
        let tc = is_table_container_tag(tag).then_some(tag);
        let next_p = in_p || tag == "p";
        let next_a = in_a || tag == "a";
        let next_btn = in_button || tag == "button";
        let mut flat = Vec::new();
        let _ = flatten_children(&el.children, tc, next_p, next_a, next_btn, &mut flat);
        push_pre_newline(tag, &flat, html);
        for c in flat {
            match c {
                FlatChild::StaticText(s) => push_escaped_html(html, &s, false),
                FlatChild::StaticEl(sub) => {
                    emit_static_element_html(sub, tc, next_p, next_a, next_btn, html);
                }
                FlatChild::Slot(_) => unreachable!("static element has no slots"),
            }
        }
        html.push_str("</");
        html.push_str(&el.tag);
        html.push('>');
    }
}

#[allow(clippy::too_many_arguments)]
fn compile_element(
    el: &ElementNode,
    is_single_root: bool,
    need_return_parent: bool,
    _parent_table_tag: Option<&str>,
    in_p: bool,
    in_a: bool,
    in_button: bool,
    out: &mut CompileOut,
) {
    if is_single_root || !el.dyn_classes.is_empty() {
        push_walk(&mut out.walk, WALK_STORE_ID);
    }
    let is_spa_link = emit_static_open_tag(el, &mut out.html);
    for (cls, cond) in &el.dyn_classes {
        out.holes
            .push(CompiledHole::ClassToggle(cls.clone(), cond.clone()));
    }
    if let Some(cb) = &el.on_click {
        push_walk(&mut out.walk, WALK_SET_CLICK);
        out.holes.push(CompiledHole::Click(is_spa_link, cb.clone()));
    }
    if !is_void_tag(&el.tag) {
        let tag = el.tag.as_str();
        let tc = is_table_container_tag(tag).then_some(tag);
        let next_p = in_p || tag == "p";
        let next_a = in_a || tag == "a";
        let next_btn = in_button || tag == "button";
        let mut flat = Vec::new();
        let _ = flatten_children(&el.children, tc, next_p, next_a, next_btn, &mut flat);

        let mut dom_child_idx = 0usize;
        let mut cur_child: Option<usize> = None;
        let mut prev_static_u16: Option<u16> = None;

        push_pre_newline(tag, &flat, &mut out.html);
        // Precompute which child is the last walked one so we can skip trailing `PARENT` at root.
        for child in flat {
            match child {
                FlatChild::StaticText(s) => {
                    push_escaped_html(&mut out.html, &s, false);
                    prev_static_u16 = Some(s.encode_utf16().count() as u16);
                    dom_child_idx += 1;
                }
                FlatChild::Slot(node) => {
                    if let Some(u16_len) = prev_static_u16.take() {
                        // Preceded by a static text node at `dom_child_idx - 1`.
                        out.html.push_str("<!---->.");
                        let text_idx = dom_child_idx - 1;
                        move_cursor(&mut cur_child, text_idx, &mut out.walk);
                        out.walk.push(WALK_SKIP_SEP);
                        let [lo, hi] = u16_len.to_le_bytes();
                        out.walk.push(lo);
                        out.walk.push(hi);
                        out.walk.push(WALK_SLOT);
                        cur_child = Some(dom_child_idx + 1);
                        dom_child_idx += 2;
                    } else if dom_child_idx == 0 && cur_child.is_none() {
                        out.html.push('.');
                        push_walk(&mut out.walk, WALK_FIRST_SLOT);
                        dom_child_idx += 1;
                    } else {
                        out.html.push('.');
                        move_cursor(&mut cur_child, dom_child_idx, &mut out.walk);
                        push_walk(&mut out.walk, WALK_SLOT);
                        dom_child_idx += 1;
                    }
                    out.holes.push(CompiledHole::Slot(Box::new(node.clone())));
                }
                FlatChild::StaticEl(sub) => {
                    prev_static_u16 = None;
                    let idx = dom_child_idx;
                    dom_child_idx += 1;
                    if idx == 0
                        && cur_child.is_none()
                        && is_click_only_leaf(sub, tc, next_p, next_a, next_btn)
                    {
                        let spa = sub.attrs.iter().any(|a| a.name == "data-lumivy-link");
                        emit_static_element_html(sub, tc, next_p, next_a, next_btn, &mut out.html);
                        push_walk(&mut out.walk, WALK_FIRST_SET_CLICK);
                        out.holes.push(CompiledHole::Click(
                            spa,
                            sub.on_click.as_ref().expect("click leaf").clone(),
                        ));
                    } else if flat_el_needs_walk(sub, tc, next_p, next_a, next_btn) {
                        move_cursor(&mut cur_child, idx, &mut out.walk);
                        compile_element(sub, false, true, tc, next_p, next_a, next_btn, out);
                    } else {
                        emit_static_element_html(sub, tc, next_p, next_a, next_btn, &mut out.html);
                    }
                }
            }
        }
        if need_return_parent && cur_child.is_some() {
            push_walk(&mut out.walk, WALK_PARENT);
        }
        out.html.push_str("</");
        out.html.push_str(&el.tag);
        out.html.push('>');
    }
}

fn emit_byte_slice(bytes: &[u8]) -> TokenStream {
    let mut inner = Vec::new();
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 {
            inner.push(TokenTree::Punct(Punct::new(',', Spacing::Alone)));
        }
        inner.push(TokenTree::Literal(Literal::u8_unsuffixed(b)));
    }
    let out = vec![
        TokenTree::Punct(Punct::new('&', Spacing::Alone)),
        TokenTree::Group(Group::new(Delimiter::Bracket, inner.into_iter().collect())),
    ];
    out.into_iter().collect()
}

fn emit_rc_new(expr: TokenStream) -> TokenStream {
    let mut out = Vec::new();
    push_std_path(&mut out, &["std", "rc", "Rc", "new"]);
    out.push(TokenTree::Group(Group::new(Delimiter::Parenthesis, expr)));
    out.into_iter().collect()
}

fn emit_compiled(
    krate: &[TokenTree],
    first_tag: &str,
    root_count: u8,
    compiled: CompileOut,
) -> TokenStream {
    let s = Span::call_site();
    let mixed = Span::mixed_site();
    let holes_local = Ident::new("__lumivy_holes", mixed);
    let mut block = Vec::new();

    let index = record_emitted(first_tag, root_count, &compiled);

    if compiled.holes.is_empty() {
        let holes_expr = emit_view_convert_call(krate, "tpl_holes", vec![]);
        return emit_tpl_view_call(
            krate,
            index,
            &compiled.html,
            &compiled.walk,
            first_tag,
            root_count,
            holes_expr,
        );
    }

    block.push(TokenTree::Ident(Ident::new("let", s)));
    block.push(TokenTree::Ident(Ident::new("mut", s)));
    block.push(TokenTree::Ident(holes_local.clone()));
    block.push(TokenTree::Punct(Punct::new('=', Spacing::Alone)));
    block.extend(emit_view_convert_call(krate, "tpl_holes", vec![]));
    block.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));

    for hole in compiled.holes {
        match hole {
            CompiledHole::Slot(node) => {
                let v = emit_node(krate, *node);
                block.extend(emit_view_convert_call(
                    krate,
                    "tpl_slot",
                    vec![emit_mut_ref_ident(&holes_local), v],
                ));
            }
            CompiledHole::Click(is_spa, cb) => {
                block.extend(emit_view_convert_call(
                    krate,
                    "tpl_click",
                    vec![
                        emit_mut_ref_ident(&holes_local),
                        TokenStream::from(TokenTree::Ident(Ident::new(
                            if is_spa { "true" } else { "false" },
                            s,
                        ))),
                        emit_rc_new(cb),
                    ],
                ));
            }
            CompiledHole::ClassToggle(cls, cond) => {
                let cond_rc = emit_autoref_wrap(krate, "__CondWrap", "__lumivy_into_cond", 4, cond);
                block.extend(emit_view_convert_call(
                    krate,
                    "tpl_class",
                    vec![
                        emit_mut_ref_ident(&holes_local),
                        TokenStream::from(TokenTree::Literal(Literal::string(&cls))),
                        cond_rc,
                    ],
                ));
            }
        }
        block.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));
    }

    block.extend(emit_tpl_view_call(
        krate,
        index,
        &compiled.html,
        &compiled.walk,
        first_tag,
        root_count,
        TokenStream::from(TokenTree::Ident(holes_local)),
    ));

    TokenStream::from(TokenTree::Group(Group::new(
        Delimiter::Brace,
        block.into_iter().collect(),
    )))
}

/// Report whether compiling `nodes` for `wasm32` needs `enable_element` (any
/// non-template `View` fallback) or `enable_tpl_class` (any template `class:` toggle).
pub(crate) fn scan_wasm_template_hooks(
    nodes: &[Node],
    needs_element: &mut bool,
    needs_tpl_class: &mut bool,
) {
    scan_wasm_template_hooks_inner(nodes, true, needs_element, needs_tpl_class);
}

fn scan_wasm_template_hooks_inner(
    nodes: &[Node],
    top_level: bool,
    needs_element: &mut bool,
    needs_tpl_class: &mut bool,
) {
    fn scan_el_classes(el: &ElementNode, needs_element: &mut bool, needs_tpl_class: &mut bool) {
        if !el.dyn_classes.is_empty() {
            *needs_tpl_class = true;
        }
        let tag = el.tag.as_str();
        let tc = is_table_container_tag(tag).then_some(tag);
        let mut flat = Vec::new();
        let _ = flatten_children(
            &el.children,
            tc,
            tag == "p",
            tag == "a",
            tag == "button",
            &mut flat,
        );
        for c in flat {
            match c {
                FlatChild::StaticEl(sub) => scan_el_classes(sub, needs_element, needs_tpl_class),
                FlatChild::Slot(node) => {
                    scan_wasm_template_hooks_inner(
                        std::slice::from_ref(node),
                        false,
                        needs_element,
                        needs_tpl_class,
                    );
                }
                FlatChild::StaticText(_) => {}
            }
        }
    }

    if nodes.len() >= 2 {
        if nodes.len() <= u8::MAX as usize {
            let all_ok = nodes.iter().all(|n| {
                matches!(n, Node::Element(el) if is_el_tree_eligible(el, None, false, false, false))
            });
            if all_ok {
                for n in nodes {
                    if let Node::Element(el) = n {
                        scan_el_classes(el, needs_element, needs_tpl_class);
                    }
                }
                return;
            }
        }
        // Emits `View::Fragment(...)`.
        *needs_element = true;
    }

    for n in nodes {
        match n {
            Node::Fragment(ch) => {
                scan_wasm_template_hooks_inner(ch, top_level, needs_element, needs_tpl_class);
            }
            Node::Component {
                children: Some(ch), ..
            } => scan_wasm_template_hooks_inner(ch, false, needs_element, needs_tpl_class),
            Node::Element(el) => {
                if is_el_tree_eligible(el, None, false, false, false) {
                    scan_el_classes(el, needs_element, needs_tpl_class);
                } else {
                    *needs_element = true;
                    scan_wasm_template_hooks_inner(
                        &el.children,
                        false,
                        needs_element,
                        needs_tpl_class,
                    );
                }
            }
            Node::TextLit(_) | Node::Expr(_) if top_level => {
                *needs_element = true;
            }
            _ => {}
        }
    }
}

/// Try to compile a single `ElementNode` into a `View::Template` token stream.
pub(crate) fn try_emit_element_template(
    krate: &[TokenTree],
    el: &ElementNode,
) -> Option<TokenStream> {
    if !is_el_tree_eligible(el, None, false, false, false) {
        return None;
    }
    let mut out = CompileOut {
        html: String::new(),
        walk: Vec::new(),
        holes: Vec::new(),
    };
    compile_element(el, true, false, None, false, false, false, &mut out);
    Some(emit_compiled(krate, &el.tag, 1, out))
}

/// Try to compile a multi-root slice of `Node`s into one multi-root `View::Template`.
pub(crate) fn try_emit_multi_root_template(
    krate: &[TokenTree],
    nodes: &[Node],
) -> Option<TokenStream> {
    if nodes.len() < 2 || nodes.len() > u8::MAX as usize {
        return None;
    }
    let mut els = Vec::with_capacity(nodes.len());
    for n in nodes {
        let Node::Element(el) = n else {
            return None;
        };
        if !is_el_tree_eligible(el, None, false, false, false) {
            return None;
        }
        els.push(el);
    }
    let last_walked = els
        .iter()
        .rposition(|el| flat_el_needs_walk(el, None, false, false, false));
    let mut out = CompileOut {
        html: String::new(),
        walk: Vec::new(),
        holes: Vec::new(),
    };
    let mut cur_child: Option<usize> = None;
    for (idx, el) in els.iter().enumerate() {
        if flat_el_needs_walk(el, None, false, false, false) {
            move_cursor(&mut cur_child, idx, &mut out.walk);
            let more_after = last_walked.is_some_and(|last| idx < last);
            compile_element(el, false, more_after, None, false, false, false, &mut out);
        } else {
            emit_static_element_html(el, None, false, false, false, &mut out.html);
        }
    }
    let first_tag = els[0].tag.as_str();
    Some(emit_compiled(krate, first_tag, els.len() as u8, out))
}
