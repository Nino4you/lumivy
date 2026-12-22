//! Minimal O(1) power-of-2 segregated free-list allocator for single-threaded `wasm32`.
//! Replaces `dlmalloc` (~9 KB raw) with ~500 bytes of WASM and zero per-block headers.

use core::alloc::Layout;
use core::ptr::{copy_nonoverlapping, null_mut};

const MIN_CLASS: usize = 16;
const MIN_SHIFT: u32 = 4;
const MAX_SIZE: usize = 1 << 30;
const BUCKETS: usize = 27; // 2^4 ..= 2^30
const PAGE_SIZE: usize = 65_536;

struct AllocState {
    cursor: usize,
    limit: usize,
    free: [usize; BUCKETS],
}

impl AllocState {
    const fn new() -> Self {
        Self {
            cursor: 0,
            limit: 0,
            free: [0; BUCKETS],
        }
    }

    #[inline]
    fn size_class(size: usize) -> Option<(usize, usize)> {
        if size > MAX_SIZE {
            return None;
        }
        let class = size.max(MIN_CLASS).next_power_of_two();
        Some((class, (class.trailing_zeros() - MIN_SHIFT) as usize))
    }

    unsafe fn bump(
        &mut self,
        size: usize,
        align: usize,
        grow: fn(usize) -> Option<usize>,
    ) -> *mut u8 {
        let mut aligned = (self.cursor.wrapping_add(align - 1)) & !(align - 1);
        if self.cursor == 0 || aligned < self.cursor || aligned.saturating_add(size) > self.limit {
            let need = size.saturating_add(align.saturating_sub(MIN_CLASS));
            let pages = (need.saturating_add(PAGE_SIZE - 1)) >> 16;
            let pages = pages.max(1);
            let Some(base) = grow(pages) else {
                return null_mut();
            };
            let end = base.saturating_add(pages << 16);
            if self.cursor != 0 && base == self.limit {
                self.limit = end;
            } else {
                self.cursor = base;
                self.limit = end;
            }
            aligned = (self.cursor.wrapping_add(align - 1)) & !(align - 1);
            if aligned.saturating_add(size) > self.limit {
                return null_mut();
            }
        }
        self.cursor = aligned + size;
        aligned as *mut u8
    }

    unsafe fn alloc_with(&mut self, layout: Layout, grow: fn(usize) -> Option<usize>) -> *mut u8 {
        if layout.align() > MIN_CLASS {
            let size = layout.size().max(MIN_CLASS);
            return self.bump(size, layout.align(), grow);
        }
        let Some((class, bucket)) = Self::size_class(layout.size()) else {
            return null_mut();
        };
        let head = self.free[bucket];
        if head != 0 {
            self.free[bucket] = *(head as *const usize);
            return head as *mut u8;
        }
        self.bump(class, MIN_CLASS, grow)
    }

    unsafe fn dealloc_with(&mut self, ptr: *mut u8, layout: Layout) {
        if ptr.is_null() || layout.align() > MIN_CLASS {
            return;
        }
        if let Some((_, bucket)) = Self::size_class(layout.size()) {
            *(ptr as *mut usize) = self.free[bucket];
            self.free[bucket] = ptr as usize;
        }
    }

    unsafe fn realloc_with(
        &mut self,
        ptr: *mut u8,
        layout: Layout,
        new_size: usize,
        grow: fn(usize) -> Option<usize>,
    ) -> *mut u8 {
        if layout.align() <= MIN_CLASS {
            if let (Some((old_c, _)), Some((new_c, _))) =
                (Self::size_class(layout.size()), Self::size_class(new_size))
            {
                if old_c == new_c {
                    return ptr;
                }
            }
        }
        let Ok(new_layout) = Layout::from_size_align(new_size, layout.align()) else {
            return null_mut();
        };
        let new_ptr = self.alloc_with(new_layout, grow);
        if !new_ptr.is_null() {
            copy_nonoverlapping(ptr, new_ptr, layout.size().min(new_size));
            self.dealloc_with(ptr, layout);
        }
        new_ptr
    }
}

