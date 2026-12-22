use super::slots::{
    unpack_key, CompKey, ScopeKey, SignalHeader, FLAG_IN_EFFECT_QUEUE, FLAG_IN_PENDING_COMP,
    FLAG_IN_PENDING_EFFECT, FLAG_IS_COMPUTED, FLAG_RUNNING, NONE_KEY, SPILLED_KEY,
    STATE_BATCH_UNIT, STATE_FLUSHING, STATE_PROP_MASK,
};
use super::Runtime;
#[cfg(not(target_arch = "wasm32"))]
use std::mem::MaybeUninit;

impl Runtime {
    /// Returns `false` if `key` was stale/disposed.
    #[inline]
    pub(super) fn notify_one(&self, key: CompKey, sig_id: u64) -> bool {
        let (idx, gen) = unpack_key(key);
        let state = self.state.get();
        let action = unsafe {
            let comps = &mut *self.comps.get();
            let slot = comps.get_unchecked_mut(idx);
            if slot.gen != gen {
                return false;
            }
            if (slot.flags & FLAG_IS_COMPUTED) != 0 {
                if state >= STATE_BATCH_UNIT {
                    if (slot.flags & FLAG_IN_PENDING_COMP) == 0 {
                        slot.flags |= FLAG_IN_PENDING_COMP;
                        #[cfg(target_arch = "wasm32")]
                        self.enqueue_batch(key, true);
                        #[cfg(not(target_arch = "wasm32"))]
                        (&mut *self.pending_computeds.get()).push(key);
                    }
                    return true;
                }
                slot.flags &= !FLAG_IN_PENDING_COMP;
                if (slot.flags & FLAG_RUNNING) != 0 {
                    return true;
                }
                let Some(call) = slot.call else {
                    return true;
                };
                slot.flags |= FLAG_RUNNING;
                let old_run_scope = slot.run_scope;
                if old_run_scope != NONE_KEY {
                    slot.run_scope = NONE_KEY;
                }
                Some((old_run_scope, call, slot.data))
            } else {
                if (slot.flags & FLAG_RUNNING) != 0 {
                    return true;
                }
                if state >= STATE_BATCH_UNIT {
                    if (slot.flags & FLAG_IN_PENDING_EFFECT) == 0 {
                        slot.flags |= FLAG_IN_PENDING_EFFECT;
                        #[cfg(target_arch = "wasm32")]
                        self.enqueue_batch(key, false);
                        #[cfg(not(target_arch = "wasm32"))]
                        (&mut *self.pending_effects.get()).push(key);
                    }
                    return true;
                }
                if (state & (STATE_PROP_MASK | STATE_FLUSHING)) != 0 {
                    if (slot.flags & FLAG_IN_EFFECT_QUEUE) == 0 {
                        slot.flags |= FLAG_IN_EFFECT_QUEUE;
                        (&mut *self.effect_queue.get()).push(key);
                    }
                    return true;
                }
                let Some(call) = slot.call else {
                    return true;
                };
                slot.flags |= FLAG_RUNNING;
                let old_run_scope = slot.run_scope;
                if old_run_scope != NONE_KEY {
                    slot.run_scope = NONE_KEY;
                }
                Some((old_run_scope, call, slot.data))
            }
        };
        if let Some((old_run_scope, call, data)) = action {
            self.run_taken(key, idx, gen, old_run_scope, call, data, sig_id);
        }
        true
    }

