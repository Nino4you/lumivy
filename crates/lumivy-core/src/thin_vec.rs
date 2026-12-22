//! Minimal growable buffer for `wasm32` without `alloc::raw_vec` formatting/panic machinery.
//!
//! Uses a single shared non-generic `RawThinVec` for growth and deallocation so
//! every `ThinVec<T>` shares one tiny growth routine and traps directly on OOM/overflow
//! instead of pulling `capacity_overflow` -> `core::panicking::panic_fmt` -> `core::fmt`.

use std::alloc::{alloc, dealloc, realloc, Layout};
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};
use std::ptr::{self, NonNull};

#[cold]
#[inline(never)]
fn oom_trap() -> ! {
    #[cfg(all(target_arch = "wasm32", not(debug_assertions)))]
    {
        core::arch::wasm32::unreachable()
    }
    #[cfg(not(all(target_arch = "wasm32", not(debug_assertions))))]
    {
        panic!("ThinVec allocation or capacity overflow")
    }
}

#[repr(C)]
struct RawThinVec {
    ptr: *mut u8,
    len: usize,
    cap: usize,
}

impl RawThinVec {
    #[cold]
    #[inline(never)]
    unsafe fn reserve_raw(&mut self, additional: usize, elem_size: usize, elem_align: usize) {
        let Some(need) = self.len.checked_add(additional) else {
            oom_trap()
        };
        if need <= self.cap || elem_size == 0 {
            return;
        }
        let min_cap = if elem_size <= 8 { 8 } else { 4 };
        let doubled = self.cap.saturating_mul(2);
        let new_cap = doubled.max(need).max(min_cap);
        let Some(new_bytes) = new_cap.checked_mul(elem_size) else {
            oom_trap()
        };
        if new_bytes > isize::MAX as usize {
            oom_trap()
        }
        let Ok(new_layout) = Layout::from_size_align(new_bytes, elem_align) else {
            oom_trap()
        };
        let new_ptr = if self.cap == 0 {
            alloc(new_layout)
        } else {
            let old_layout = Layout::from_size_align_unchecked(self.cap * elem_size, elem_align);
            realloc(self.ptr, old_layout, new_bytes)
        };
        if new_ptr.is_null() {
            oom_trap()
        }
        self.ptr = new_ptr;
        self.cap = new_cap;
    }

    #[inline(never)]
    unsafe fn push_raw(&mut self, src: *const u8, elem_size: usize, elem_align: usize) {
        if self.len == self.cap {
            self.reserve_raw(1, elem_size, elem_align);
        }
        if elem_size > 0 {
            ptr::copy_nonoverlapping(src, self.ptr.add(self.len * elem_size), elem_size);
        }
        self.len += 1;
    }

    #[inline(never)]
    unsafe fn dealloc_raw(&mut self, elem_size: usize, elem_align: usize) {
        if self.cap > 0 && elem_size > 0 {
            let layout = Layout::from_size_align_unchecked(self.cap * elem_size, elem_align);
            dealloc(self.ptr, layout);
        }
    }
}

/// Compact growable contiguous array with shared non-generic growth logic.
pub struct ThinVec<T> {
    raw: RawThinVec,
    _marker: PhantomData<T>,
}

impl<T> Default for ThinVec<T> {
    #[inline]
    fn default() -> Self {
        Self::new()
    }
}

impl<T> ThinVec<T> {
    #[inline]
    pub const fn new() -> Self {
        Self {
            raw: RawThinVec {
                ptr: NonNull::<T>::dangling().as_ptr() as *mut u8,
                len: 0,
                cap: if std::mem::size_of::<T>() == 0 {
                    usize::MAX
                } else {
                    0
                },
            },
            _marker: PhantomData,
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.raw.len
    }

    #[inline]
    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.raw.len == 0
    }

    #[inline]
    #[allow(dead_code)]
    pub fn capacity(&self) -> usize {
        self.raw.cap
    }

