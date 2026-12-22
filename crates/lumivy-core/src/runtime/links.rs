//! Dependency edges. Every link is in two lists: the sources of its
//! computation (in read order) and the subscribers of its signal.
//!
//! SAFETY, for all blocks here: link and slot indexes always point into their
//! arenas, which never shrink. Signal boxes are never deallocated while the
//! runtime lives, and freeing a signal clears `sig` in its links. No reference
//! or pointer into an arena is kept across a push or across user code.

use super::slots::{unpack_key, SignalHeader, NONE_KEY};
use super::Runtime;
use std::ptr::null;

/// Index 0 means "none"; the arena starts with an unused entry.
#[derive(Clone, Copy)]
pub(crate) struct Link {
    /// Null once the signal was freed.
    pub(crate) sig: *const SignalHeader,
    /// Slot index of the subscriber.
    pub(crate) comp: u32,
    /// Next source of `comp`, or the next free link.
    pub(crate) next_dep: u32,
    pub(crate) prev_sub: u32,
    pub(crate) next_sub: u32,
}

/// Where the running computation is in its list of sources: the link it read
/// last (low half) and the one that followed in its previous run. Both are 0
/// for "none". One value, so saving it right after a write stays fast.
#[derive(Clone, Copy)]
pub(crate) struct Cursor(u64);

impl Cursor {
    #[inline(always)]
    pub(crate) const fn new(last: u32, next: u32) -> Self {
        Self(last as u64 | (next as u64) << 32)
    }

    #[inline(always)]
    pub(super) fn last(self) -> u32 {
        self.0 as u32
    }

    #[inline(always)]
    pub(super) fn next(self) -> u32 {
        (self.0 >> 32) as u32
    }
}

impl Runtime {
    /// Pointer to link `l`, valid until the next link is created.
    #[inline(always)]
    pub(super) fn link(&self, l: u32) -> *mut Link {
        // SAFETY: see the module docs.
        unsafe { (*self.links.get()).as_mut_ptr().add(l as usize) }
    }

    /// Subscribe the running computation to `header`. Reading the same sources
    /// in the same order as last time only moves the cursor.
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn track(&self, header: &SignalHeader) {
        let cur = self.current_comp.get();
        if cur == NONE_KEY {
            return;
        }
        let cursor = self.cursor.get();
        let next = cursor.next();
        // SAFETY: see the module docs. Entry 0 exists once anything was
        // subscribed; `next` is 0 otherwise.
        if next != 0 && std::ptr::eq(unsafe { (*self.link(next)).sig }, header) {
            // SAFETY: as above.
            let after = unsafe { (*self.link(next)).next_dep };
            // With a single source there is nothing to mix up.
            if after != 0 || cursor.last() != 0 {
                header.stamp.set(self.stamp());
            }
            self.cursor.set(Cursor::new(next, after));
        } else {
            self.track_other(header, unpack_key(cur).0);
        }
    }

    /// Number of the current run, given on first use.
    #[inline(always)]
    fn stamp(&self) -> u64 {
        let mut stamp = self.run_stamp.get();
        if stamp == 0 {
            stamp = self.next_stamp.get() + 1;
            self.next_stamp.set(stamp);
            self.run_stamp.set(stamp);
        }
        stamp
    }

    /// A source that is new, read again or read in another order.
    #[inline(never)]
    fn track_other(&self, header: &SignalHeader, idx: usize) {
        let cursor = self.cursor.get();
        let last = cursor.last();
        let stamp = self.stamp();
        // SAFETY: see the module docs.
        let was_last = last != 0 && std::ptr::eq(unsafe { (*self.link(last)).sig }, header);
        if header.stamp.replace(stamp) != stamp && !was_last {
            let l = self.subscribe(header, idx, last, cursor.next());
            self.cursor.set(Cursor::new(l, cursor.next()));
        }
    }

    /// Add `header` to the sources of `idx`, between `last` and `next_dep`.
    pub(crate) fn subscribe(
        &self,
        header: &SignalHeader,
        idx: usize,
        last: u32,
        next_dep: u32,
    ) -> u32 {
        let prev_sub = header.subs_tail.get();
        let link = Link {
            sig: header,
            comp: idx as u32,
            next_dep,
            prev_sub,
            next_sub: 0,
        };
        // SAFETY: see the module docs.
        unsafe {
            let free = self.free_link.get();
            let l = if free != 0 {
                let p = self.link(free);
                self.free_link.set((*p).next_dep);
                *p = link;
                free
            } else {
                let links = &mut *self.links.get();
                if links.is_empty() {
                    links.push(Link {
                        sig: null(),
                        ..link
                    });
                }
                links.push(link);
                (links.len() - 1) as u32
            };
            self.set_next_source(idx, last, l);
            match prev_sub {
                0 => header.subs_head.set(l),
                p => (*self.link(p)).next_sub = l,
            }
            header.subs_tail.set(l);
            l
        }
    }

    #[inline]
    fn set_next_source(&self, idx: usize, last: u32, l: u32) {
        // SAFETY: see the module docs.
        unsafe {
            match last {
                0 => (*self.slot(idx)).deps_head = l,
                last => (*self.link(last)).next_dep = l,
            }
        }
    }

    /// Drop the sources of `idx` behind `last`, starting with `l`.
    #[inline(never)]
    pub(super) fn drop_sources(&self, idx: usize, last: u32, mut l: u32) {
        self.set_next_source(idx, last, 0);
        while l != 0 {
            // SAFETY: see the module docs.
            unsafe {
                let p = self.link(l);
                let Link {
                    sig,
                    next_dep,
                    prev_sub,
                    next_sub,
                    ..
                } = *p;
                if !sig.is_null() {
                    match prev_sub {
                        0 => (*sig).subs_head.set(next_sub),
                        s => (*self.link(s)).next_sub = next_sub,
                    }
                    match next_sub {
                        0 => (*sig).subs_tail.set(prev_sub),
                        s => (*self.link(s)).prev_sub = prev_sub,
                    }
                }
                (*p).next_dep = self.free_link.replace(l);
                l = next_dep;
            }
        }
    }

    /// Unsubscribe a disposed computation from everything.
    #[inline]
    pub(super) fn drop_all_sources(&self, idx: usize) {
        // SAFETY: see the module docs.
        let head = unsafe { (*self.slot(idx)).deps_head };
        if head != 0 {
            self.drop_sources(idx, 0, head);
        }
    }

    /// Cut a freed signal out of its links and its computed.
    #[inline]
    pub(super) fn detach_signal(&self, header: &SignalHeader) {
        let mut l = header.subs_head.replace(0);
        header.subs_tail.set(0);
        while l != 0 {
            // SAFETY: see the module docs.
            unsafe {
                let p = self.link(l);
                (*p).sig = null();
                l = (*p).next_sub;
            }
        }
        let source = header.source.replace(0);
        if source != 0 {
            // SAFETY: see the module docs. The slots are gone only while the
            // runtime drops, hence the checked access.
            if let Some(slot) = unsafe { (&mut *self.comps.get()).get_mut(source as usize - 1) } {
                slot.out = null();
            }
        }
    }
}
