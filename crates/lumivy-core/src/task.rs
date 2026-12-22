//! Minimal single-threaded executor for UI futures.
//!
//! [`spawn_local`] queues a `!Send` future on the current thread. A platform
//! scheduler set with [`set_scheduler`] decides when [`run_until_stalled`]
//! runs; `lumivy-web` installs one that uses the browser microtask queue.
//! Without a scheduler (native tests) call [`run_until_stalled`] yourself.
//! Wakers may be called from any thread; the tasks still run on the thread
//! that spawned them.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Wake, Waker};

type LocalFuture = Pin<Box<dyn Future<Output = ()>>>;

struct ReadyQueue {
    ids: Mutex<Vec<(u32, u32)>>,
    scheduled: AtomicBool,
}

struct TaskWaker {
    idx: u32,
    gen: u32,
    queue: Arc<ReadyQueue>,
}

static SCHEDULER: AtomicPtr<()> = AtomicPtr::new(std::ptr::null_mut());

fn schedule(queue: &ReadyQueue) {
    if !queue.scheduled.swap(true, Ordering::AcqRel) {
        let f = SCHEDULER.load(Ordering::Acquire);
        if !f.is_null() {
            // SAFETY: only `set_scheduler` stores non-null values, always a `fn()`.
            let f: fn() = unsafe { std::mem::transmute::<*mut (), fn()>(f) };
            f();
        }
    }
}

impl Wake for TaskWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        if let Ok(mut ids) = self.queue.ids.lock() {
            ids.push((self.idx, self.gen));
        }
        schedule(&self.queue);
    }
}

enum Slot {
    Free(u32),
    Idle(u32, LocalFuture, Waker),
    Running(u32),
    Aborted(u32),
}

impl Slot {
    fn gen(&self) -> u32 {
        match self {
            Slot::Free(g) | Slot::Idle(g, ..) | Slot::Running(g) | Slot::Aborted(g) => *g,
        }
    }
}

struct Executor {
    slots: RefCell<Vec<Slot>>,
    free: RefCell<Vec<u32>>,
    queue: Arc<ReadyQueue>,
}

thread_local! {
    static EXEC: Executor = Executor {
        slots: RefCell::new(Vec::new()),
        free: RefCell::new(Vec::new()),
        queue: Arc::new(ReadyQueue {
            ids: Mutex::new(Vec::new()),
            scheduled: AtomicBool::new(false),
        }),
    };
    static CURRENT_TASK: Cell<Option<(u32, u32)>> = const { Cell::new(None) };
    static ABORT_CURRENT: Cell<bool> = const { Cell::new(false) };
}

/// Abort the task currently being polled once its poll returns. Used when a
/// task has failed and only needs to unwind before the error is reported.
#[doc(hidden)]
pub fn abort_current() {
    if CURRENT_TASK.with(Cell::get).is_some() {
        ABORT_CURRENT.with(|c| c.set(true));
    }
}

struct TaskStateGuard {
    prev_task: Option<(u32, u32)>,
    prev_abort: bool,
}

impl TaskStateGuard {
    fn enter(task: (u32, u32)) -> Self {
        let prev_task = CURRENT_TASK.with(|c| c.replace(Some(task)));
        let prev_abort = ABORT_CURRENT.with(|c| c.replace(false));
        Self {
            prev_task,
            prev_abort,
        }
    }

    fn abort_requested(&self) -> bool {
        ABORT_CURRENT.with(Cell::get)
    }
}

impl Drop for TaskStateGuard {
    fn drop(&mut self) {
        CURRENT_TASK.with(|c| c.set(self.prev_task));
        ABORT_CURRENT.with(|c| c.set(self.prev_abort));
    }
}

/// Handle to a spawned task. Dropping it does not cancel the task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskHandle {
    idx: u32,
    gen: u32,
}

impl TaskHandle {
    /// Cancel the task. Its future is dropped; a running task is dropped when
    /// its current poll returns.
    pub fn abort(self) {
        let _ = EXEC.try_with(|ex| {
            let dropped = {
                let mut slots = ex.slots.borrow_mut();
                let Some(slot) = slots.get_mut(self.idx as usize) else {
                    return;
                };
                if slot.gen() != self.gen {
                    return;
                }
                match std::mem::replace(slot, Slot::Free(self.gen.wrapping_add(1))) {
                    Slot::Idle(_, fut, _) => Some(fut),
                    Slot::Running(g) => {
                        *slot = Slot::Aborted(g);
                        return;
                    }
                    other => {
                        *slot = other;
                        return;
                    }
                }
            };
            ex.free.borrow_mut().push(self.idx);
            drop(dropped);
        });
    }

    /// `true` while the task has not completed or been aborted.
    pub fn is_pending(self) -> bool {
        EXEC.try_with(|ex| {
            matches!(
                ex.slots.borrow().get(self.idx as usize),
                Some(Slot::Idle(g, ..) | Slot::Running(g)) if *g == self.gen
            )
        })
        .unwrap_or(false)
    }
}

