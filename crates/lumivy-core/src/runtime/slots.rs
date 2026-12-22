use super::Runtime;
use crate::__Buf;
use std::alloc::Layout;
use std::any::{Any, TypeId};
use std::cell::{Cell, UnsafeCell};
use std::rc::Rc;

pub(crate) type CompKey = u64;
pub(crate) type ScopeKey = u64;

pub(crate) const NONE_KEY: u64 = 0;
pub(crate) const SPILLED_KEY: u64 = u64::MAX;

pub(crate) const FLAG_RUNNING: u8 = 1 << 0;
pub(crate) const FLAG_IS_COMPUTED: u8 = 1 << 1;
pub(crate) const FLAG_IN_EFFECT_QUEUE: u8 = 1 << 2;
pub(crate) const FLAG_IN_PENDING_COMP: u8 = 1 << 3;
pub(crate) const FLAG_SCOPE_OWNED: u8 = 1 << 5;
/// Created other computations while running, so it may dispose them.
pub(crate) const FLAG_IS_OWNER: u8 = 1 << 4;

/// Packed runtime state bit layout (single `Cell<u32>`):
/// - bit 0: `flushing`
/// - bits 1..15: `prop_depth` (step `STATE_PROP_UNIT`)
/// - bits 16..31: `batch_depth` (step `STATE_BATCH_UNIT`)
///
/// `state == 0` iff `!flushing && prop_depth == 0 && batch_depth == 0`.
pub(crate) const STATE_FLUSHING: u32 = 1;
pub(crate) const STATE_PROP_UNIT: u32 = 1 << 1;
pub(crate) const STATE_PROP_MASK: u32 = 0xFFFE;
pub(crate) const STATE_BATCH_UNIT: u32 = 1 << 16;

pub(crate) const BORROW_PLAIN_BIT: u32 = 1 << 31;
pub(crate) const BORROW_MUT_BIT: u32 = 1 << 30;
pub(crate) const BORROW_COUNT_MASK: u32 = (1 << 30) - 1;

#[cfg_attr(not(target_arch = "wasm32"), inline(always))]
pub(crate) fn pack_key(idx: u32, gen: u32) -> u64 {
    ((gen as u64) << 32) | (idx as u64)
}

#[cfg_attr(not(target_arch = "wasm32"), inline(always))]
pub(crate) fn unpack_key(key: u64) -> (usize, u32) {
    ((key & 0xFFFF_FFFF) as usize, (key >> 32) as u32)
}

#[cfg(all(target_arch = "wasm32", not(debug_assertions)))]
#[cold]
#[inline(never)]
pub(crate) fn trap_wasm() -> ! {
    core::arch::wasm32::unreachable()
}

/// Hot computation slot, 40 bytes on 64-bit.
/// Direct `(call, data)` avoids vtable pointer chase on every notification.
/// Cold metadata (`owner_scope`, `drop_fn`, `known_sigs`) lives in parallel `CompMeta`.
pub(crate) struct CompSlot {
    pub(crate) call: Option<unsafe fn(*mut ())>,
    pub(crate) data: *mut (),
    pub(crate) run_scope: ScopeKey,
    pub(crate) gen: u32,
    pub(crate) flags: u8,
    pub(crate) seq: CompSeq,
    #[cfg(target_arch = "wasm32")]
    pub(crate) owner_scope: ScopeKey,
    #[cfg(target_arch = "wasm32")]
    pub(crate) drop_fn: Option<unsafe fn(*mut ())>,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<CompSlot>() == 40);

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct CompMeta {
    pub(crate) owner_scope: ScopeKey,
    pub(crate) drop_fn: Option<unsafe fn(*mut ())>,
    pub(crate) known_sigs: [u64; 4],
}

#[cfg(not(target_arch = "wasm32"))]
impl CompMeta {
    #[inline(always)]
    pub(crate) fn has_known_sig(&self, sig_id: u64) -> bool {
        let k = &self.known_sigs;
        k[0] == sig_id || k[1] == sig_id || k[2] == sig_id || k[3] == sig_id
    }

    #[inline(always)]
    pub(crate) fn record_known_sig(&mut self, sig_id: u64) {
        if self.has_known_sig(sig_id) {
            return;
        }
        for slot in &mut self.known_sigs {
            if *slot == 0 {
                *slot = sig_id;
                return;
            }
        }
    }
}

pub(crate) struct ScopeSlot {
    pub(crate) gen: u32,
    /// Head of this scope's context chain in `Runtime::contexts` (index + 1, 0 = none).
    pub(crate) ctx_head: u32,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) inline_comp_len: u8,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) inline_comps: [CompKey; 4],
    pub(crate) parent: ScopeKey,
    pub(crate) is_run_scope: bool,
    pub(crate) comps: __Buf<CompKey>,
    pub(crate) children: __Buf<ScopeKey>,
    pub(crate) cleanups: __Buf<Box<dyn FnOnce()>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) signals: Vec<usize>,
    #[cfg(target_arch = "wasm32")]
    pub(crate) signals: __Buf<SignalDrop>,
}

impl ScopeSlot {
    #[inline]
    pub(crate) fn push_comp(&mut self, key: CompKey) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let n = self.inline_comp_len as usize;
            if n < self.inline_comps.len() {
                self.inline_comps[n] = key;
                self.inline_comp_len = (n + 1) as u8;
                return;
            }
        }
        self.comps.push(key);
    }
}