#[cfg(all(
    target_arch = "wasm32",
    not(target_feature = "atomics"),
    feature = "wasm-alloc"
))]
mod global {
    use super::*;
    use core::alloc::GlobalAlloc;
    use core::cell::UnsafeCell;

    struct WasmAlloc(UnsafeCell<AllocState>);
    // SAFETY: wasm32 without atomics has one thread.
    unsafe impl Sync for WasmAlloc {}

    fn wasm_grow(pages: usize) -> Option<usize> {
        let prev = core::arch::wasm32::memory_grow(0, pages);
        (prev != usize::MAX).then_some(prev << 16)
    }

    // SAFETY: blocks come from memory that `memory.grow` returned, are aligned
    // to their class and are reused only after `dealloc`.
    unsafe impl GlobalAlloc for WasmAlloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            (*self.0.get()).alloc_with(layout, wasm_grow)
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            (*self.0.get()).dealloc_with(ptr, layout);
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            (*self.0.get()).realloc_with(ptr, layout, new_size, wasm_grow)
        }
    }

    #[global_allocator]
    static ALLOC: WasmAlloc = WasmAlloc(UnsafeCell::new(AllocState::new()));
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const TEST_PAGES: usize = 8;

    thread_local! {
        static TEST_HEAP: RefCell<Option<(Vec<u8>, usize, usize)>> = const { RefCell::new(None) };
    }

    fn mock_grow(pages: usize) -> Option<usize> {
        TEST_HEAP.with(|cell| {
            let mut guard = cell.borrow_mut();
            let (_buf, aligned_base, used) = guard.as_mut()?;
            if *used + pages > TEST_PAGES {
                return None;
            }
            let base = *aligned_base + (*used * PAGE_SIZE);
            *used += pages;
            Some(base)
        })
    }

    #[test]
    fn alloc_reuse_and_realloc() {
        let mut buf = vec![0u8; PAGE_SIZE * (TEST_PAGES + 1)];
        let raw = buf.as_mut_ptr() as usize;
        let aligned = (raw + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
        TEST_HEAP.with(|cell| {
            *cell.borrow_mut() = Some((buf, aligned, 0));
        });
        let mut st = AllocState::new();
        // SAFETY: the blocks are used within their layouts and freed once.
        unsafe {
            let l1 = Layout::from_size_align(24, 8).unwrap();
            let p1 = st.alloc_with(l1, mock_grow);
            assert!(!p1.is_null());
            assert_eq!((p1 as usize) % 16, 0);
            core::ptr::write_bytes(p1, 0xAB, 24);

            // Realloc within same 32-byte class stays in-place.
            let p1_same = st.realloc_with(p1, l1, 30, mock_grow);
            assert_eq!(p1_same, p1);
            assert_eq!(*p1_same, 0xAB);

            // Realloc to larger 64-byte class copies data and recycles 32-byte block.
            let l1_30 = Layout::from_size_align(30, 8).unwrap();
            let p2 = st.realloc_with(p1_same, l1_30, 48, mock_grow);
            assert_ne!(p2, p1);
            assert_eq!(*p2, 0xAB);

            // Next 32-byte allocation pops the recycled block p1.
            let p3 = st.alloc_with(l1, mock_grow);
            assert_eq!(p3, p1);

            // High alignment (> 16) is honored cleanly.
            let l_hi = Layout::from_size_align(64, 64).unwrap();
            let p_hi = st.alloc_with(l_hi, mock_grow);
            assert!(!p_hi.is_null());
            assert_eq!((p_hi as usize) % 64, 0);
            st.dealloc_with(p_hi, l_hi);

            st.dealloc_with(p2, Layout::from_size_align(48, 8).unwrap());
            st.dealloc_with(p3, l1);
        }
        TEST_HEAP.with(|cell| *cell.borrow_mut() = None);
    }
}
