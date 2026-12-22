use crate::effect::Effect;
#[cfg(all(target_arch = "wasm32", not(debug_assertions)))]
use crate::runtime::trap_wasm;
use crate::runtime::{
    drop_signal_value, SignalBox, SignalDrop, SignalHeader, BORROW_COUNT_MASK, BORROW_MUT_BIT,
    BORROW_PLAIN_BIT, NONE_KEY, RT,
};
use crate::runtime::{ScopeKey, SIGNAL_DETACHED, SIGNAL_PIN_MASK};
use crate::scope::Scope;
use std::alloc::Layout;
use std::any::TypeId;
use std::cell::Cell;
use std::marker::PhantomData;

/// Returns `true` only for built-in Rust primitives whose `Clone`, `PartialEq`,
/// and `Drop` cannot execute user code or re-enter the signal runtime.
#[cfg_attr(not(target_arch = "wasm32"), inline(always))]
fn is_plain_scalar<T: 'static>() -> bool {
    let tid = TypeId::of::<T>();
    tid == TypeId::of::<bool>()
        || tid == TypeId::of::<char>()
        || tid == TypeId::of::<u8>()
        || tid == TypeId::of::<u16>()
        || tid == TypeId::of::<u32>()
        || tid == TypeId::of::<u64>()
        || tid == TypeId::of::<u128>()
        || tid == TypeId::of::<usize>()
        || tid == TypeId::of::<i8>()
        || tid == TypeId::of::<i16>()
        || tid == TypeId::of::<i32>()
        || tid == TypeId::of::<i64>()
        || tid == TypeId::of::<i128>()
        || tid == TypeId::of::<isize>()
        || tid == TypeId::of::<f32>()
        || tid == TypeId::of::<f64>()
        || tid == TypeId::of::<()>()
}

#[cold]
#[inline(never)]
fn panic_already_borrowed() -> ! {
    #[cfg(all(target_arch = "wasm32", not(debug_assertions)))]
    trap_wasm();
    #[cfg(not(all(target_arch = "wasm32", not(debug_assertions))))]
    panic!("signal already borrowed")
}

#[cold]
#[inline(never)]
fn panic_already_mut_borrowed() -> ! {
    #[cfg(all(target_arch = "wasm32", not(debug_assertions)))]
    trap_wasm();
    #[cfg(not(all(target_arch = "wasm32", not(debug_assertions))))]
    panic!("signal already mutably borrowed")
}

#[cold]
#[inline(never)]
fn panic_borrow_overflow() -> ! {
    #[cfg(all(target_arch = "wasm32", not(debug_assertions)))]
    trap_wasm();
    #[cfg(not(all(target_arch = "wasm32", not(debug_assertions))))]
    panic!("signal borrow count overflow")
}

#[cold]
#[inline(never)]
#[cfg_attr(any(not(target_arch = "wasm32"), feature = "lens"), track_caller)]
fn panic_freed() -> ! {
    #[cfg(all(target_arch = "wasm32", not(debug_assertions)))]
    trap_wasm();
    #[cfg(not(all(target_arch = "wasm32", not(debug_assertions))))]
    panic!("signal read after the view branch or scope that created it was disposed")
}

/// Bring the value up to date and tell whether the signal still exists.
/// One shared function keeps every `get`/`set` instance small on wasm.
#[cfg_attr(not(target_arch = "wasm32"), inline(always))]
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn settle(header: &SignalHeader, gen: u32) -> bool {
    // SAFETY: a signal box never outlives its runtime.
    unsafe { &*header.rt }.refresh(header);
    header.sig_id.get() as u32 == gen
}

/// [`settle`], then subscribe whoever is running. Panics if the signal was freed.
#[cfg_attr(not(target_arch = "wasm32"), inline(always))]
#[cfg_attr(target_arch = "wasm32", inline(never))]
#[cfg_attr(any(not(target_arch = "wasm32"), feature = "lens"), track_caller)]
fn settle_tracked(header: &SignalHeader, gen: u32) {
    if !settle(header, gen) {
        panic_freed();
    }
    // SAFETY: a signal box never outlives its runtime.
    let rt = unsafe { &*header.rt };
    #[cfg(feature = "lens")]
    crate::lens::watch::read(
        header as *const SignalHeader as usize,
        std::panic::Location::caller().into(),
        rt.current_comp.get() != NONE_KEY,
        rt.current_scope.get(),
    );
    rt.track(header);
}

