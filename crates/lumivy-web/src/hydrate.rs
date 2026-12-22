use crate::backend::{
    finish_region_update, svg_ns_for, DomBackend, HydrateCursor, KeyMap, NsGuard, RowEntry,
};
use crate::reconcile::{reconcile_keyed_rows, ListState};
use lumivy_core::{untrack, Effect, Scope};
use lumivy_view::template::walk_op;
use lumivy_view::{
    DynamicView, Element, KeyedListView, ShowView, TemplateHole, TemplateView, View,
};
use std::cell::RefCell;
use std::rc::Rc;

#[inline]
fn lens_reused() {
    #[cfg(feature = "lens")]
    lumivy_core::lens::record_hydration_reused();
}

#[inline]
fn lens_replaced() {
    #[cfg(feature = "lens")]
    lumivy_core::lens::record_hydration_replaced();
}

#[inline]
fn lens_unexpected() {
    #[cfg(feature = "lens")]
    lumivy_core::lens::record_hydration_unexpected();
}

fn hydrate_static_text<B: DomBackend>(
    backend: &B,
    s: &str,
    parent: &B::Node,
    cursor: &mut Option<B::Node>,
) -> Vec<B::Node> {
    if s.is_empty() {
        return Vec::new();
    }
    if let Some(cur) = cursor.as_ref().filter(|n| backend.is_text_node(n)).cloned() {
        let _ = backend.split_text_if_prefix(&cur, s);
        *cursor = backend.next_sibling(&cur);
        lens_reused();
        vec![cur]
    } else {
        lens_unexpected();
        let t = backend.create_text(s);
        backend.insert_before_in_parent(parent, &t, cursor.as_ref());
        vec![t]
    }
}

fn hydrate_show<B: DomBackend>(
    backend: &B,
    sv: &ShowView,
    parent: &B::Node,
    cursor: &mut Option<B::Node>,
    scope: Scope,
) -> Vec<B::Node> {
    let sv = sv.clone();
    let backend = backend.clone();
    let svg = backend.svg_ns();
    let branch = untrack(|| sv.eval_cond_tracked());
    let init_scope = scope.child();
    let sub_view = init_scope.run(|| sv.build_branch(branch));
    let init_nodes =
        init_scope.run(|| hydrate_view(&backend, &sub_view, parent, cursor, init_scope));
    let anchor = backend.create_text("");
    backend.insert_before_in_parent(parent, &anchor, cursor.as_ref());
    let anchor_ref = anchor.clone();

    struct ShowState<N> {
        last_branch: Option<bool>,
        branch_scope: Option<Scope>,
        nodes: Vec<N>,
    }

    let state = Rc::new(RefCell::new(ShowState {
        last_branch: Some(branch),
        branch_scope: Some(init_scope),
        nodes: init_nodes.clone(),
    }));
    let state_eff = state.clone();

    let _ = Effect::new_in(scope, move || {
        let _ns = NsGuard::enter(&backend, svg);
        let next = sv.eval_cond_tracked();
        let (old_scope, old_nodes) = {
            let mut st = state_eff.borrow_mut();
            if st.last_branch == Some(next) {
                return;
            }
            st.last_branch = Some(next);
            (st.branch_scope.take(), std::mem::take(&mut st.nodes))
        };

        if let Some(sc) = old_scope {
            sc.dispose_all();
        }
        for n in old_nodes {
            backend.remove_node(&n);
        }

        let next_scope = scope.child();
        let sub_view = next_scope.run(|| sv.build_branch(next));
        let new_nodes = next_scope.run(|| backend.build_view(&sub_view, next_scope));

        if backend.has_parent(&anchor_ref) {
            for n in &new_nodes {
                backend.insert_before_anchor(&anchor_ref, n, &anchor_ref);
            }
            finish_region_update(&backend, &anchor_ref);
        }

        let mut st = state_eff.borrow_mut();
        st.branch_scope = Some(next_scope);
        st.nodes = new_nodes;
    });

    let mut out = init_nodes;
    out.push(anchor);
    out
}

