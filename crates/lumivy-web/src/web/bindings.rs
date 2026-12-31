use super::bridge::{self, ArenaRef};
use super::delegated::{self, DirectHandler};
use super::hooks;
use super::WebDom;
use crate::backend::DomBackend;
use lumivy_core::{Effect, Scope, Signal};
use lumivy_view::{is_aria_bool_attr, AttrValue, Element};
use std::cell::RefCell;
use std::rc::Rc;

fn bind_bool_attr(
    el: &ArenaRef,
    tag: &str,
    name: &str,
    scope: Scope,
    guard_first: bool,
    read: impl Fn() -> bool + 'static,
    sync: Option<Signal<bool>>,
) {
    let el2 = el.clone();
    if tag == "dialog" && name == "open" {
        if let Some(sig) = sync {
            let id = el.id();
            delegated::add_direct(
                scope,
                el.id(),
                "close",
                DirectHandler::Plain(Rc::new(move || {
                    if !bridge::has_attr(id, "open") && sig.get_untracked() {
                        sig.set(false);
                    }
                })),
            );
        }
        let _ = Effect::new_in(scope, move || {
            bridge::set_dialog_open(el2.id(), read());
        });
    } else {
        let name = name.to_string();
        let mut first = guard_first;
        let _ = Effect::new_in(scope, move || {
            let on = read();
            let is_first = first;
            first = false;
            bridge::set_bool_attr(el2.id(), &name, on, is_first);
        });
    }
}

type DynClassState = Rc<RefCell<Vec<(String, bool)>>>;
type DynStyleState = Rc<RefCell<Vec<(String, String)>>>;

// Shared class/style re-apply state for one dynamic attribute binding.
#[derive(Clone)]
struct DynAttrReapply {
    class_state: Option<DynClassState>,
    style_state: Option<DynStyleState>,
}

impl DynAttrReapply {
    fn for_attr(
        name: &str,
        class_state: &Option<DynClassState>,
        style_state: &Option<DynStyleState>,
    ) -> Self {
        let class_state = (name == "class").then(|| class_state.clone()).flatten();
        let style_state = (name == "style").then(|| style_state.clone()).flatten();
        Self {
            class_state,
            style_state,
        }
    }

    fn reapply_extras(&self, el_id: u32) {
        if let Some(state) = &self.class_state {
            for (cls, active) in state.borrow().iter() {
                if *active {
                    bridge::toggle_class(el_id, cls, true);
                }
            }
        }
        if let Some(state) = &self.style_state {
            for (prop, val) in state.borrow().iter() {
                if !val.is_empty() {
                    bridge::set_style(el_id, prop, val);
                }
            }
        }
    }

    fn apply(&self, el_id: u32, name: &str, v: &str, is_first: bool) {
        if bridge::set_attr(el_id, name, v, is_first) {
            self.reapply_extras(el_id);
        }
    }

    fn apply_opt(&self, el_id: u32, name: &str, v: Option<&str>, is_first: bool) {
        match v {
            Some(s) => self.apply(el_id, name, s, is_first),
            None => {
                if bridge::remove_attr(el_id, name) {
                    self.reapply_extras(el_id);
                }
            }
        }
    }
}

/// Always-linked minimal path: static attributes + delegated `on:click`.
/// Dynamic attributes, `class:`, `style:`, `node_ref`, `on:mount`, and direct
/// DOM event listeners are dispatched via lazy hooks so unused code is stripped.
pub(super) fn wire_element_bindings(
    backend: &WebDom,
    el: &ArenaRef,
    e: &Element,
    scope: Scope,
    set_static_attrs: bool,
) {
    let el_id = el.id();
    let mut is_spa_link = if !set_static_attrs && e.on_click.is_some() {
        bridge::has_attr(el_id, "data-lumivy-link")
    } else {
        false
    };
    for (name, value) in &e.attrs {
        if name == "data-lumivy-link" {
            is_spa_link = true;
        }
        if set_static_attrs {
            match value {
                AttrValue::Static(s) => {
                    bridge::set_attr(el_id, name, s, false);
                }
                AttrValue::StaticStr(s) => {
                    bridge::set_attr(el_id, name, s, false);
                }
                AttrValue::StaticBool(on) if *on || is_aria_bool_attr(name) => {
                    bridge::set_bool_attr(el_id, name, *on, false);
                }
                _ => {}
            }
        }
    }
    if let Some(handler) = &e.on_click {
        delegated::register(scope, el_id, is_spa_link, Rc::clone(handler));
    }
    hooks::call_rich_bindings(backend, el, e, scope, set_static_attrs);
    hooks::call_direct_events(el, e, scope);
}

