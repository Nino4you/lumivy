//! Asynchronous / deferred resource loading with stale-write protection.

use crate::{dispose_comp_key, signal, spawn_computation_key, untrack, CompKey, Signal};
use std::cell::RefCell;

/// State of an async or deferred [`Resource`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResourceState<T, E = String> {
    Loading,
    Ready(T),
    Error(E),
}

/// Bookkeeping of one resource. Every fetch and every [`Resource::set`] gets a
/// version.
#[derive(Clone, Copy, Default)]
struct Fetches {
    current: u64,
    /// Newest version whose result is in the state.
    settled: u64,
    /// How often `source` changed.
    source: u64,
    /// A refetch was asked for and has not started, for example inside `batch`.
    queued: bool,
    /// The queued refetch keeps the current value.
    quiet: bool,
}

impl Fetches {
    fn next(&mut self) -> u64 {
        self.current = self.current.wrapping_add(1);
        self.current
    }
}

/// What an optimistic view of a resource needs to know about its fetches.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct __FetchMarks {
    /// Newest version whose result is in the state.
    pub settled: u64,
    /// The version that will contain everything saved up to now.
    pub latest: u64,
    /// Changes when the resource loads something else.
    pub source: u64,
}

/// Write handle passed to the fetcher closure of [`create_resource`].
/// Automatically ignores completions from superseded fetches (race-condition safe).
pub struct ResourceSetter<T, E = String> {
    state: Signal<ResourceState<T, E>>,
    version: Signal<Fetches>,
    state_key: usize,
    life_slot: u32,
    life_gen: u32,
    my_version: u64,
}

impl<T, E> Copy for ResourceSetter<T, E> {}

impl<T, E> Clone for ResourceSetter<T, E> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}

type CancelFn = Box<dyn FnOnce()>;

struct CancelEntry {
    key: usize,
    version: u64,
    cancel: Option<CancelFn>,
}

crate::__local_storage! {
    static CANCELS: RefCell<Vec<CancelEntry>> = const { RefCell::new(Vec::new()) };
}

struct LifeEntry {
    generation: u32,
    alive: bool,
}

struct LifeTable {
    entries: Vec<LifeEntry>,
    free: Vec<u32>,
}

crate::__local_storage! {
    static LIVES: RefCell<LifeTable> = const {
        RefCell::new(LifeTable {
            entries: Vec::new(),
            free: Vec::new(),
        })
    };
}

fn alloc_life() -> (u32, u32) {
    LIVES
        .try_with(|table| {
            let mut table = table.borrow_mut();
            if let Some(idx) = table.free.pop() {
                let entry = &mut table.entries[idx as usize];
                entry.generation = entry.generation.wrapping_add(1).max(1);
                entry.alive = true;
                (idx, entry.generation)
            } else {
                let idx = table.entries.len() as u32;
                table.entries.push(LifeEntry {
                    generation: 1,
                    alive: true,
                });
                (idx, 1)
            }
        })
        .unwrap_or((u32::MAX, 0))
}

fn mark_life_dead(slot: u32, generation: u32) {
    let _ = LIVES.try_with(|table| {
        let mut table = table.borrow_mut();
        if let Some(entry) = table.entries.get_mut(slot as usize) {
            if entry.generation == generation && entry.alive {
                entry.alive = false;
                table.free.push(slot);
            }
        }
    });
}

fn life_alive(slot: u32, generation: u32) -> bool {
    LIVES
        .try_with(|table| {
            let table = table.borrow();
            table
                .entries
                .get(slot as usize)
                .is_some_and(|entry| entry.alive && entry.generation == generation)
        })
        .unwrap_or(false)
}

fn cancel_resource(key: usize) {
    let callbacks: Vec<CancelFn> = CANCELS
        .try_with(|slot| {
            let mut entries = slot.borrow_mut();
            let mut callbacks = Vec::new();
            entries.retain_mut(|entry| {
                if entry.key == key {
                    if let Some(cb) = entry.cancel.take() {
                        callbacks.push(cb);
                    }
                    false
                } else {
                    true
                }
            });
            callbacks
        })
        .unwrap_or_default();
    for cb in callbacks {
        untrack(cb);
    }
}

