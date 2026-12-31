//! Runtime instantiator for compile-time [`TemplateView`]s emitted by `view!` on `wasm32`.

use super::bridge::{self, ArenaRef, BridgeState, BRIDGE, OP_INSTANTIATE_MULTI, OP_INSTANTIATE_N};
use super::delegated;
use super::hooks;
use super::{build_web, WebDom};
use crate::backend::DomBackend;
use crate::origin::with_template_origin;
use lumivy_core::{__Buf, Effect, Scope, Signal};
use lumivy_view::template::walk_op;
use lumivy_view::{DynamicText, TemplateHole, TemplateView, View};
use std::rc::Rc;

pub(super) fn wire_tpl_class_impl(
    node: ArenaRef,
    cls: &'static str,
    cond: Rc<dyn Fn() -> bool>,
    scope: Scope,
) {
    let mut prev = false;
    let _ = Effect::new_in(scope, move || {
        let active = cond();
        if active != prev {
            prev = active;
            bridge::toggle_class(node.id(), cls, active);
        }
    });
}

enum PendingHole<'a> {
    SigText(ArenaRef, Signal<String>),
    DynText(ArenaRef, DynamicText),
    ClassToggle(ArenaRef, &'static str, Rc<dyn Fn() -> bool>),
    SubView(ArenaRef, &'a View),
}

fn push_str_into(strs: &mut __Buf<u8>, s: &str) -> u32 {
    let bytes = s.as_bytes();
    strs.extend_from_slice(bytes);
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

fn emit_walk_args<'a, const ROW_OWNED_CLICKS: bool>(
    tpl: &'a TemplateView,
    scope: Scope,
    b: &mut BridgeState,
    ops: &mut __Buf<u32>,
    strs: &mut __Buf<u8>,
    pending: &mut __Buf<PendingHole<'a>>,
    click_head: &mut u32,
) -> Option<ArenaRef> {
    let walk = tpl.walk;
    let holes = tpl.holes.as_slice();
    let mut wi = 0usize;
    let mut hi = 0usize;
    let mut root_ref: Option<ArenaRef> = None;

    while wi < walk.len() {
        // SAFETY: `wi < walk.len()`.
        let op = unsafe { *walk.get_unchecked(wi) };
        wi += 1;
        match op {
            walk_op::SKIP_SEP => {
                wi += 2;
            }
            walk_op::STORE_ID => {
                let r = b.alloc_id_ref();
                ops.push(r.id());
                if root_ref.is_none() && tpl.root_count == 1 {
                    root_ref = Some(b.clone_id_ref(&r));
                }
                while let Some(TemplateHole::ClassToggle(cls, cond)) = holes.get(hi) {
                    hi += 1;
                    pending.push(PendingHole::ClassToggle(
                        b.clone_id_ref(&r),
                        cls,
                        Rc::clone(cond),
                    ));
                }
                let id = r.id() as usize;
                std::mem::forget(r);
                // SAFETY: `id` is a live `ArenaRef`, so it is in the table.
                unsafe {
                    *b.ref_counts.get_unchecked_mut(id) -= 1;
                }
            }
            walk_op::SET_CLICK | walk_op::FIRST_SET_CLICK => {
                if let Some(TemplateHole::Click(is_spa, handler)) = holes.get(hi) {
                    hi += 1;
                    let packed = if ROW_OWNED_CLICKS {
                        let (p, idx) = delegated::register_owned(
                            scope,
                            *is_spa,
                            Rc::clone(handler),
                            *click_head,
                        );
                        *click_head = idx;
                        p
                    } else {
                        delegated::register_scoped_id(scope, *is_spa, Rc::clone(handler))
                    };
                    ops.push(packed);
                }
            }
            walk_op::SLOT | walk_op::FIRST_SLOT => {
                if let Some(TemplateHole::Slot(sub)) = holes.get(hi) {
                    hi += 1;
                    match sub.as_ref() {
                        View::Empty => {
                            ops.push(2);
                        }
                        View::StaticText(s) => {
                            ops.push(0);
                            let len = push_str_into(strs, s);
                            ops.push(len);
                        }
                        View::Text(s) => {
                            ops.push(0);
                            let len = push_str_into(strs, s);
                            ops.push(len);
                        }
                        View::Dynamic(sig) => {
                            let text_ref = b.alloc_id_ref();
                            ops.push(1);
                            ops.push(text_ref.id());
                            sig.with_untracked(|s| {
                                let len = push_str_into(strs, s);
                                ops.push(len);
                            });
                            pending.push(PendingHole::SigText(text_ref, *sig));
                        }
                        View::DynamicText(dt) => {
                            let text_ref = b.alloc_id_ref();
                            ops.push(1);
                            ops.push(text_ref.id());
                            ops.push(0);
                            pending.push(PendingHole::DynText(text_ref, dt.clone()));
                        }
                        other => {
                            let anchor = b.alloc_id_ref();
                            ops.push(3);
                            ops.push(anchor.id());
                            pending.push(PendingHole::SubView(anchor, other));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    root_ref
}

fn wire_pending_direct<const BATCHED: bool>(
    pending: __Buf<PendingHole<'_>>,
    backend: &WebDom,
    scope: Scope,
) {
    for item in pending {
        match item {
            PendingHole::SigText(node, sig) => {
                let _ = sig.on_change_in(scope, move || {
                    sig.with_untracked(|s| {
                        if BATCHED {
                            bridge::queue_or_set_text(node.id(), s);
                        } else {
                            bridge::set_text_checked(node.id(), s);
                        }
                    });
                });
            }
            PendingHole::DynText(node, dt) => {
                let _ = Effect::new_in(scope, move || {
                    dt.with_tracked_str(|s| {
                        if BATCHED {
                            bridge::queue_or_set_text(node.id(), s);
                        } else {
                            bridge::set_text_checked(node.id(), s);
                        }
                    });
                });
            }
            PendingHole::ClassToggle(node, cls, cond) => {
                if BATCHED {
                    let mut prev = false;
                    let _ = Effect::new_in(scope, move || {
                        let active = cond();
                        if active != prev {
                            prev = active;
                            bridge::queue_or_toggle_class(node.id(), cls, active);
                        }
                    });
                } else {
                    hooks::call_tpl_class(node, cls, cond, scope);
                }
            }
            PendingHole::SubView(anchor, sub) => {
                match sub {
                    View::Template(t) => {
                        mount_tpl_at(t, backend, anchor.id(), 0, scope);
                    }
                    other => {
                        super::mount_before_anchor_impl(other, backend, &anchor, scope);
                    }
                }
                bridge::remove_id(anchor.id());
            }
        }
    }
}

/// Mount a compile-time [`TemplateView`] directly into `target_id` (`ref_id == u32::MAX` appends
/// into `target_id`; `ref_id == 0` inserts before anchor `target_id`).
pub(super) fn mount_tpl_at(
    tpl: &TemplateView,
    backend: &WebDom,
    target_id: u32,
    ref_id: u32,
    scope: Scope,
) {
    let mut ops = __Buf::<u32>::new();
    let mut strs = __Buf::<u8>::new();
    let mut pending = __Buf::<PendingHole<'_>>::new();
    let mut click_head = 0u32;
    let svg = backend.svg_ns();

    let _root = BRIDGE.with(|cell| {
        let mut b = cell.borrow_mut();
        let tpl_id = b.lookup_or_register_static_tpl(tpl.html, tpl.walk, svg);
        ops.push(OP_INSTANTIATE_N);
        ops.push(tpl_id);
        ops.push(1);
        emit_walk_args::<false>(
            tpl,
            scope,
            &mut b,
            &mut ops,
            &mut strs,
            &mut pending,
            &mut click_head,
        )
    });

    bridge::flush_ops_direct(&ops, &strs, target_id, ref_id);
    with_template_origin(tpl, || {
        wire_pending_direct::<false>(pending, backend, scope)
    });
}

/// Mount a compile-time [`TemplateView`] directly into `parent_id` with zero `Vec` allocations.
pub(super) fn mount_into_parent(
    tpl: &TemplateView,
    backend: &WebDom,
    parent_id: u32,
    scope: Scope,
) {
    mount_tpl_at(tpl, backend, parent_id, u32::MAX, scope);
}

/// Owned variant for top-level mounts that drop the tree after wiring.
pub(super) fn mount_into_parent_owned(
    tpl: TemplateView,
    backend: &WebDom,
    parent_id: u32,
    scope: Scope,
) {
    mount_into_parent(&tpl, backend, parent_id, scope);
}

/// Build a compile-time [`TemplateView`] detached, returning its top-level DOM nodes.
pub(super) fn build_detached(tpl: &TemplateView, backend: &WebDom, scope: Scope) -> Vec<ArenaRef> {
    let mut ops = __Buf::<u32>::new();
    let mut strs = __Buf::<u8>::new();
    let mut pending = __Buf::<PendingHole<'_>>::new();
    let mut click_head = 0u32;
    let mut roots: Vec<ArenaRef> = Vec::with_capacity(tpl.root_count as usize);
    let svg = backend.svg_ns();

    BRIDGE.with(|cell| {
        let mut b = cell.borrow_mut();
        let tpl_id = b.lookup_or_register_static_tpl(tpl.html, tpl.walk, svg);
        if tpl.root_count == 1 {
            ops.push(OP_INSTANTIATE_N);
            ops.push(tpl_id);
            ops.push(1);
            if let Some(r) = emit_walk_args::<false>(
                tpl,
                scope,
                &mut b,
                &mut ops,
                &mut strs,
                &mut pending,
                &mut click_head,
            ) {
                roots.push(r);
            }
        } else {
            ops.push(OP_INSTANTIATE_MULTI);
            ops.push(tpl_id);
            ops.push(tpl.root_count as u32);
            for _ in 0..tpl.root_count {
                let r = b.alloc_id_ref();
                ops.push(r.id());
                roots.push(r);
            }
            let _ = emit_walk_args::<false>(
                tpl,
                scope,
                &mut b,
                &mut ops,
                &mut strs,
                &mut pending,
                &mut click_head,
            );
        }
    });

    bridge::flush_ops_direct(&ops, &strs, 0, 0);
    for item in pending {
        match item {
            PendingHole::SigText(node, sig) => {
                let _ = sig.on_change_in(scope, move || {
                    sig.with_untracked(|s| bridge::queue_or_set_text(node.id(), s));
                });
            }
            PendingHole::DynText(node, dt) => {
                let _ = Effect::new_in(scope, move || {
                    dt.with_tracked_str(|s| bridge::queue_or_set_text(node.id(), s));
                });
            }
            PendingHole::ClassToggle(node, cls, cond) => {
                let mut prev = false;
                let _ = Effect::new_in(scope, move || {
                    let active = cond();
                    if active != prev {
                        prev = active;
                        bridge::queue_or_toggle_class(node.id(), cls, active);
                    }
                });
            }
            PendingHole::SubView(anchor, sub) => {
                let nodes = build_web(sub, backend, scope);
                for n in &nodes {
                    bridge::insert_before_anchor(anchor.id(), n.id(), anchor.id());
                }
                bridge::remove_id(anchor.id());
            }
        }
    }
    roots
}

/// Fast batched instantiation for `KeyedList` rows (coalesces consecutive identical
/// compile-time templates into one `OP_INSTANTIATE_N` loop with zero `Element`s).
pub(super) fn try_instantiate_in_batch(
    tpl: &TemplateView,
    in_svg: bool,
    scope: Scope,
) -> Option<ArenaRef> {
    if in_svg || tpl.root_count != 1 {
        return None;
    }
    for h in tpl.holes.as_slice() {
        if let TemplateHole::Slot(sub) = h {
            if !matches!(
                sub.as_ref(),
                View::Empty
                    | View::StaticText(_)
                    | View::Text(_)
                    | View::Dynamic(_)
                    | View::DynamicText(_)
            ) {
                return None;
            }
        }
    }

    let mut pending = __Buf::<PendingHole<'_>>::new();
    let mut click_head = 0u32;

    let root_ref = BRIDGE.with(|cell| {
        let mut b = cell.borrow_mut();
        let tpl_id = b.lookup_or_register_static_tpl(tpl.html, tpl.walk, in_svg);
        if let Some((last_id, count_pos, last_end)) = b.last_inst {
            if last_id == tpl_id && last_end == b.ops.len() {
                // SAFETY: `count_pos` was the length of `ops` after a push that is still there.
                unsafe {
                    *b.ops.get_unchecked_mut(count_pos) += 1;
                }
            } else {
                b.ops.push(OP_INSTANTIATE_N);
                b.ops.push(tpl_id);
                let count_pos = b.ops.len();
                b.ops.push(1);
                b.last_inst = Some((tpl_id, count_pos, 0));
            }
        } else {
            b.ops.push(OP_INSTANTIATE_N);
            b.ops.push(tpl_id);
            let count_pos = b.ops.len();
            b.ops.push(1);
            b.last_inst = Some((tpl_id, count_pos, 0));
        }

        // Split borrows via raw locals taken out of `BridgeState` temporarily
        // so `emit_walk_args` can allocate IDs on `b` while pushing to `ops`/`strs`.
        let mut ops = std::mem::take(&mut b.ops);
        let mut strs = std::mem::take(&mut b.strs);
        let root_ref = emit_walk_args::<true>(
            tpl,
            scope,
            &mut b,
            &mut ops,
            &mut strs,
            &mut pending,
            &mut click_head,
        );
        b.ops = ops;
        b.strs = strs;
        if let Some((_, count_pos, _)) = b.last_inst {
            b.last_inst = Some((tpl_id, count_pos, b.ops.len()));
        }
        if let Some(ref root) = root_ref {
            if click_head != 0 {
                b.set_click_head(root.id(), click_head);
            }
        }
        root_ref
    });

    with_template_origin(tpl, || wire_pending_direct::<true>(pending, &WebDom, scope));
    root_ref
}
