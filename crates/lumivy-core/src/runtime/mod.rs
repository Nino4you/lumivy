mod links;
mod propagate;
mod slots;

use links::{Cursor, Link};
pub(crate) use propagate::FirstRun;
pub(crate) use slots::*;

use crate::{__Buf, __FastCell};
use std::alloc::Layout;
use std::any::{Any, TypeId};
#[cfg(not(target_arch = "wasm32"))]
use std::cell::RefCell;
use std::cell::{Cell, UnsafeCell};
use std::marker::PhantomPinned;
use std::ptr::{null, null_mut};
use std::rc::Rc;

#[cfg(target_arch = "wasm32")]
crate::__local_storage! {
    static CONTEXT_DROP_HOOK: Cell<Option<fn(&Runtime, u32)>> = const { Cell::new(None) };
}
#[cfg(target_arch = "wasm32")]
crate::__local_storage! {
    static RUN_SCOPE_DISPOSE_HOOK: Cell<Option<fn(&Runtime, ScopeKey)>> = const { Cell::new(None) };
}
#[cfg(target_arch = "wasm32")]
crate::__local_storage! {
    static COMP_DISPOSED_HOOK: Cell<Option<fn(&Runtime, usize)>> = const { Cell::new(None) };
}

#[cfg(target_arch = "wasm32")]
#[inline]
pub(crate) fn enable_context_hook() {
    CONTEXT_DROP_HOOK.with(|c| c.set(Some(Runtime::drop_contexts_impl)));
}

#[cfg(target_arch = "wasm32")]
#[inline]
pub(crate) fn enable_run_scope_dispose_hook() {
    RUN_SCOPE_DISPOSE_HOOK.with(|c| c.set(Some(Runtime::dispose_scope::<false>)));
}

#[cfg(target_arch = "wasm32")]
#[inline]
pub(crate) fn enable_comp_disposed_hook() {
    COMP_DISPOSED_HOOK.with(|c| c.set(Some(Runtime::finish_disposed_running_impl)));
}

// On wasm, panics abort without running destructors. Before trapping, repair
// the runtime fields a panic unwound past, so later writes flush again.
#[cfg(all(target_arch = "wasm32", not(panic = "unwind")))]
crate::__local_storage! {
    static PANIC_HOOK: Cell<bool> = const { Cell::new(false) };
}

#[cfg(all(target_arch = "wasm32", not(panic = "unwind")))]
#[cold]
#[inline(never)]
pub(crate) fn ensure_panic_hook() {
    PANIC_HOOK.with(|installed| {
        if installed.replace(true) {
            return;
        }
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = RT.try_with(|rt| rt.reset_after_panic());
            prev(info);
        }));
    });
}

unsafe fn call_closure<F: FnMut()>(ptr: *mut ()) {
    (&mut *(ptr as *mut F))()
}

unsafe fn drop_closure<F>(ptr: *mut ()) {
    drop(Box::from_raw(ptr as *mut F));
}

/// Runs every step of a disposal even if one panics, then passes the first
/// panic on. Does nothing where panics abort (wasm).
#[derive(Default)]
struct FirstPanic {
    #[cfg(panic = "unwind")]
    payload: Option<Box<dyn Any + Send>>,
}

impl FirstPanic {
    #[inline]
    fn catch(&mut self, f: impl FnOnce()) {
        #[cfg(panic = "unwind")]
        if let Err(p) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
            self.payload.get_or_insert(p);
        }
        #[cfg(not(panic = "unwind"))]
        f();
    }

    #[inline]
    fn resume(self) {
        #[cfg(panic = "unwind")]
        if let Some(p) = self.payload {
            std::panic::resume_unwind(p);
        }
    }
}

/// Hot fields are laid out contiguously at the top (`#[repr(C)]`) so `signal_single`,
/// `signal_diamond`, and `signal_batch` stay within 2 L1 cache lines.
#[repr(C)]
pub(crate) struct Runtime {
    // --- Hot cache line 1 ---
    pub(crate) state: Cell<u32>,
    pub(crate) current_comp: Cell<CompKey>,
    pub(crate) owner_comp: Cell<CompKey>,
    pub(crate) current_scope: Cell<ScopeKey>,
    pub(crate) comps: UnsafeCell<__Buf<CompSlot>>,
    // --- Hot cache line 2 ---
    pub(crate) effect_queue: UnsafeCell<CursorQueue>,
    pub(crate) links: UnsafeCell<__Buf<Link>>,
    /// See [`links::Cursor`].
    pub(crate) cursor: Cell<Cursor>,
    // Between two values that are saved together: one wide load right after
    // two narrow stores stalls.
    pub(crate) next_stamp: Cell<u64>,
    /// Number of the current run; 0 until it needs one.
    pub(crate) run_stamp: Cell<u64>,
    pub(crate) free_link: Cell<u32>,
    pub(crate) mark_stack: UnsafeCell<__Buf<u32>>,
    // --- Cold metadata ---
    pub(crate) ssr_scope: Cell<ScopeKey>,
    pub(crate) next_sig_id: Cell<u64>,
    pub(crate) next_comp_seq: Cell<CompSeq>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) comp_meta: UnsafeCell<__Buf<CompMeta>>,
    pub(crate) free_comps: UnsafeCell<__Buf<u32>>,
    pub(crate) scopes: __FastCell<__Buf<ScopeSlot>>,
    pub(crate) free_scopes: __FastCell<__Buf<u32>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) signal_drops: RefCell<Vec<Option<SignalDrop>>>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) free_signal_drops: RefCell<Vec<usize>>,
    pub(crate) signal_pools: __FastCell<__Buf<SignalPool>>,
    /// Signals whose release waits for a turn, borrow or pin to end.
    pub(crate) retired: __FastCell<__Buf<SignalDrop>>,
    pub(crate) turn_depth: Cell<u32>,
    pub(crate) contexts: __FastCell<__Buf<ContextEntry>>,
    pub(crate) free_context: Cell<u32>,
    /// Signals point back here, also while `drop` holds `&mut self`.
    _shared: PhantomPinned,
}