    #[inline]
    pub fn as_slice(&self) -> &[T] {
        // SAFETY: the first `len` elements are initialized.
        unsafe { std::slice::from_raw_parts(self.raw.ptr as *const T, self.raw.len) }
    }

    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [T] {
        // SAFETY: the first `len` elements are initialized. `&mut self` is unique.
        unsafe { std::slice::from_raw_parts_mut(self.raw.ptr as *mut T, self.raw.len) }
    }

    #[inline]
    pub fn reserve(&mut self, additional: usize) {
        if self.raw.cap.wrapping_sub(self.raw.len) < additional {
            // SAFETY: size and alignment are those of `T`.
            unsafe {
                self.raw.reserve_raw(
                    additional,
                    std::mem::size_of::<T>(),
                    std::mem::align_of::<T>(),
                );
            }
        }
    }

    #[inline]
    pub fn push(&mut self, val: T) {
        let val = std::mem::ManuallyDrop::new(val);
        // SAFETY: copies one `T` by its bytes; `ManuallyDrop` keeps the original
        // from being dropped too.
        unsafe {
            self.raw.push_raw(
                &*val as *const T as *const u8,
                std::mem::size_of::<T>(),
                std::mem::align_of::<T>(),
            );
        }
    }

    #[inline]
    pub fn pop(&mut self) -> Option<T> {
        if self.raw.len == 0 {
            return None;
        }
        self.raw.len -= 1;
        // SAFETY: the element was initialized and is now behind `len`.
        Some(unsafe { ptr::read((self.raw.ptr as *const T).add(self.raw.len)) })
    }

    #[inline]
    pub fn clear(&mut self) {
        let len = self.raw.len;
        self.raw.len = 0;
        if std::mem::needs_drop::<T>() && len > 0 {
            // SAFETY: these elements were initialized; `len` is already 0, so a
            // panicking drop cannot drop them twice.
            unsafe {
                ptr::drop_in_place(ptr::slice_from_raw_parts_mut(self.raw.ptr as *mut T, len));
            }
        }
    }

    #[inline]
    pub fn truncate(&mut self, new_len: usize) {
        if new_len < self.raw.len {
            let drop_len = self.raw.len - new_len;
            self.raw.len = new_len;
            if std::mem::needs_drop::<T>() {
                // SAFETY: as in `clear`, for the elements behind `new_len`.
                unsafe {
                    ptr::drop_in_place(ptr::slice_from_raw_parts_mut(
                        (self.raw.ptr as *mut T).add(new_len),
                        drop_len,
                    ));
                }
            }
        }
    }

    #[inline]
    pub fn extend_from_slice(&mut self, other: &[T])
    where
        T: Copy,
    {
        if other.is_empty() {
            return;
        }
        self.reserve(other.len());
        // SAFETY: `reserve` made room, `T: Copy`, and the buffers are distinct.
        unsafe {
            ptr::copy_nonoverlapping(
                other.as_ptr(),
                (self.raw.ptr as *mut T).add(self.raw.len),
                other.len(),
            );
        }
        self.raw.len += other.len();
    }

    /// Turn this buffer into an owned cursor that frees only the backing buffer
    /// on drop (caller consumes every item via [`__ThinConsume::take_next`]).
    #[inline]
    pub fn into_consume(self) -> __ThinConsume<T> {
        let me = std::mem::ManuallyDrop::new(self);
        __ThinConsume {
            raw: RawThinVec {
                ptr: me.raw.ptr,
                len: me.raw.len,
                cap: me.raw.cap,
            },
            pos: 0,
            _marker: PhantomData,
        }
    }
}

/// Owned forward cursor over a [`ThinVec`] that avoids emitting `drop_in_place::<T>`
/// when the caller moves out every item.
#[doc(hidden)]
pub struct __ThinConsume<T> {
    raw: RawThinVec,
    pos: usize,
    _marker: PhantomData<T>,
}

impl<T> __ThinConsume<T> {
    #[inline]
    pub fn peek(&self) -> Option<&T> {
        if self.pos == self.raw.len {
            return None;
        }
        // SAFETY: `pos < len`.
        Some(unsafe { &*(self.raw.ptr as *const T).add(self.pos) })
    }

