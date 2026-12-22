use super::slots::{unpack_key, CompKey, SignalHeader, NONE_KEY, SPILLED_KEY};
use super::Runtime;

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
            let mut dead_idx = usize::MAX;
            for i in 0..vec.len() {
                let k = *vec.get_unchecked(i);
                if k == cur {
                    return;
                }
                if dead_idx == usize::MAX {
                    let (idx, gen) = unpack_key(k);
                    if !comps.get(idx).is_some_and(|s| s.gen == gen) {
                        dead_idx = i;
                    }
                }
            }
            if dead_idx != usize::MAX {
                *vec.get_unchecked_mut(dead_idx) = cur;
            } else {
                vec.push(cur);
            }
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
            let pos = vec.iter().position(|&k| {
                let (idx, gen) = unpack_key(k);
                !comps.get(idx).is_some_and(|s| s.gen == gen)
            });
            if let Some(i) = pos {
                *vec.get_unchecked_mut(i) = cur;
            } else {
                vec.push(cur);
            }
            if comps.get(c_idx).is_some_and(|s| s.gen == c_gen) {
                meta.get_unchecked_mut(c_idx)
                    .record_known_sig(header.sig_id.get());
            }
        }
    }
}
