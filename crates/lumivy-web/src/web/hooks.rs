//! Lazy per-feature renderer hooks for `wasm32`.
//!
//! Constructors in the `lumivy` facade (and `lumivy::view!`) enable only the
//! DOM renderer features an app actually constructs. Under LTO, any hook whose
//! enabler is never called stays provably `None` and LLVM dead-code-eliminates
//! the entire subsystem (e.g. `KeyedList` + `<template>` compiler, `Show`,
//! `Portal`, rich bindings, direct DOM listeners, `WebEvent`).
//!
//! Calling `lumivy_web::{mount, hydrate, mount_app, hydrate_app}` directly
//! invokes [`install_all`] so standalone `lumivy-web` users always get the full
//! renderer without needing facade wrappers.

use super::bindings::{wire_direct_events_impl, wire_rich_bindings_impl};
use super::bridge::{self, ArenaRef};
use super::delegated::{dispatch_direct_impl, release_owned_chain};
use super::event::with_dom_event;
use super::static_tpl::wire_tpl_class_impl;
use super::{flush_mounts_impl, mount_fallback_owned_impl, WebDom};
use crate::backend::DomBackend;
use crate::reconcile::{mount_dynamic_view, mount_keyed_list, mount_show};
use lumivy_core::Scope;
use lumivy_view::{AsyncSuspenseView, DynamicView, Element, KeyedListView, ShowView, View};
use std::cell::Cell;
use std::rc::Rc;

