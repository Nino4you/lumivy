//! Native in-memory DOM. It runs the same reconciler as the browser
//! renderer, so one binding effect per text node, attribute, class or
//! style updates one node. Used by `lumivy::testing::mount` and by the
//! renderer's own tests. Not compiled for `wasm32`.

use crate::backend::{svg_ns_for, DomBackend, MountQueue, NsGuard, RowEntry};
use crate::hydrate::text_prefix_len;
use crate::reconcile::{mount_dynamic_view, mount_keyed_list, mount_show};
use lumivy_core::{Effect, Scope, Signal};
use lumivy_view::{is_aria_bool_attr, AttrValue, DynamicText, Element, View};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// DOM operations issued by the native renderer, counted per kind.
///
/// Creation counts every node, writes count binding updates. Class writes
/// count only real toggles, as in the browser. Static attributes set while
/// building an element are part of its creation and not counted as writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DomOps {
    /// Elements created.
    pub elements: u32,
    /// Text and comment nodes created, including splits during hydration.
    pub texts: u32,
    /// Text node contents written by a binding.
    pub text_writes: u32,
    /// Attributes set or removed by a binding.
    pub attr_writes: u32,
    /// Classes toggled by `class:` bindings.
    pub class_writes: u32,
    /// Style properties written by `style:` bindings.
    pub style_writes: u32,
    /// Nodes inserted or moved into a mounted parent.
    pub inserts: u32,
    /// Nodes removed from their parent.
    pub removes: u32,
}

impl DomOps {
    /// Sum of all counters.
    pub fn total(&self) -> u32 {
        self.elements
            + self.texts
            + self.text_writes
            + self.attr_writes
            + self.class_writes
            + self.style_writes
            + self.inserts
            + self.removes
    }

    /// Operations counted since `earlier`, a snapshot of the same DOM.
    pub fn since(&self, earlier: &DomOps) -> DomOps {
        DomOps {
            elements: self.elements - earlier.elements,
            texts: self.texts - earlier.texts,
            text_writes: self.text_writes - earlier.text_writes,
            attr_writes: self.attr_writes - earlier.attr_writes,
            class_writes: self.class_writes - earlier.class_writes,
            style_writes: self.style_writes - earlier.style_writes,
            inserts: self.inserts - earlier.inserts,
            removes: self.removes - earlier.removes,
        }
    }
}

/// An element without attributes or children, keeping only its handlers.
fn listeners_base(tag: String) -> Element {
    let mut el = lumivy_view::__view_convert::el_new("");
    el.tag = tag;
    el
}

// Effects created while building `e` report its `view!` call (feature `lens`).
#[inline]
fn with_element_origin<R>(_e: &Element, f: impl FnOnce() -> R) -> R {
    #[cfg(feature = "lens")]
    return lumivy_core::lens::with_binding_origin(_e.origin, f);
    #[cfg(not(feature = "lens"))]
    f()
}