#[cfg_attr(not(target_arch = "wasm32"), inline)]
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn pin(header: &SignalHeader, gen: u32) {
    let pins = header.pins.get();
    assert!(
        header.sig_id.get() as u32 == gen && pins < SIGNAL_PIN_MASK,
        "signal pin overflow or use after scope disposal"
    );
    header.pins.set(pins + 1);
}

#[cfg_attr(not(target_arch = "wasm32"), inline)]
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn unpin(entry: SignalDrop) {
    // SAFETY: signal boxes are never deallocated while the runtime lives.
    let cell = unsafe { &(*entry.0).pins };
    let pins = cell.get();
    assert!(pins & SIGNAL_PIN_MASK > 0, "signal unpin without pin");
    let next = pins - 1;
    cell.set(next);
    if next == SIGNAL_DETACHED {
        // A caller further up the stack may still borrow the value.
        // The runtime is gone only while its thread shuts down.
        let _ = RT.try_with(|rt| rt.retire_signal(entry));
    }
}

struct BorrowGuard<'a>(&'a Cell<u32>);

impl<'a> BorrowGuard<'a> {
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    fn new(cell: &'a Cell<u32>) -> Self {
        let b = cell.get();
        if (b & BORROW_MUT_BIT) != 0 {
            panic_already_mut_borrowed();
        }
        if (b & BORROW_COUNT_MASK) == BORROW_COUNT_MASK {
            panic_borrow_overflow();
        }
        cell.set(b + 1);
        Self(cell)
    }
}

impl Drop for BorrowGuard<'_> {
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    fn drop(&mut self) {
        self.0.set(self.0.get() - 1);
    }
}

struct BorrowMutGuard<'a>(&'a Cell<u32>);

impl<'a> BorrowMutGuard<'a> {
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    fn new(cell: &'a Cell<u32>) -> Self {
        let b = cell.get();
        if (b & !BORROW_PLAIN_BIT) != 0 {
            panic_already_borrowed();
        }
        cell.set(b | BORROW_MUT_BIT);
        Self(cell)
    }
}

impl Drop for BorrowMutGuard<'_> {
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    fn drop(&mut self) {
        self.0.set(self.0.get() & !BORROW_MUT_BIT);
    }
}

/// A reactive value. `Copy` handle backed by a thread-local arena;
/// copies share the same underlying value and subscribers.
///
/// The value is freed when its owner is: a control-flow branch or list row that
/// is replaced, or [`Scope::dispose_all`]. After that, writes do nothing and
/// reads panic; see [`Signal::is_alive`].
pub struct Signal<T> {
    ptr: *const SignalBox<T>,
    gen: u32,
    _marker: PhantomData<*const T>,
}

impl<T> Copy for Signal<T> {}

impl<T> Clone for Signal<T> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Signal<T> {
    pub(crate) fn __identity(&self) -> usize {
        self.ptr as usize
    }

    /// Boxes are never deallocated while the runtime lives, so the header is
    /// readable even for a stale handle.
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    pub(crate) fn header(&self) -> &SignalHeader {
        // SAFETY: signal boxes are never deallocated while the runtime lives.
        unsafe { &*(self.ptr as *const SignalHeader) }
    }

    /// `false` once the signal was freed with the branch, row or scope that
    /// created it. Check this before reading after an `.await`. Does not subscribe.
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    pub fn is_alive(&self) -> bool {
        self.header().sig_id.get() as u32 == self.gen
    }

    /// The signal's box, up to date; panics if the signal was freed.
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    #[cfg_attr(any(not(target_arch = "wasm32"), feature = "lens"), track_caller)]
    fn live(&self) -> &SignalBox<T> {
        if !settle(self.header(), self.gen) {
            panic_freed();
        }
        // SAFETY: signal boxes are never deallocated while the runtime lives. The
        // value is there because the signal is alive.
        unsafe { &*self.ptr }
    }

    /// Keep the allocation alive if its owner scope is disposed before `unpin`.
    #[inline]
    pub(crate) fn pin(&self) {
        pin(self.header(), self.gen);
    }

    /// Whether the owner scope was disposed while this allocation stayed pinned.
    #[inline]
    pub(crate) fn is_detached(&self) -> bool {
        self.header().pins.get() & SIGNAL_DETACHED != 0
    }

    /// Release a [`Signal::pin`]; frees the allocation if its scope already
    /// went away, once no borrow or turn needs the value.
    #[inline]
    pub(crate) fn unpin(&self) {
        unpin((self.ptr as *mut SignalHeader, drop_signal_value::<T>));
    }

