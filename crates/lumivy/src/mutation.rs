//! Saving data: [`mutation`] runs the request and tracks its state,
//! [`optimistic`] shows the expected result until the reply arrives.
//!
//! An optimistic view never writes to its source. It keeps the changes of the
//! running mutations as patches and applies them to the current value, so
//! undoing one leaves the others and every change that arrived meanwhile alone.

use crate::{batch, signal, spawn_local, untrack, Computed, Resource, ResourceState, Signal};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

type Patch<T> = Rc<dyn Fn(&mut T)>;

struct Pending<T> {
    id: u64,
    apply: Patch<T>,
    /// What the source showed when the mutation started.
    source: u64,
    /// `None` while the mutation runs, then the version that replaces it.
    until: Option<u64>,
}

/// State of a source, as far as patches depend on it.
#[doc(hidden)]
#[derive(Clone, Copy, Default)]
pub struct Marks {
    settled: u64,
    latest: u64,
    source: u64,
}

mod sealed {
    pub trait Sealed {}
    impl<T> Sealed for crate::Signal<T> {}
    impl<T, E> Sealed for crate::Resource<T, E> {}
}

/// What [`optimistic`] can show: a [`Signal`] or a [`Resource`].
pub trait OptimisticSource: sealed::Sealed + Copy + 'static {
    /// What the view shows: `T` for a signal, [`ResourceState`] for a resource.
    type Shown: Clone + PartialEq + 'static;
    /// What a patch changes. A resource is only patched while it is ready.
    type Item: 'static;
    #[doc(hidden)]
    fn __shown(self) -> Self::Shown;
    #[doc(hidden)]
    fn __item(shown: &mut Self::Shown) -> Option<&mut Self::Item>;
    #[doc(hidden)]
    fn __marks(self) -> Marks {
        Marks::default()
    }
}

impl<T: Clone + PartialEq + 'static> OptimisticSource for Signal<T> {
    type Shown = T;
    type Item = T;
    fn __shown(self) -> T {
        self.get()
    }
    fn __item(shown: &mut T) -> Option<&mut T> {
        Some(shown)
    }
}

impl<T, E> OptimisticSource for Resource<T, E>
where
    T: Clone + PartialEq + 'static,
    E: Clone + PartialEq + 'static,
{
    type Shown = ResourceState<T, E>;
    type Item = T;
    fn __shown(self) -> ResourceState<T, E> {
        self.state()
    }
    fn __item(shown: &mut ResourceState<T, E>) -> Option<&mut T> {
        match shown {
            ResourceState::Ready(value) => Some(value),
            _ => None,
        }
    }
    fn __marks(self) -> Marks {
        self.__fetch_marks().map_or_else(Marks::default, |m| Marks {
            settled: m.settled,
            latest: m.latest,
            source: m.source,
        })
    }
}

/// A signal or resource with the changes of running mutations on top. `Copy`.
/// Created by [`optimistic`].
pub struct Optimistic<S: OptimisticSource> {
    source: S,
    pending: Signal<Vec<Pending<S::Item>>>,
    shown: Computed<S::Shown>,
}

impl<S: OptimisticSource> Clone for Optimistic<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: OptimisticSource> Copy for Optimistic<S> {}

/// Show `source` together with the changes that running mutations expect.
/// Name the change with [`Mutation::optimistic`].
///
/// ```rust
/// use lumivy::server::ServerFnError;
/// use lumivy::{for_each, mutation, optimistic, render_to_string, signal, task, view};
///
/// async fn save(tag: String) -> Result<String, ServerFnError> {
///     if tag == "spam" { Err("rejected".into()) } else { Ok(tag) }
/// }
///
/// let tags = signal(vec!["rust".to_string()]);
/// let shown = optimistic(tags);
/// let add = mutation(save)
///     .optimistic(shown, |list, tag| list.push(tag.clone()))
///     .on_success(move |saved, _| tags.update(|list| list.push(saved.clone())));
/// let ui = view! { <ul>{for_each(shown.as_signal(), |t| t.clone(), |t| view! { <li>{t}</li> })}</ul> };
///
/// add.run("spam".into());
/// assert!(render_to_string(&ui).contains("spam"), "shown at once");
/// task::run_until_stalled(); // the browser does this
/// assert!(!render_to_string(&ui).contains("spam"), "undone after the error");
/// assert_eq!(add.error().unwrap().message, "rejected");
/// ```
#[cfg_attr(feature = "lens", track_caller)]
pub fn optimistic<S: OptimisticSource>(source: S) -> Optimistic<S> {
    let pending = signal(Vec::<Pending<S::Item>>::new());
    let shown = Computed::new(move || {
        let mut shown = source.__shown();
        let marks = source.__marks();
        pending.with(|list| {
            for p in list {
                let open = p.until.map_or(true, |version| marks.settled < version);
                if open && p.source == marks.source {
                    if let Some(item) = S::__item(&mut shown) {
                        (p.apply)(item);
                    }
                }
            }
        });
        shown
    });
    Optimistic {
        source,
        pending,
        shown,
    }
}

