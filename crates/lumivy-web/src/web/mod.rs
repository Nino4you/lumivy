mod bindings;
pub(crate) mod bridge;
mod delegated;
mod event;
pub(crate) mod fetch;
pub(crate) mod handlers;
mod head;
pub mod hooks;
pub mod hot;
#[cfg(debug_assertions)]
mod hot_tpl;
pub(crate) mod interval;
pub(crate) mod islands;
#[cfg(feature = "lens")]
mod lens_overlay;
#[cfg(feature = "split")]
pub mod split;
mod static_tpl;
pub(crate) mod stream;
mod template;

use crate::backend::{svg_ns_for, DomBackend, NsGuard, RowEntry};
use crate::hydrate::{hydrate_view, text_prefix_len};
use crate::origin::{with_element_origin, with_template_origin};
use crate::Mount;
use bindings::wire_element_bindings;
use bridge::ArenaRef;
use lumivy_core::{__Buf, __FastCell, __building, __hold_effects, Effect, Scope, Signal};
use lumivy_view::{AsyncSuspenseView, DynamicText, Element, View};
use std::cell::Cell;
use std::rc::Rc;

lumivy_core::__local_storage! {
    static SVG_NS: Cell<bool> = const { Cell::new(false) };
}
lumivy_core::__local_storage! {
    static POST_MOUNTS: __FastCell<__Buf<Rc<dyn Fn()>>> = const { __FastCell::new(__Buf::new()) };
}

pub(super) fn flush_mounts_impl() {
    let cbs = POST_MOUNTS.with(|q| std::mem::take(&mut *q.borrow_mut()));
    for cb in cbs {
        cb();
    }
}

pub(crate) struct WebBatchFrag {
    mounted: bool,
    committed: Cell<bool>,
}