fn disarm_cancel(key: usize, version: u64) {
    let old = CANCELS
        .try_with(|slot| {
            let mut entries = slot.borrow_mut();
            let mut old = None;
            entries.retain_mut(|entry| {
                if entry.key == key && entry.version == version {
                    old = entry.cancel.take();
                    false
                } else {
                    true
                }
            });
            old
        })
        .ok()
        .flatten();
    drop(old);
}

impl<T: 'static, E: 'static> ResourceSetter<T, E> {
    /// Register a callback that runs if this fetch is superseded by a newer
    /// fetch, invalidated by [`Resource::set`] or [`Resource::dispose`], or
    /// its owning scope is disposed before [`resolve`](Self::resolve) or
    /// [`reject`](Self::reject). Use it to abort the underlying work, for
    /// example `let task = spawn_local(...); setter.on_cancel(move || task.abort());`.
    /// If the fetch is already stale, the callback runs immediately.
    pub fn on_cancel(self, cancel: impl FnOnce() + 'static) {
        if self.is_stale() {
            untrack(cancel);
            return;
        }
        disarm_cancel(self.state_key, self.my_version);
        if self.is_stale() {
            untrack(cancel);
            return;
        }
        let mut cb: Option<CancelFn> = Some(Box::new(cancel));
        let stored = CANCELS
            .try_with(|slot| {
                slot.borrow_mut().push(CancelEntry {
                    key: self.state_key,
                    version: self.my_version,
                    cancel: cb.take(),
                });
            })
            .is_ok();
        if !stored {
            if let Some(cb) = cb {
                untrack(cb);
            }
        }
    }

    /// Returns `true` if a newer fetch or optimistic write has superseded this request.
    #[inline]
    pub fn is_stale(&self) -> bool {
        if !life_alive(self.life_slot, self.life_gen) {
            return true;
        }
        self.version.with_untracked(|f| f.current) != self.my_version
    }

    /// Transition the resource to [`ResourceState::Ready`] if this request is still current.
    pub fn resolve(&self, value: T) {
        if self.is_stale() {
            return;
        }
        disarm_cancel(self.state_key, self.my_version);
        if self.is_stale() {
            return;
        }
        self.version.update(|f| f.settled = self.my_version);
        #[cfg(feature = "lens")]
        return crate::lens::watch::resolving(self.state_key, || {
            self.state.set_always(ResourceState::Ready(value));
        });
        #[cfg(not(feature = "lens"))]
        self.state.set_always(ResourceState::Ready(value));
    }

    /// Transition the resource to [`ResourceState::Error`] if this request is still current.
    pub fn reject(&self, err: E) {
        if self.is_stale() {
            return;
        }
        disarm_cancel(self.state_key, self.my_version);
        if self.is_stale() {
            return;
        }
        self.version.update(|f| f.settled = self.my_version);
        self.state.set_always(ResourceState::Error(err));
    }
}

/// Reactive resource handle (`Copy`), automatically re-fetching when dependencies
/// read in `source` change or when [`Resource::refetch`] is called.
pub struct Resource<T, E = String> {
    state: Signal<ResourceState<T, E>>,
    refetch_tick: Signal<u64>,
    version: Signal<Fetches>,
    state_key: usize,
    life_slot: u32,
    life_gen: u32,
    comp: CompKey,
}

impl<T, E> Copy for Resource<T, E> {}

