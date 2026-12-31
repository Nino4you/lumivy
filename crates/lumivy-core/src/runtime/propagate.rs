//! Push-pull propagation. A write only marks what depends on it: direct
//! readers as dirty, everything behind a computed as "check". Values are
//! computed when they are read, or when a queued effect asks whether one of
//! its sources really changed. So nobody sees a half-updated graph, and each
//! computation runs at most once per change.
//!
//! Invariant: whoever reads a stale computed is marked too, unless it was
//! running at that moment. [`Runtime::finish_run`] catches up on those.
//!
//! SAFETY, for all blocks here: see `links.rs`. `call` and `data` belong to
//! one closure, which stays allocated while its slot has `FLAG_RUNNING`.

use super::slots::{
    pack_key, unpack_key, CompKey, CompSlot, SignalHeader, FLAG_CHECK, FLAG_DIRTY, FLAG_DISPOSED,
    FLAG_IN_EFFECT_QUEUE, FLAG_IS_COMPUTED, FLAG_IS_OWNER, FLAG_KEEP_FIRST, FLAG_MISSED,
    FLAG_RUNNING, FLAG_STALE, NONE_KEY, STATE_FLUSHING, STATE_HOLD_UNIT,
};
use super::{Cursor, Runtime, ScopeKey};

/// Holds effects back; see [`Runtime::hold`].
pub(crate) struct HoldGuard<'a>(&'a Runtime);

impl Drop for HoldGuard<'_> {
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn drop(&mut self) {
        let state = self.0.state.get() - STATE_HOLD_UNIT;
        self.0.state.set(state);
        if state == 0 {
            self.0.flush_effects();
        }
    }
}

/// Restores who was running before. Mostly that is nobody.
pub(super) struct Context<'a> {
    rt: &'a Runtime,
    outer: Option<Outer>,
}

struct Outer {
    comp: CompKey,
    scope: ScopeKey,
    stamp: u64,
    cursor: Cursor,
}

impl Drop for Context<'_> {
    #[inline(always)]
    fn drop(&mut self) {
        match &self.outer {
            None => self.rt.current_comp.set(NONE_KEY),
            Some(outer) => {
                self.rt.current_comp.set(outer.comp);
                self.rt.current_scope.set(outer.scope);
                self.rt.run_stamp.set(outer.stamp);
                self.rt.cursor.set(outer.cursor);
            }
        }
    }
}

/// Clears the running flag on drop, also after a panic. A run that panicked
/// keeps its old sources.
struct Running<'a>(&'a Runtime, usize);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        // SAFETY: see the module docs.
        let slot = unsafe { &mut *self.0.slot(self.1) };
        let flags = slot.flags;
        slot.flags = flags & !(FLAG_RUNNING | FLAG_MISSED | FLAG_DISPOSED);
        if flags & FLAG_DISPOSED != 0 {
            self.0.finish_disposed_running(self.1);
        }
    }
}

/// Unmarks a computation whose check panicked, so later changes reach it.
struct Unmark<'a>(&'a Runtime, usize);

impl Drop for Unmark<'_> {
    fn drop(&mut self) {
        // SAFETY: see the module docs.
        unsafe { (*self.0.slot(self.1)).flags &= !(FLAG_STALE | FLAG_IN_EFFECT_QUEUE) };
    }
}

/// First run of a computed, before its value has a place.
pub(crate) struct FirstRun<'a> {
    rt: &'a Runtime,
    key: CompKey,
    done: bool,
    _context: Context<'a>,
}

impl<'a> FirstRun<'a> {
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn new(rt: &'a Runtime, key: CompKey) -> Self {
        let context = rt.save_context();
        // SAFETY: see the module docs; `key` was just created.
        let slot = unsafe { &mut *rt.slot(unpack_key(key).0) };
        slot.flags |= FLAG_RUNNING;
        rt.start_tracking(key, slot);
        Self {
            rt,
            key,
            done: false,
            _context: context,
        }
    }