impl Runtime {
    pub(crate) const fn new() -> Self {
        Self {
            state: Cell::new(0),
            current_comp: Cell::new(NONE_KEY),
            owner_comp: Cell::new(NONE_KEY),
            current_scope: Cell::new(NONE_KEY),
            comps: UnsafeCell::new(__Buf::new()),
            effect_queue: UnsafeCell::new(CursorQueue::new()),
            links: UnsafeCell::new(__Buf::new()),
            cursor: Cell::new(Cursor::new(0, 0)),
            run_stamp: Cell::new(0),
            next_stamp: Cell::new(0),
            free_link: Cell::new(0),
            mark_stack: UnsafeCell::new(__Buf::new()),
            ssr_scope: Cell::new(NONE_KEY),
            next_sig_id: Cell::new(1),
            next_comp_seq: Cell::new(0),
            #[cfg(not(target_arch = "wasm32"))]
            comp_meta: UnsafeCell::new(__Buf::new()),
            free_comps: UnsafeCell::new(__Buf::new()),
            scopes: __FastCell::new(__Buf::new()),
            free_scopes: __FastCell::new(__Buf::new()),
            #[cfg(not(target_arch = "wasm32"))]
            signal_drops: RefCell::new(Vec::new()),
            #[cfg(not(target_arch = "wasm32"))]
            free_signal_drops: RefCell::new(Vec::new()),
            signal_pools: __FastCell::new(__Buf::new()),
            retired: __FastCell::new(__Buf::new()),
            turn_depth: Cell::new(0),
            contexts: __FastCell::new(__Buf::new()),
            free_context: Cell::new(0),
            _shared: PhantomPinned,
        }
    }

    /// Pointer to slot `idx`, valid until the next computation is created.
    #[inline(always)]
    pub(crate) fn slot(&self, idx: usize) -> *mut CompSlot {
        // SAFETY: see `links.rs`.
        unsafe { (*self.comps.get()).as_mut_ptr().add(idx) }
    }

    pub(crate) fn alloc_scope(&self) -> ScopeKey {
        let mut scopes = self.scopes.borrow_mut();
        self.alloc_scope_locked(&mut scopes)
    }

    pub(crate) fn alloc_scope_locked(&self, scopes: &mut __Buf<ScopeSlot>) -> ScopeKey {
        if let Some(idx) = self.free_scopes.borrow_mut().pop() {
            // SAFETY: free indexes come from this arena, which never shrinks.
            let slot = unsafe { scopes.get_unchecked_mut(idx as usize) };
            let mut next_gen = slot.gen.wrapping_add(1);
            if next_gen == 0 {
                next_gen = 1;
            }
            slot.gen = next_gen;
            slot.ctx_head = 0;
            #[cfg(not(target_arch = "wasm32"))]
            {
                slot.inline_comp_len = 0;
            }
            slot.parent = NONE_KEY;
            slot.is_run_scope = false;
            slot.comps.clear();
            slot.children.clear();
            slot.cleanups.clear();
            slot.signals.clear();
            pack_key(idx, next_gen)
        } else {
            let idx_usize = scopes.len();
            #[cfg(all(target_arch = "wasm32", not(debug_assertions)))]
            if idx_usize >= u32::MAX as usize {
                trap_wasm();
            }
            #[cfg(not(all(target_arch = "wasm32", not(debug_assertions))))]
            assert!(idx_usize < u32::MAX as usize, "scope arena overflow");
            let idx = idx_usize as u32;
            let gen = 1;
            scopes.push(ScopeSlot {
                gen,
                ctx_head: 0,
                #[cfg(not(target_arch = "wasm32"))]
                inline_comp_len: 0,
                #[cfg(not(target_arch = "wasm32"))]
                inline_comps: [NONE_KEY; 4],
                parent: NONE_KEY,
                is_run_scope: false,
                comps: __Buf::new(),
                children: __Buf::new(),
                cleanups: __Buf::new(),
                signals: __Buf::new(),
            });
            pack_key(idx, gen)
        }
    }

    #[inline]
    pub(crate) fn is_scope_alive(&self, key: ScopeKey) -> bool {
        if key == NONE_KEY {
            return false;
        }
        let (idx, gen) = unpack_key(key);
        self.scopes.borrow().get(idx).is_some_and(|s| s.gen == gen)
    }