    /// Like [`Signal::live`], and subscribes whoever is running.
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    #[cfg_attr(any(not(target_arch = "wasm32"), feature = "lens"), track_caller)]
    fn live_tracked(&self) -> &SignalBox<T> {
        settle_tracked(self.header(), self.gen);
        // SAFETY: as in `live`.
        unsafe { &*self.ptr }
    }

    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    #[cfg_attr(feature = "lens", track_caller)]
    fn notify_all(&self) {
        #[cfg(feature = "lens")]
        crate::lens::signal_set(self.ptr as usize, Some(std::panic::Location::caller()));
        let header = self.header();
        // SAFETY: a signal box never outlives its runtime.
        unsafe { &*header.rt }.notify(header);
    }

    /// Borrowed tracked read: subscribes like [`Signal::get`], but `f`
    /// receives `&T` instead of a clone. The closure runs under the
    /// borrow — do not `set`/`update` this signal inside it.
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn with<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        let sb = self.live_tracked();
        let _guard = BorrowGuard::new(&sb.header.borrow);
        // SAFETY: `live` checked the value, and the guard keeps writers out.
        f(unsafe { &*sb.value.get() })
    }

    /// Borrowed read without subscribing — like [`Signal::with`], but
    /// untracked (use in event handlers).
    #[inline]
    pub fn with_untracked<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        let sb = self.live();
        let _guard = BorrowGuard::new(&sb.header.borrow);
        // SAFETY: `live` checked the value, and the guard keeps writers out.
        f(unsafe { &*sb.value.get() })
    }

    /// Assign and notify unconditionally. Escape hatch for
    /// `T: PartialEq` when a refresh must be forced, and the only
    /// named write (besides [`Signal::update`]) for `T` without
    /// `PartialEq`.
    #[inline]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn set_always(&self, v: T) {
        if !settle(self.header(), self.gen) {
            return;
        }
        // SAFETY: signal boxes are never deallocated while the runtime lives.
        let sb = unsafe { &*self.ptr };
        if sb.header.borrow.get() == BORROW_PLAIN_BIT {
            // SAFETY: alive, not borrowed, and dropping a plain scalar runs no code.
            unsafe { *sb.value.get() = v };
        } else {
            let _guard = BorrowMutGuard::new(&sb.header.borrow);
            // SAFETY: alive, and the guard keeps other borrows out.
            unsafe { *sb.value.get() = v };
        }
        self.notify_all();
    }

    /// Mutate in place; always notifies, even if nothing changed.
    #[inline]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn update(&self, f: impl FnOnce(&mut T)) {
        if !settle(self.header(), self.gen) {
            return;
        }
        // SAFETY: signal boxes are never deallocated while the runtime lives.
        let sb = unsafe { &*self.ptr };
        {
            let _guard = BorrowMutGuard::new(&sb.header.borrow);
            // SAFETY: alive, and the guard keeps other borrows out.
            f(unsafe { &mut *sb.value.get() });
        }
        self.notify_all();
    }

    /// Subscribe an effect owned by `scope` directly to `self` without running
    /// `f` initially. Useful when the initial value has already been rendered.
    #[inline]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn on_change_in(&self, scope: Scope, f: impl FnMut() + 'static) -> Effect {
        #[cfg(feature = "lens")]
        let f = crate::lens::wrap_run(
            crate::lens::RunKind::Effect,
            std::panic::Location::caller(),
            Some(self.ptr as usize),
            f,
        );
        if !settle(self.header(), self.gen) {
            return Effect::from_raw_key(NONE_KEY);
        }
        // SAFETY: signal boxes are never deallocated while the runtime lives.
        let sb = unsafe { &*self.ptr };
        // SAFETY: signal boxes are never deallocated while the runtime lives.
        let rt = unsafe { &*sb.header.rt };
        Effect::from_raw_key(rt.on_change_in_comp(&sb.header, scope.key, f))
    }

    /// Subscribe an effect owned by `scope` directly to `self` without returning
    /// a droppable [`Effect`] handle.
    #[doc(hidden)]
    #[inline]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn __spawn_on_change_in(&self, scope: Scope, f: impl FnMut() + 'static) {
        #[cfg(feature = "lens")]
        let f = crate::lens::wrap_run(
            crate::lens::RunKind::Effect,
            std::panic::Location::caller(),
            Some(self.ptr as usize),
            f,
        );
        if !settle(self.header(), self.gen) {
            return;
        }
        // SAFETY: signal boxes are never deallocated while the runtime lives.
        let sb = unsafe { &*self.ptr };
        // SAFETY: signal boxes are never deallocated while the runtime lives.
        let rt = unsafe { &*sb.header.rt };
        let _ = rt.on_change_in_comp(&sb.header, scope.key, f);
    }
}