    pub(crate) fn finish(mut self) {
        self.done = true;
    }
}

impl Drop for FirstRun<'_> {
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn drop(&mut self) {
        if !self.done {
            self.rt.dispose_comp(self.key);
        }
        self.rt.finish_run(unpack_key(self.key).0);
    }
}

impl Runtime {
    /// Queue effects instead of running them until the guard drops.
    #[inline]
    pub(crate) fn hold(&self) -> HoldGuard<'_> {
        #[cfg(all(target_arch = "wasm32", not(panic = "unwind")))]
        super::ensure_panic_hook();
        self.state.set(self.state.get() + STATE_HOLD_UNIT);
        HoldGuard(self)
    }

    /// The value behind `header` changed: mark its readers, run the effects
    /// unless something holds them back.
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn notify(&self, header: &SignalHeader) {
        let head = header.subs_head.get();
        if head == 0 {
            return;
        }
        // One effect and nothing else going on: no need to queue it.
        #[cfg(not(target_arch = "wasm32"))]
        if head == header.subs_tail.get() && self.state.get() == 0 {
            // SAFETY: see the module docs.
            let (idx, flags) = unsafe {
                let idx = (*self.link(head)).comp as usize;
                (idx, (*self.slot(idx)).flags)
            };
            if flags & (FLAG_IS_COMPUTED | FLAG_RUNNING) == 0 {
                self.flush(Some(idx));
                return;
            }
        }
        self.mark(header);
        if self.state.get() == 0 {
            self.flush_effects();
        }
    }

    /// Mark everything that depends on `header`. Runs no user code.
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn mark(&self, header: &SignalHeader) {
        let head = header.subs_head.get();
        if head == 0 {
            return;
        }
        // Often only the reader that just asked for the value.
        #[cfg(not(target_arch = "wasm32"))]
        if head == header.subs_tail.get() {
            // SAFETY: see the module docs.
            let flags = unsafe { (*self.slot((*self.link(head)).comp as usize)).flags };
            if flags & (FLAG_RUNNING | FLAG_DIRTY) != 0 {
                return;
            }
        }
        self.mark_from(head);
    }

    #[inline(never)]
    fn mark_from(&self, head: u32) {
        let mut l = head;
        // SAFETY: see the module docs.
        unsafe {
            // Where to go on after the readers of a computed.
            let stack = &mut *self.mark_stack.get();
            let queue = &mut *self.effect_queue.get();
            let comps = &mut *self.comps.get();
            let links = &*self.links.get();
            let mut stale = FLAG_DIRTY;
            loop {
                while l != 0 {
                    let link = links.get_unchecked(l as usize);
                    let idx = link.comp as usize;
                    l = link.next_sub;
                    let slot = comps.get_unchecked_mut(idx);
                    let flags = slot.flags;
                    if flags & FLAG_RUNNING != 0 {
                        if stale == FLAG_CHECK {
                            slot.flags = flags | FLAG_MISSED;
                        }
                        continue;
                    }
                    if flags & FLAG_IS_COMPUTED == 0 {
                        slot.flags = flags | stale | FLAG_IN_EFFECT_QUEUE;
                        if flags & FLAG_IN_EFFECT_QUEUE == 0 {
                            let (seq, owner) = (slot.seq, flags & FLAG_IS_OWNER != 0);
                            queue.push_effect(comps, idx as u32, seq, owner);
                        }
                        continue;
                    }
                    slot.flags = flags | stale;
                    if flags & FLAG_STALE == 0 && !slot.out.is_null() {
                        stack.push(l);
                        stale = FLAG_CHECK;
                        l = (*slot.out).subs_head.get();
                    }
                }
                let Some(up) = stack.pop() else { return };
                l = up;
                if stack.is_empty() {
                    stale = FLAG_DIRTY;
                }
            }
        }
    }

    /// Bring the computed behind `header` up to date, if it has one.
    #[inline(always)]
    pub(crate) fn refresh(&self, header: &SignalHeader) {
        let source = header.source.get();
        if source != 0 {
            self.refresh_computed(source as usize - 1);
        }
    }

    #[inline]
    fn refresh_computed(&self, idx: usize) {
        // SAFETY: see the module docs.
        let flags = unsafe { (*self.slot(idx)).flags };
        // One that reads itself gets its previous value.
        if flags & FLAG_STALE != 0 && flags & FLAG_RUNNING == 0 {
            self.recompute(idx);
        }
    }

    #[inline(never)]
    fn recompute(&self, idx: usize) {
        let _hold = self.hold();
        let _context = self.save_context();
        // SAFETY: see the module docs.
        let flags = unsafe { (*self.slot(idx)).flags };
        if flags & FLAG_DIRTY != 0 || self.must_run(idx) {
            self.exec_now(idx);
        }
    }

    /// Whether a source of the stale computation `idx` really changed.
    /// Updates its computeds in read order and stops at the first change:
    /// what is read after it may no longer apply.
    fn must_run(&self, idx: usize) -> bool {
        // SAFETY: see the module docs.
        let (gen, flags, mut l) = unsafe {
            let slot = &*self.slot(idx);
            (slot.gen, slot.flags, slot.deps_head)
        };
        if flags & FLAG_DIRTY != 0 {
            return true;
        }
        let unmark = Unmark(self, idx);
        while l != 0 {
            // SAFETY: see the module docs.
            let source = unsafe {
                let link = *self.link(l);
                l = link.next_dep;
                if link.sig.is_null() {
                    continue;
                }
                match (*link.sig).source.get() {
                    0 => continue,
                    s => s as usize - 1,
                }
            };
            // SAFETY: see the module docs.
            let flags = unsafe { (*self.slot(source)).flags };
            if flags & FLAG_STALE == 0 || flags & FLAG_RUNNING != 0 {
                continue;
            }
            if flags & FLAG_DIRTY != 0 || self.must_run(source) {
                self.exec(source);
            }
            // SAFETY: see the module docs.
            let slot = unsafe { &*self.slot(idx) };
            if slot.gen != gen || slot.flags & FLAG_DIRTY != 0 {
                std::mem::forget(unmark);
                return slot.gen == gen;
            }
        }
        // Nothing changed: no longer stale or queued.
        drop(unmark);
        false
    }

    #[inline]
    pub(super) fn save_context(&self) -> Context<'_> {
        let (comp, scope) = (self.current_comp.get(), self.current_scope.get());
        let outer = (comp | scope != NONE_KEY).then(|| {
            self.current_scope.set(NONE_KEY);
            Outer {
                comp,
                scope,
                stamp: self.run_stamp.get(),
                cursor: self.cursor.get(),
            }
        });
        Context { rt: self, outer }
    }

    /// Make `key`, in the running `slot`, the subscriber of what is read next.
    #[inline(always)]
    fn start_tracking(&self, key: CompKey, slot: &CompSlot) {
        self.current_comp.set(key);
        self.run_stamp.set(0);
        let head = slot.deps_head;
        if slot.flags & FLAG_KEEP_FIRST == 0 {
            self.cursor.set(Cursor::new(0, head));
        } else {
            // SAFETY: see the module docs.
            let next = unsafe { (*self.link(head)).next_dep };
            self.cursor.set(Cursor::new(head, next));
        }
    }

    /// Run the live computation `idx`, which is not running. The caller holds
    /// a [`Context`].
    #[inline(never)]
    fn exec(&self, idx: usize) {
        self.exec_now(idx);
    }

    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn exec_now(&self, idx: usize) {
        // SAFETY: see the module docs.
        let slot = unsafe { &mut *self.slot(idx) };
        let Some(call) = slot.call else { return };
        let data = slot.data;
        let key = pack_key(idx as u32, slot.gen);
        slot.flags = slot.flags & !(FLAG_STALE | FLAG_IN_EFFECT_QUEUE) | FLAG_RUNNING;
        let running = Running(self, idx);
        if slot.run_scope == NONE_KEY {
            self.start_tracking(key, slot);
        } else if !self.clear_last_run(key) {
            return;
        }
        // SAFETY: see the module docs.
        unsafe { call(data) };
        std::mem::forget(running);
        self.finish_run(idx);
    }

    /// Dispose what the previous run created. `false` if that included `key`.
    #[inline(never)]
    fn clear_last_run(&self, key: CompKey) -> bool {
        // SAFETY: see the module docs.
        let slot = unsafe { &mut *self.slot(unpack_key(key).0) };
        let run_scope = std::mem::replace(&mut slot.run_scope, NONE_KEY);
        // Cleanups belong to nobody's run.
        self.current_comp.set(NONE_KEY);
        self.dispose_run_scope(run_scope);
        let alive = self.is_alive(key);
        if alive {
            // SAFETY: see the module docs.
            self.start_tracking(key, unsafe { &*self.slot(unpack_key(key).0) });
        }
        alive
    }

    /// End a run that did not panic.
    #[inline(always)]
    fn finish_run(&self, idx: usize) {
        // SAFETY: see the module docs.
        let slot = unsafe { &mut *self.slot(idx) };
        if self.cursor.get().next() | (slot.flags & (FLAG_MISSED | FLAG_DISPOSED)) == 0 {
            slot.flags &= !FLAG_RUNNING;
        } else {
            self.finish_changed_run(idx);
        }
    }

    /// End a run that read less than before, missed something or was disposed.
    #[inline(never)]
    fn finish_changed_run(&self, idx: usize) {
        let _end = Running(self, idx);
        // SAFETY: see the module docs.
        let flags = unsafe { (*self.slot(idx)).flags };
        if flags & FLAG_DISPOSED != 0 {
            return;
        }
        let cursor = self.cursor.get();
        if cursor.next() != 0 {
            self.drop_sources(idx, cursor.last(), cursor.next());
        }
        // It wrote to something its own computeds depend on. It does not run
        // again for its own writes, but the computeds must not stay stale.
        if flags & FLAG_MISSED != 0 {
            let _hold = self.hold();
            self.must_run(idx);
        }
    }

    /// Run a new effect.
    pub(crate) fn run_comp(&self, key: CompKey) {
        let _context = self.save_context();
        self.exec(unpack_key(key).0);
    }

    #[inline]
    pub(crate) fn flush_effects(&self) {
        // SAFETY: see the module docs.
        if unsafe { !(*self.effect_queue.get()).is_empty() } {
            self.flush(None);
        }
    }

    /// Run `first`, then all queued effects. Only while the state is 0.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn flush(&self, first: Option<usize>) {
        struct Flushing<'a>(&'a Runtime);
        impl Drop for Flushing<'_> {
            #[inline(always)]
            fn drop(&mut self) {
                self.0.state.set(0);
                #[cfg(feature = "lens")]
                crate::lens::watch::update_end();
            }
        }
        debug_assert_eq!(self.state.get(), 0);
        self.state.set(STATE_FLUSHING);
        let _flushing = Flushing(self);
        #[cfg(all(target_arch = "wasm32", not(panic = "unwind")))]
        for idx in super::INTERRUPTED_DROPS.with(std::cell::Cell::take) {
            self.finish_disposed_running_impl(idx);
        }
        #[cfg(feature = "lens")]
        crate::lens::watch::update_start();
        let _context = self.save_context();
        if let Some(idx) = first {
            self.exec_now(idx);
        }
        // SAFETY: see the module docs.
        while let Some(idx) = unsafe { (*self.effect_queue.get()).pop() } {
            let idx = idx as usize;
            // SAFETY: see the module docs.
            let flags = unsafe { (*self.slot(idx)).flags };
            if flags & FLAG_IN_EFFECT_QUEUE != 0 && (flags & FLAG_DIRTY != 0 || self.must_run(idx))
            {
                self.exec_now(idx);
            }
        }
    }
}