impl<S: OptimisticSource> Optimistic<S> {
    /// The value to show. Reactive.
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn get(&self) -> S::Shown {
        self.shown.get()
    }

    /// Borrow the value to show. Reactive.
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn with<R>(&self, f: impl FnOnce(&S::Shown) -> R) -> R {
        self.shown.with(f)
    }

    /// Read without subscribing.
    pub fn get_untracked(&self) -> S::Shown {
        self.shown.get_untracked()
    }

    /// The value as a signal, for `for_each` and bindings. Only read it, and
    /// write to the source instead.
    pub fn as_signal(&self) -> Signal<S::Shown> {
        self.shown.as_signal()
    }

    fn apply(&self, patch: Patch<S::Item>) -> u64 {
        let Marks {
            settled, source, ..
        } = self.source.__marks();
        let mut id = 0;
        self.pending.update(|list| {
            // A reload has replaced these. Running ones stay, they own their id.
            list.retain(|p| p.until.map_or(true, |v| settled < v));
            id = list.last().map_or(0, |p| p.id + 1);
            list.push(Pending {
                id,
                apply: patch,
                source,
                until: None,
            });
        });
        id
    }

    /// Drop a patch, or keep it until the reload that contains the change is done.
    fn finish(&self, id: u64, saved: bool) {
        let Marks {
            settled, latest, ..
        } = self.source.__marks();
        self.pending.update(|list| {
            if saved && settled < latest {
                if let Some(p) = list.iter_mut().find(|p| p.id == id) {
                    p.until = Some(latest);
                }
            } else {
                list.retain(|p| p.id != id);
            }
        });
    }
}

type Action<I, T, E> = Rc<dyn Fn(I) -> Pin<Box<dyn Future<Output = Result<T, E>>>>>;
/// Ends an optimistic change; `true` when the mutation succeeded.
type Finish = Box<dyn FnOnce(bool)>;
type Start<I> = Rc<dyn Fn(&I) -> Finish>;
type Hook<A, I> = Rc<dyn Fn(&A, &I)>;

struct Hooks<I, T, E> {
    action: Action<I, T, E>,
    start: Vec<Start<I>>,
    success: Vec<Hook<T, I>>,
    error: Vec<Hook<E, I>>,
}

impl<I, T, E> Clone for Hooks<I, T, E> {
    fn clone(&self) -> Self {
        Self {
            action: self.action.clone(),
            start: self.start.clone(),
            success: self.success.clone(),
            error: self.error.clone(),
        }
    }
}

struct Outcome<T, E> {
    /// Counts the runs, to find the newest one.
    runs: u64,
    value: Option<(u64, T)>,
    error: Option<E>,
}

/// A request that changes data, with its state. `Copy`. Created by [`mutation`].
///
/// Runs may overlap. A run goes on when the view that started it is gone, so
/// closing a dialog does not lose the save.
pub struct Mutation<I: 'static, T: 'static, E: 'static> {
    hooks: Signal<Rc<Hooks<I, T, E>>>,
    running: Signal<u32>,
    outcome: Signal<Outcome<T, E>>,
}

impl<I, T, E> Clone for Mutation<I, T, E> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<I, T, E> Copy for Mutation<I, T, E> {}