fn listeners_of(e: &Element) -> Option<Element> {
    let any = e.on_click.is_some()
        || e.on_input.is_some()
        || e.on_submit.is_some()
        || e.on_change.is_some()
        || e.on_keydown.is_some()
        || e.on_blur.is_some()
        || e.on_focus.is_some()
        || !e.events.is_empty();
    any.then(|| Element {
        on_click: e.on_click.clone(),
        on_input: e.on_input.clone(),
        on_submit: e.on_submit.clone(),
        on_change: e.on_change.clone(),
        on_keydown: e.on_keydown.clone(),
        on_blur: e.on_blur.clone(),
        on_focus: e.on_focus.clone(),
        events: e.events.clone(),
        ..listeners_base(e.tag.clone())
    })
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct NativeNode(pub(crate) usize);

pub(crate) struct NativeNodeData {
    pub(crate) is_text: bool,
    pub(crate) tag_or_text: String,
    pub(crate) attrs: Vec<(String, String)>,
    pub(crate) classes: Vec<String>,
    pub(crate) styles: Vec<(String, String)>,
    pub(crate) parent: Option<usize>,
    pub(crate) children: Vec<usize>,
    /// Event handlers of the element, without attributes or children.
    pub(crate) listeners: Option<Rc<Element>>,
}

#[derive(Default)]
pub(crate) struct NativeDomState {
    pub(crate) nodes: Vec<NativeNodeData>,
    pub(crate) ops: DomOps,
    pub(crate) portals: HashMap<String, usize>,
    pub(crate) mount_events: Rc<RefCell<Vec<&'static str>>>,
    pub(crate) svg_elements: Vec<usize>,
    pub(crate) chunk_values: HashMap<String, String>,
    pub(crate) chunk_waiters: HashMap<String, Vec<Box<dyn FnOnce()>>>,
}

#[derive(Clone)]
pub(crate) struct NativeDom {
    pub(crate) state: Rc<RefCell<NativeDomState>>,
    post_mounts: MountQueue,
    svg: Rc<Cell<bool>>,
}

impl NativeDom {
    pub(crate) fn new() -> (Self, NativeNode) {
        let mut st = NativeDomState::default();
        st.nodes.push(NativeNodeData {
            is_text: false,
            tag_or_text: "root".into(),
            attrs: Vec::new(),
            classes: Vec::new(),
            styles: Vec::new(),
            parent: None,
            children: Vec::new(),
            listeners: None,
        });
        (
            Self {
                state: Rc::new(RefCell::new(st)),
                post_mounts: Rc::new(RefCell::new(Vec::new())),
                svg: Rc::new(Cell::new(false)),
            },
            NativeNode(0),
        )
    }

    pub(crate) fn add_portal_target(&self, selector: &str) -> NativeNode {
        let mut st = self.state.borrow_mut();
        let id = st.nodes.len();
        st.nodes.push(NativeNodeData {
            is_text: false,
            tag_or_text: "div".into(),
            attrs: Vec::new(),
            classes: Vec::new(),
            styles: Vec::new(),
            parent: None,
            children: Vec::new(),
            listeners: None,
        });
        st.portals.insert(selector.to_string(), id);
        NativeNode(id)
    }

    pub(crate) fn alloc_el(&self, tag: String) -> NativeNode {
        let mut st = self.state.borrow_mut();
        let id = st.nodes.len();
        st.ops.elements += 1;
        st.nodes.push(NativeNodeData {
            is_text: false,
            tag_or_text: tag,
            attrs: Vec::new(),
            classes: Vec::new(),
            styles: Vec::new(),
            parent: None,
            children: Vec::new(),
            listeners: None,
        });
        NativeNode(id)
    }

    pub(crate) fn alloc_text(&self, text: String) -> NativeNode {
        let mut st = self.state.borrow_mut();
        let id = st.nodes.len();
        st.ops.texts += 1;
        st.nodes.push(NativeNodeData {
            is_text: true,
            tag_or_text: text,
            attrs: Vec::new(),
            classes: Vec::new(),
            styles: Vec::new(),
            parent: None,
            children: Vec::new(),
            listeners: None,
        });
        NativeNode(id)
    }

    pub(crate) fn alloc_comment(&self, data: &str) -> NativeNode {
        let n = self.alloc_text(String::new());
        let mut st = self.state.borrow_mut();
        st.nodes[n.0].is_text = false;
        st.nodes[n.0].tag_or_text = format!("#comment:{data}");
        n
    }

    /// Mimic `$lumivySwap`: replace the nodes between the markers of `label`
    /// under `parent` with `content`, store `value`, notify waiters.
    pub(crate) fn swap_chunk(
        &self,
        parent: &NativeNode,
        label: &str,
        content: Vec<NativeNode>,
        value: Option<&str>,
    ) {
        if let Some(v) = value {
            self.state
                .borrow_mut()
                .chunk_values
                .insert(label.to_string(), v.to_string());
        }
        let start = format!("#comment:lumivy:b:{label}");
        let end = format!("#comment:/lumivy:b:{label}");
        let ids = self.child_ids(parent);
        let (Some(a), Some(b)) = (
            ids.iter()
                .position(|&i| self.state.borrow().nodes[i].tag_or_text == start),
            ids.iter()
                .position(|&i| self.state.borrow().nodes[i].tag_or_text == end),
        ) else {
            return;
        };
        for &id in &ids[a + 1..b] {
            self.remove_node(&NativeNode(id));
        }
        for c in content {
            self.insert_before_in_parent(parent, &c, Some(&NativeNode(ids[b])));
        }
        let waiters = self
            .state
            .borrow_mut()
            .chunk_waiters
            .remove(label)
            .unwrap_or_default();
        for w in waiters {
            w();
        }
    }

    pub(crate) fn append_to_root(&self, root: &NativeNode, children: Vec<NativeNode>) {
        for c in children {
            self.detach(c.0);
            let mut st = self.state.borrow_mut();
            st.nodes[c.0].parent = Some(root.0);
            st.nodes[root.0].children.push(c.0);
        }
        self.flush_mounts();
    }

    fn detach(&self, id: usize) {
        let mut st = self.state.borrow_mut();
        if let Some(old_p) = st.nodes[id].parent.take() {
            st.nodes[old_p].children.retain(|&x| x != id);
        }
    }

    pub(crate) fn child_ids(&self, parent: &NativeNode) -> Vec<usize> {
        self.state.borrow().nodes[parent.0]
            .children
            .iter()
            .copied()
            .filter(|&id| !self.state.borrow().nodes[id].tag_or_text.is_empty())
            .collect()
    }

    pub(crate) fn attr(&self, node: &NativeNode, name: &str) -> Option<String> {
        self.state.borrow().nodes[node.0]
            .attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
    }

    fn set_attr(st: &mut NativeDomState, id: usize, name: &str, val: Option<String>) {
        let attrs = &mut st.nodes[id].attrs;
        attrs.retain(|(n, _)| n != name);
        if let Some(v) = val {
            attrs.push((name.to_string(), v));
        }
    }

    fn set_bool_attr(st: &mut NativeDomState, id: usize, name: &str, on: bool) {
        if is_aria_bool_attr(name) {
            Self::set_attr(st, id, name, Some(if on { "true" } else { "false" }.into()));
        } else if on {
            Self::set_attr(st, id, name, Some(String::new()));
        } else {
            Self::set_attr(st, id, name, None);
        }
    }

    fn write_attr(st: &mut NativeDomState, id: usize, name: &str, val: Option<String>) {
        st.ops.attr_writes += 1;
        Self::set_attr(st, id, name, val);
    }

    fn write_bool_attr(st: &mut NativeDomState, id: usize, name: &str, on: bool) {
        st.ops.attr_writes += 1;
        Self::set_bool_attr(st, id, name, on);
    }

    // Like the browser renderer: toggle only when the state changes.
    fn toggle_class(st: &mut NativeDomState, id: usize, cls: &str, active: bool) {
        let list = &mut st.nodes[id].classes;
        let present = list.iter().any(|c| c == cls);
        if active == present {
            return;
        }
        if active {
            list.push(cls.to_string());
        } else {
            list.retain(|c| c != cls);
        }
        st.ops.class_writes += 1;
    }

    fn wire_element(&self, node: &NativeNode, e: &Element, scope: Scope) {
        for (name, value) in &e.attrs {
            let id = node.0;
            match value {
                AttrValue::Static(s) => {
                    Self::set_attr(&mut self.state.borrow_mut(), id, name, Some(s.clone()));
                }
                AttrValue::StaticStr(s) => {
                    Self::set_attr(
                        &mut self.state.borrow_mut(),
                        id,
                        name,
                        Some((*s).to_string()),
                    );
                }
                AttrValue::StaticBool(on) => {
                    Self::set_bool_attr(&mut self.state.borrow_mut(), id, name, *on);
                }
                AttrValue::Omitted => {}
                AttrValue::Bound(sig) => {
                    let sig = *sig;
                    let name = name.clone();
                    let st = self.state.clone();
                    let _ = Effect::new_in(scope, move || {
                        sig.with(|v| {
                            Self::write_attr(&mut st.borrow_mut(), id, &name, Some(v.clone()))
                        });
                    });
                }
                AttrValue::BoundBool(sig) => {
                    let sig = *sig;
                    let name = name.clone();
                    let st = self.state.clone();
                    let _ = Effect::new_in(scope, move || {
                        Self::write_bool_attr(&mut st.borrow_mut(), id, &name, sig.get());
                    });
                }
                AttrValue::Dynamic(dt) => {
                    let dt = dt.clone();
                    let name = name.clone();
                    let st = self.state.clone();
                    let _ = Effect::new_in(scope, move || {
                        let mut buf = String::new();
                        dt.fmt_tracked(&mut buf);
                        Self::write_attr(&mut st.borrow_mut(), id, &name, Some(buf));
                    });
                }
                AttrValue::DynamicBool(f) => {
                    let f = f.clone();
                    let name = name.clone();
                    let st = self.state.clone();
                    let _ = Effect::new_in(scope, move || {
                        Self::write_bool_attr(&mut st.borrow_mut(), id, &name, f());
                    });
                }
                AttrValue::DynamicOption(f) => {
                    let f = f.clone();
                    let name = name.clone();
                    let st = self.state.clone();
                    let _ = Effect::new_in(scope, move || {
                        Self::write_attr(&mut st.borrow_mut(), id, &name, f());
                    });
                }
                _ => unreachable!("native DOM: unhandled AttrValue variant"),
            }
        }
        for (cls, cond) in &e.dyn_classes {
            let cls = cls.clone();
            let cond = cond.clone();
            let st = self.state.clone();
            let id = node.0;
            let _ = Effect::new_in(scope, move || {
                let active = cond();
                Self::toggle_class(&mut st.borrow_mut(), id, &cls, active);
            });
        }
        for (prop, val_fn) in &e.dyn_styles {
            let prop = prop.clone();
            let val_fn = val_fn.clone();
            let st = self.state.clone();
            let id = node.0;
            let _ = Effect::new_in(scope, move || {
                let v = val_fn();
                let mut guard = st.borrow_mut();
                guard.ops.style_writes += 1;
                let styles = &mut guard.nodes[id].styles;
                styles.retain(|(p, _)| p != &prop);
                if !v.is_empty() {
                    styles.push((prop.clone(), v));
                }
            });
        }
        if let Some(nr) = &e.node_ref {
            nr.set_raw(Rc::new(node.0));
            let nr_drop = nr.clone();
            scope.on_cleanup(move || nr_drop.clear());
        }
        if let Some(cb) = &e.on_mount {
            self.queue_mount(cb.clone());
        }
        if let Some(listeners) = listeners_of(e) {
            self.set_listeners(node.0, listeners, scope);
        }
    }

    fn set_listeners(&self, id: usize, listeners: Element, scope: Scope) {
        self.state.borrow_mut().nodes[id].listeners = Some(Rc::new(listeners));
        let st = self.state.clone();
        scope.on_cleanup(move || {
            st.borrow_mut().nodes[id].listeners = None;
        });
    }

    #[cfg(test)]
    pub(crate) fn click(&self, node: &NativeNode) {
        let cb = self.state.borrow().nodes[node.0]
            .listeners
            .as_ref()
            .and_then(|l| l.on_click.clone());
        if let Some(f) = cb {
            f();
        }
    }

    pub(crate) fn render_native(&self, node: &NativeNode) -> String {
        let st = self.state.borrow();
        let data = &st.nodes[node.0];
        if data.is_text {
            return data.tag_or_text.clone();
        }
        if let Some(c) = data.tag_or_text.strip_prefix("#comment:") {
            return format!("<!--{c}-->");
        }
        let mut out = String::new();
        if node.0 != 0 {
            out.push('<');
            out.push_str(&data.tag_or_text);
            if !data.classes.is_empty() {
                out.push_str(" class=\"");
                out.push_str(&data.classes.join(" "));
                out.push('"');
            }
            if !data.styles.is_empty() {
                out.push_str(" style=\"");
                for (i, (k, v)) in data.styles.iter().enumerate() {
                    if i > 0 {
                        out.push(';');
                    }
                    out.push_str(k);
                    out.push(':');
                    out.push_str(v);
                }
                out.push('"');
            }
            out.push('>');
        }
        for &ch in &data.children {
            out.push_str(&self.render_native(&NativeNode(ch)));
        }
        if node.0 != 0 {
            out.push_str("</");
            out.push_str(&data.tag_or_text);
            out.push('>');
        }
        out
    }

    // Tags of the elements created in the SVG namespace, in creation order.
    pub(crate) fn svg_tags(&self) -> Vec<String> {
        let st = self.state.borrow();
        st.svg_elements
            .iter()
            .map(|&id| st.nodes[id].tag_or_text.clone())
            .collect()
    }
}

impl DomBackend for NativeDom {
    type Node = NativeNode;
    type BatchFrag = ();

    fn create_text(&self, text: &str) -> Self::Node {
        self.alloc_text(text.to_string())
    }

    fn has_parent(&self, node: &Self::Node) -> bool {
        self.state.borrow().nodes[node.0].parent.is_some()
    }

    fn next_sibling_is(&self, node: &Self::Node, expected: &Self::Node) -> bool {
        let st = self.state.borrow();
        let Some(p) = st.nodes[node.0].parent else {
            return false;
        };
        let ch = &st.nodes[p].children;
        ch.iter()
            .position(|&id| id == node.0)
            .and_then(|idx| ch.get(idx + 1))
            == Some(&expected.0)
    }

    fn insert_before_anchor(&self, anchor: &Self::Node, node: &Self::Node, ref_node: &Self::Node) {
        let parent = self.state.borrow().nodes[anchor.0].parent;
        let Some(p) = parent else { return };
        self.detach(node.0);
        let mut st = self.state.borrow_mut();
        st.ops.inserts += 1;
        st.nodes[node.0].parent = Some(p);
        let pos = st.nodes[p]
            .children
            .iter()
            .position(|&id| id == ref_node.0)
            .unwrap_or(st.nodes[p].children.len());
        st.nodes[p].children.insert(pos, node.0);
    }

    fn remove_node(&self, node: &Self::Node) {
        let mut st = self.state.borrow_mut();
        if let Some(p) = st.nodes[node.0].parent.take() {
            st.nodes[p].children.retain(|&id| id != node.0);
            st.ops.removes += 1;
        }
    }

    fn clear_list_nodes(&self, rows: &[RowEntry<Self::Node>], _anchor: &Self::Node) {
        for r in rows {
            for n in &r.nodes {
                self.remove_node(n);
            }
        }
    }

    fn begin_batch_fragment(&self, _mounted: bool) -> Option<Self::BatchFrag> {
        None
    }

    fn build_row_for_batch(
        &self,
        view: &View,
        scope: Scope,
        _frag: Option<&Self::BatchFrag>,
    ) -> Vec<Self::Node> {
        self.build_view(view, scope)
    }

    fn append_to_batch_fragment(&self, _frag: &Self::BatchFrag, _node: &Self::Node) {}

    fn commit_batch_fragment(
        &self,
        _frag: Option<Self::BatchFrag>,
        anchor: &Self::Node,
        ref_node: &Self::Node,
        rows: &[RowEntry<Self::Node>],
    ) {
        for r in rows {
            for n in &r.nodes {
                self.insert_before_anchor(anchor, n, ref_node);
            }
        }
    }

    fn mount_portal(&self, target: &str, child: &View, scope: Scope) {
        let existing = self.state.borrow().portals.get(target).copied();
        let target_id = match existing {
            Some(id) => id,
            None => self.add_portal_target(target).0,
        };
        let portal_scope = scope.child();
        let nodes = {
            let _ns = NsGuard::enter(self, false);
            portal_scope.run(|| self.build_view(child, portal_scope))
        };
        self.append_to_root(&NativeNode(target_id), nodes.clone());
        let me = self.clone();
        scope.on_cleanup(move || {
            portal_scope.dispose_all();
            for n in nodes {
                me.remove_node(&n);
            }
        });
    }

    fn queue_mount(&self, cb: Rc<dyn Fn()>) {
        self.post_mounts.borrow_mut().push(cb);
    }

    fn flush_mounts(&self) {
        let cbs = std::mem::take(&mut *self.post_mounts.borrow_mut());
        for cb in cbs {
            cb();
        }
    }

    fn svg_ns(&self) -> bool {
        self.svg.get()
    }

    fn set_svg_ns(&self, svg: bool) -> bool {
        self.svg.replace(svg)
    }

    fn first_child(&self, node: &Self::Node) -> Option<Self::Node> {
        self.state.borrow().nodes[node.0]
            .children
            .first()
            .copied()
            .map(NativeNode)
    }

    fn next_sibling(&self, node: &Self::Node) -> Option<Self::Node> {
        let st = self.state.borrow();
        let p = st.nodes[node.0].parent?;
        let ch = &st.nodes[p].children;
        let idx = ch.iter().position(|&id| id == node.0)?;
        ch.get(idx + 1).copied().map(NativeNode)
    }

    fn is_element_tag(&self, node: &Self::Node, tag: &str) -> bool {
        let st = self.state.borrow();
        let d = &st.nodes[node.0];
        !d.is_text && d.tag_or_text.eq_ignore_ascii_case(tag)
    }

    fn is_text_node(&self, node: &Self::Node) -> bool {
        self.state.borrow().nodes[node.0].is_text
    }

    fn split_text_if_prefix(&self, node: &Self::Node, prefix: &str) -> bool {
        let rest_opt = {
            let mut st = self.state.borrow_mut();
            let d = &mut st.nodes[node.0];
            if d.is_text && d.tag_or_text.len() > prefix.len() && d.tag_or_text.starts_with(prefix)
            {
                let rest = d.tag_or_text[prefix.len()..].to_string();
                d.tag_or_text = prefix.to_string();
                d.parent.map(|p| (p, rest))
            } else {
                None
            }
        };
        if let Some((parent_id, rest)) = rest_opt {
            let next_node = self.alloc_text(rest);
            let mut st = self.state.borrow_mut();
            st.nodes[next_node.0].parent = Some(parent_id);
            let ch = &mut st.nodes[parent_id].children;
            let pos = ch.iter().position(|&id| id == node.0).unwrap_or(ch.len());
            ch.insert(pos + 1, next_node.0);
            return true;
        }
        false
    }

    fn split_text_after_prefix(
        &self,
        node: &Self::Node,
        prefix: &str,
    ) -> Option<Option<Self::Node>> {
        let (parent_id, consumed, data_len) = {
            let st = self.state.borrow();
            let d = &st.nodes[node.0];
            if !d.is_text {
                return None;
            }
            let consumed = text_prefix_len(&d.tag_or_text, prefix)?;
            (d.parent, consumed, d.tag_or_text.len())
        };
        if consumed >= data_len {
            return Some(self.next_sibling(node));
        }
        // No parent: nowhere to insert the remainder; leave the
        // node untouched rather than truncating its text away.
        let Some(parent_id) = parent_id else {
            return Some(self.next_sibling(node));
        };
        let rest = {
            let mut st = self.state.borrow_mut();
            let d = &mut st.nodes[node.0];
            let rest = d.tag_or_text[consumed..].to_string();
            d.tag_or_text.truncate(consumed);
            rest
        };
        let next_node = self.alloc_text(rest);
        let mut st = self.state.borrow_mut();
        st.nodes[next_node.0].parent = Some(parent_id);
        let ch = &mut st.nodes[parent_id].children;
        let pos = ch.iter().position(|&id| id == node.0).unwrap_or(ch.len());
        ch.insert(pos + 1, next_node.0);
        Some(Some(next_node))
    }

    fn insert_before_in_parent(
        &self,
        parent: &Self::Node,
        new_node: &Self::Node,
        ref_node: Option<&Self::Node>,
    ) {
        self.detach(new_node.0);
        let mut st = self.state.borrow_mut();
        st.ops.inserts += 1;
        st.nodes[new_node.0].parent = Some(parent.0);
        let ch = &mut st.nodes[parent.0].children;
        if let Some(r) = ref_node {
            let pos = ch.iter().position(|&id| id == r.0).unwrap_or(ch.len());
            ch.insert(pos, new_node.0);
        } else {
            ch.push(new_node.0);
        }
    }

    fn bind_existing_text_dyn(&self, node: &Self::Node, sig: Signal<String>, scope: Scope) {
        let st = self.state.clone();
        let id = node.0;
        let _ = Effect::new_in(scope, move || {
            sig.with(|txt| {
                let mut st = st.borrow_mut();
                st.ops.text_writes += 1;
                st.nodes[id].tag_or_text = txt.clone();
            });
        });
    }

    fn bind_existing_text_dt(&self, node: &Self::Node, dt: &DynamicText, scope: Scope) {
        let dt = dt.clone();
        let st = self.state.clone();
        let id = node.0;
        let mut buf = String::new();
        let _ = Effect::new_in(scope, move || {
            buf.clear();
            dt.fmt_tracked(&mut buf);
            let mut st = st.borrow_mut();
            st.ops.text_writes += 1;
            st.nodes[id].tag_or_text = buf.clone();
        });
    }

    fn hydrate_existing_element(&self, node: &Self::Node, e: &Element, scope: Scope) {
        with_element_origin(e, || self.wire_element(node, e, scope));
    }

    fn split_text_utf16(&self, node: &Self::Node, utf16_offset: u32) -> Option<Self::Node> {
        let (parent_id, byte_off, data_len) = {
            let st = self.state.borrow();
            let d = &st.nodes[node.0];
            if !d.is_text {
                return None;
            }
            let mut u16_seen = 0u32;
            let mut byte_off = d.tag_or_text.len();
            for (idx, ch) in d.tag_or_text.char_indices() {
                if u16_seen >= utf16_offset {
                    byte_off = idx;
                    break;
                }
                u16_seen += ch.len_utf16() as u32;
            }
            (d.parent, byte_off, d.tag_or_text.len())
        };
        if byte_off >= data_len {
            return self.next_sibling(node);
        }
        let parent_id = parent_id?;
        let rest = {
            let mut st = self.state.borrow_mut();
            let d = &mut st.nodes[node.0];
            let rest = d.tag_or_text[byte_off..].to_string();
            d.tag_or_text.truncate(byte_off);
            rest
        };
        let next_node = self.alloc_text(rest);
        let mut st = self.state.borrow_mut();
        st.nodes[next_node.0].parent = Some(parent_id);
        let ch = &mut st.nodes[parent_id].children;
        let pos = ch.iter().position(|&id| id == node.0).unwrap_or(ch.len());
        ch.insert(pos + 1, next_node.0);
        Some(next_node)
    }

    fn bind_template_click(
        &self,
        node: &Self::Node,
        _is_spa_link: bool,
        handler: Rc<dyn Fn()>,
        scope: Scope,
    ) {
        let mut listeners = listeners_base(String::new());
        listeners.on_click = Some(handler);
        self.set_listeners(node.0, listeners, scope);
    }

    fn bind_template_class(
        &self,
        node: &Self::Node,
        cls: &'static str,
        cond: Rc<dyn Fn() -> bool>,
        scope: Scope,
    ) {
        let st = self.state.clone();
        let id = node.0;
        let _ = Effect::new_in(scope, move || {
            let active = cond();
            Self::toggle_class(&mut st.borrow_mut(), id, cls, active);
        });
    }

    fn comment_data(&self, node: &Self::Node) -> Option<String> {
        self.state.borrow().nodes[node.0]
            .tag_or_text
            .strip_prefix("#comment:")
            .map(str::to_string)
    }

    fn chunk_value(&self, label: &str) -> Option<String> {
        self.state.borrow().chunk_values.get(label).cloned()
    }

    fn on_chunk(&self, label: &str, cb: Box<dyn FnOnce()>) {
        self.state
            .borrow_mut()
            .chunk_waiters
            .entry(label.to_string())
            .or_default()
            .push(cb);
    }

    fn build_view(&self, view: &View, scope: Scope) -> Vec<Self::Node> {
        match view {
            View::Empty => vec![],
            View::Text(s) => vec![self.alloc_text(s.clone())],
            View::StaticText(s) => vec![self.alloc_text((*s).to_string())],
            View::Dynamic(sig) => {
                let sig = *sig;
                let n = self.alloc_text(String::new());
                self.bind_existing_text_dyn(&n, sig, scope);
                vec![n]
            }
            View::DynamicText(dt) => {
                let n = self.alloc_text(String::new());
                self.bind_existing_text_dt(&n, dt, scope);
                vec![n]
            }
            View::DynamicView(dv) => mount_dynamic_view(self, dv, scope),
            View::Show(sv) => mount_show(self, sv, scope),
            View::KeyedList(kl) => mount_keyed_list(self, kl, scope),
            View::Portal { target, child } => {
                self.mount_portal(target, child, scope);
                vec![]
            }
            View::Fragment(cs) => cs.iter().flat_map(|c| self.build_view(c, scope)).collect(),
            View::Template(_) => vec![],
            View::AsyncSuspense(s) => crate::async_region::mount_async(self, s, scope),
            View::Element(e) => with_element_origin(e, || {
                let node = self.alloc_el(e.tag.clone());
                let (is_svg, child_svg) = svg_ns_for(&e.tag, self.svg.get());
                if is_svg {
                    self.state.borrow_mut().svg_elements.push(node.0);
                }
                self.wire_element(&node, e, scope);
                let _ns = NsGuard::enter(self, child_svg);
                for c in &e.children {
                    for ch in self.build_view(c, scope) {
                        let mut st = self.state.borrow_mut();
                        st.nodes[ch.0].parent = Some(node.0);
                        st.nodes[node.0].children.push(ch.0);
                    }
                }
                vec![node]
            }),
            _ => unreachable!("native DOM: unhandled View variant"),
        }
    }
}

/// A view mounted into a native DOM, for tests. Dropping it disposes the
/// view's scope like dropping a browser [`Mount`](crate::Mount).
pub struct NativeMount {
    dom: NativeDom,
    root: NativeNode,
    _mount: crate::Mount,
}

impl NativeMount {
    /// Mount `view` into an empty native root.
    pub fn new(view: &View) -> Self {
        let (dom, root) = NativeDom::new();
        let mount = crate::Mount::new();
        let scope = mount.scope;
        lumivy_core::__hold_effects(|| {
            let nodes = scope.run(|| dom.build_view(view, scope));
            dom.append_to_root(&root, nodes);
        });
        Self {
            dom,
            root,
            _mount: mount,
        }
    }

    /// Counted operations since the mount started.
    pub fn ops(&self) -> DomOps {
        self.dom.state.borrow().ops
    }

    /// The mounted tree as HTML: tags, classes, styles and text. Other
    /// attributes are left out.
    pub fn html(&self) -> String {
        self.dom.render_native(&self.root)
    }

    /// Value of attribute `name` on the element with HTML id `id`.
    pub fn attr(&self, id: &str, name: &str) -> Result<Option<String>, String> {
        let node = self.find(id)?;
        let st = self.dom.state.borrow();
        Ok(st.nodes[node]
            .attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone()))
    }

    /// Handlers of the element with HTML id `id`, as an element without
    /// attributes or children.
    pub fn listeners(&self, id: &str) -> Result<Option<Rc<Element>>, String> {
        let node = self.find(id)?;
        Ok(self.dom.state.borrow().nodes[node].listeners.clone())
    }

    // Exactly one element below the root or a portal target has this id.
    fn find(&self, id: &str) -> Result<usize, String> {
        let st = self.dom.state.borrow();
        let mut found = Vec::new();
        let mut stack: Vec<usize> = vec![self.root.0];
        stack.extend(st.portals.values().copied());
        while let Some(n) = stack.pop() {
            let data = &st.nodes[n];
            if !data.is_text && data.attrs.iter().any(|(k, v)| k == "id" && v == id) {
                found.push(n);
            }
            stack.extend(data.children.iter().copied());
        }
        match found.as_slice() {
            [one] => Ok(*one),
            _ => Err(format!(
                "expected one mounted element with id {id:?}, found {}",
                found.len()
            )),
        }
    }
}