impl<T, E> Clone for Resource<T, E> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: 'static, E: 'static> Resource<T, E> {
    /// Borrow the current [`ResourceState`] reactively.
    #[inline]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn with_state<R>(&self, f: impl FnOnce(&ResourceState<T, E>) -> R) -> R {
        self.state.with(f)
    }

    /// Reactive loading check (`true` while in [`ResourceState::Loading`]).
    #[inline]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn loading(&self) -> bool {
        self.state.with(|s| matches!(s, ResourceState::Loading))
    }

    /// Underlying reactive state signal.
    #[inline]
    pub fn signal(&self) -> Signal<ResourceState<T, E>> {
        self.state
    }

    /// Trigger a manual reload using the current source value.
    pub fn refetch(&self) {
        self.reload(false);
    }

    /// Reload like [`refetch`](Self::refetch), but keep showing the current
    /// value until the new one arrives. Without a value it shows `Loading`.
    pub fn revalidate(&self) {
        self.reload(true);
    }

    fn reload(&self, quiet: bool) {
        if life_alive(self.life_slot, self.life_gen) {
            self.version.update(|f| {
                f.quiet = quiet && (f.quiet || !f.queued);
                f.queued = true;
            });
            self.refetch_tick.update(|n| *n = n.wrapping_add(1));
        }
    }

    /// `None` once the resource is gone.
    #[doc(hidden)]
    pub fn __fetch_marks(&self) -> Option<__FetchMarks> {
        self.version.is_alive().then(|| {
            self.version.with_untracked(|f| __FetchMarks {
                settled: f.settled,
                latest: f.current + u64::from(f.queued),
                source: f.source,
            })
        })
    }

    /// Optimistically set a ready value and invalidate any in-flight fetches.
    pub fn set(&self, value: T) {
        if !life_alive(self.life_slot, self.life_gen) {
            return;
        }
        let mut mine = 0;
        self.version.update(|f| mine = f.next());
        cancel_resource(self.state_key);
        if !life_alive(self.life_slot, self.life_gen)
            || self.version.with_untracked(|f| f.current) != mine
        {
            return;
        }
        self.version.update(|f| f.settled = mine);
        self.state.set_always(ResourceState::Ready(value));
    }

    /// Stop watching the source, cancel any in-flight fetch, and drop the
    /// underlying computation.
    pub fn dispose(&self) {
        if !life_alive(self.life_slot, self.life_gen) {
            return;
        }
        self.version.update(|f| {
            f.next();
        });
        dispose_comp_key(self.comp);
        cancel_resource(self.state_key);
        mark_life_dead(self.life_slot, self.life_gen);
    }
}

impl<T: Clone + 'static, E: Clone + 'static> Resource<T, E> {
    /// Read the current [`ResourceState`] reactively.
    #[inline]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn state(&self) -> ResourceState<T, E> {
        self.state.get()
    }
}

impl<T: Clone + 'static, E: 'static> Resource<T, E> {
    /// Reactive `Some(T)` when [`ResourceState::Ready`], else `None`.
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn ready(&self) -> Option<T> {
        self.state.with(|s| match s {
            ResourceState::Ready(v) => Some(v.clone()),
            _ => None,
        })
    }
}

impl<T: 'static, E: Clone + 'static> Resource<T, E> {
    /// Reactive `Some(E)` when [`ResourceState::Error`], else `None`.
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn error(&self) -> Option<E> {
        self.state.with(|s| match s {
            ResourceState::Error(e) => Some(e.clone()),
            _ => None,
        })
    }
}

/// Create a reactive resource driven by `source()`. Whenever signals read inside
/// `source()` change (or `refetch()` is called), the resource enters `Loading` and
/// invokes `fetcher(src, setter)`.
#[cfg_attr(feature = "lens", track_caller)]
pub fn create_resource<S, T, E>(
    source: impl Fn() -> S + 'static,
    fetcher: impl Fn(S, ResourceSetter<T, E>) + 'static,
) -> Resource<T, E>
where
    S: 'static,
    T: 'static,
    E: 'static,
{
    create_resource_with_initial(None, source, fetcher)
}

