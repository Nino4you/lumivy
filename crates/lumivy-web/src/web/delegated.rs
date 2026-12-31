use super::bridge;
use super::event::{with_dom_event, WebEvent};
use super::hooks;
use lumivy_core::{__Buf, __FastCell, Scope};
use lumivy_view::EventHandler;
use std::cell::Cell;
use std::rc::Rc;
use wasm_bindgen::closure::Closure;

// 32-bit packed click ID layout:
//   bits  0..20 = slot index (1..=1_048_575; 0 = none)
//   bits 20..32 = 12-bit generation (1..=4095, wraps skipping 0)
const IDX_BITS: u32 = 20;
const IDX_MASK: u32 = (1 << IDX_BITS) - 1;
const GEN_MASK: u32 = (1 << (32 - IDX_BITS)) - 1;

#[inline]
fn pack_id(idx: u32, gen: u16) -> u32 {
    ((gen as u32) << IDX_BITS) | (idx & IDX_MASK)
}

#[inline]
fn unpack_id(packed: u32) -> (usize, u16) {
    ((packed & IDX_MASK) as usize, (packed >> IDX_BITS) as u16)
}

#[inline]
fn bump_gen(gen: u16) -> u16 {
    let next = (gen.wrapping_add(1)) & (GEN_MASK as u16);
    if next == 0 {
        1
    } else {
        next
    }
}

struct ClickEntry {
    scope: Scope,
    is_spa_link: bool,
    handler: Rc<dyn Fn()>,
}

struct ClickSlot {
    gen: u16,
    next_in_owner: u32,
    entry: Option<ClickEntry>,
}

struct ClickRegistry {
    entries: __Buf<ClickSlot>,
    free: __Buf<u32>,
}

impl ClickRegistry {
    const fn new() -> Self {
        Self {
            entries: __Buf::new(),
            free: __Buf::new(),
        }
    }
}

pub(super) enum DirectHandler {
    Input(Rc<dyn Fn(String)>),
    Submit(Rc<dyn Fn()>),
    Change(Rc<dyn Fn(String)>),
    Keydown(Rc<dyn Fn(String)>),
    Plain(Rc<dyn Fn()>),
    Custom(EventHandler),
}

struct DirectRegistry {
    entries: __Buf<Option<DirectHandler>>,
    free: __Buf<u32>,
}

impl DirectRegistry {
    const fn new() -> Self {
        Self {
            entries: __Buf::new(),
            free: __Buf::new(),
        }
    }
}

lumivy_core::__local_storage! {
    static DISPATCH_INIT: Cell<bool> = const { Cell::new(false) };
}
lumivy_core::__local_storage! {
    static CLICK_INSTALLED: Cell<bool> = const { Cell::new(false) };
}
lumivy_core::__local_storage! {
    static REGISTRY: __FastCell<ClickRegistry> = const { __FastCell::new(ClickRegistry::new()) };
}
lumivy_core::__local_storage! {
    static DIRECT: __FastCell<DirectRegistry> = const { __FastCell::new(DirectRegistry::new()) };
}

fn dispatch_click(packed: u32) {
    let (idx, gen) = unpack_id(packed);
    let item = REGISTRY.with(|reg| {
        let reg = reg.borrow();
        let slot = reg.entries.get(idx)?;
        if slot.gen != gen {
            return None;
        }
        let entry = slot.entry.as_ref()?;
        if entry.scope.is_disposed() {
            return None;
        }
        Some((entry.is_spa_link, Rc::clone(&entry.handler)))
    });
    let Some((is_spa_link, handler)) = item else {
        return;
    };
    if let Some(wrap) = hooks::current_event_wrap() {
        wrap(is_spa_link, &*handler);
    } else {
        if is_spa_link && !bridge::ev_take_link() {
            return;
        }
        handler();
    }
}

pub(super) fn dispatch_direct_impl(id: u32) {
    let handler = DIRECT.with(|reg| {
        let reg = reg.borrow();
        let h = reg.entries.get(id as usize)?.as_ref()?;
        Some(match h {
            DirectHandler::Input(f) => DirectHandler::Input(Rc::clone(f)),
            DirectHandler::Submit(f) => DirectHandler::Submit(Rc::clone(f)),
            DirectHandler::Change(f) => DirectHandler::Change(Rc::clone(f)),
            DirectHandler::Keydown(f) => DirectHandler::Keydown(Rc::clone(f)),
            DirectHandler::Plain(f) => DirectHandler::Plain(Rc::clone(f)),
            DirectHandler::Custom(f) => DirectHandler::Custom(Rc::clone(f)),
        })
    });
    let Some(handler) = handler else {
        return;
    };
    match handler {
        DirectHandler::Input(h) => {
            if let Some(val) = bridge::ev_target_value() {
                with_dom_event(|| h(val));
            }
        }
        DirectHandler::Submit(h) => {
            bridge::ev_prevent_default();
            with_dom_event(|| h());
        }
        DirectHandler::Change(h) => {
            if let Some(val) = bridge::ev_target_value() {
                let checked = bridge::ev_target_checked();
                with_dom_event(|| {
                    lumivy_view::__view_convert::with_event_checked(checked, || h(val))
                });
            }
        }
        DirectHandler::Keydown(h) => {
            if let Some(key) = bridge::ev_key() {
                with_dom_event(|| h(key));
            }
        }
        DirectHandler::Plain(h) => {
            with_dom_event(|| h());
        }
        DirectHandler::Custom(h) => {
            let lev = lumivy_view::Event::new(WebEvent::new());
            lumivy_view::event::with_current_event(&lev, || h(&lev));
        }
    }
}