type KeyedMountFn = fn(&WebDom, &KeyedListView, Scope) -> Vec<ArenaRef>;
type ShowMountFn = fn(&WebDom, &ShowView, Scope) -> Vec<ArenaRef>;
type DynMountFn = fn(&WebDom, &DynamicView, Scope) -> Vec<ArenaRef>;
type PortalMountFn = fn(&WebDom, &str, &View, Scope);
type RichBindFn = fn(&WebDom, &ArenaRef, &Element, Scope, bool);
type FlushMountsFn = fn();
type ReleaseClicksFn = fn(u32);
type MountFallbackFn = fn(View, &WebDom, u32, Scope);
type TplClassFn = fn(ArenaRef, &'static str, Rc<dyn Fn() -> bool>, Scope);
type DirectEvFn = fn(&ArenaRef, &Element, Scope);
type DirectDispatchFn = fn(u32);
type CurrentEvWrapFn = fn(bool, &dyn Fn());
type AsyncMountFn = fn(&WebDom, &AsyncSuspenseView, Scope) -> Vec<ArenaRef>;
type AsyncHydrateFn =
    fn(&WebDom, &AsyncSuspenseView, &ArenaRef, &mut Option<ArenaRef>, Scope) -> Vec<ArenaRef>;

lumivy_core::__local_storage! {
    static KEYED_MOUNT: Cell<Option<KeyedMountFn>> = const { Cell::new(None) };
}
lumivy_core::__local_storage! {
    static RELEASE_CLICKS: Cell<Option<ReleaseClicksFn>> = const { Cell::new(None) };
}
lumivy_core::__local_storage! {
    static SHOW_MOUNT: Cell<Option<ShowMountFn>> = const { Cell::new(None) };
}
lumivy_core::__local_storage! {
    static DYN_MOUNT: Cell<Option<DynMountFn>> = const { Cell::new(None) };
}
lumivy_core::__local_storage! {
    static PORTAL_MOUNT: Cell<Option<PortalMountFn>> = const { Cell::new(None) };
}
lumivy_core::__local_storage! {
    static RICH_BIND: Cell<Option<RichBindFn>> = const { Cell::new(None) };
}
lumivy_core::__local_storage! {
    static FLUSH_MOUNTS: Cell<Option<FlushMountsFn>> = const { Cell::new(None) };
}
lumivy_core::__local_storage! {
    static MOUNT_FALLBACK: Cell<Option<MountFallbackFn>> = const { Cell::new(None) };
}
lumivy_core::__local_storage! {
    static TPL_CLASS: Cell<Option<TplClassFn>> = const { Cell::new(None) };
}
lumivy_core::__local_storage! {
    static DIRECT_EV: Cell<Option<DirectEvFn>> = const { Cell::new(None) };
}
lumivy_core::__local_storage! {
    static DIRECT_DISPATCH: Cell<Option<DirectDispatchFn>> = const { Cell::new(None) };
}
lumivy_core::__local_storage! {
    static CURRENT_EV_WRAP: Cell<Option<CurrentEvWrapFn>> = const { Cell::new(None) };
}

lumivy_core::__local_storage! {
    static ASYNC_MOUNT: Cell<Option<AsyncMountFn>> = const { Cell::new(None) };
}
lumivy_core::__local_storage! {
    static ASYNC_HYDRATE: Cell<Option<AsyncHydrateFn>> = const { Cell::new(None) };
}

fn run_with_current_event(is_spa_link: bool, handler: &dyn Fn()) {
    with_dom_event(|| {
        if is_spa_link && !bridge::ev_take_link() {
            return;
        }
        handler();
    });
}

fn mount_portal_impl(backend: &WebDom, target: &str, child: &View, scope: Scope) {
    backend.mount_portal(target, child, scope);
}

#[inline]
pub fn enable_element() {
    MOUNT_FALLBACK.with(|c| c.set(Some(mount_fallback_owned_impl)));
}

#[inline]
pub fn enable_tpl_class() {
    TPL_CLASS.with(|c| c.set(Some(wire_tpl_class_impl)));
}

#[inline]
pub fn enable_keyed_list() {
    enable_element();
    KEYED_MOUNT.with(|c| c.set(Some(mount_keyed_list::<WebDom>)));
    RELEASE_CLICKS.with(|c| c.set(Some(release_owned_chain)));
}

#[inline]
pub fn enable_show() {
    enable_element();
    SHOW_MOUNT.with(|c| c.set(Some(mount_show::<WebDom>)));
}

#[inline]
pub fn enable_dyn_view() {
    enable_element();
    DYN_MOUNT.with(|c| c.set(Some(mount_dynamic_view::<WebDom>)));
}

#[inline]
pub fn enable_portal() {
    enable_element();
    PORTAL_MOUNT.with(|c| c.set(Some(mount_portal_impl)));
}

#[inline]
pub fn enable_rich_bindings() {
    enable_element();
    RICH_BIND.with(|c| c.set(Some(wire_rich_bindings_impl)));
    FLUSH_MOUNTS.with(|c| c.set(Some(flush_mounts_impl)));
}

#[inline]
pub fn enable_direct_events() {
    enable_element();
    DIRECT_EV.with(|c| c.set(Some(wire_direct_events_impl)));
    DIRECT_DISPATCH.with(|c| c.set(Some(dispatch_direct_impl)));
    CURRENT_EV_WRAP.with(|c| c.set(Some(run_with_current_event)));
}

#[inline]
pub(crate) fn enable_direct_dispatch() {
    DIRECT_DISPATCH.with(|c| c.set(Some(dispatch_direct_impl)));
}

#[inline]
pub fn enable_current_event() {
    CURRENT_EV_WRAP.with(|c| c.set(Some(run_with_current_event)));
}

/// Run `suspense_future` / `suspense_stream` futures in the browser and
/// hydrate streamed boundaries.
#[inline]
pub fn enable_async() {
    enable_element();
    ASYNC_MOUNT.with(|c| c.set(Some(crate::async_region::mount_async::<WebDom>)));
    ASYNC_HYDRATE.with(|c| c.set(Some(crate::async_region::hydrate_async::<WebDom>)));
}

#[inline]
pub(super) fn async_mount() -> Option<AsyncMountFn> {
    ASYNC_MOUNT.with(Cell::get)
}

#[inline]
pub(super) fn async_hydrate() -> Option<AsyncHydrateFn> {
    ASYNC_HYDRATE.with(Cell::get)
}

/// Let `lumivy_view::head` write to the document.
#[inline]
pub fn enable_head() {
    lumivy_view::head::__set_sink(super::head::set);
}

pub(crate) fn install_all() {
    enable_head();
    // The view may have been built before this call.
    lumivy_view::head::__sync();
    enable_element();
    enable_tpl_class();
    enable_keyed_list();
    enable_show();
    enable_dyn_view();
    enable_portal();
    enable_rich_bindings();
    enable_direct_events();
    enable_async();
}

#[inline]
pub(super) fn call_keyed_list(backend: &WebDom, kl: &KeyedListView, scope: Scope) -> Vec<ArenaRef> {
    match KEYED_MOUNT.with(Cell::get) {
        Some(f) => f(backend, kl, scope),
        None => Vec::new(),
    }
}

#[inline]
pub(super) fn call_show(backend: &WebDom, sv: &ShowView, scope: Scope) -> Vec<ArenaRef> {
    match SHOW_MOUNT.with(Cell::get) {
        Some(f) => f(backend, sv, scope),
        None => Vec::new(),
    }
}

#[inline]
pub(super) fn call_dyn_view(backend: &WebDom, dv: &DynamicView, scope: Scope) -> Vec<ArenaRef> {
    match DYN_MOUNT.with(Cell::get) {
        Some(f) => f(backend, dv, scope),
        None => Vec::new(),
    }
}

#[inline]
pub(super) fn call_portal(backend: &WebDom, target: &str, child: &View, scope: Scope) {
    if let Some(f) = PORTAL_MOUNT.with(Cell::get) {
        f(backend, target, child, scope);
    }
}

#[inline]
pub(super) fn call_rich_bindings(
    backend: &WebDom,
    el: &ArenaRef,
    e: &Element,
    scope: Scope,
    set_static_attrs: bool,
) {
    if let Some(f) = RICH_BIND.with(Cell::get) {
        f(backend, el, e, scope, set_static_attrs);
    }
}

#[inline]
pub(super) fn call_direct_events(el: &ArenaRef, e: &Element, scope: Scope) {
    if let Some(f) = DIRECT_EV.with(Cell::get) {
        f(el, e, scope);
    }
}

#[inline]
pub(super) fn call_direct_dispatch(id: u32) {
    if let Some(f) = DIRECT_DISPATCH.with(Cell::get) {
        f(id);
    }
}

#[inline]
pub(super) fn current_event_wrap() -> Option<CurrentEvWrapFn> {
    CURRENT_EV_WRAP.with(Cell::get)
}

#[inline]
pub(super) fn call_flush_mounts() {
    if let Some(f) = FLUSH_MOUNTS.with(Cell::get) {
        f();
    }
}

#[inline]
pub(super) fn call_release_owned_chain(head: u32) {
    if let Some(f) = RELEASE_CLICKS.with(Cell::get) {
        f(head);
    }
}

#[inline]
pub(super) fn call_mount_fallback_owned(
    view: View,
    backend: &WebDom,
    parent_id: u32,
    scope: Scope,
) {
    if let Some(f) = MOUNT_FALLBACK.with(Cell::get) {
        f(view, backend, parent_id, scope);
    } else {
        std::mem::forget(view);
    }
}

#[inline]
pub(super) fn call_tpl_class(
    node: ArenaRef,
    cls: &'static str,
    cond: Rc<dyn Fn() -> bool>,
    scope: Scope,
) {
    if let Some(f) = TPL_CLASS.with(Cell::get) {
        f(node, cls, cond, scope);
    }
}

/// Let `lumivy dev` swap edited `view!` templates (debug builds only;
/// `view!` calls this under `debug_assertions`).
#[inline]
pub fn enable_hot_templates() {
    #[cfg(debug_assertions)]
    super::hot_tpl::enable();
}