/// One provided context value. Entries of a scope form a singly linked chain
/// (`next` = index + 1, 0 = end); freed entries are chained the same way.
pub(crate) struct ContextEntry {
    pub(crate) tid: TypeId,
    pub(crate) val: Option<Rc<dyn Any>>,
    pub(crate) next: u32,
}

/// Creation order of a computation. A computation is always older than what it
/// creates.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) type CompSeq = u64;
#[cfg(target_arch = "wasm32")]
pub(crate) type CompSeq = u32;

pub(crate) struct CursorQueue {
    items: __Buf<CompKey>,
    head: usize,
    /// Newest computation in the queue; only kept by [`push_effect`](Self::push_effect).
    last: CompSeq,
}

impl CursorQueue {
    pub(crate) const fn new() -> Self {
        Self {
            items: __Buf::new(),
            head: 0,
            last: 0,
        }
    }

    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    pub(crate) fn is_empty(&self) -> bool {
        self.head >= self.items.len()
    }

    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    pub(crate) fn push(&mut self, key: CompKey) {
        self.items.push(key);
    }

    /// Queue the effect in `comps[idx]`. One that created computations goes in
    /// front of everything newer, so it can dispose them before they run.
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    pub(crate) fn push_effect(&mut self, comps: &__Buf<CompSlot>, idx: usize, key: CompKey) {
        self.items.push(key);
        let slot = unsafe { comps.get_unchecked(idx) };
        if slot.seq >= self.last {
            self.last = slot.seq;
        } else if slot.flags & FLAG_IS_OWNER != 0 {
            self.move_forward(comps, slot.seq);
        }
    }

    /// Move the last entry in front of the first one newer than `seq`.
    #[cold]
    #[inline(never)]
    fn move_forward(&mut self, comps: &__Buf<CompSlot>, seq: CompSeq) {
        // Safety: indexes stay below `len`, and computation slots are never
        // removed. Stale keys may misplace themselves but are skipped anyway.
        unsafe {
            let last = self.items.len() - 1;
            let items = self.items.as_mut_ptr();
            let key = *items.add(last);
            let mut at = self.head;
            while at < last && comps.get_unchecked(unpack_key(*items.add(at)).0).seq < seq {
                at += 1;
            }
            std::ptr::copy(items.add(at), items.add(at + 1), last - at);
            *items.add(at) = key;
        }
    }

    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    pub(crate) fn pop(&mut self) -> Option<CompKey> {
        if self.head >= self.items.len() {
            return None;
        }
        let key = unsafe { *self.items.get_unchecked(self.head) };
        self.head += 1;
        if self.head == self.items.len() {
            self.items.clear();
            self.head = 0;
            self.last = 0;
        }
        Some(key)
    }
}

/// Header for every signal allocation. Sized to 56 bytes on 64-bit so scalar
/// `SignalBox<T>` (e.g. `u32`, `u64`, `bool`, `f64`) fits in one 64-byte cache line.
#[repr(C)]
pub(crate) struct SignalHeader {
    pub(crate) rt: *const Runtime,
    /// Unique per signal; 0 once freed. The low half is the handle generation.
    pub(crate) sig_id: Cell<u64>,
    pub(crate) sub0: Cell<CompKey>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) sub1: Cell<CompKey>,
    // Boxed so the inline header stays <= 56 B (1 cache line for scalar signals).
    #[allow(clippy::box_collection)]
    pub(crate) many_subs: UnsafeCell<Option<Box<__Buf<CompKey>>>>,
    pub(crate) borrow: Cell<u32>,
    /// Low bits: active capture pins. Top bit: owner scope was disposed
    /// while pinned; the last unpin drops the allocation.
    pub(crate) pins: Cell<u32>,
    /// Index of this box's layout in `Runtime::signal_pools`.
    pub(crate) pool: u32,
}

pub(crate) const SIGNAL_DETACHED: u32 = 1 << 31;
pub(crate) const SIGNAL_PIN_MASK: u32 = !SIGNAL_DETACHED;

#[repr(C)]
pub(crate) struct SignalBox<T> {
    pub(crate) header: SignalHeader,
    pub(crate) value: UnsafeCell<T>,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<SignalBox<u64>>() <= 64);

pub(crate) type SignalDrop = (*mut SignalHeader, unsafe fn(*mut SignalHeader));

/// Drop only the value of a signal. Its box stays allocated so stale handles
/// can still check the header.
pub(crate) unsafe fn drop_signal_value<T>(ptr: *mut SignalHeader) {
    let value = std::ptr::addr_of!((*(ptr as *mut SignalBox<T>)).value) as *mut T;
    std::ptr::drop_in_place(value);
}

/// Freed signal boxes of one layout, reused by the next signals of that layout.
pub(crate) struct SignalPool {
    pub(crate) layout: Layout,
    pub(crate) free: __Buf<*mut SignalHeader>,
}

pub(crate) struct PropGuard<'a>(pub(crate) &'a Runtime);

impl Drop for PropGuard<'_> {
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    fn drop(&mut self) {
        self.0.state.set(self.0.state.get() - STATE_PROP_UNIT);
    }
}