#[cold]
fn install_dispatcher() {
    if DISPATCH_INIT.with(Cell::get) {
        return;
    }
    DISPATCH_INIT.with(|c| c.set(true));
    let cb = Closure::wrap(Box::new(|kind: u32, id: u32| {
        lumivy_core::__turn(|| {
            if kind == 0 {
                dispatch_click(id);
            } else {
                hooks::call_direct_dispatch(id);
            }
        });
    }) as Box<dyn FnMut(u32, u32)>);
    bridge::init_dispatcher(cb.as_ref());
    cb.forget();
}

#[inline]
fn ensure_click_installed() {
    if CLICK_INSTALLED.with(Cell::get) {
        return;
    }
    CLICK_INSTALLED.with(|c| c.set(true));
    install_dispatcher();
    bridge::ensure_click_listener();
    #[cfg(feature = "split")]
    super::split::watch_preload();
}

fn alloc_slot(
    scope: Scope,
    is_spa_link: bool,
    handler: Rc<dyn Fn()>,
    next_in_owner: u32,
) -> (u32, u32) {
    ensure_click_installed();
    REGISTRY.with(|reg| {
        let mut reg = reg.borrow_mut();
        if reg.entries.is_empty() {
            reg.entries.push(ClickSlot {
                gen: 0,
                next_in_owner: 0,
                entry: None,
            });
        }
        let entry = Some(ClickEntry {
            scope,
            is_spa_link,
            handler,
        });
        if let Some(idx) = reg.free.pop() {
            // SAFETY: free slots are indices of `entries`, which never shrinks.
            let slot = unsafe { reg.entries.get_unchecked_mut(idx as usize) };
            slot.next_in_owner = next_in_owner;
            slot.entry = entry;
            (pack_id(idx, slot.gen), idx)
        } else {
            let idx = reg.entries.len() as u32;
            debug_assert!(idx <= IDX_MASK, "click registry overflow");
            reg.entries.push(ClickSlot {
                gen: 1,
                next_in_owner,
                entry,
            });
            (pack_id(idx, 1), idx)
        }
    })
}

pub(super) fn release_id(packed: u32) {
    let (idx, gen) = unpack_id(packed);
    let _ = REGISTRY.try_with(|reg| {
        let mut reg = reg.borrow_mut();
        if let Some(slot) = reg.entries.get_mut(idx) {
            if slot.gen == gen {
                slot.entry = None;
                slot.next_in_owner = 0;
                slot.gen = bump_gen(slot.gen);
                reg.free.push(idx as u32);
            }
        }
    });
}

/// Allocate a click handler linked to a template row's arena root.
pub(super) fn register_owned(
    scope: Scope,
    is_spa_link: bool,
    handler: Rc<dyn Fn()>,
    prev_head: u32,
) -> (u32, u32) {
    alloc_slot(scope, is_spa_link, handler, prev_head)
}

/// Allocate a click handler owned by `scope`.
pub(super) fn register_scoped_id(scope: Scope, is_spa_link: bool, handler: Rc<dyn Fn()>) -> u32 {
    let (packed, _) = alloc_slot(scope, is_spa_link, handler, 0);
    scope.on_cleanup(move || release_id(packed));
    packed
}

/// Release an entire linked chain of row-owned click handlers in one borrow.
pub(super) fn release_owned_chain(mut head_idx: u32) {
    if head_idx == 0 {
        return;
    }
    let _ = REGISTRY.try_with(|reg| {
        let mut reg = reg.borrow_mut();
        while head_idx != 0 {
            let Some(slot) = reg.entries.get_mut(head_idx as usize) else {
                break;
            };
            let next = slot.next_in_owner;
            slot.next_in_owner = 0;
            slot.entry = None;
            slot.gen = bump_gen(slot.gen);
            reg.free.push(head_idx);
            head_idx = next;
        }
    });
}

pub(super) fn register(scope: Scope, el_id: u32, is_spa_link: bool, handler: Rc<dyn Fn()>) {
    let packed = register_scoped_id(scope, is_spa_link, handler);
    bridge::set_click_id(el_id, packed);
}

pub(super) fn add_direct(scope: Scope, el_id: u32, event: &str, handler: DirectHandler) {
    hooks::enable_direct_dispatch();
    install_dispatcher();
    let hid = DIRECT.with(|reg| {
        let mut reg = reg.borrow_mut();
        if let Some(idx) = reg.free.pop() {
            reg.entries[idx as usize] = Some(handler);
            idx
        } else {
            let idx = reg.entries.len() as u32;
            reg.entries.push(Some(handler));
            idx
        }
    });
    let lid = bridge::listen(el_id, event, hid);
    scope.on_cleanup(move || {
        bridge::unlisten(lid);
        let _ = DIRECT.try_with(|reg| {
            let mut reg = reg.borrow_mut();
            if let Some(slot) = reg.entries.get_mut(hid as usize) {
                *slot = None;
                reg.free.push(hid);
            }
        });
    });
}