fn hydrate_dynamic_view<B: DomBackend>(
    backend: &B,
    dv: &DynamicView,
    parent: &B::Node,
    cursor: &mut Option<B::Node>,
    scope: Scope,
) -> Vec<B::Node> {
    let dv = dv.clone();
    let backend = backend.clone();
    let svg = backend.svg_ns();
    let anchor = backend.create_text("");
    let anchor_ref = anchor.clone();

    struct DynViewState<N> {
        branch_scope: Option<Scope>,
        nodes: Vec<N>,
    }

    let state = Rc::new(RefCell::new(DynViewState {
        branch_scope: None,
        nodes: Vec::new(),
    }));
    let state_eff = state.clone();
    let hydrate_cursor: HydrateCursor<B::Node> =
        Rc::new(RefCell::new(Some((parent.clone(), cursor.take()))));
    let hydrate_cursor_eff = hydrate_cursor.clone();

    let _ = Effect::new_in(scope, move || {
        let _ns = NsGuard::enter(&backend, svg);
        let first_init = hydrate_cursor_eff.borrow_mut().take();
        if let Some((init_parent, mut init_cur)) = first_init {
            let next_scope = scope.child();
            let sub_view = next_scope.run(|| dv.build());
            let new_nodes = next_scope
                .run(|| hydrate_view(&backend, &sub_view, &init_parent, &mut init_cur, next_scope));
            backend.insert_before_in_parent(&init_parent, &anchor_ref, init_cur.as_ref());
            let mut st = state_eff.borrow_mut();
            st.branch_scope = Some(next_scope);
            st.nodes = new_nodes;
            *hydrate_cursor_eff.borrow_mut() = Some((init_parent, init_cur));
            return;
        }

        let (old_scope, old_nodes) = {
            let mut st = state_eff.borrow_mut();
            (st.branch_scope.take(), std::mem::take(&mut st.nodes))
        };
        if let Some(sc) = old_scope {
            sc.dispose_all();
        }
        for n in old_nodes {
            backend.remove_node(&n);
        }

        let next_scope = scope.child();
        let sub_view = next_scope.run(|| dv.build());
        let new_nodes = next_scope.run(|| backend.build_view(&sub_view, next_scope));
        if backend.has_parent(&anchor_ref) {
            for n in &new_nodes {
                backend.insert_before_anchor(&anchor_ref, n, &anchor_ref);
            }
            finish_region_update(&backend, &anchor_ref);
        }

        let mut st = state_eff.borrow_mut();
        st.branch_scope = Some(next_scope);
        st.nodes = new_nodes;
    });

    if let Some((_, updated_cur)) = hydrate_cursor.borrow_mut().take() {
        *cursor = updated_cur;
    }

    let mut out = state.borrow().nodes.clone();
    out.push(anchor);
    out
}

fn hydrate_keyed_list<B: DomBackend>(
    backend: &B,
    kl: &KeyedListView,
    parent: &B::Node,
    cursor: &mut Option<B::Node>,
    scope: Scope,
) -> Vec<B::Node> {
    let kl = kl.clone();
    let backend = backend.clone();
    let svg = backend.svg_ns();
    let anchor = backend.create_text("");
    let anchor_ref = anchor.clone();

    let state: Rc<RefCell<ListState<B::Node>>> = Rc::new(RefCell::new(ListState {
        rows: Vec::new(),
        keys_buf: Vec::new(),
    }));
    let state_eff = state.clone();
    let hydrate_cursor: HydrateCursor<B::Node> =
        Rc::new(RefCell::new(Some((parent.clone(), cursor.take()))));
    let hydrate_cursor_eff = hydrate_cursor.clone();

    let _ = Effect::new_in(scope, move || {
        let _ns = NsGuard::enter(&backend, svg);
        let first_init = hydrate_cursor_eff.borrow_mut().take();
        if let Some((init_parent, mut init_cur)) = first_init {
            let mut keys = Vec::new();
            kl.keys_tracked(&mut keys);
            let mut seen = KeyMap::with_capacity(keys.len());
            let mut new_rows = Vec::with_capacity(keys.len());
            for (i, k) in keys.iter().enumerate() {
                if !seen.insert_if_absent(k.clone(), 0) {
                    debug_assert!(false, "keyed_list/for_each: duplicate key");
                    continue;
                }
                let row_scope = scope.child();
                let row_view = row_scope.run(|| kl.build_row_at(i));
                let mut nodes = row_scope.run(|| {
                    hydrate_view(&backend, &row_view, &init_parent, &mut init_cur, row_scope)
                });
                if nodes.is_empty() {
                    let placeholder = backend.create_text("");
                    backend.insert_before_in_parent(&init_parent, &placeholder, init_cur.as_ref());
                    nodes.push(placeholder);
                }
                new_rows.push(RowEntry {
                    key: k.clone(),
                    scope: row_scope,
                    nodes,
                });
            }
            backend.insert_before_in_parent(&init_parent, &anchor_ref, init_cur.as_ref());
            let mut st = state_eff.borrow_mut();
            st.rows = new_rows;
            st.keys_buf = keys;
            *hydrate_cursor_eff.borrow_mut() = Some((init_parent, init_cur));
            return;
        }

        reconcile_keyed_rows(&backend, &kl, scope, &anchor_ref, &state_eff);
    });

    if let Some((_, updated_cur)) = hydrate_cursor.borrow_mut().take() {
        *cursor = updated_cur;
    }

    let st = state.borrow();
    let mut out = Vec::with_capacity(st.rows.len() + 1);
    for row in &st.rows {
        out.extend(row.nodes.iter().cloned());
    }
    out.push(anchor);
    out
}

