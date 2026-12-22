use super::slots::{unpack_key, CompKey, CompSlot, SignalHeader, NONE_KEY, SPILLED_KEY};
use super::Runtime;
use crate::__Buf;

impl Runtime {
    #[cold]
    pub(super) fn prune_many_subs(&self, header: &SignalHeader) {
        if header.sub0.get() != SPILLED_KEY {
            return;
        }
        unsafe {
            let opt = &mut *header.many_subs.get();
            if let Some(subs) = opt.as_deref_mut() {
                let comps = &*self.comps.get();
                let mut write = 0;
                for read in 0..subs.len() {
                    let k = *subs.get_unchecked(read);
                    let (idx, gen) = unpack_key(k);
                    if comps.get(idx).is_some_and(|s| s.gen == gen) {
                        *subs.get_unchecked_mut(write) = k;
                        write += 1;
                    }
                }
                subs.truncate(write);
                match subs.len() {
                    0 => {
                        *opt = None;
                        header.sub0.set(NONE_KEY);
                        #[cfg(not(target_arch = "wasm32"))]
                        header.sub1.set(NONE_KEY);
                    }
                    1 => {
                        let only = *subs.get_unchecked(0);
                        *opt = None;
                        header.sub0.set(only);
                        #[cfg(not(target_arch = "wasm32"))]
                        header.sub1.set(NONE_KEY);
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    2 => {
                        let s0 = *subs.get_unchecked(0);
                        let s1 = *subs.get_unchecked(1);
                        *opt = None;
                        header.sub0.set(s0);
                        header.sub1.set(s1);
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Append `cur`, first dropping dead entries when the list is about to grow.
/// The order stays: older subscribers may own newer ones.
#[inline(never)]
fn push_compacting(subs: &mut __Buf<CompKey>, comps: &__Buf<CompSlot>, cur: CompKey) {
    if subs.len() == subs.capacity() {
        let mut write = 0;
        for read in 0..subs.len() {
            unsafe {
                let k = *subs.get_unchecked(read);
                let (idx, gen) = unpack_key(k);
                if comps.get(idx).is_some_and(|s| s.gen == gen) {
                    *subs.get_unchecked_mut(write) = k;
                    write += 1;
                }
            }
        }
        subs.truncate(write);
        // Room for as many again keeps repeated compaction amortized.
        subs.reserve(write + 1);
    }
    subs.push(cur);
}

#[cold]
pub(crate) fn subscribe_slow(header: &SignalHeader, rt: &Runtime, cur: CompKey) {
    let sub0 = header.sub0.get();
    if sub0 == NONE_KEY {
        header.sub0.set(cur);
        return;
    }
    if sub0 != SPILLED_KEY {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let sub1 = header.sub1.get();
            if sub1 == NONE_KEY {
                if !rt.is_alive(sub0) {
                    header.sub0.set(cur);
                } else {
                    header.sub1.set(cur);
                }
                return;
            }
            if !rt.is_alive(sub0) {
                header.sub0.set(sub1);
                header.sub1.set(cur);
                return;
            }
            if !rt.is_alive(sub1) {
                header.sub1.set(cur);
                return;
            }
            unsafe {
                *header.many_subs.get() = Some(Box::new(vec![sub0, sub1, cur]));
            }
            header.sub0.set(SPILLED_KEY);
            header.sub1.set(NONE_KEY);
        }
        #[cfg(target_arch = "wasm32")]
        {
            if !rt.is_alive(sub0) {
                header.sub0.set(cur);
                return;
            }
            let mut buf = crate::__Buf::new();
            buf.push(sub0);
            buf.push(cur);
            unsafe {
                *header.many_subs.get() = Some(Box::new(buf));
            }
            header.sub0.set(SPILLED_KEY);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (c_idx, c_gen) = unpack_key(cur);
            unsafe {
                let comps = &*rt.comps.get();
                if comps.get(c_idx).is_some_and(|s| s.gen == c_gen) {
                    let meta = &mut *rt.comp_meta.get();
                    meta.get_unchecked_mut(c_idx)
                        .record_known_sig(header.sig_id.get());
                }
            }
            return;
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    let (c_idx, c_gen) = unpack_key(cur);
    unsafe {
        let comps = &*rt.comps.get();
        #[cfg(not(target_arch = "wasm32"))]
        let meta = &mut *rt.comp_meta.get();
        #[cfg(not(target_arch = "wasm32"))]
        if comps.get(c_idx).is_some_and(|s| s.gen == c_gen)
            && meta.get_unchecked(c_idx).has_known_sig(header.sig_id.get())
        {
            return;
        }
        let opt = &mut *header.many_subs.get();
        let Some(vec) = opt.as_deref_mut() else {
            return;
        };
        #[cfg(target_arch = "wasm32")]
        {
            for i in 0..vec.len() {
                if *vec.get_unchecked(i) == cur {
                    return;
                }
            }
            push_compacting(vec, comps, cur);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if vec.last() == Some(&cur) || vec.contains(&cur) {
                if comps.get(c_idx).is_some_and(|s| s.gen == c_gen) {
                    meta.get_unchecked_mut(c_idx)
                        .record_known_sig(header.sig_id.get());
                }
                return;
            }
            push_compacting(vec, comps, cur);
            if comps.get(c_idx).is_some_and(|s| s.gen == c_gen) {
                meta.get_unchecked_mut(c_idx)
                    .record_known_sig(header.sig_id.get());
            }
        }
    }
}