    pub(crate) fn dispose_scope<const FREE_SIGNALS: bool>(&self, key: ScopeKey) {
        if key == NONE_KEY {
            return;
        }
        let (idx, gen) = unpack_key(key);

        // Fast path for leaf scopes (the common case for keyed list rows on native):
        // no children, no overflow comps, no cleanups, no contexts, no signal drops.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let fast_inline = {
                let mut scopes = self.scopes.borrow_mut();
                let Some(slot) = scopes.get_mut(idx) else {
                    return;
                };
                if slot.gen != gen {
                    return;
                }
                if slot.children.is_empty()
                    && slot.comps.is_empty()
                    && slot.cleanups.is_empty()
                    && slot.ctx_head == 0
                    && (!FREE_SIGNALS || slot.signals.is_empty())
                {
                    slot.gen = slot.gen.wrapping_add(1);
                    slot.parent = NONE_KEY;
                    let n = slot.inline_comp_len as usize;
                    let arr = slot.inline_comps;
                    slot.inline_comp_len = 0;
                    slot.signals.clear();
                    Some((arr, n))
                } else {
                    None
                }
            };
            if let Some((arr, n)) = fast_inline {
                for &k in arr[..n].iter().rev() {
                    self.dispose_comp(k);
                }
                self.free_scopes.borrow_mut().push(idx as u32);
                return;
            }
        }

        let (inline_arr, inline_len, children, comps, cleanups, signals, ctx_head) = {
            let mut scopes = self.scopes.borrow_mut();
            let Some(slot) = scopes.get_mut(idx) else {
                return;
            };
            if slot.gen != gen {
                return;
            }
            slot.gen = slot.gen.wrapping_add(1);
            slot.parent = NONE_KEY;
            #[cfg(not(target_arch = "wasm32"))]
            let (inline_arr, inline_len) = {
                let n = slot.inline_comp_len as usize;
                slot.inline_comp_len = 0;
                (slot.inline_comps, n)
            };
            #[cfg(target_arch = "wasm32")]
            let (inline_arr, inline_len) = ([NONE_KEY; 0], 0usize);
            let children = std::mem::take(&mut slot.children);
            let comps = std::mem::take(&mut slot.comps);
            let cleanups = std::mem::take(&mut slot.cleanups);
            let signals = if FREE_SIGNALS {
                std::mem::take(&mut slot.signals)
            } else {
                slot.signals.clear();
                __Buf::new()
            };
            let ctx_head = std::mem::take(&mut slot.ctx_head);
            (
                inline_arr, inline_len, children, comps, cleanups, signals, ctx_head,
            )
        };
        #[cfg(not(target_arch = "wasm32"))]
        let contexts = self.take_contexts(ctx_head);

        let mut panicked = FirstPanic::default();
        for c in children.into_iter().rev() {
            panicked.catch(|| self.dispose_scope::<FREE_SIGNALS>(c));
        }
        for k in comps.into_iter().rev() {
            panicked.catch(|| self.dispose_comp(k));
        }
        #[cfg(not(target_arch = "wasm32"))]
        for &k in inline_arr[..inline_len].iter().rev() {
            panicked.catch(|| self.dispose_comp(k));
        }
        #[cfg(target_arch = "wasm32")]
        let _ = (inline_arr, inline_len);
        for cb in cleanups.into_iter().rev() {
            panicked.catch(cb);
        }
        #[cfg(not(target_arch = "wasm32"))]
        drop(contexts);
        #[cfg(target_arch = "wasm32")]
        if ctx_head != 0 {
            if let Some(f) = CONTEXT_DROP_HOOK.with(Cell::get) {
                f(self, ctx_head);
            }
        }
        if FREE_SIGNALS {
            #[cfg(target_arch = "wasm32")]
            for entry in signals {
                self.retire_signal(entry);
            }
            #[cfg(not(target_arch = "wasm32"))]
            for sig_idx in signals {
                let entry = self
                    .signal_drops
                    .borrow_mut()
                    .get_mut(sig_idx)
                    .and_then(Option::take);
                if let Some(entry) = entry {
                    self.free_signal_drops.borrow_mut().push(sig_idx);
                    self.retire_signal(entry);
                }
            }
        }
        self.free_scopes.borrow_mut().push(idx as u32);
        panicked.resume();
    }

    /// Release a signal whose scope is gone, now or when its turn or borrow ends.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn retire_signal(&self, entry: SignalDrop) {
        if self.turn_depth.get() != 0 {
            self.retired.borrow_mut().push(entry);
            return;
        }
        if !self.retired.borrow().is_empty() {
            self.drain_retired();
        }
        self.release_signal(entry);
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn release_signal(&self, entry: SignalDrop) {
        let (ptr, drop_fn) = entry;
        // SAFETY: signal boxes are never deallocated while the runtime lives.
        let header = unsafe { &*ptr };
        let pins = header.pins.get();
        if pins & SIGNAL_PIN_MASK != 0 {
            header.pins.set(pins | SIGNAL_DETACHED);
        } else if header.borrow.get() & !BORROW_PLAIN_BIT != 0 {
            self.retired.borrow_mut().push(entry);
        } else {
            self.free_signal(ptr, drop_fn);
        }
    }

    /// Invalidate every handle, drop the value and keep the box for reuse.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn free_signal(
        &self,
        ptr: *mut SignalHeader,
        drop_fn: unsafe fn(*mut SignalHeader),
    ) {
        // SAFETY: signal boxes are never deallocated while the runtime lives.
        let header = unsafe { &*ptr };
        header.sig_id.set(0);
        self.detach_signal(header);
        // User code: runs without any runtime borrow.
        // SAFETY: `sig_id` is 0 now, so nobody else reads or drops the value.
        unsafe { drop_fn(ptr) };
        let mut pools = self.signal_pools.borrow_mut();
        // `get_mut` keeps the bounds-check panic text out of wasm bundles.
        if let Some(pool) = pools.get_mut(header.pool as usize) {
            pool.free.push(ptr);
        }
    }

    /// Allocate and register a signal box. The caller writes the value next,
    /// before anything else can run.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn alloc_signal(
        &self,
        layout: Layout,
        borrow: u32,
        drop_fn: unsafe fn(*mut SignalHeader),
        owner: Option<ScopeKey>,
    ) -> (*mut SignalHeader, u32) {
        #[cfg(all(target_arch = "wasm32", not(panic = "unwind")))]
        ensure_panic_hook();
        let (pool, reused) = {
            let mut pools = self.signal_pools.borrow_mut();
            let mut i = 0;
            loop {
                match pools.get_mut(i) {
                    Some(pool) if pool.layout == layout => break (i as u32, pool.free.pop()),
                    Some(_) => i += 1,
                    None => {
                        pools.push(SignalPool {
                            layout,
                            free: __Buf::new(),
                        });
                        break (i as u32, None);
                    }
                }
            }
        };
        let ptr = match reused {
            Some(ptr) => {
                // Only `Cell`s change: a caller further up the stack may
                // still hold a `&SignalHeader` to this box.
                // SAFETY: signal boxes are never deallocated while the runtime lives.
                let header = unsafe { &*ptr };
                header.borrow.set(borrow);
                header.pins.set(0);
                ptr
            }
            // SAFETY: `layout` is that of a `SignalBox`, which starts with the header
            // and is not zero-sized.
            None => unsafe {
                let ptr = std::alloc::alloc(layout) as *mut SignalHeader;
                if ptr.is_null() {
                    std::alloc::handle_alloc_error(layout);
                }
                ptr.write(SignalHeader {
                    rt: self,
                    sig_id: Cell::new(0),
                    stamp: Cell::new(0),
                    subs_head: Cell::new(0),
                    subs_tail: Cell::new(0),
                    source: Cell::new(0),
                    borrow: Cell::new(borrow),
                    pins: Cell::new(0),
                    pool,
                });
                ptr
            },
        };
        (ptr, self.register_signal_header(ptr, drop_fn, owner))
    }

    /// Release signals retired during a turn. Still borrowed ones are kept.
    #[cold]
    #[inline(never)]
    pub(crate) fn drain_retired(&self) {
        let entries = std::mem::take(&mut *self.retired.borrow_mut());
        for entry in entries {
            self.release_signal(entry);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[inline]
    fn take_contexts(&self, head: u32) -> Vec<Rc<dyn Any>> {
        if head == 0 {
            return Vec::new();
        }
        self.take_contexts_impl(head)
    }

    /// Free a scope's context chain. Values are returned so they drop outside the borrow.
    fn take_contexts_impl(&self, mut head: u32) -> __Buf<Rc<dyn Any>> {
        let mut out = __Buf::new();
        let mut all = self.contexts.borrow_mut();
        while head != 0 {
            // SAFETY: chain entries point into this arena, which never shrinks.
            let e = unsafe { all.get_unchecked_mut(head as usize - 1) };
            if let Some(v) = e.val.take() {
                out.push(v);
            }
            let next = e.next;
            e.next = self.free_context.replace(head);
            head = next;
        }
        out
    }

    #[cfg(target_arch = "wasm32")]
    fn drop_contexts_impl(&self, head: u32) {
        drop(self.take_contexts_impl(head));
    }

    /// Store `val` in a free context entry linked before `next`. Returns its handle.
    pub(crate) fn alloc_context(
        all: &mut __Buf<ContextEntry>,
        free: &Cell<u32>,
        tid: TypeId,
        val: Rc<dyn Any>,
        next: u32,
    ) -> u32 {
        let entry = ContextEntry {
            tid,
            val: Some(val),
            next,
        };
        let h = free.get();
        if h != 0 {
            let slot = &mut all[h as usize - 1];
            free.set(slot.next);
            *slot = entry;
            h
        } else {
            all.push(entry);
            all.len() as u32
        }
    }

    #[inline]
    pub(super) fn dispose_run_scope(&self, key: ScopeKey) {
        if key == NONE_KEY {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        {
            if let Some(f) = RUN_SCOPE_DISPOSE_HOOK.with(Cell::get) {
                f(self, key);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.dispose_scope::<false>(key);
        }
    }

    /// Resolve owner scope for a newly created computation when no explicit
    /// scope was passed: explicit `current_scope` (e.g. `scope.run(...)`)
    /// takes precedence, else the running computation's per-run scope, else None.
    pub(crate) fn resolve_owner_scope(&self) -> Option<ScopeKey> {
        let sc = self.current_scope.get();
        if sc != NONE_KEY {
            return Some(sc);
        }
        let comp = self.current_comp.get();
        let comp = if comp != NONE_KEY {
            comp
        } else {
            self.owner_comp.get()
        };
        if comp != NONE_KEY {
            let (idx, gen) = unpack_key(comp);
            // SAFETY: no other reference into the arena lives here; the index is checked.
            let existing = unsafe {
                let comps = &*self.comps.get();
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let meta = &*self.comp_meta.get();
                    comps
                        .get(idx)
                        .filter(|s| s.gen == gen)
                        .map(|s| (s.run_scope, meta[idx].owner_scope))
                }
                #[cfg(target_arch = "wasm32")]
                {
                    comps
                        .get(idx)
                        .filter(|s| s.gen == gen)
                        .map(|s| (s.run_scope, s.owner_scope))
                }
            };
            if let Some((run_sc, owner_sc)) = existing {
                if run_sc != NONE_KEY {
                    return Some(run_sc);
                }
                let new_sc = self.alloc_scope();
                let (new_idx, _) = unpack_key(new_sc);
                {
                    let mut scopes = self.scopes.borrow_mut();
                    if let Some(sc_slot) = scopes.get_mut(new_idx) {
                        sc_slot.parent = owner_sc;
                        sc_slot.is_run_scope = true;
                    }
                }
                // SAFETY: no other reference into the arena lives here; the index is checked.
                let attached = unsafe {
                    let comps = &mut *self.comps.get();
                    if let Some(slot) = comps.get_mut(idx) {
                        if slot.gen == gen {
                            slot.run_scope = new_sc;
                            true
                        } else {
                            false
                        }
                    } else {
                        false
                    }
                };
                if attached {
                    return Some(new_sc);
                }
                self.dispose_scope::<false>(new_sc);
            }
        }
        None
    }

    /// Where a context lookup starts: the active scope, else the per-run scope
    /// of the running computation, else that computation's owner.
    pub(crate) fn context_scope(&self) -> ScopeKey {
        let sc = self.current_scope.get();
        if sc != NONE_KEY {
            return sc;
        }
        let cur = self.current_comp.get();
        let comp = if cur != NONE_KEY {
            cur
        } else {
            self.owner_comp.get()
        };
        if comp == NONE_KEY || !self.is_alive(comp) {
            return NONE_KEY;
        }
        let (idx, _) = unpack_key(comp);
        // SAFETY: `comp` is alive, so its index is in both arenas.
        unsafe {
            let slot = (&*self.comps.get()).get_unchecked(idx);
            if slot.run_scope != NONE_KEY {
                return slot.run_scope;
            }
            #[cfg(target_arch = "wasm32")]
            return slot.owner_scope;
            #[cfg(not(target_arch = "wasm32"))]
            return (&*self.comp_meta.get()).get_unchecked(idx).owner_scope;
        }
    }

    /// Nearest non-ephemeral owner for signals created in a computation.
    /// Per-run scopes dispose without freeing signals, so backing signals
    /// belong to the durable scope above them.
    pub(crate) fn resolve_signal_owner(&self, scope: ScopeKey) -> ScopeKey {
        let mut sc = scope;
        loop {
            if sc == NONE_KEY {
                return NONE_KEY;
            }
            let (idx, gen) = unpack_key(sc);
            let scopes = self.scopes.borrow();
            let Some(slot) = scopes.get(idx).filter(|s| s.gen == gen) else {
                return NONE_KEY;
            };
            if !slot.is_run_scope {
                return sc;
            }
            sc = slot.parent;
        }
    }

    pub(crate) fn create_effect_in_scope<F: FnMut() + 'static>(
        &self,
        sc_key: ScopeKey,
        f: F,
    ) -> CompKey {
        let data = Box::into_raw(Box::new(f)) as *mut ();
        self.create_effect_in_scope_erased(sc_key, call_closure::<F>, data, drop_closure::<F>)
    }

    pub(crate) fn create_effect_auto<F: FnMut() + 'static>(&self, f: F) -> CompKey {
        let data = Box::into_raw(Box::new(f)) as *mut ();
        self.create_effect_auto_erased(call_closure::<F>, data, drop_closure::<F>)
    }

    fn create_effect_in_scope_erased(
        &self,
        sc_key: ScopeKey,
        call: unsafe fn(*mut ()),
        data: *mut (),
        drop_fn: unsafe fn(*mut ()),
    ) -> CompKey {
        let (idx, gen) = unpack_key(sc_key);
        let mut scopes = self.scopes.borrow_mut();
        if sc_key == NONE_KEY || !scopes.get(idx).is_some_and(|s| s.gen == gen) {
            drop(scopes);
            // SAFETY: `data` is the closure `drop_fn` was made for, and nobody else has it.
            unsafe { drop_fn(data) };
            return NONE_KEY;
        }
        let key = self.alloc_comp_erased(Some(call), data, Some(drop_fn), false, true, sc_key);
        // SAFETY: checked above; creating a computation adds no scopes.
        unsafe { scopes.get_unchecked_mut(idx) }.push_comp(key);
        drop(scopes);
        self.run_comp(key);
        key
    }

    fn create_effect_auto_erased(
        &self,
        call: unsafe fn(*mut ()),
        data: *mut (),
        drop_fn: unsafe fn(*mut ()),
    ) -> CompKey {
        if let Some(sc_key) = self.resolve_owner_scope() {
            return self.create_effect_in_scope_erased(sc_key, call, data, drop_fn);
        }
        let key = self.alloc_comp_erased(Some(call), data, Some(drop_fn), false, false, NONE_KEY);
        self.run_comp(key);
        key
    }

    pub(crate) fn on_change_in_comp<F: FnMut() + 'static>(
        &self,
        header: &SignalHeader,
        scope_key: ScopeKey,
        f: F,
    ) -> CompKey {
        let data = Box::into_raw(Box::new(f)) as *mut ();
        self.on_change_erased(
            header,
            scope_key,
            call_closure::<F>,
            data,
            drop_closure::<F>,
        )
    }

    fn on_change_erased(
        &self,
        header: &SignalHeader,
        scope_key: ScopeKey,
        call: unsafe fn(*mut ()),
        data: *mut (),
        drop_fn: unsafe fn(*mut ()),
    ) -> CompKey {
        let key = {
            let (idx, gen) = unpack_key(scope_key);
            let mut scopes = self.scopes.borrow_mut();
            if scope_key == NONE_KEY || !scopes.get(idx).is_some_and(|s| s.gen == gen) {
                drop(scopes);
                // SAFETY: `data` is the closure `drop_fn` was made for, and nobody else has it.
                unsafe { drop_fn(data) };
                return NONE_KEY;
            }
            let key =
                self.alloc_comp_erased(Some(call), data, Some(drop_fn), false, true, scope_key);
            // SAFETY: checked above; creating a computation adds no scopes.
            unsafe { scopes.get_unchecked_mut(idx) }.push_comp(key);
            key
        };
        // Readers of a stale computed would never be marked.
        self.refresh(header);
        let (idx, gen) = unpack_key(key);
        // SAFETY: see `links.rs`.
        unsafe {
            let slot = self.slot(idx);
            if (*slot).gen == gen {
                (*slot).flags |= FLAG_KEEP_FIRST;
                self.subscribe(header, idx, 0, 0);
            }
        }
        key
    }

    fn register_signal_header(
        &self,
        ptr: *mut SignalHeader,
        drop_fn: unsafe fn(*mut SignalHeader),
        owner: Option<ScopeKey>,
    ) -> u32 {
        let sig_id = self.next_sig_id.get();
        // Generation 0 marks a freed box, so skip ids whose low half is 0.
        let next_id = sig_id.wrapping_add(1);
        self.next_sig_id
            .set(next_id + u64::from(next_id as u32 == 0));
        // SAFETY: signal boxes are never deallocated while the runtime lives.
        unsafe { (*ptr).sig_id.set(sig_id) };
        let gen = sig_id as u32;
        let owner_sc = match owner {
            Some(sc) => {
                if sc != NONE_KEY && self.is_scope_alive(sc) {
                    sc
                } else {
                    NONE_KEY
                }
            }
            None => {
                let sc = self.current_scope.get();
                if sc != NONE_KEY && self.is_scope_alive(sc) {
                    sc
                } else {
                    self.ssr_scope.get()
                }
            }
        };
        // wasm: the runtime never drops, so only scope-owned signals are tracked,
        // directly in their scope slot.
        #[cfg(target_arch = "wasm32")]
        {
            if owner_sc == NONE_KEY {
                return gen;
            }
            let (idx, sc_gen) = unpack_key(owner_sc);
            let mut scopes = self.scopes.borrow_mut();
            if let Some(slot) = scopes.get_mut(idx).filter(|s| s.gen == sc_gen) {
                slot.signals.push((ptr, drop_fn));
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let entry = Some((ptr, drop_fn));
            let drop_idx = if let Some(idx) = self.free_signal_drops.borrow_mut().pop() {
                self.signal_drops.borrow_mut()[idx] = entry;
                idx
            } else {
                let mut drops = self.signal_drops.borrow_mut();
                let idx = drops.len();
                drops.push(entry);
                idx
            };
            if owner_sc != NONE_KEY {
                let (idx, sc_gen) = unpack_key(owner_sc);
                let mut scopes = self.scopes.borrow_mut();
                if let Some(slot) = scopes.get_mut(idx).filter(|s| s.gen == sc_gen) {
                    slot.signals.push(drop_idx);
                }
            }
        }
        gen
    }

    pub(crate) fn push_scope_cleanup(&self, scope_key: ScopeKey, cb: Box<dyn FnOnce()>) {
        let (idx, gen) = unpack_key(scope_key);
        let mut scopes = self.scopes.borrow_mut();
        if let Some(slot) = scopes.get_mut(idx) {
            if slot.gen == gen {
                slot.cleanups.push(cb);
                return;
            }
        }
        drop(scopes);
        drop(cb);
    }

    /// Slot for a computed without a body, and the owner of its signal. No
    /// slot if `owner`, or else the current owner, is disposed.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn alloc_computed(&self, owner: Option<ScopeKey>) -> (Option<CompKey>, ScopeKey) {
        let alloc =
            |owned, scope| self.alloc_comp_erased(None, null_mut(), None, true, owned, scope);
        let Some(sc_key) = owner.or_else(|| self.resolve_owner_scope()) else {
            return (Some(alloc(false, NONE_KEY)), NONE_KEY);
        };
        let (idx, gen) = unpack_key(sc_key);
        let mut scopes = self.scopes.borrow_mut();
        let Some(slot) = scopes.get_mut(idx).filter(|s| s.gen == gen) else {
            return (None, NONE_KEY);
        };
        let key = alloc(true, sc_key);
        slot.push_comp(key);
        drop(scopes);
        (Some(key), self.resolve_signal_owner(sc_key))
    }

    /// Give a computed its body and the signal it writes. Does nothing if it
    /// was disposed during its first run.
    pub(crate) fn set_computed_body<F: FnMut() + 'static>(
        &self,
        key: CompKey,
        out: *const SignalHeader,
        body: F,
    ) {
        if self.is_alive(key) {
            let data = Box::into_raw(Box::new(body)) as *mut ();
            self.set_body_erased(key, out, call_closure::<F>, data, drop_closure::<F>);
        }
    }

    fn set_body_erased(
        &self,
        key: CompKey,
        out: *const SignalHeader,
        call: unsafe fn(*mut ()),
        data: *mut (),
        drop_fn: unsafe fn(*mut ()),
    ) {
        let (idx, _) = unpack_key(key);
        // SAFETY: see `links.rs`; `out` is the box of a live signal.
        unsafe {
            let slot = self.slot(idx);
            (*slot).call = Some(call);
            (*slot).data = data;
            (*slot).out = out;
            #[cfg(target_arch = "wasm32")]
            {
                (*slot).drop_fn = Some(drop_fn);
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                (&mut *self.comp_meta.get()).get_unchecked_mut(idx).drop_fn = Some(drop_fn);
            }
            (*out).source.set(idx as u32 + 1);
        }
    }

    fn alloc_comp_erased(
        &self,
        call: Option<unsafe fn(*mut ())>,
        data: *mut (),
        drop_fn: Option<unsafe fn(*mut ())>,
        is_computed: bool,
        scope_owned: bool,
        owner_scope: ScopeKey,
    ) -> CompKey {
        #[cfg(all(target_arch = "wasm32", not(panic = "unwind")))]
        ensure_panic_hook();
        let flags = (if is_computed { FLAG_IS_COMPUTED } else { 0 })
            | (if scope_owned { FLAG_SCOPE_OWNED } else { 0 });
        let seq = self.next_comp_seq.get();
        self.next_comp_seq.set(seq.wrapping_add(1));
        let running = match self.current_comp.get() {
            NONE_KEY => self.owner_comp.get(),
            comp => comp,
        };
        // SAFETY: free indexes come from these arenas, which never shrink and have
        // the same length. No other reference into them lives here.
        unsafe {
            let comps = &mut *self.comps.get();
            if running != NONE_KEY {
                if let Some(slot) = comps.get_mut(unpack_key(running).0) {
                    slot.flags |= FLAG_IS_OWNER;
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            let meta = &mut *self.comp_meta.get();
            if let Some(idx) = (&mut *self.free_comps.get()).pop() {
                let slot = comps.get_unchecked_mut(idx as usize);
                let mut next_gen = slot.gen.wrapping_add(1);
                if next_gen == 0 {
                    next_gen = 1;
                }
                slot.gen = next_gen;
                slot.flags = flags;
                slot.run_scope = NONE_KEY;
                slot.call = call;
                slot.data = data;
                slot.out = null();
                slot.deps_head = 0;
                slot.seq = seq;
                #[cfg(target_arch = "wasm32")]
                {
                    slot.owner_scope = owner_scope;
                    slot.drop_fn = drop_fn;
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let m = meta.get_unchecked_mut(idx as usize);
                    m.owner_scope = owner_scope;
                    m.drop_fn = drop_fn;
                }
                pack_key(idx, next_gen)
            } else {
                let idx_usize = comps.len();
                #[cfg(all(target_arch = "wasm32", not(debug_assertions)))]
                if idx_usize >= u32::MAX as usize {
                    trap_wasm();
                }
                #[cfg(not(all(target_arch = "wasm32", not(debug_assertions))))]
                assert!(idx_usize < u32::MAX as usize, "computation arena overflow");
                let idx = idx_usize as u32;
                let gen = 1;
                comps.push(CompSlot {
                    call,
                    data,
                    run_scope: NONE_KEY,
                    out: null(),
                    deps_head: 0,
                    gen,
                    flags,
                    seq,
                    #[cfg(target_arch = "wasm32")]
                    owner_scope,
                    #[cfg(target_arch = "wasm32")]
                    drop_fn,
                });
                #[cfg(not(target_arch = "wasm32"))]
                meta.push(CompMeta {
                    owner_scope,
                    drop_fn,
                });
                pack_key(idx, gen)
            }
        }
    }

    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    pub(crate) fn is_alive(&self, key: CompKey) -> bool {
        let (idx, gen) = unpack_key(key);
        // SAFETY: no other reference into the arena lives here; the index is checked.
        unsafe {
            let comps = &*self.comps.get();
            comps.get(idx).is_some_and(|s| s.gen == gen)
        }
    }

    #[cfg(target_arch = "wasm32")]
    #[inline]
    pub(super) fn finish_disposed_running(&self, idx: usize) {
        if let Some(f) = COMP_DISPOSED_HOOK.with(Cell::get) {
            f(self, idx);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[cold]
    #[inline(never)]
    pub(super) fn finish_disposed_running(&self, idx: usize) {
        self.finish_disposed_running_impl(idx);
    }

    #[cold]
    #[inline(never)]
    fn finish_disposed_running_impl(&self, idx: usize) {
        // It may have read more after it was disposed.
        self.drop_all_sources(idx);
        // SAFETY: see `links.rs`.
        let dead = unsafe {
            let comps = &mut *self.comps.get();
            let slot = comps.get_unchecked_mut(idx);
            slot.call = None;
            let data = slot.data;
            slot.data = null_mut();
            #[cfg(target_arch = "wasm32")]
            let drop_fn = slot.drop_fn.take();
            #[cfg(not(target_arch = "wasm32"))]
            let drop_fn = (&mut *self.comp_meta.get())
                .get_unchecked_mut(idx)
                .drop_fn
                .take();
            drop_fn.map(|f| (f, data))
        };
        // SAFETY: no other reference to the list lives here.
        unsafe { (&mut *self.free_comps.get()).push(idx as u32) };
        if let Some((drop_fn, data)) = dead {
            // SAFETY: `data` is the closure `drop_fn` was made for, dropped only here.
            unsafe { drop_fn(data) };
        }
    }

    pub(crate) fn dispose_comp(&self, key: CompKey) {
        if key == NONE_KEY {
            return;
        }
        let (idx, gen) = unpack_key(key);
        if !self.is_alive(key) {
            return;
        }
        // A running one keeps them until it ends; its cursor points there.
        // SAFETY: see `links.rs`.
        unsafe {
            let slot = self.slot(idx);
            if (*slot).flags & FLAG_RUNNING == 0 {
                self.drop_all_sources(idx);
            } else {
                (*slot).flags |= FLAG_DISPOSED;
            }
        }
        // SAFETY: no other reference into the arena lives here; the index is checked.
        // `out` is a signal box, never deallocated while the runtime lives.
        let Some((old_run_scope, dead)) = (unsafe {
            let comps = &mut *self.comps.get();
            comps.get_mut(idx).and_then(|slot| {
                if slot.gen != gen {
                    None
                } else {
                    slot.gen = slot.gen.wrapping_add(1);
                    slot.flags &= !(FLAG_IN_EFFECT_QUEUE | FLAG_STALE);
                    let out = std::mem::replace(&mut slot.out, null());
                    // The signal keeps its last value.
                    if !out.is_null() {
                        (*out).source.set(0);
                    }
                    let old_run_scope = slot.run_scope;
                    if old_run_scope != NONE_KEY {
                        slot.run_scope = NONE_KEY;
                    }
                    let was_running = (slot.flags & FLAG_RUNNING) != 0;
                    if was_running {
                        Some((old_run_scope, None))
                    } else {
                        slot.call = None;
                        let data = slot.data;
                        slot.data = null_mut();
                        #[cfg(target_arch = "wasm32")]
                        let drop_fn = slot.drop_fn.take();
                        #[cfg(not(target_arch = "wasm32"))]
                        let drop_fn = (&mut *self.comp_meta.get())
                            .get_unchecked_mut(idx)
                            .drop_fn
                            .take();
                        (&mut *self.free_comps.get()).push(idx as u32);
                        Some((old_run_scope, drop_fn.map(|f| (f, data))))
                    }
                }
            })
        }) else {
            return;
        };
        self.dispose_run_scope(old_run_scope);
        if let Some((drop_fn, data)) = dead {
            // SAFETY: `data` is the closure `drop_fn` was made for, dropped only here.
            unsafe { drop_fn(data) };
        }
    }

    /// What the unwinding guards would have repaired, before wasm traps.
    #[cfg(all(target_arch = "wasm32", not(panic = "unwind")))]
    #[cold]
    #[inline(never)]
    fn reset_after_panic(&self) {
        self.state.set(0);
        self.current_comp.set(NONE_KEY);
        self.owner_comp.set(NONE_KEY);
        self.current_scope.set(NONE_KEY);
        self.ssr_scope.set(NONE_KEY);
        self.run_stamp.set(0);
        self.cursor.set(Cursor::new(0, 0));
        self.turn_depth.set(0);
        let comps = self.comps.get();
        // SAFETY: single-threaded runtime; the arena does not move here.
        let len = unsafe { (&*comps).len() };
        for idx in 0..len {
            // SAFETY: index below the arena length; single-threaded runtime.
            let (flags, call_none) = unsafe {
                let slot = (&*comps).get_unchecked(idx);
                (slot.flags, slot.call.is_none())
            };
            let disposed = flags & FLAG_DISPOSED != 0;
            let first_run = !disposed
                && call_none
                && flags & (FLAG_IS_COMPUTED | FLAG_RUNNING) == (FLAG_IS_COMPUTED | FLAG_RUNNING);
            if disposed || first_run {
                self.drop_all_sources(idx);
                // SAFETY: see `links.rs`; leave the closure allocation leaked
                // because dropping user code inside the panic hook may trap.
                unsafe {
                    let slot = (&mut *comps).get_unchecked_mut(idx);
                    slot.call = None;
                    slot.data = null_mut();
                    slot.drop_fn = None;
                    slot.out = null();
                    slot.run_scope = NONE_KEY;
                    slot.flags &= !(FLAG_RUNNING
                        | FLAG_MISSED
                        | FLAG_DISPOSED
                        | FLAG_STALE
                        | FLAG_IN_EFFECT_QUEUE);
                    if first_run {
                        let mut gen = slot.gen.wrapping_add(1);
                        if gen == 0 {
                            gen = 1;
                        }
                        slot.gen = gen;
                    }
                }
                // SAFETY: no other reference into the list lives here.
                unsafe { (*self.free_comps.get()).push(idx as u32) };
            } else {
                // SAFETY: index below the arena length; single-threaded runtime.
                let queued = unsafe { (&*self.effect_queue.get()).contains(idx as u32) };
                let clear = FLAG_RUNNING
                    | FLAG_MISSED
                    | FLAG_DISPOSED
                    | if queued {
                        0
                    } else {
                        FLAG_STALE | FLAG_IN_EFFECT_QUEUE
                    };
                unsafe {
                    (&mut *comps).get_unchecked_mut(idx).flags &= !clear;
                }
            }
        }
        #[cfg(feature = "lens")]
        crate::lens::watch::reset_after_panic();
    }
}

#[cfg(not(all(target_arch = "wasm32", not(target_feature = "atomics"))))]
impl Drop for Runtime {
    fn drop(&mut self) {
        let scopes = std::mem::take(&mut *self.scopes.borrow_mut());
        for mut sc in scopes {
            for cb in sc.cleanups.drain(..).rev() {
                cb();
            }
            #[cfg(target_arch = "wasm32")]
            for entry in sc.signals.drain(..) {
                self.release_signal(entry);
            }
        }
        // Dropping closures runs user code, which may still write signals. Cut
        // every link first, so that no write looks for a computation.
        for idx in 0..self.comps.get_mut().len() {
            self.drop_all_sources(idx);
            // SAFETY: see `links.rs`.
            unsafe {
                let out = std::mem::replace(&mut (*self.slot(idx)).out, null());
                if !out.is_null() {
                    (*out).source.set(0);
                }
            }
        }
        let comps = std::mem::take(self.comps.get_mut());
        #[cfg(not(target_arch = "wasm32"))]
        {
            let meta = std::mem::take(self.comp_meta.get_mut());
            for (slot, mut m) in comps.into_iter().zip(meta) {
                if let Some(drop_fn) = m.drop_fn.take() {
                    // SAFETY: `data` is the closure `drop_fn` was made for, dropped only here.
                    unsafe { drop_fn(slot.data) };
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            for mut slot in comps {
                if let Some(drop_fn) = slot.drop_fn.take() {
                    unsafe { drop_fn(slot.data) };
                }
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        for entry in std::mem::take(&mut *self.signal_drops.borrow_mut())
            .into_iter()
            .flatten()
        {
            self.release_signal(entry);
        }
        self.drain_retired();
        for mut pool in std::mem::take(&mut *self.signal_pools.borrow_mut()) {
            for ptr in pool.free.drain(..) {
                // SAFETY: freed boxes were allocated with the layout of their pool.
                unsafe { std::alloc::dealloc(ptr as *mut u8, pool.layout) };
            }
        }
    }
}

crate::__local_storage! {
    pub(crate) static RT: Runtime = const { Runtime::new() };
}