    #[inline]
    pub fn take_next(&mut self) -> Option<T> {
        if self.pos == self.raw.len {
            return None;
        }
        let i = self.pos;
        self.pos += 1;
        // SAFETY: `i < len`, and `pos` moved on, so it is read once.
        Some(unsafe { ptr::read((self.raw.ptr as *const T).add(i)) })
    }
}

impl<T> Drop for __ThinConsume<T> {
    #[inline]
    fn drop(&mut self) {
        debug_assert_eq!(
            self.pos, self.raw.len,
            "__ThinConsume dropped with unconsumed items"
        );
        // SAFETY: `cap` and `T` are what the buffer was allocated with; the elements
        // are gone.
        unsafe {
            self.raw
                .dealloc_raw(std::mem::size_of::<T>(), std::mem::align_of::<T>());
        }
    }
}

impl<T: Copy> Clone for ThinVec<T> {
    fn clone(&self) -> Self {
        let mut out = Self::new();
        out.extend_from_slice(self.as_slice());
        out
    }
}

impl<T> Deref for ThinVec<T> {
    type Target = [T];
    #[inline]
    fn deref(&self) -> &[T] {
        self.as_slice()
    }
}

impl<T> DerefMut for ThinVec<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut [T] {
        self.as_mut_slice()
    }
}

impl<T> Drop for ThinVec<T> {
    fn drop(&mut self) {
        self.clear();
        // SAFETY: `cap` and `T` are what the buffer was allocated with; the elements
        // are gone.
        unsafe {
            self.raw
                .dealloc_raw(std::mem::size_of::<T>(), std::mem::align_of::<T>());
        }
    }
}

pub struct ThinIntoIter<T> {
    raw: RawThinVec,
    start: usize,
    _marker: PhantomData<T>,
}

impl<T> IntoIterator for ThinVec<T> {
    type Item = T;
    type IntoIter = ThinIntoIter<T>;

    #[inline]
    fn into_iter(self) -> ThinIntoIter<T> {
        let me = std::mem::ManuallyDrop::new(self);
        ThinIntoIter {
            raw: RawThinVec {
                ptr: me.raw.ptr,
                len: me.raw.len,
                cap: me.raw.cap,
            },
            start: 0,
            _marker: PhantomData,
        }
    }
}

impl<T> Iterator for ThinIntoIter<T> {
    type Item = T;

    #[inline]
    fn next(&mut self) -> Option<T> {
        if self.start == self.raw.len {
            return None;
        }
        let i = self.start;
        self.start += 1;
        // SAFETY: `i < len`, and `start` moved on, so it is read once.
        Some(unsafe { ptr::read((self.raw.ptr as *const T).add(i)) })
    }
}

impl<T> DoubleEndedIterator for ThinIntoIter<T> {
    #[inline]
    fn next_back(&mut self) -> Option<T> {
        if self.start == self.raw.len {
            return None;
        }
        self.raw.len -= 1;
        // SAFETY: the element was initialized and is now behind `len`.
        Some(unsafe { ptr::read((self.raw.ptr as *const T).add(self.raw.len)) })
    }
}

impl<T> Drop for ThinIntoIter<T> {
    fn drop(&mut self) {
        if std::mem::needs_drop::<T>() && self.start < self.raw.len {
            // SAFETY: `start..len` was not handed out yet.
            unsafe {
                ptr::drop_in_place(ptr::slice_from_raw_parts_mut(
                    (self.raw.ptr as *mut T).add(self.start),
                    self.raw.len - self.start,
                ));
            }
        }
        // SAFETY: `cap` and `T` are what the buffer was allocated with; the elements
        // are gone.
        unsafe {
            self.raw
                .dealloc_raw(std::mem::size_of::<T>(), std::mem::align_of::<T>());
        }
    }
}