/// Byte length of the leading segment of `data` that SSR wrote for a
/// `<textarea>` `value`: the value itself, or `"\n"` + value when the
/// newline survived (a browser parser normally strips it).
pub(crate) fn text_prefix_len(data: &str, prefix: &str) -> Option<usize> {
    if !prefix.is_empty() && data.starts_with(prefix) {
        Some(prefix.len())
    } else if data
        .strip_prefix('\n')
        .is_some_and(|rest| rest.starts_with(prefix))
    {
        Some(prefix.len() + 1)
    } else {
        None
    }
}

/// The string a `<textarea>` `value` attribute rendered as leading text
/// content during SSR (last `value` attribute wins, as in SSR); `None`
/// for bool kinds, which render nothing there.
fn textarea_value_prefix(e: &Element) -> Option<String> {
    e.attrs
        .iter()
        .rev()
        .find(|(name, _)| name == "value")
        .and_then(|(_, value)| value.text_untracked())
}

fn hydrate_template<B: DomBackend>(
    backend: &B,
    tpl: &TemplateView,
    view: &View,
    parent: &B::Node,
    cursor: &mut Option<B::Node>,
    scope: Scope,
) -> Vec<B::Node> {
    let first_matches = cursor
        .as_ref()
        .is_some_and(|n| backend.is_element_tag(n, tpl.first_tag));
    if !first_matches {
        let nodes = backend.build_view(view, scope);
        for n in &nodes {
            backend.insert_before_in_parent(parent, n, cursor.as_ref());
        }
        if cursor.is_some() {
            lens_replaced();
        } else {
            lens_unexpected();
        }
        return nodes;
    }

    let mut roots = Vec::with_capacity(tpl.root_count as usize);
    for _ in 0..tpl.root_count {
        let Some(r) = cursor.take() else {
            break;
        };
        *cursor = backend.next_sibling(&r);
        roots.push(r);
    }
    for _ in &roots {
        lens_reused();
    }
    if roots.is_empty() || tpl.walk.is_empty() {
        return roots;
    }

    let walk = tpl.walk;
    let holes = tpl.holes.as_slice();
    let mut wi = if tpl.root_count > 1 && walk[0] == walk_op::FIRST_CHILD {
        1
    } else {
        0
    };
    let mut hi = 0usize;
    let mut cur: Option<B::Node> = Some(roots[0].clone());
    let mut ancestors: Vec<B::Node> = vec![parent.clone()];

    while wi < walk.len() {
        let op = walk[wi];
        wi += 1;
        match op {
            walk_op::FIRST_CHILD => {
                if let Some(ref n) = cur {
                    ancestors.push(n.clone());
                    cur = backend.first_child(n);
                } else {
                    cur = None;
                }
            }
            walk_op::NEXT_SIBLING => {
                cur = cur.as_ref().and_then(|n| backend.next_sibling(n));
            }
            walk_op::PARENT => {
                cur = ancestors.pop();
            }
            walk_op::PARENT_NEXT => {
                let p = ancestors.pop();
                cur = p.as_ref().and_then(|n| backend.next_sibling(n));
            }
            walk_op::SKIP_SEP => {
                let off = u16::from_le_bytes([walk[wi], walk[wi + 1]]) as u32;
                wi += 2;
                cur = cur.as_ref().and_then(|n| backend.split_text_utf16(n, off));
            }
            walk_op::STORE_ID => {
                while let Some(TemplateHole::ClassToggle(cls, cond)) = holes.get(hi) {
                    hi += 1;
                    if let Some(ref n) = cur {
                        backend.bind_template_class(n, cls, Rc::clone(cond), scope);
                    }
                }
            }
            walk_op::SET_CLICK => {
                if let Some(TemplateHole::Click(is_spa, handler)) = holes.get(hi) {
                    hi += 1;
                    if let Some(ref n) = cur {
                        backend.bind_template_click(n, *is_spa, Rc::clone(handler), scope);
                    }
                }
            }
            walk_op::FIRST_SET_CLICK => {
                if let Some(TemplateHole::Click(is_spa, handler)) = holes.get(hi) {
                    hi += 1;
                    if let Some(fc) = cur.as_ref().and_then(|n| backend.first_child(n)) {
                        backend.bind_template_click(&fc, *is_spa, Rc::clone(handler), scope);
                    }
                }
            }
            walk_op::SLOT => {
                if let Some(TemplateHole::Slot(sub)) = holes.get(hi) {
                    hi += 1;
                    if let Some(slot_parent) = ancestors.last() {
                        let _ = hydrate_view(backend, sub, slot_parent, &mut cur, scope);
                    }
                }
            }
            walk_op::FIRST_SLOT => {
                if let Some(TemplateHole::Slot(sub)) = holes.get(hi) {
                    hi += 1;
                    if let Some(ref p) = cur {
                        let mut fc = backend.first_child(p);
                        let _ = hydrate_view(backend, sub, p, &mut fc, scope);
                    }
                }
            }
            _ => {}
        }
    }

    roots
}