/// Create a reactive resource pre-seeded with `initial`. When `Some(...)` is
/// supplied, the initial `fetcher` call is skipped while still subscribing to
/// `source()` so subsequent dependency changes or [`Resource::refetch`] trigger fetches.
#[cfg_attr(feature = "lens", track_caller)]
pub fn create_resource_with_initial<S, T, E>(
    initial: Option<Result<T, E>>,
    source: impl Fn() -> S + 'static,
    fetcher: impl Fn(S, ResourceSetter<T, E>) + 'static,
) -> Resource<T, E>
where
    S: 'static,
    T: 'static,
    E: 'static,
{
    let has_initial = initial.is_some();
    let init_state = match initial {
        Some(Ok(v)) => ResourceState::Ready(v),
        Some(Err(e)) => ResourceState::Error(e),
        None => ResourceState::Loading,
    };
    let state = signal(init_state);
    let refetch_tick = signal(0u64);
    let version = signal(Fetches::default());
    let state_key = state.__identity();
    let (life_slot, life_gen) = alloc_life();
    let cleanup_version = version;
    if let Some(scope) = crate::scope::resolved_owner_scope() {
        scope.on_cleanup(move || {
            cleanup_version.update(|f| {
                f.next();
            });
            mark_life_dead(life_slot, life_gen);
            cancel_resource(state_key);
        });
    }
    let mut skip_initial = has_initial;
    #[cfg(feature = "lens")]
    let mut first_fetch = !has_initial;

    let comp = spawn_computation_key(move || {
        let _ = refetch_tick.get();
        let src = source();
        if !life_alive(life_slot, life_gen) {
            return;
        }
        if skip_initial {
            skip_initial = false;
            return;
        }
        let (mut next_ver, mut quiet) = (0u64, false);
        untrack(|| {
            version.update(|f| {
                next_ver = f.next();
                // Not asked for, so `source` changed.
                f.source += u64::from(!f.queued);
                f.queued = false;
                quiet = std::mem::take(&mut f.quiet);
            });
            cancel_resource(state_key);
        });
        if !life_alive(life_slot, life_gen) || version.with_untracked(|f| f.current) != next_ver {
            return;
        }
        untrack(|| {
            if !quiet || !state.with_untracked(|s| matches!(s, ResourceState::Ready(_))) {
                state.set_always(ResourceState::Loading);
            }
        });
        if !life_alive(life_slot, life_gen) || version.with_untracked(|f| f.current) != next_ver {
            return;
        }
        let setter = ResourceSetter {
            state,
            version,
            state_key,
            life_slot,
            life_gen,
            my_version: next_ver,
        };
        #[cfg(feature = "lens")]
        let _fetching = {
            if std::mem::take(&mut first_fetch) {
                crate::lens::watch::first_fetch(state_key);
            }
            crate::lens::watch::fetching()
        };
        untrack(|| fetcher(src, setter));
    });

    Resource {
        state,
        refetch_tick,
        version,
        state_key,
        life_slot,
        life_gen,
        comp,
    }
}

/// Create a reactive resource that checks [`crate::use_ssr_data`] for a preloaded
/// value under `key` before falling back to `fetcher`.
///
/// `decode` receives what [`SsrData::get`](crate::SsrData::get) returns: the
/// text of a string entry, or the raw JSON of any other entry. For types that
/// implement [`Transfer`](crate::Transfer), prefer
/// [`create_hydrated_transfer_resource`], which needs no decoder.
#[cfg_attr(feature = "lens", track_caller)]
pub fn create_hydrated_resource<S, T, E>(
    key: &str,
    source: impl Fn() -> S + 'static,
    decode: impl Fn(&str) -> Option<T>,
    fetcher: impl Fn(S, ResourceSetter<T, E>) + 'static,
) -> Resource<T, E>
where
    S: 'static,
    T: 'static,
    E: 'static,
{
    let initial = crate::use_ssr_data()
        .and_then(|data| data.read_for_hydration(key))
        .and_then(|raw| decode(&raw))
        .map(Ok);
    create_resource_with_initial(initial, source, fetcher)
}

/// Like [`create_hydrated_resource`], but the preloaded value under `key` is
/// decoded with [`Transfer`](crate::Transfer), the codec that streamed
/// suspense and server functions use. Store it on the server with
/// [`SsrData::insert_value`](crate::SsrData::insert_value).
///
/// ```rust
/// use lumivy_core::{create_hydrated_transfer_resource, provide_ssr_data, ResourceState, Scope, SsrData};
///
/// let server = SsrData::new();
/// server.insert_value("ids", &vec![1u32, 2]);
/// let client = SsrData::from_json(&server.to_json()).unwrap();
///
/// Scope::new().run(|| {
///     provide_ssr_data(client.clone());
///     let ids = create_hydrated_transfer_resource::<_, Vec<u32>, String>(
///         "ids",
///         || (),
///         |_, setter| setter.resolve(Vec::new()),
///     );
///     assert_eq!(ids.state(), ResourceState::Ready(vec![1, 2]));
/// });
/// assert!(client.is_empty());
/// ```
#[cfg_attr(feature = "lens", track_caller)]
pub fn create_hydrated_transfer_resource<S, T, E>(
    key: &str,
    source: impl Fn() -> S + 'static,
    fetcher: impl Fn(S, ResourceSetter<T, E>) + 'static,
) -> Resource<T, E>
where
    S: 'static,
    T: crate::Transfer + 'static,
    E: 'static,
{
    let initial = crate::use_ssr_data()
        .and_then(|data| data.read_value_for_hydration::<T>(key))
        .map(Ok);
    create_resource_with_initial(initial, source, fetcher)
}