/// Concatenate string slices into a standard `String` without calling `RawVec::reserve`.
#[cfg(target_arch = "wasm32")]
pub fn concat_string(parts: &[&str]) -> String {
    let mut total = 0usize;
    for p in parts {
        let Some(next) = total.checked_add(p.len()) else {
            oom_trap()
        };
        total = next;
    }
    if total == 0 {
        return String::new();
    }
    if total > isize::MAX as usize {
        oom_trap()
    }
    // SAFETY: alignment 1, and `total` was checked against `isize::MAX`.
    let layout = unsafe { Layout::from_size_align_unchecked(total, 1) };
    // SAFETY: `total` is not 0 here.
    let ptr = unsafe { alloc(layout) };
    if ptr.is_null() {
        oom_trap()
    }
    let mut off = 0usize;
    for p in parts {
        // SAFETY: the parts add up to `total`.
        unsafe {
            ptr::copy_nonoverlapping(p.as_ptr(), ptr.add(off), p.len());
        }
        off += p.len();
    }
    // SAFETY: `total` bytes were allocated and filled with whole `str`s.
    unsafe { String::from_utf8_unchecked(Vec::from_raw_parts(ptr, total, total)) }
}

#[cfg(test)]
mod tests {
    use super::ThinVec;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn push_pop_grow_truncate_and_drop_count() {
        struct Tracked(u32, Rc<Cell<usize>>);
        impl Drop for Tracked {
            fn drop(&mut self) {
                self.1.set(self.1.get() + 1);
            }
        }
        let drops = Rc::new(Cell::new(0));
        {
            let mut v = ThinVec::new();
            for i in 0..30 {
                v.push(Tracked(i, drops.clone()));
            }
            assert_eq!(v.len(), 30);
            assert_eq!(v[29].0, 29);
            assert_eq!(v.pop().unwrap().0, 29);
            assert_eq!(drops.get(), 1);
            v.truncate(10);
            assert_eq!(v.len(), 10);
            assert_eq!(drops.get(), 20);
        }
        assert_eq!(drops.get(), 30);
    }

    #[test]
    fn into_iter_rev_and_partial_drop() {
        struct Tracked(u32, Rc<Cell<usize>>);
        impl Drop for Tracked {
            fn drop(&mut self) {
                self.1.set(self.1.get() + 1);
            }
        }
        let drops = Rc::new(Cell::new(0));
        let mut v = ThinVec::new();
        for i in 0..6 {
            v.push(Tracked(i, drops.clone()));
        }
        let mut it = v.into_iter().rev();
        assert_eq!(it.next().unwrap().0, 5);
        assert_eq!(it.next().unwrap().0, 4);
        assert_eq!(drops.get(), 2);
        drop(it);
        assert_eq!(drops.get(), 6);
    }

    #[test]
    fn zst_and_copy_clone_and_extend() {
        let mut z = ThinVec::<()>::new();
        for _ in 0..10 {
            z.push(());
        }
        assert_eq!(z.len(), 10);
        assert_eq!(z.pop(), Some(()));

        let mut a = ThinVec::<u32>::new();
        a.extend_from_slice(&[1, 2, 3, 4, 5]);
        let b = a.clone();
        assert_eq!(&*b, &[1, 2, 3, 4, 5]);
    }

    #[test]
    fn into_consume_moves_every_item_and_frees_buffer() {
        struct Tracked(u32, Rc<Cell<usize>>);
        impl Drop for Tracked {
            fn drop(&mut self) {
                self.1.set(self.1.get() + 1);
            }
        }
        let drops = Rc::new(Cell::new(0));
        let mut v = ThinVec::new();
        for i in 0..5 {
            v.push(Tracked(i, drops.clone()));
        }
        let mut c = v.into_consume();
        assert_eq!(c.peek().unwrap().0, 0);
        let mut seen = Vec::new();
        while let Some(item) = c.take_next() {
            seen.push(item.0);
        }
        assert_eq!(seen, vec![0, 1, 2, 3, 4]);
        assert_eq!(drops.get(), 5);
    }
}