impl Drop for WebBatchFrag {
    fn drop(&mut self) {
        if !self.committed.get() {
            bridge::end_batch_commit(0, 0);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct WebDom;

impl WebDom {
    fn create_element(&self, tag: &str) -> (ArenaRef, bool) {
        let (is_svg, child_svg) = svg_ns_for(tag, self.svg_ns());
        (bridge::create_el(tag, is_svg), child_svg)
    }
}

impl DomBackend for WebDom {
    type Node = ArenaRef;
    type BatchFrag = WebBatchFrag;

    fn create_text(&self, text: &str) -> Self::Node {
        bridge::create_text(text)
    }

    fn has_parent(&self, node: &Self::Node) -> bool {
        bridge::has_parent(node.id())
    }

    fn next_sibling_is(&self, node: &Self::Node, expected: &Self::Node) -> bool {
        bridge::next_sib_eq(node.id(), expected.id())
    }

    fn insert_before_anchor(&self, anchor: &Self::Node, node: &Self::Node, ref_node: &Self::Node) {
        bridge::insert_before_anchor(anchor.id(), node.id(), ref_node.id());
    }

    fn remove_node(&self, node: &Self::Node) {
        bridge::remove_id(node.id());
    }

    fn clear_list_nodes(&self, rows: &[RowEntry<Self::Node>], anchor: &Self::Node) {
        if rows.is_empty() {
            return;
        }
        let first_id = rows[0].nodes.first().map_or(0, ArenaRef::id);
        if bridge::clear_parent_fast(anchor.id(), first_id) {
            bridge::flush_pending_frees();
            return;
        }
        let mut id_buf: Vec<u32> = Vec::with_capacity(rows.len());
        for r in rows {
            for n in &r.nodes {
                id_buf.push(n.id());
            }
        }
        bridge::remove_ids(&id_buf);
        bridge::flush_pending_frees();
    }

    fn begin_batch_fragment(&self, mounted: bool) -> Option<Self::BatchFrag> {
        bridge::begin_batch();
        Some(WebBatchFrag {
            mounted,
            committed: Cell::new(false),
        })
    }

    fn build_row_for_batch(
        &self,
        view: &View,
        scope: Scope,
        frag: Option<&Self::BatchFrag>,
    ) -> Vec<Self::Node> {
        if let Some(bf) = frag {
            match view {
                View::Template(tpl) => {
                    if let Some(root_ref) =
                        static_tpl::try_instantiate_in_batch(tpl, self.svg_ns(), scope)
                    {
                        return vec![root_ref];
                    }
                }
                View::Element(e) => {
                    if let Some(root_ref) = with_element_origin(e, || {
                        template::try_instantiate_in_batch(e, self.svg_ns(), scope, true)
                    }) {
                        return vec![root_ref];
                    }
                }
                _ => {}
            }
            let nodes = build_web(view, self, scope);
            if bf.mounted {
                for n in &nodes {
                    bridge::queue_append_id(n.id());
                }
            }
            return nodes;
        }
        build_web(view, self, scope)
    }

    fn append_to_batch_fragment(&self, frag: &Self::BatchFrag, node: &Self::Node) {
        if frag.mounted {
            bridge::queue_append_id(node.id());
        }
    }

    fn commit_batch_fragment(
        &self,
        frag: Option<Self::BatchFrag>,
        anchor: &Self::Node,
        ref_node: &Self::Node,
        rows: &[RowEntry<Self::Node>],
    ) {
        if let Some(bf) = frag {
            bf.committed.set(true);
            let anc = if bf.mounted { anchor.id() } else { 0 };
            bridge::end_batch_commit(anc, ref_node.id());
            return;
        }
        for r in rows {
            for n in &r.nodes {
                self.insert_before_anchor(anchor, n, ref_node);
            }
        }
    }

    fn build_view(&self, view: &View, scope: Scope) -> Vec<Self::Node> {
        build_web(view, self, scope)
    }

    fn same_node(&self, a: &Self::Node, b: &Self::Node) -> bool {
        a.id() == b.id() || bridge::same_node(a.id(), b.id())
    }

    fn comment_data(&self, node: &Self::Node) -> Option<String> {
        bridge::comment_data(node.id())
    }

    fn chunk_value(&self, label: &str) -> Option<String> {
        stream::chunk_value(label)
    }

    fn on_chunk(&self, label: &str, cb: Box<dyn FnOnce()>) {
        stream::on_chunk(label, cb);
    }

    fn spawn(
        &self,
        fut: std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>,
    ) -> lumivy_core::TaskHandle {
        stream::spawn_local(fut)
    }

    fn hydrate_async(
        &self,
        s: &AsyncSuspenseView,
        parent: &Self::Node,
        cursor: &mut Option<Self::Node>,
        scope: Scope,
    ) -> Vec<Self::Node> {
        match hooks::async_hydrate() {
            Some(f) => f(self, s, parent, cursor, scope),
            None => hydrate_view(self, &s.fallback(), parent, cursor, scope),
        }
    }

    fn mount_portal(&self, target: &str, child: &View, scope: Scope) {
        let Some(target_ref) = bridge::query_selector_or_body(target) else {
            return;
        };
        let target_svg = bridge::is_svg_parent(target_ref.id());
        let portal_scope = scope.child();
        let nodes = {
            let _ns = NsGuard::enter(self, target_svg);
            portal_scope.run(|| build_web(child, self, portal_scope))
        };
        for n in &nodes {
            bridge::append_id(target_ref.id(), n.id());
        }
        self.flush_mounts();
        scope.on_cleanup(move || {
            portal_scope.dispose_all();
            for n in nodes {
                bridge::remove_id(n.id());
            }
            bridge::flush_pending_frees();
        });
    }

    fn queue_mount(&self, cb: Rc<dyn Fn()>) {
        POST_MOUNTS.with(|q| q.borrow_mut().push(cb));
    }

    fn flush_mounts(&self) {
        hooks::call_flush_mounts();
        bridge::flush_pending_frees();
    }

    #[inline]
    fn svg_ns(&self) -> bool {
        SVG_NS.with(Cell::get)
    }

    #[inline]
    fn set_svg_ns(&self, svg: bool) -> bool {
        SVG_NS.with(|c| c.replace(svg))
    }

    fn region_updated(&self, anchor: &Self::Node) {
        bridge::resync_parent_select(anchor.id());
    }

    fn first_child(&self, node: &Self::Node) -> Option<Self::Node> {
        bridge::first_child(node.id())
    }

    fn next_sibling(&self, node: &Self::Node) -> Option<Self::Node> {
        bridge::next_sibling(node.id())
    }

    fn is_element_tag(&self, node: &Self::Node, tag: &str) -> bool {
        bridge::is_tag(node.id(), tag)
    }

    fn is_text_node(&self, node: &Self::Node) -> bool {
        bridge::is_text_node(node.id())
    }

    fn split_text_if_prefix(&self, node: &Self::Node, prefix: &str) -> bool {
        bridge::split_text_if_prefix(node.id(), prefix)
    }

    fn split_text_after_prefix(
        &self,
        node: &Self::Node,
        prefix: &str,
    ) -> Option<Option<Self::Node>> {
        let data = bridge::text_data(node.id())?;
        let consumed = text_prefix_len(&data, prefix)?;
        if consumed >= data.len() {
            return Some(bridge::next_sibling(node.id()));
        }
        let utf16_offset = data[..consumed].encode_utf16().count() as u32;
        Some(bridge::split_text_at(node.id(), utf16_offset))
    }

    fn insert_before_in_parent(
        &self,
        parent: &Self::Node,
        new_node: &Self::Node,
        ref_node: Option<&Self::Node>,
    ) {
        bridge::insert_before_in_parent(
            parent.id(),
            new_node.id(),
            ref_node.map_or(0, ArenaRef::id),
        );
    }

    fn bind_existing_text_dyn(&self, node: &Self::Node, sig: Signal<String>, scope: Scope) {
        if bridge::is_text_node(node.id()) {
            let node = node.clone();
            Effect::__spawn_in(scope, move || {
                sig.with(|s| bridge::set_text_checked(node.id(), s));
            });
        }
    }

    fn bind_existing_text_dt(&self, node: &Self::Node, dt: &DynamicText, scope: Scope) {
        if bridge::is_text_node(node.id()) {
            let node = node.clone();
            let dt = dt.clone();
            let mut buf = String::new();
            Effect::__spawn_in(scope, move || {
                buf.clear();
                dt.fmt_tracked(&mut buf);
                bridge::set_text_checked(node.id(), &buf);
            });
        }
    }

    fn hydrate_existing_element(&self, node: &Self::Node, e: &Element, scope: Scope) {
        wire_element_bindings(self, node, e, scope, false);
    }

    fn split_text_utf16(&self, node: &Self::Node, utf16_offset: u32) -> Option<Self::Node> {
        bridge::split_text_at(node.id(), utf16_offset)
    }

    fn bind_template_click(
        &self,
        node: &Self::Node,
        is_spa_link: bool,
        handler: Rc<dyn Fn()>,
        scope: Scope,
    ) {
        delegated::register(scope, node.id(), is_spa_link, handler);
    }

    fn bind_template_class(
        &self,
        node: &Self::Node,
        cls: &'static str,
        cond: Rc<dyn Fn() -> bool>,
        scope: Scope,
    ) {
        let node = node.clone();
        let mut prev: Option<bool> = None;
        Effect::__spawn_in(scope, move || {
            let active = cond();
            if prev != Some(active) {
                prev = Some(active);
                bridge::toggle_class(node.id(), cls, active);
            }
        });
    }
}

fn attach_arena<const REUSE: bool>(view: &View, container: &ArenaRef, scope: Scope) {
    #[cfg(feature = "lens")]
    lens_overlay::watch();
    let backend = WebDom;
    let prev_svg = backend.set_svg_ns(bridge::is_svg_parent(container.id()));
    if REUSE {
        let mut cursor = bridge::first_child(container.id());
        __hold_effects(|| {
            scope.run(|| {
                let _ = hydrate_view(&backend, view, container, &mut cursor, scope);
            });
        });
    } else {
        __hold_effects(|| scope.run(|| mount_into(view, &backend, container.id(), scope)));
    }
    backend.set_svg_ns(prev_svg);
    backend.flush_mounts();
}

fn attach_arena_owned(view: View, container: &ArenaRef, scope: Scope) {
    let backend = WebDom;
    let prev_svg = backend.set_svg_ns(bridge::is_svg_parent(container.id()));
    __hold_effects(|| scope.run(|| mount_into_owned(view, &backend, container.id(), scope)));
    backend.set_svg_ns(prev_svg);
    backend.flush_mounts();
}

fn mount_into_owned(view: View, backend: &WebDom, parent_id: u32, scope: Scope) {
    match view {
        View::Empty => {}
        View::Template(tpl) => {
            static_tpl::mount_into_parent_owned(tpl, backend, parent_id, scope);
        }
        other => hooks::call_mount_fallback_owned(other, backend, parent_id, scope),
    }
}

#[cfg(feature = "web-sys")]
pub(crate) fn attach<const REUSE: bool>(view: &View, container: &web_sys::Element, scope: Scope) {
    let container_ref = bridge::intern_node(container.as_ref());
    attach_arena::<REUSE>(view, &container_ref, scope);
    #[cfg(feature = "lens")]
    lens_overlay::install();
}

pub(crate) fn attach_app<const REUSE: bool>(
    id: &str,
    build: impl FnOnce() -> View,
) -> Result<Mount, String> {
    let Some(container) = bridge::by_id(id) else {
        return Err(lumivy_core::__concat_string(&[
            "Lumivy could not find a root element with id '",
            id,
            "'",
        ]));
    };
    #[cfg(feature = "lens")]
    lens_overlay::watch();
    let root = Mount::root();
    #[cfg(feature = "lens")]
    if REUSE {
        lumivy_core::lens::reset_hydration_report();
    }
    let view = root.scope.run(|| __building(build));
    if REUSE {
        attach_arena::<true>(&view, &container, root.scope);
    } else {
        attach_arena_owned(view, &container, root.scope);
    }
    #[cfg(feature = "lens")]
    lens_overlay::install();
    Ok(root)
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn attach_app_auto(
    id: &str,
    build: impl FnOnce() -> View + 'static,
) -> Result<Mount, String> {
    let Some(container) = bridge::by_id(id) else {
        return Err(lumivy_core::__concat_string(&[
            "Lumivy could not find a root element with id '",
            id,
            "'",
        ]));
    };
    #[cfg(feature = "split")]
    {
        let chunks = split::route_chunks(id);
        if !chunks.is_empty() {
            #[cfg(feature = "lens")]
            lens_overlay::watch();
            let root = Mount::root();
            let scope = root.scope;
            let task = stream::spawn_local(async move {
                if let Err(error) = split::wait_chunks(&chunks).await {
                    split::throw_later(&lumivy_core::__concat_string(&["Lumivy: ", &error]));
                    return;
                }
                if scope.is_disposed() {
                    return;
                }
                #[cfg(feature = "lens")]
                lumivy_core::lens::reset_hydration_report();
                let view = scope.run(|| __building(build));
                if scope.is_disposed() {
                    return;
                }
                attach_arena::<true>(&view, &container, scope);
                #[cfg(feature = "lens")]
                lens_overlay::install();
            });
            scope.on_cleanup(move || task.abort());
            return Ok(root);
        }
    }
    #[cfg(feature = "lens")]
    lens_overlay::watch();
    let root = Mount::root();
    #[cfg(feature = "lens")]
    lumivy_core::lens::reset_hydration_report();
    let view = root.scope.run(|| __building(build));
    attach_arena::<true>(&view, &container, root.scope);
    #[cfg(feature = "lens")]
    lens_overlay::install();
    Ok(root)
}

pub(super) fn mount_fallback_owned_impl(
    view: View,
    backend: &WebDom,
    parent_id: u32,
    scope: Scope,
) {
    mount_into(&view, backend, parent_id, scope);
}

fn mount_into(view: &View, backend: &WebDom, parent_id: u32, scope: Scope) {
    match view {
        View::Empty => {}
        View::Text(s) => {
            let n = bridge::create_text(s);
            bridge::append_id(parent_id, n.id());
        }
        View::StaticText(s) => {
            let n = bridge::create_text(s);
            bridge::append_id(parent_id, n.id());
        }
        View::Dynamic(sig) => {
            let sig = *sig;
            let node = sig.with_untracked(|s| bridge::create_text(s));
            bridge::append_id(parent_id, node.id());
            sig.__spawn_on_change_in(scope, move || {
                sig.with_untracked(|s| bridge::set_text_checked(node.id(), s));
            });
        }
        View::DynamicText(dt) => {
            let dt = dt.clone();
            let node = bridge::create_text("");
            bridge::append_id(parent_id, node.id());
            Effect::__spawn_in(scope, move || {
                dt.with_tracked_str(|s| bridge::set_text_checked(node.id(), s));
            });
        }
        View::DynamicView(dv) => {
            for n in hooks::call_dyn_view(backend, dv, scope) {
                bridge::append_id(parent_id, n.id());
            }
        }
        View::Show(sv) => {
            for n in hooks::call_show(backend, sv, scope) {
                bridge::append_id(parent_id, n.id());
            }
        }
        View::KeyedList(kl) => {
            for n in hooks::call_keyed_list(backend, kl, scope) {
                bridge::append_id(parent_id, n.id());
            }
        }
        View::Portal { target, child } => {
            hooks::call_portal(backend, target, child, scope);
        }
        View::Fragment(children) => {
            for c in children {
                mount_into(c, backend, parent_id, scope);
            }
        }
        View::Template(tpl) => {
            static_tpl::mount_into_parent(tpl, backend, parent_id, scope);
        }
        View::AsyncSuspense(s) => {
            for n in build_async(s, backend, scope) {
                bridge::append_id(parent_id, n.id());
            }
        }
        View::Element(e) => {
            with_element_origin(e, || mount_element_impl(e, backend, parent_id, scope));
        }
        other => {
            for n in build_web(other, backend, scope) {
                bridge::append_id(parent_id, n.id());
            }
        }
    }
}

fn mount_element_impl(e: &Element, backend: &WebDom, parent_id: u32, scope: Scope) {
    let (el, child_svg) = backend.create_element(&e.tag);
    wire_element_bindings(backend, &el, e, scope, true);
    if !e.children.is_empty() {
        let _ns = NsGuard::enter(backend, child_svg);
        for child in &e.children {
            mount_into(child, backend, el.id(), scope);
        }
        if e.tag == "select" {
            bridge::resync_select(el.id());
        }
    }
    bridge::append_id(parent_id, el.id());
}

pub(super) fn mount_before_anchor_impl(
    view: &View,
    backend: &WebDom,
    anchor: &ArenaRef,
    scope: Scope,
) {
    match view {
        View::Empty => {}
        View::Portal { target, child } => {
            hooks::call_portal(backend, target, child, scope);
        }
        View::Fragment(children) => {
            for c in children {
                mount_before_anchor_impl(c, backend, anchor, scope);
            }
        }
        other => {
            for n in build_web(other, backend, scope) {
                bridge::insert_before_anchor(anchor.id(), n.id(), anchor.id());
            }
        }
    }
}

fn build_web_element(e: &Element, backend: &WebDom, scope: Scope) -> ArenaRef {
    let (el, child_svg) = backend.create_element(&e.tag);
    wire_element_bindings(backend, &el, e, scope, true);
    if !e.children.is_empty() {
        let _ns = NsGuard::enter(backend, child_svg);
        for child in &e.children {
            for n in build_web(child, backend, scope) {
                bridge::append_id(el.id(), n.id());
            }
        }
        if e.tag == "select" {
            bridge::resync_select(el.id());
        }
    }
    el
}

fn build_async(s: &AsyncSuspenseView, backend: &WebDom, scope: Scope) -> Vec<ArenaRef> {
    match hooks::async_mount() {
        Some(f) => f(backend, s, scope),
        None => build_web(&s.fallback(), backend, scope),
    }
}

fn build_web(view: &View, backend: &WebDom, scope: Scope) -> Vec<ArenaRef> {
    match view {
        View::Empty => vec![],
        View::Text(s) => vec![bridge::create_text(s)],
        View::StaticText(s) => vec![bridge::create_text(s)],
        View::Dynamic(sig) => {
            let sig = *sig;
            let node = sig.with_untracked(|s| bridge::create_text(s));
            let n2 = node.clone();
            sig.__spawn_on_change_in(scope, move || {
                sig.with_untracked(|s| bridge::queue_or_set_text(n2.id(), s));
            });
            vec![node]
        }
        View::DynamicText(dt) => {
            let dt = dt.clone();
            let node = bridge::create_text("");
            let n2 = node.clone();
            let mut buf = String::new();
            Effect::__spawn_in(scope, move || {
                buf.clear();
                dt.fmt_tracked(&mut buf);
                bridge::set_text_checked(n2.id(), &buf);
            });
            vec![node]
        }
        View::DynamicView(dv) => hooks::call_dyn_view(backend, dv, scope),
        View::Show(sv) => hooks::call_show(backend, sv, scope),
        View::KeyedList(kl) => hooks::call_keyed_list(backend, kl, scope),
        View::Portal { target, child } => {
            hooks::call_portal(backend, target, child, scope);
            vec![]
        }
        View::Fragment(children) => {
            let mut nodes = Vec::new();
            for c in children {
                nodes.extend(build_web(c, backend, scope));
            }
            nodes
        }
        View::Template(tpl) => {
            with_template_origin(tpl, || static_tpl::build_detached(tpl, backend, scope))
        }
        View::AsyncSuspense(s) => build_async(s, backend, scope),
        View::Element(e) => with_element_origin(e, || vec![build_web_element(e, backend, scope)]),
        _ => vec![],
    }
}