pub(super) fn wire_rich_bindings_impl(
    backend: &WebDom,
    el: &ArenaRef,
    e: &Element,
    scope: Scope,
    set_static_attrs: bool,
) {
    let is_dyn_attr = |n: &str, v: &AttrValue| {
        matches!(
            v,
            AttrValue::Bound(_) | AttrValue::Dynamic(_) | AttrValue::DynamicOption(_)
        ) && ((n == "class" && !e.dyn_classes.is_empty())
            || (n == "style" && !e.dyn_styles.is_empty()))
    };
    let has_dyn_class = e
        .attrs
        .iter()
        .any(|(n, v)| is_dyn_attr(n, v) && n == "class");
    let has_dyn_style = e
        .attrs
        .iter()
        .any(|(n, v)| is_dyn_attr(n, v) && n == "style");
    let dyn_class_state: Option<DynClassState> = has_dyn_class.then(|| {
        Rc::new(RefCell::new(
            e.dyn_classes
                .iter()
                .map(|(cls, _)| (cls.clone(), false))
                .collect(),
        ))
    });
    let dyn_style_state: Option<DynStyleState> = has_dyn_style.then(|| {
        Rc::new(RefCell::new(
            e.dyn_styles
                .iter()
                .map(|(prop, _)| (prop.clone(), String::new()))
                .collect(),
        ))
    });
    for (name, value) in &e.attrs {
        match value {
            AttrValue::BoundBool(sig) => {
                let sig = *sig;
                bind_bool_attr(
                    el,
                    &e.tag,
                    name,
                    scope,
                    !set_static_attrs,
                    move || sig.get(),
                    Some(sig),
                );
            }
            AttrValue::DynamicBool(f) => {
                let f = f.clone();
                bind_bool_attr(
                    el,
                    &e.tag,
                    name,
                    scope,
                    !set_static_attrs,
                    move || f(),
                    None,
                );
            }
            AttrValue::Bound(sig) => {
                let sig = *sig;
                let el2 = el.clone();
                let name = name.clone();
                let reapply = DynAttrReapply::for_attr(&name, &dyn_class_state, &dyn_style_state);
                let mut first = !set_static_attrs;
                let _ = Effect::new_in(scope, move || {
                    let is_first = first;
                    first = false;
                    sig.with(|v| reapply.apply(el2.id(), &name, v, is_first));
                });
            }
            AttrValue::Dynamic(dt) => {
                let dt = dt.clone();
                let el2 = el.clone();
                let name = name.clone();
                let reapply = DynAttrReapply::for_attr(&name, &dyn_class_state, &dyn_style_state);
                let mut buf = String::new();
                let mut first = !set_static_attrs;
                let _ = Effect::new_in(scope, move || {
                    let is_first = first;
                    first = false;
                    buf.clear();
                    dt.fmt_tracked(&mut buf);
                    reapply.apply(el2.id(), &name, &buf, is_first);
                });
            }
            AttrValue::DynamicOption(f) => {
                let f = f.clone();
                let el2 = el.clone();
                let name = name.clone();
                let reapply = DynAttrReapply::for_attr(&name, &dyn_class_state, &dyn_style_state);
                let mut first = !set_static_attrs;
                let _ = Effect::new_in(scope, move || {
                    let is_first = first;
                    first = false;
                    let val = f();
                    reapply.apply_opt(el2.id(), &name, val.as_deref(), is_first);
                });
            }
            AttrValue::Static(_)
            | AttrValue::StaticStr(_)
            | AttrValue::StaticBool(_)
            | AttrValue::Omitted => {}
            _ => {}
        }
    }

    for (idx, (cls, cond)) in e.dyn_classes.iter().enumerate() {
        let cls = cls.clone();
        let cond = cond.clone();
        let el2 = el.clone();
        let state = dyn_class_state.clone();
        let mut prev = if set_static_attrs { Some(false) } else { None };
        let _ = Effect::new_in(scope, move || {
            let active = cond();
            if let Some(state) = &state {
                state.borrow_mut()[idx].1 = active;
            }
            if prev != Some(active) {
                prev = Some(active);
                bridge::toggle_class(el2.id(), &cls, active);
            }
        });
    }

    for (idx, (prop, val_fn)) in e.dyn_styles.iter().enumerate() {
        let prop = prop.clone();
        let val_fn = val_fn.clone();
        let el2 = el.clone();
        let state = dyn_style_state.clone();
        let _ = Effect::new_in(scope, move || {
            let v = val_fn();
            bridge::set_style(el2.id(), &prop, &v);
            if let Some(state) = &state {
                state.borrow_mut()[idx].1 = v;
            }
        });
    }

    if let Some(nr) = &e.node_ref {
        nr.set_raw(Rc::new(el.clone()));
        let nr_drop = nr.clone();
        scope.on_cleanup(move || nr_drop.clear());
    }
    if let Some(cb) = &e.on_mount {
        backend.queue_mount(cb.clone());
    }
}

pub(super) fn wire_direct_events_impl(el: &ArenaRef, e: &Element, scope: Scope) {
    let el_id = el.id();
    if let Some(handler) = &e.on_input {
        delegated::add_direct(scope, el_id, "input", DirectHandler::Input(handler.clone()));
    }
    if let Some(handler) = &e.on_submit {
        delegated::add_direct(
            scope,
            el_id,
            "submit",
            DirectHandler::Submit(handler.clone()),
        );
    }
    if let Some(handler) = &e.on_change {
        delegated::add_direct(
            scope,
            el_id,
            "change",
            DirectHandler::Change(handler.clone()),
        );
    }
    if let Some(handler) = &e.on_keydown {
        delegated::add_direct(
            scope,
            el_id,
            "keydown",
            DirectHandler::Keydown(handler.clone()),
        );
    }
    if let Some(handler) = &e.on_blur {
        delegated::add_direct(scope, el_id, "blur", DirectHandler::Plain(handler.clone()));
    }
    if let Some(handler) = &e.on_focus {
        delegated::add_direct(scope, el_id, "focus", DirectHandler::Plain(handler.clone()));
    }
    for (name, handler) in &e.events {
        delegated::add_direct(scope, el_id, name, DirectHandler::Custom(handler.clone()));
    }
}