impl<T: Clone> Signal<T> {
    /// Current value. Inside an [`Effect`](crate::Effect) this subscribes the effect.
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn get(&self) -> T {
        let sb = self.live_tracked();
        let b = sb.header.borrow.get();
        if (b & (BORROW_PLAIN_BIT | BORROW_MUT_BIT)) == BORROW_PLAIN_BIT {
            // SAFETY: the signal is alive, and cloning a plain scalar runs no user code
            // that could write to it.
            return unsafe { (&*sb.value.get()).clone() };
        }
        let _guard = BorrowGuard::new(&sb.header.borrow);
        // SAFETY: the signal is alive, and the guard keeps writers out.
        unsafe { (&*sb.value.get()).clone() }
    }

    /// Read without subscribing (use in event handlers).
    #[inline]
    pub fn get_untracked(&self) -> T {
        let sb = self.live();
        let b = sb.header.borrow.get();
        if (b & (BORROW_PLAIN_BIT | BORROW_MUT_BIT)) == BORROW_PLAIN_BIT {
            // SAFETY: the signal is alive, and cloning a plain scalar runs no user code
            // that could write to it.
            return unsafe { (&*sb.value.get()).clone() };
        }
        let _guard = BorrowGuard::new(&sb.header.borrow);
        // SAFETY: the signal is alive, and the guard keeps writers out.
        unsafe { (&*sb.value.get()).clone() }
    }
}

impl<T: PartialEq> Signal<T> {
    /// Assign and notify only if `v` differs from the current value;
    /// an equal write is a no-op (compares by borrow, no clone).
    /// `NaN != NaN`, so NaN writes always notify. Force a refresh
    /// with [`Signal::set_always`]. `PartialEq` runs under a borrow:
    /// a custom `eq` must not touch this same signal.
    #[inline]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn set(&self, v: T) {
        if settle(self.header(), self.gen) && self.replace(v) {
            self.notify_all();
        }
    }

    /// Store the new value of a computed and mark its readers.
    #[inline]
    pub(crate) fn store(&self, v: T) {
        if self.replace(v) {
            #[cfg(feature = "lens")]
            crate::lens::signal_set(self.ptr as usize, None);
            let header = self.header();
            // SAFETY: a signal box never outlives its runtime.
            unsafe { &*header.rt }.mark(header);
        }
    }

    /// Write `v` if it differs. The signal must be alive.
    #[cfg_attr(not(target_arch = "wasm32"), inline(always))]
    fn replace(&self, v: T) -> bool {
        // SAFETY: boxes are never deallocated while the runtime lives, and the
        // caller checked that the value is there. A plain scalar runs no user
        // code; otherwise the guard keeps other borrows out.
        unsafe {
            let sb = &*self.ptr;
            let _guard;
            if sb.header.borrow.get() != BORROW_PLAIN_BIT {
                _guard = BorrowMutGuard::new(&sb.header.borrow);
            }
            let val = &mut *sb.value.get();
            if *val == v {
                return false;
            }
            *val = v;
            true
        }
    }
}

/// Create a signal: `let count = signal(0);`
#[cfg_attr(feature = "lens", track_caller)]
pub fn signal<T: 'static>(initial: T) -> Signal<T> {
    signal_with_owner(initial, None)
}

#[cfg_attr(feature = "lens", track_caller)]
pub(crate) fn signal_with_owner<T: 'static>(initial: T, owner: Option<ScopeKey>) -> Signal<T> {
    let borrow_init = if is_plain_scalar::<T>() {
        BORROW_PLAIN_BIT
    } else {
        0
    };
    let (header, gen) = RT.with(|rt| {
        rt.alloc_signal(
            Layout::new::<SignalBox<T>>(),
            borrow_init,
            drop_signal_value::<T>,
            owner,
        )
    });
    let ptr = header as *mut SignalBox<T>;
    // SAFETY: the box was just allocated for `T`, and nobody has a handle yet.
    unsafe { (std::ptr::addr_of!((*ptr).value) as *mut T).write(initial) };
    #[cfg(feature = "lens")]
    crate::lens::signal_created(ptr as usize, std::panic::Location::caller());
    Signal {
        ptr,
        gen,
        _marker: PhantomData,
    }
}