    pub(super) fn drain_effects(&self) {
        #[cfg(target_arch = "wasm32")]
        {
            while let Some(key) = unsafe { (&mut *self.effect_queue.get()).pop() } {
                let (idx, _) = unpack_key(key);
                unsafe {
                    let comps = &mut *self.comps.get();
                    comps.get_unchecked_mut(idx).flags &= !FLAG_IN_EFFECT_QUEUE;
                }
                self.run_comp(key);
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let prev_current = self.current_comp.get();
            let prev_scope = self.current_scope.replace(NONE_KEY);
            let prev_sig = self.notifying_sig.replace(0);
            let prev_comp = self.notifying_comp.get();
            struct DrainGuard<'a> {
                rt: &'a Runtime,
                prev_current: CompKey,
                prev_scope: ScopeKey,
                prev_sig: u64,
                prev_comp: CompKey,
            }
            impl Drop for DrainGuard<'_> {
                fn drop(&mut self) {
                    self.rt.notifying_comp.set(self.prev_comp);
                    self.rt.notifying_sig.set(self.prev_sig);
                    self.rt.current_scope.set(self.prev_scope);
                    self.rt.current_comp.set(self.prev_current);
                }
            }
            let _dg = DrainGuard {
                rt: self,
                prev_current,
                prev_scope,
                prev_sig,
                prev_comp,
            };

            struct SlotGuard<'a> {
                rt: &'a Runtime,
                idx: usize,
                gen: u32,
            }
            impl Drop for SlotGuard<'_> {
                #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
                fn drop(&mut self) {
                    let disposed = unsafe {
                        let comps = &mut *self.rt.comps.get();
                        let slot = comps.get_unchecked_mut(self.idx);
                        slot.flags &= !FLAG_RUNNING;
                        slot.gen != self.gen
                    };
                    if disposed {
                        self.rt.finish_disposed_running(self.idx);
                    }
                }
            }

            while let Some(key) = unsafe { (&mut *self.effect_queue.get()).pop() } {
                let (idx, gen) = unpack_key(key);
                let Some((old_run_scope, call, data)) = (unsafe {
                    let comps = &mut *self.comps.get();
                    let slot = comps.get_unchecked_mut(idx);
                    slot.flags &= !FLAG_IN_EFFECT_QUEUE;
                    if slot.gen != gen || (slot.flags & FLAG_RUNNING) != 0 {
                        None
                    } else {
                        slot.call.map(|call| {
                            slot.flags |= FLAG_RUNNING;
                            let old = slot.run_scope;
                            if old != NONE_KEY {
                                slot.run_scope = NONE_KEY;
                            }
                            (old, call, slot.data)
                        })
                    }
                }) else {
                    continue;
                };
                if old_run_scope != NONE_KEY {
                    self.dispose_scope::<false>(old_run_scope);
                }
                if self.disposed_running(idx, gen) {
                    continue;
                }
                self.current_comp.set(key);
                self.notifying_comp.set(key);
                let _sg = SlotGuard { rt: self, idx, gen };
                unsafe { call(data) };
            }
        }
    }

    #[inline]
    pub(super) fn flush_effects(&self) {
        if unsafe { (&*self.effect_queue.get()).is_empty() } {
            return;
        }
        struct FlushGuard<'a>(&'a Runtime);
        impl Drop for FlushGuard<'_> {
            #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
            fn drop(&mut self) {
                self.0.state.set(self.0.state.get() & !STATE_FLUSHING);
            }
        }
        self.state.set(self.state.get() | STATE_FLUSHING);
        let _guard = FlushGuard(self);
        self.drain_effects();
    }

    pub(crate) fn flush_batch(&self) {
        let s0 = self.state.get();
        let was_flushing = (s0 & STATE_FLUSHING) != 0;
        struct RestoreFlushing<'a>(&'a Runtime, bool);
        impl Drop for RestoreFlushing<'_> {
            fn drop(&mut self) {
                if !self.1 {
                    self.0.state.set(self.0.state.get() & !STATE_FLUSHING);
                }
            }
        }
        if !was_flushing {
            self.state.set(s0 | STATE_FLUSHING);
        }
        let _guard = RestoreFlushing(self, was_flushing);

        while let Some(key) = unsafe { (&mut *self.pending_computeds.get()).pop() } {
            let (idx, gen) = unpack_key(key);
            let Some((old_run_scope, call, data)) = (unsafe {
                let comps = &mut *self.comps.get();
                let slot = comps.get_unchecked_mut(idx);
                if slot.gen != gen || (slot.flags & FLAG_IN_PENDING_COMP) == 0 {
                    None
                } else {
                    slot.flags &= !FLAG_IN_PENDING_COMP;
                    if (slot.flags & FLAG_RUNNING) != 0 {
                        None
                    } else {
                        slot.call.map(|call| {
                            slot.flags |= FLAG_RUNNING;
                            let old = slot.run_scope;
                            if old != NONE_KEY {
                                slot.run_scope = NONE_KEY;
                            }
                            (old, call, slot.data)
                        })
                    }
                }
            }) else {
                continue;
            };
            self.run_taken(key, idx, gen, old_run_scope, call, data, 0);
        }

        if !was_flushing && (self.state.get() & STATE_PROP_MASK) == 0 {
            let prev_current = self.current_comp.get();
            let prev_scope = self.current_scope.replace(NONE_KEY);
            let prev_sig = self.notifying_sig.replace(0);
            let prev_comp = self.notifying_comp.get();
            struct BatchEffectGuard<'a> {
                rt: &'a Runtime,
                prev_current: CompKey,
                prev_scope: ScopeKey,
                prev_sig: u64,
                prev_comp: CompKey,
            }
            impl Drop for BatchEffectGuard<'_> {
                fn drop(&mut self) {
                    self.rt.notifying_comp.set(self.prev_comp);
                    self.rt.notifying_sig.set(self.prev_sig);
                    self.rt.current_scope.set(self.prev_scope);
                    self.rt.current_comp.set(self.prev_current);
                }
            }
            let _bg = BatchEffectGuard {
                rt: self,
                prev_current,
                prev_scope,
                prev_sig,
                prev_comp,
            };

            struct SlotGuard<'a> {
                rt: &'a Runtime,
                idx: usize,
                gen: u32,
            }
            impl Drop for SlotGuard<'_> {
                #[inline(always)]
                fn drop(&mut self) {
                    let disposed = unsafe {
                        let comps = &mut *self.rt.comps.get();
                        let slot = comps.get_unchecked_mut(self.idx);
                        slot.flags &= !FLAG_RUNNING;
                        slot.gen != self.gen
                    };
                    if disposed {
                        self.rt.finish_disposed_running(self.idx);
                    }
                }
            }

            while let Some(key) = unsafe { (&mut *self.pending_effects.get()).pop() } {
                let (idx, gen) = unpack_key(key);
                let Some((old_run_scope, call, data)) = (unsafe {
                    let comps = &mut *self.comps.get();
                    let slot = comps.get_unchecked_mut(idx);
                    slot.flags &= !FLAG_IN_PENDING_EFFECT;
                    if slot.gen != gen || (slot.flags & (FLAG_IN_EFFECT_QUEUE | FLAG_RUNNING)) != 0
                    {
                        None
                    } else {
                        slot.call.map(|call| {
                            slot.flags |= FLAG_RUNNING;
                            let old = slot.run_scope;
                            if old != NONE_KEY {
                                slot.run_scope = NONE_KEY;
                            }
                            (old, call, slot.data)
                        })
                    }
                }) else {
                    continue;
                };
                if old_run_scope != NONE_KEY {
                    self.dispose_scope::<false>(old_run_scope);
                }
                if self.disposed_running(idx, gen) {
                    continue;
                }
                self.current_comp.set(key);
                self.notifying_comp.set(key);
                let _sg = SlotGuard { rt: self, idx, gen };
                unsafe { call(data) };
            }
            drop(_bg);
            if unsafe { !(&*self.effect_queue.get()).is_empty() } {
                self.drain_effects();
            }
        } else {
            while let Some(key) = unsafe { (&mut *self.pending_effects.get()).pop() } {
                let (idx, gen) = unpack_key(key);
                unsafe {
                    let comps = &mut *self.comps.get();
                    let slot = comps.get_unchecked_mut(idx);
                    slot.flags &= !FLAG_IN_PENDING_EFFECT;
                    if slot.gen != gen {
                        continue;
                    }
                    if (slot.flags & (FLAG_IN_EFFECT_QUEUE | FLAG_RUNNING)) == 0 {
                        slot.flags |= FLAG_IN_EFFECT_QUEUE;
                        (&mut *self.effect_queue.get()).push(key);
                    }
                }
            }
        }
    }

    /// Returns: 0 = dead/stale, 1 = ran or already running, 2 = is Computed (use general path).
    #[cfg(not(target_arch = "wasm32"))]
    #[inline(always)]
    fn run_leaf_fast(&self, key: CompKey) -> u8 {
        let (idx, gen) = unpack_key(key);
        let (old_run_scope, call, data) = unsafe {
            let comps = &mut *self.comps.get();
            let slot = comps.get_unchecked_mut(idx);
            if slot.gen != gen {
                return 0;
            }
            if (slot.flags & (FLAG_IS_COMPUTED | FLAG_RUNNING)) != 0 {
                return if (slot.flags & FLAG_IS_COMPUTED) != 0 {
                    2
                } else {
                    1
                };
            }
            let Some(call) = slot.call else {
                return 1;
            };
            slot.flags |= FLAG_RUNNING;
            let old_run_scope = slot.run_scope;
            if old_run_scope != NONE_KEY {
                slot.run_scope = NONE_KEY;
            }
            (old_run_scope, call, slot.data)
        };

        if old_run_scope != NONE_KEY {
            self.dispose_scope::<false>(old_run_scope);
        }
        if self.disposed_running(idx, gen) {
            self.state.set(STATE_FLUSHING);
            if unsafe { !(&*self.effect_queue.get()).is_empty() } {
                self.drain_effects();
            }
            self.state.set(0);
            return 1;
        }

        struct LeafFastGuard<'a> {
            rt: &'a Runtime,
            idx: usize,
            gen: u32,
            prev_current: CompKey,
            prev_scope: ScopeKey,
        }
        impl Drop for LeafFastGuard<'_> {
            fn drop(&mut self) {
                if self.prev_scope != NONE_KEY {
                    self.rt.current_scope.set(self.prev_scope);
                }
                self.rt.current_comp.set(self.prev_current);
                let disposed = unsafe {
                    let comps = &mut *self.rt.comps.get();
                    let slot = comps.get_unchecked_mut(self.idx);
                    slot.flags &= !FLAG_RUNNING;
                    slot.gen != self.gen
                };
                if disposed {
                    self.rt.finish_disposed_running(self.idx);
                }
                self.rt.state.set(0);
            }
        }

        self.state.set(STATE_FLUSHING);
        let prev_current = self.current_comp.replace(key);
        let prev_scope = self.current_scope.get();
        if prev_scope != NONE_KEY {
            self.current_scope.set(NONE_KEY);
        }
        let guard = LeafFastGuard {
            rt: self,
            idx,
            gen,
            prev_current,
            prev_scope,
        };
        unsafe { call(data) };
        if guard.prev_scope != NONE_KEY {
            self.current_scope.set(guard.prev_scope);
        }
        self.current_comp.set(guard.prev_current);
        std::mem::forget(guard);
        let disposed = unsafe {
            let comps = &mut *self.comps.get();
            let slot = comps.get_unchecked_mut(idx);
            slot.flags &= !FLAG_RUNNING;
            slot.gen != gen
        };
        if disposed {
            self.finish_disposed_running(idx);
        }
        if unsafe { !(&*self.effect_queue.get()).is_empty() } {
            self.drain_effects();
        }
        self.state.set(0);
        1
    }

    #[cfg(target_arch = "wasm32")]
    #[inline(never)]
    pub(crate) fn notify_signal(&self, header: &SignalHeader, sub0: CompKey) {
        if sub0 == SPILLED_KEY {
            self.notify_spilled(header);
            return;
        }
        let dead = unsafe {
            let comps = &*self.comps.get();
            let (idx, gen) = unpack_key(sub0);
            comps.get_unchecked(idx).gen != gen
        };
        if dead {
            header.sub0.set(NONE_KEY);
            return;
        }
        let sig_id = header.sig_id.get();
        {
            let _prop = self.enter_prop();
            let _ = self.notify_one(sub0, sig_id);
        }
        if self.state.get() == 0 {
            self.flush_effects();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[inline(always)]
    pub(crate) fn notify_signal(&self, header: &SignalHeader, sub0: CompKey) {
        if sub0 != SPILLED_KEY {
            let sub1 = header.sub1.get();
            if sub1 == NONE_KEY {
                let state = self.state.get();
                if state == 0 {
                    match self.run_leaf_fast(sub0) {
                        0 => {
                            header.sub0.set(NONE_KEY);
                            return;
                        }
                        1 => return,
                        _ => {}
                    }
                } else {
                    let (idx, gen) = unpack_key(sub0);
                    unsafe {
                        let comps = &mut *self.comps.get();
                        let slot = comps.get_unchecked_mut(idx);
                        if slot.gen != gen {
                            header.sub0.set(NONE_KEY);
                            return;
                        }
                        if (slot.flags & FLAG_IS_COMPUTED) == 0 {
                            if state >= STATE_BATCH_UNIT {
                                if (slot.flags & (FLAG_RUNNING | FLAG_IN_PENDING_EFFECT)) == 0 {
                                    slot.flags |= FLAG_IN_PENDING_EFFECT;
                                    (&mut *self.pending_effects.get()).push(sub0);
                                }
                            } else if (slot.flags & (FLAG_RUNNING | FLAG_IN_EFFECT_QUEUE)) == 0 {
                                slot.flags |= FLAG_IN_EFFECT_QUEUE;
                                (&mut *self.effect_queue.get()).push(sub0);
                            }
                            return;
                        }
                        if state >= STATE_BATCH_UNIT {
                            if (slot.flags & FLAG_IN_PENDING_COMP) == 0 {
                                slot.flags |= FLAG_IN_PENDING_COMP;
                                (&mut *self.pending_computeds.get()).push(sub0);
                            }
                            return;
                        }
                    }
                }

                let dead = unsafe {
                    let comps = &*self.comps.get();
                    let (idx, gen) = unpack_key(sub0);
                    comps.get_unchecked(idx).gen != gen
                };
                if dead {
                    header.sub0.set(NONE_KEY);
                    return;
                }
                let sig_id = header.sig_id.get();
                let _prop = self.enter_prop();
                let _ = self.notify_one(sub0, sig_id);
                drop(_prop);
                if self.state.get() == 0 {
                    self.flush_effects();
                }
                return;
            }

            self.notify_two(header, sub0, sub1);
            return;
        }

        self.notify_spilled(header);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[inline]
    fn notify_two(&self, header: &SignalHeader, sub0: CompKey, sub1: CompKey) {
        let alive = |k| unsafe {
            let comps = &*self.comps.get();
            let (idx, gen) = unpack_key(k);
            comps.get_unchecked(idx).gen == gen
        };
        let alive0 = alive(sub0);
        let alive1 = alive(sub1);
        let sig_id = header.sig_id.get();
        if (!alive0 || !alive1) && header.sub0.get() != SPILLED_KEY {
            match (alive0, alive1) {
                (true, true) => {}
                (true, false) => header.sub1.set(NONE_KEY),
                (false, true) => {
                    header.sub0.set(sub1);
                    header.sub1.set(NONE_KEY);
                }
                (false, false) => {
                    header.sub0.set(NONE_KEY);
                    header.sub1.set(NONE_KEY);
                }
            }
        }
        {
            let _prop = self.enter_prop();
            if alive0 {
                let _ = self.notify_one(sub0, sig_id);
            }
            if alive1 {
                let _ = self.notify_one(sub1, sig_id);
            }
        }
        if self.state.get() == 0 {
            self.flush_effects();
        }
    }

    #[cfg(target_arch = "wasm32")]
    #[inline(never)]
    fn notify_spilled(&self, header: &SignalHeader) {
        let subs: crate::__Buf<CompKey> = unsafe {
            match (*header.many_subs.get()).as_deref() {
                Some(v) => v.clone(),
                None => {
                    header.sub0.set(NONE_KEY);
                    return;
                }
            }
        };
        let sig_id = header.sig_id.get();
        let any_dead = unsafe {
            let comps = &*self.comps.get();
            subs.as_slice().iter().any(|&k| {
                let (idx, gen) = unpack_key(k);
                comps.get_unchecked(idx).gen != gen
            })
        };
        if any_dead {
            self.prune_many_subs(header);
        }
        {
            let _prop = self.enter_prop();
            for &k in subs.as_slice() {
                let _ = self.notify_one(k, sig_id);
            }
        }
        if self.state.get() == 0 {
            self.flush_effects();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[inline(never)]
    fn notify_spilled(&self, header: &SignalHeader) {
        const STACK_CAP: usize = 128;
        let mut stack_buf: [MaybeUninit<CompKey>; STACK_CAP] =
            [const { MaybeUninit::uninit() }; STACK_CAP];
        let mut heap_buf: Option<Vec<CompKey>> = None;
        let mut used_scratch = false;

        struct ScratchGuard<'a>(&'a Runtime, bool);
        impl Drop for ScratchGuard<'_> {
            fn drop(&mut self) {
                if self.1 {
                    self.0.scratch_in_use.set(false);
                }
            }
        }

        let len = unsafe {
            let opt = &*header.many_subs.get();
            let Some(subs) = opt.as_deref() else {
                header.sub0.set(NONE_KEY);
                header.sub1.set(NONE_KEY);
                return;
            };
            let len = subs.len();
            if len <= STACK_CAP {
                std::ptr::copy_nonoverlapping(
                    subs.as_ptr(),
                    stack_buf.as_mut_ptr() as *mut CompKey,
                    len,
                );
            } else if !self.scratch_in_use.get() {
                self.scratch_in_use.set(true);
                used_scratch = true;
                let scratch = &mut *self.scratch_subs.get();
                scratch.clear();
                scratch.extend_from_slice(subs);
            } else {
                heap_buf = Some(subs.clone());
            }
            len
        };
        let _scratch_guard = ScratchGuard(self, used_scratch);
        let slice: &[CompKey] = if used_scratch {
            unsafe {
                let scratch = &*self.scratch_subs.get();
                std::slice::from_raw_parts(scratch.as_ptr(), len)
            }
        } else if let Some(ref v) = heap_buf {
            v.as_slice()
        } else {
            unsafe { std::slice::from_raw_parts(stack_buf.as_ptr() as *const CompKey, len) }
        };

        // Direct leaf-effect loop when top-level and no Computed subscribers.
        if self.state.get() == 0 {
            let (any_computed, any_dead) = unsafe {
                let comps = &*self.comps.get();
                let mut has_comp = false;
                let mut has_dead = false;
                for &k in slice {
                    let (idx, gen) = unpack_key(k);
                    let slot = comps.get_unchecked(idx);
                    if slot.gen != gen {
                        has_dead = true;
                    } else if (slot.flags & FLAG_IS_COMPUTED) != 0 {
                        has_comp = true;
                        break;
                    }
                }
                (has_comp, has_dead)
            };

            if !any_computed {
                if any_dead {
                    self.prune_many_subs(header);
                }
                struct DirectFlushGuard<'a> {
                    rt: &'a Runtime,
                    prev_current: CompKey,
                    prev_scope: ScopeKey,
                    prev_sig: u64,
                    prev_comp: CompKey,
                }
                impl Drop for DirectFlushGuard<'_> {
                    fn drop(&mut self) {
                        self.rt.notifying_comp.set(self.prev_comp);
                        self.rt.notifying_sig.set(self.prev_sig);
                        self.rt.current_scope.set(self.prev_scope);
                        self.rt.current_comp.set(self.prev_current);
                        self.rt.state.set(0);
                    }
                }
                struct SlotGuard<'a> {
                    rt: &'a Runtime,
                    idx: usize,
                    gen: u32,
                }
                impl Drop for SlotGuard<'_> {
                    #[inline(always)]
                    fn drop(&mut self) {
                        let disposed = unsafe {
                            let comps = &mut *self.rt.comps.get();
                            let slot = comps.get_unchecked_mut(self.idx);
                            slot.flags &= !FLAG_RUNNING;
                            slot.gen != self.gen
                        };
                        if disposed {
                            self.rt.finish_disposed_running(self.idx);
                        }
                    }
                }
                self.state.set(STATE_FLUSHING);
                let prev_current = self.current_comp.get();
                let prev_scope = self.current_scope.replace(NONE_KEY);
                let prev_sig = self.notifying_sig.replace(header.sig_id.get());
                let prev_comp = self.notifying_comp.get();
                let _fg = DirectFlushGuard {
                    rt: self,
                    prev_current,
                    prev_scope,
                    prev_sig,
                    prev_comp,
                };

                for &k in slice {
                    let (idx, gen) = unpack_key(k);
                    let Some((old_run_scope, call, data)) = (unsafe {
                        let comps = &mut *self.comps.get();
                        let slot = comps.get_unchecked_mut(idx);
                        if slot.gen != gen || (slot.flags & FLAG_RUNNING) != 0 {
                            None
                        } else {
                            slot.call.map(|call| {
                                slot.flags |= FLAG_RUNNING;
                                let old = slot.run_scope;
                                if old != NONE_KEY {
                                    slot.run_scope = NONE_KEY;
                                }
                                (old, call, slot.data)
                            })
                        }
                    }) else {
                        continue;
                    };
                    if old_run_scope != NONE_KEY {
                        self.dispose_scope::<false>(old_run_scope);
                    }
                    if self.disposed_running(idx, gen) {
                        continue;
                    }
                    self.current_comp.set(k);
                    self.notifying_comp.set(k);
                    let _sg = SlotGuard { rt: self, idx, gen };
                    unsafe { call(data) };
                }

                if unsafe { !(&*self.effect_queue.get()).is_empty() } {
                    self.notifying_comp.set(prev_comp);
                    self.notifying_sig.set(prev_sig);
                    self.current_comp.set(prev_current);
                    self.drain_effects();
                }
                drop(_fg);
                return;
            }
        }

        let prop_guard = self.enter_prop();
        let in_batch = self.state.get() >= STATE_BATCH_UNIT;
        let mut any_dead = false;
        let mut computeds_buf: [MaybeUninit<CompKey>; 32] = [const { MaybeUninit::uninit() }; 32];
        let mut computeds_len = 0usize;
        let mut computeds_heap: Option<Vec<CompKey>> = None;

        unsafe {
            let comps = &mut *self.comps.get();
            if in_batch {
                let pc = &mut *self.pending_computeds.get();
                let pe = &mut *self.pending_effects.get();
                for &k in slice {
                    let (idx, gen) = unpack_key(k);
                    let slot = comps.get_unchecked_mut(idx);
                    if slot.gen != gen {
                        any_dead = true;
                        continue;
                    }
                    if (slot.flags & FLAG_IS_COMPUTED) != 0 {
                        if (slot.flags & FLAG_IN_PENDING_COMP) == 0 {
                            slot.flags |= FLAG_IN_PENDING_COMP;
                            pc.push(k);
                        }
                    } else if (slot.flags & (FLAG_RUNNING | FLAG_IN_PENDING_EFFECT)) == 0 {
                        slot.flags |= FLAG_IN_PENDING_EFFECT;
                        pe.push(k);
                    }
                }
            } else {
                let eq = &mut *self.effect_queue.get();
                for &k in slice {
                    let (idx, gen) = unpack_key(k);
                    let slot = comps.get_unchecked_mut(idx);
                    if slot.gen != gen {
                        any_dead = true;
                        continue;
                    }
                    if (slot.flags & FLAG_IS_COMPUTED) != 0 {
                        slot.flags &= !FLAG_IN_PENDING_COMP;
                        if (slot.flags & FLAG_RUNNING) == 0 {
                            if let Some(ref mut v) = computeds_heap {
                                v.push(k);
                            } else if computeds_len < 32 {
                                computeds_buf[computeds_len].write(k);
                                computeds_len += 1;
                            } else {
                                let mut v = Vec::with_capacity(48);
                                let cur_slice = std::slice::from_raw_parts(
                                    computeds_buf.as_ptr() as *const CompKey,
                                    32,
                                );
                                v.extend_from_slice(cur_slice);
                                v.push(k);
                                computeds_heap = Some(v);
                            }
                        }
                    } else if (slot.flags & (FLAG_RUNNING | FLAG_IN_EFFECT_QUEUE)) == 0 {
                        slot.flags |= FLAG_IN_EFFECT_QUEUE;
                        eq.push(k);
                    }
                }
            }
        }

        if any_dead {
            self.prune_many_subs(header);
        }
        let comp_slice: &[CompKey] = match computeds_heap.as_deref() {
            Some(v) => v,
            None => unsafe {
                std::slice::from_raw_parts(computeds_buf.as_ptr() as *const CompKey, computeds_len)
            },
        };
        for &k in comp_slice {
            self.run_comp(k);
        }

        drop(prop_guard);
        if self.state.get() == 0 {
            self.flush_effects();
        }
    }
}