pub(crate) fn hydrate_view<B: DomBackend>(
    backend: &B,
    view: &View,
    parent: &B::Node,
    cursor: &mut Option<B::Node>,
    scope: Scope,
) -> Vec<B::Node> {
    match view {
        View::Empty => Vec::new(),
        View::Text(s) => hydrate_static_text(backend, s, parent, cursor),
        View::StaticText(s) => hydrate_static_text(backend, s, parent, cursor),
        View::Dynamic(sig) => {
            if let Some(cur) = cursor.as_ref().filter(|n| backend.is_text_node(n)).cloned() {
                *cursor = backend.next_sibling(&cur);
                lens_reused();
                backend.bind_existing_text_dyn(&cur, *sig, scope);
                vec![cur]
            } else {
                if cursor.is_some() {
                    lens_replaced();
                } else {
                    lens_unexpected();
                }
                let nodes = backend.build_view(view, scope);
                for n in &nodes {
                    backend.insert_before_in_parent(parent, n, cursor.as_ref());
                }
                nodes
            }
        }
        View::DynamicText(dt) => {
            if let Some(cur) = cursor.as_ref().filter(|n| backend.is_text_node(n)).cloned() {
                *cursor = backend.next_sibling(&cur);
                lens_reused();
                backend.bind_existing_text_dt(&cur, dt, scope);
                vec![cur]
            } else {
                if cursor.is_some() {
                    lens_replaced();
                } else {
                    lens_unexpected();
                }
                let nodes = backend.build_view(view, scope);
                for n in &nodes {
                    backend.insert_before_in_parent(parent, n, cursor.as_ref());
                }
                nodes
            }
        }
        View::Fragment(cs) => {
            let mut out = Vec::new();
            for c in cs {
                out.extend(hydrate_view(backend, c, parent, cursor, scope));
            }
            out
        }
        View::Template(tpl) => hydrate_template(backend, tpl, view, parent, cursor, scope),
        View::AsyncSuspense(s) => backend.hydrate_async(s, parent, cursor, scope),
        View::Portal { target, child } => {
            backend.mount_portal(target, child, scope);
            Vec::new()
        }
        View::Element(e) => {
            if let Some(cur) = cursor
                .as_ref()
                .filter(|n| backend.is_element_tag(n, &e.tag))
                .cloned()
            {
                *cursor = backend.next_sibling(&cur);
                lens_reused();
                backend.hydrate_existing_element(&cur, e, scope);
                if !e.children.is_empty() {
                    let (_, child_svg) = svg_ns_for(&e.tag, backend.svg_ns());
                    let _ns = NsGuard::enter(backend, child_svg);
                    let mut child_cursor = backend.first_child(&cur);
                    // A `<textarea>` `value` rendered as leading text
                    // content merged into the first text node; split it
                    // off so children adopt only their own text.
                    if e.tag == "textarea" {
                        if let Some(prefix) = textarea_value_prefix(e) {
                            if let Some(first) = child_cursor
                                .as_ref()
                                .filter(|n| backend.is_text_node(n))
                                .cloned()
                            {
                                if let Some(rest) = backend.split_text_after_prefix(&first, &prefix)
                                {
                                    child_cursor = rest;
                                }
                            }
                        }
                    }
                    for ch in &e.children {
                        let _ = hydrate_view(backend, ch, &cur, &mut child_cursor, scope);
                    }
                }
                vec![cur]
            } else {
                if cursor.is_some() {
                    lens_replaced();
                } else {
                    lens_unexpected();
                }
                let nodes = backend.build_view(view, scope);
                for n in &nodes {
                    backend.insert_before_in_parent(parent, n, cursor.as_ref());
                }
                nodes
            }
        }
        View::Show(sv) => hydrate_show(backend, sv, parent, cursor, scope),
        View::DynamicView(dv) => hydrate_dynamic_view(backend, dv, parent, cursor, scope),
        View::KeyedList(kl) => hydrate_keyed_list(backend, kl, parent, cursor, scope),
        // Unknown variant: render fresh instead of adopting SSR nodes.
        _ => {
            if cursor.is_some() {
                lens_replaced();
            } else {
                lens_unexpected();
            }
            let nodes = backend.build_view(view, scope);
            for n in &nodes {
                backend.insert_before_in_parent(parent, n, cursor.as_ref());
            }
            nodes
        }
    }
}
