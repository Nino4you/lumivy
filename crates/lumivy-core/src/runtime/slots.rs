use super::Runtime;
use crate::__Buf;
use std::alloc::Layout;
use std::any::{Any, TypeId};
use std::cell::{Cell, UnsafeCell};
use std::rc::Rc;

pub(crate) type CompKey = u64;
pub(crate) type ScopeKey = u64;

pub(crate) const NONE_KEY: u64 = 0;

pub(crate) const FLAG_RUNNING: u32 = 1 << 0;
pub(crate) const FLAG_IS_COMPUTED: u32 = 1 << 1;
pub(crate) const FLAG_IN_EFFECT_QUEUE: u32 = 1 << 2;
/// A source changed.
pub(crate) const FLAG_DIRTY: u32 = 1 << 3;
/// Created other computations while running, so it may dispose them.
pub(crate) const FLAG_IS_OWNER: u32 = 1 << 4;
pub(crate) const FLAG_SCOPE_OWNED: u32 = 1 << 5;
/// A computed among the sources may change.
pub(crate) const FLAG_CHECK: u32 = 1 << 6;
/// The first source stays, whether the run reads it or not.
pub(crate) const FLAG_KEEP_FIRST: u32 = 1 << 7;
/// A computed among the sources went stale during the run.
pub(crate) const FLAG_MISSED: u32 = 1 << 8;
/// Disposed during its run; the slot is freed when the run ends.
pub(crate) const FLAG_DISPOSED: u32 = 1 << 9;
pub(crate) const FLAG_STALE: u32 = FLAG_DIRTY | FLAG_CHECK;

/// Bit 0 of `Runtime::state`: effects are being flushed. The rest counts
/// what holds effects back (`batch` and running computeds). A write runs
/// effects right away only if the state is 0.
pub(crate) const STATE_FLUSHING: u32 = 1;
pub(crate) const STATE_HOLD_UNIT: u32 = 1 << 1;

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
    #[cfg(not(panic = "unwind"))]
    let _ = super::RT.try_with(|rt| rt.reset_after_panic());
    core::arch::wasm32::unreachable()
}

/// Hot computation slot. While it is alive and not running, `call` is there.
/// Direct `(call, data)` avoids vtable pointer chase on every notification.
/// Cold metadata (`owner_scope`, `drop_fn`) lives in parallel `CompMeta`.
pub(crate) struct CompSlot {
    pub(crate) call: Option<unsafe fn(*mut ())>,
    pub(crate) data: *mut (),
    pub(crate) run_scope: ScopeKey,
    /// Where a computed keeps its value; null for effects.
    pub(crate) out: *const SignalHeader,
    pub(crate) seq: CompSeq,
    pub(crate) gen: u32,
    /// First source, see `links.rs`.
    pub(crate) deps_head: u32,
    /// As wide as `gen`: a narrower store followed by a wider load stalls.
    pub(crate) flags: u32,
    #[cfg(target_arch = "wasm32")]
    pub(crate) owner_scope: ScopeKey,
    #[cfg(target_arch = "wasm32")]
    pub(crate) drop_fn: Option<unsafe fn(*mut ())>,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<CompSlot>() == 56);

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct CompMeta {
    pub(crate) owner_scope: ScopeKey,
    pub(crate) drop_fn: Option<unsafe fn(*mut ())>,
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
    /// Slot indexes. An entry counts only while its slot has
    /// `FLAG_IN_EFFECT_QUEUE`, so stale ones do no harm.
    items: __Buf<u32>,
    head: usize,
    /// Newest computation in the queue.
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

    /// Queue an effect. One that created computations goes in front of
    /// everything newer, so it can dispose them before they run.
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    pub(crate) fn push_effect(
        &mut self,
        comps: &__Buf<CompSlot>,
        idx: u32,
        seq: CompSeq,
        is_owner: bool,
    ) {
        self.items.push(idx);
        if seq >= self.last {
            self.last = seq;
        } else if is_owner {
            self.move_forward(comps, seq);
        }
    }

    /// Move the last entry in front of the first one newer than `seq`.
    #[cold]
    #[inline(never)]
    fn move_forward(&mut self, comps: &__Buf<CompSlot>, seq: CompSeq) {
        // SAFETY: indexes stay below `len`, and computation slots are never
        // removed. Stale entries may misplace themselves but do nothing.
        unsafe {
            let last = self.items.len() - 1;
            let items = self.items.as_mut_ptr();
            let idx = *items.add(last);
            let mut at = self.head;
            while at < last && comps.get_unchecked(*items.add(at) as usize).seq < seq {
                at += 1;
            }
            std::ptr::copy(items.add(at), items.add(at + 1), last - at);
            *items.add(at) = idx;
        }
    }

    #[cfg(all(target_arch = "wasm32", not(panic = "unwind")))]
    pub(crate) fn contains(&self, idx: u32) -> bool {
        self.items
            .get(self.head..)
            .is_some_and(|rest| rest.contains(&idx))
    }

    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    pub(crate) fn pop(&mut self) -> Option<u32> {
        if self.head >= self.items.len() {
            return None;
        }
        // SAFETY: checked above.
        let idx = unsafe { *self.items.get_unchecked(self.head) };
        self.head += 1;
        if self.head == self.items.len() {
            self.items.clear();
            self.head = 0;
            self.last = 0;
        }
        Some(idx)
    }
}

/// Header for every signal allocation. Small enough that a scalar
/// `SignalBox<T>` (e.g. `u32`, `u64`, `bool`, `f64`) fits in one 64-byte cache line.
#[repr(C)]
pub(crate) struct SignalHeader {
    pub(crate) rt: *const Runtime,
    /// Unique per signal; 0 once freed. The low half is the handle generation.
    pub(crate) sig_id: Cell<u64>,
    /// Latest run that read this signal.
    pub(crate) stamp: Cell<u64>,
    /// Subscribers, see `links.rs`.
    pub(crate) subs_head: Cell<u32>,
    pub(crate) subs_tail: Cell<u32>,
    /// Slot index + 1 of the computed that writes this signal, or 0.
    pub(crate) source: Cell<u32>,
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