/// Create a mutation from an async function, usually a server function. Start
/// it with [`Mutation::run`]. Several arguments travel as a tuple.
///
/// ```rust
/// use lumivy::server::ServerFnError;
/// use lumivy::{mutation, server_fn, task};
///
/// server_fn! {
///     async fn rename(id: u32, title: String) -> Result<String, ServerFnError> {
///         if title.is_empty() { Err("title missing".into()) } else { Ok(format!("{id}: {title}")) }
///     }
/// }
///
/// fn main() {
///     let save = mutation(|(id, title)| rename(id, title));
///     save.run((7, "Tea".to_string()));
///     assert!(save.pending());
///     task::run_until_stalled(); // the browser does this
///     assert_eq!(save.value().as_deref(), Some("7: Tea"));
///     assert!(!save.pending() && save.error().is_none());
/// }
/// ```
#[cfg_attr(feature = "lens", track_caller)]
pub fn mutation<I, T, E, F>(action: impl Fn(I) -> F + 'static) -> Mutation<I, T, E>
where
    I: Clone + 'static,
    T: 'static,
    E: 'static,
    F: Future<Output = Result<T, E>> + 'static,
{
    Mutation {
        hooks: signal(Rc::new(Hooks {
            action: Rc::new(move |input| Box::pin(action(input))),
            start: Vec::new(),
            success: Vec::new(),
            error: Vec::new(),
        })),
        running: signal(0),
        outcome: signal(Outcome {
            runs: 0,
            value: None,
            error: None,
        }),
    }
}

impl<I: Clone + 'static, T: 'static, E: 'static> Mutation<I, T, E> {
    fn hook(self, add: impl FnOnce(&mut Hooks<I, T, E>)) -> Self {
        self.hooks.update(|hooks| add(Rc::make_mut(hooks)));
        self
    }

    /// Change what `shown` displays as soon as a run starts. The change goes
    /// away when the run fails. After a success it stays until a reload that
    /// [`refresh`](Self::refresh) or an `on_success` hook started is done.
    ///
    /// `patch` runs again whenever the source changes, so it should only
    /// depend on its arguments. Give a new list item a key that no other item
    /// has, for example `u64::MAX - list.len() as u64`.
    pub fn optimistic<S: OptimisticSource>(
        self,
        shown: Optimistic<S>,
        patch: impl Fn(&mut S::Item, &I) + 'static,
    ) -> Self {
        let patch = Rc::new(patch);
        self.hook(move |hooks| {
            hooks.start.push(Rc::new(move |input: &I| {
                let (patch, input) = (patch.clone(), input.clone());
                let id = shown.apply(Rc::new(move |item| patch(item, &input)));
                Box::new(move |saved| shown.finish(id, saved)) as Finish
            }));
        })
    }

    /// Run `f` with the result and the input after a success, together with
    /// the end of the optimistic change in one [`batch`].
    ///
    /// Writes are safe even if the view is gone by then. Check
    /// [`Signal::is_alive`] before you read a signal of that view.
    pub fn on_success(self, f: impl Fn(&T, &I) + 'static) -> Self {
        self.hook(|hooks| hooks.success.push(Rc::new(f)))
    }

    /// Run `f` with the error and the input after each failed run, when the
    /// optimistic change is gone. The place for
    /// [`Field::set_error`](crate::form::Field::set_error) or for giving back
    /// the visitor's text.
    pub fn on_error(self, f: impl Fn(&E, &I) + 'static) -> Self {
        self.hook(|hooks| hooks.error.push(Rc::new(f)))
    }

    /// Reload `resource` after a success with [`Resource::revalidate`], so it
    /// keeps its value meanwhile. Can be called for several resources.
    pub fn refresh<U: 'static, X: 'static>(self, resource: Resource<U, X>) -> Self {
        self.on_success(move |_, _| resource.revalidate())
    }

    /// Start a run. Clears the last error. Does nothing once the view that
    /// created the mutation is gone.
    pub fn run(&self, input: I) {
        if !self.hooks.is_alive() {
            return;
        }
        let hooks = self.hooks.get_untracked();
        let mut run = 0;
        let mut active = batch(|| {
            self.running.update(|n| *n += 1);
            self.outcome.update(|o| {
                o.runs += 1;
                o.error = None;
                run = o.runs;
            });
            Active {
                running: self.running,
                finish: hooks.start.iter().map(|start| start(&input)).collect(),
            }
        });
        let future = untrack(|| (hooks.action)(input.clone()));
        let outcome = self.outcome;
        spawn_local(async move {
            match future.await {
                Ok(value) => batch(move || {
                    for hook in &hooks.success {
                        hook(&value, &input);
                    }
                    active.end(true);
                    outcome.update(|o| {
                        if o.value.as_ref().map_or(true, |(newest, _)| *newest < run) {
                            o.value = Some((run, value));
                        }
                    });
                    drop(active);
                }),
                Err(error) => {
                    batch(move || drop(active));
                    for hook in &hooks.error {
                        hook(&error, &input);
                    }
                    outcome.update(|o| o.error = Some(error));
                }
            }
        });
    }

    /// `true` while at least one run waits for its reply. Reactive.
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn pending(&self) -> bool {
        self.running.get() > 0
    }

    /// The result of the newest successful run. Reactive.
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn value(&self) -> Option<T>
    where
        T: Clone,
    {
        self.outcome
            .with(|o| o.value.as_ref().map(|(_, value)| value.clone()))
    }

    /// The last error since the newest [`run`](Self::run) started. Reactive.
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn error(&self) -> Option<E>
    where
        E: Clone,
    {
        self.outcome.with(|o| o.error.clone())
    }

    /// Forget the result and the error.
    pub fn reset(&self) {
        self.outcome.update(|o| {
            o.value = None;
            o.error = None;
        });
    }
}

/// Ends a run, also when its future is dropped or panics.
struct Active {
    running: Signal<u32>,
    finish: Vec<Finish>,
}

impl Active {
    fn end(&mut self, saved: bool) {
        for finish in self.finish.drain(..) {
            finish(saved);
        }
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        if lumivy_core::__runtime_alive() {
            batch(|| {
                self.end(false);
                self.running.update(|n| *n -= 1);
            });
        }
    }
}