/// Abort every task of this thread. For servers that reuse a thread for the
/// next page.
#[doc(hidden)]
pub fn __abort_all() {
    let tasks: Vec<TaskHandle> = EXEC
        .try_with(|ex| {
            let slots = ex.slots.borrow();
            let handle = |(idx, slot): (usize, &Slot)| TaskHandle {
                idx: idx as u32,
                gen: slot.gen(),
            };
            slots.iter().enumerate().map(handle).collect()
        })
        .unwrap_or_default();
    for task in tasks {
        task.abort();
    }
}

/// Install the function that arranges a later call to [`run_until_stalled`]
/// after a task is woken (e.g. a browser microtask).
pub fn set_scheduler(f: fn()) {
    SCHEDULER.store(f as *const () as *mut (), Ordering::Release);
}

/// Spawn a future on the current thread's executor.
pub fn spawn_local(fut: impl Future<Output = ()> + 'static) -> TaskHandle {
    EXEC.with(|ex| {
        let idx = ex.free.borrow_mut().pop();
        let mut slots = ex.slots.borrow_mut();
        let (idx, gen) = match idx {
            Some(i) => (i, slots[i as usize].gen()),
            None => {
                slots.push(Slot::Free(0));
                ((slots.len() - 1) as u32, 0)
            }
        };
        let waker = Waker::from(Arc::new(TaskWaker {
            idx,
            gen,
            queue: ex.queue.clone(),
        }));
        let w2 = waker.clone();
        slots[idx as usize] = Slot::Idle(gen, Box::pin(fut), waker);
        drop(slots);
        w2.wake();
        TaskHandle { idx, gen }
    })
}

/// Poll every woken task until none is ready. Returns the number of polls.
pub fn run_until_stalled() -> usize {
    EXEC.with(|ex| {
        let mut polls = 0;
        loop {
            ex.queue.scheduled.store(false, Ordering::Release);
            let batch = match ex.queue.ids.lock() {
                Ok(mut ids) => std::mem::take(&mut *ids),
                Err(_) => break,
            };
            if batch.is_empty() {
                break;
            }
            for pos in 0..batch.len() {
                let (idx, gen) = batch[pos];
                let taken = {
                    let mut slots = ex.slots.borrow_mut();
                    match slots.get_mut(idx as usize) {
                        Some(slot @ Slot::Idle(..)) if slot.gen() == gen => {
                            match std::mem::replace(slot, Slot::Running(gen)) {
                                Slot::Idle(_, fut, waker) => Some((fut, waker)),
                                _ => None,
                            }
                        }
                        _ => None,
                    }
                };
                let Some((mut fut, waker)) = taken else {
                    continue;
                };
                polls += 1;
                let guard = TaskStateGuard::enter((idx, gen));
                let polled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    crate::__turn(|| fut.as_mut().poll(&mut Context::from_waker(&waker)))
                }));
                let done = match polled {
                    Ok(poll) => poll.is_ready(),
                    Err(payload) => {
                        drop(guard);
                        let mut slots = ex.slots.borrow_mut();
                        if let Some(slot) = slots.get_mut(idx as usize) {
                            *slot = Slot::Free(gen.wrapping_add(1));
                        }
                        drop(slots);
                        ex.free.borrow_mut().push(idx);
                        drop(fut);
                        let mut restored = false;
                        if let Ok(mut ids) = ex.queue.ids.lock() {
                            let later = std::mem::take(&mut *ids);
                            ids.extend(batch[pos + 1..].iter().copied());
                            ids.extend(later);
                            restored = !ids.is_empty();
                        }
                        if restored {
                            schedule(&ex.queue);
                        }
                        std::panic::resume_unwind(payload);
                    }
                };
                let abort = guard.abort_requested();
                drop(guard);
                let mut slots = ex.slots.borrow_mut();
                let slot = &mut slots[idx as usize];
                let aborted = matches!(slot, Slot::Aborted(_));
                if done || aborted || abort {
                    *slot = Slot::Free(gen.wrapping_add(1));
                    drop(slots);
                    ex.free.borrow_mut().push(idx);
                    drop(fut);
                } else {
                    *slot = Slot::Idle(gen, fut, waker);
                }
            }
        }
        polls
    })
}

/// Run a future to completion on the current thread, parking while it waits.
/// Spawned local tasks are polled in between. Native targets only.
#[cfg(not(target_arch = "wasm32"))]
pub fn block_on<F: Future>(fut: F) -> F::Output {
    struct Unpark(std::thread::Thread, AtomicBool);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.wake_by_ref();
        }
        fn wake_by_ref(self: &Arc<Self>) {
            self.1.store(true, Ordering::Release);
            self.0.unpark();
        }
    }
    let signal = Arc::new(Unpark(std::thread::current(), AtomicBool::new(true)));
    let waker = Waker::from(signal.clone());
    let mut fut = std::pin::pin!(fut);
    let mut cx = Context::from_waker(&waker);
    loop {
        if signal.1.swap(false, Ordering::AcqRel) {
            if let std::task::Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
                return v;
            }
        }
        if run_until_stalled() == 0 && !signal.1.load(Ordering::Acquire) {
            std::thread::park();
        }
    }
}
