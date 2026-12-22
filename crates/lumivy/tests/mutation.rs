//! Mutations: state, optimistic changes, rollback and reloads.

use lumivy::form::Form;
use lumivy::task::run_until_stalled;
use lumivy::{
    computed, create_resource, mutation, optimistic, signal, Effect, Mutation, Resource,
    ResourceSetter, ResourceState, Scope, Signal,
};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::future::poll_fn;
use std::rc::Rc;
use std::task::{Poll, Waker};

/// A server whose replies the test sends one by one.
#[derive(Clone, Default)]
struct Server(Rc<RefCell<HashMap<&'static str, Request>>>);

#[derive(Default)]
struct Request {
    reply: Option<Result<String, String>>,
    waker: Option<Waker>,
}

impl Server {
    async fn save(self, input: &'static str) -> Result<String, String> {
        poll_fn(move |cx| {
            let mut all = self.0.borrow_mut();
            let request = all.entry(input).or_default();
            request.waker = Some(cx.waker().clone());
            request.reply.take().map_or(Poll::Pending, Poll::Ready)
        })
        .await
    }

    fn reply(&self, input: &'static str, reply: Result<&str, &str>) {
        run_until_stalled();
        let waker = {
            let mut all = self.0.borrow_mut();
            let request = all.get_mut(input).expect("request was sent");
            request.reply = Some(reply.map(Into::into).map_err(Into::into));
            request.waker.take().unwrap()
        };
        waker.wake();
        run_until_stalled();
    }

    fn mutation(&self) -> Mutation<&'static str, String, String> {
        let server = self.clone();
        mutation(move |input| server.clone().save(input))
    }
}

type List = Vec<String>;

fn list(items: &[&str]) -> List {
    items.iter().map(|s| s.to_string()).collect()
}

fn push(list: &mut List, item: &&'static str) {
    list.push(format!("{item}?"));
}

/// Every value an effect saw, in order.
fn history<T: 'static>(read: impl Fn() -> T + 'static) -> Rc<RefCell<Vec<T>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let out = seen.clone();
    std::mem::forget(Effect::new(move || {
        let value = read();
        out.borrow_mut().push(value);
    }));
    seen
}

#[test]
fn tracks_pending_value_and_error() {
    let server = Server::default();
    let save = server.mutation();
    assert!(!save.pending() && save.value().is_none() && save.error().is_none());

    save.run("a");
    assert!(save.pending());
    server.reply("a", Err("no"));
    assert!(!save.pending());
    assert_eq!(save.error().as_deref(), Some("no"));

    save.run("a");
    assert_eq!(save.error(), None, "a new run clears the error");
    server.reply("a", Ok("done"));
    assert_eq!(save.value().as_deref(), Some("done"));
    save.reset();
    assert_eq!(save.value(), None);
}

#[test]
fn overlapping_runs_keep_the_newest_value_and_every_error() {
    let server = Server::default();
    let errors = Rc::new(Cell::new(0));
    let count = errors.clone();
    let save = server
        .mutation()
        .on_error(move |_, _| count.set(count.get() + 1));
    save.run("old");
    save.run("new");
    server.reply("new", Ok("new"));
    assert!(save.pending(), "one is still running");
    server.reply("old", Ok("old"));
    assert_eq!(save.value().as_deref(), Some("new"));
    assert!(!save.pending());

    save.run("old");
    save.run("new");
    server.reply("old", Err("lost"));
    server.reply("new", Ok("new"));
    assert_eq!(save.error().as_deref(), Some("lost"));
    assert_eq!(errors.get(), 1);
}

#[test]
fn success_replaces_the_optimistic_value_in_one_step() {
    let server = Server::default();
    let items = signal(list(&["a"]));
    let shown = optimistic(items);
    let add = server
        .mutation()
        .optimistic(shown, push)
        .on_success(move |saved, _| items.update(|l| l.push(saved.clone())));
    let seen = history(move || (shown.get(), add.pending()));
    add.run("b");
    assert_eq!(items.get(), list(&["a"]), "the source stays untouched");
    server.reply("b", Ok("b"));
    assert_eq!(
        *seen.borrow(),
        [
            (list(&["a"]), false),
            (list(&["a", "b?"]), true),
            (list(&["a", "b"]), false),
        ]
    );
}

#[test]
fn a_failure_undoes_only_its_own_change() {
    let server = Server::default();
    let items = signal(list(&["a"]));
    let shown = optimistic(items);
    let add = server
        .mutation()
        .optimistic(shown, push)
        .on_success(move |saved, _| items.update(|l| l.push(saved.clone())));
    add.run("b");
    add.run("c");
    // Something else changes the list meanwhile.
    items.update(|l| l.insert(0, "x".into()));
    assert_eq!(shown.get(), list(&["x", "a", "b?", "c?"]));
    server.reply("b", Err("no"));
    assert_eq!(shown.get(), list(&["x", "a", "c?"]));
    server.reply("c", Ok("c"));
    assert_eq!(shown.get(), list(&["x", "a", "c"]));
}

#[test]
fn a_failure_can_give_the_text_back_with_an_error() {
    let server = Server::default();
    let form = Form::new();
    let field = form.field(String::new(), []);
    let shown = optimistic(signal(Vec::new()));
    let add = server
        .mutation()
        .optimistic(shown, push)
        .on_error(move |e, text| {
            assert!(shown.get_untracked().is_empty(), "undone before the hook");
            field.value.set(text.to_string());
            field.set_error(e.as_str());
        });
    add.run("a");
    server.reply("a", Err("no"));
    assert_eq!(field.value.get(), "a");
    assert_eq!(field.visible_error().as_deref(), Some("no"));
}

type Setters = Rc<RefCell<Vec<ResourceSetter<List, String>>>>;

fn resource(source: Signal<u32>) -> (Resource<List, String>, Setters) {
    let setters = Setters::default();
    let keep = setters.clone();
    let res = create_resource(
        move || source.get(),
        move |_, setter| keep.borrow_mut().push(setter),
    );
    (res, setters)
}

#[test]
fn a_reload_takes_over_without_a_gap() {
    let server = Server::default();
    let (items, setters) = resource(signal(0));
    let shown = optimistic(items);
    let add = server.mutation().optimistic(shown, push).refresh(items);
    add.run("early");
    assert_eq!(shown.get(), ResourceState::Loading, "nothing to change yet");
    setters.borrow()[0].resolve(list(&["a"]));
    assert_eq!(shown.get(), ResourceState::Ready(list(&["a", "early?"])));
    server.reply("early", Err("no"));
    assert_eq!(setters.borrow().len(), 1, "no reload after an error");

    let seen = history(move || shown.get());
    add.run("b");
    server.reply("b", Ok("b"));
    assert!(!add.pending());
    assert_eq!(setters.borrow().len(), 2, "reload started");
    setters.borrow()[1].resolve(list(&["a", "b"]));
    assert_eq!(
        *seen.borrow(),
        [&["a"][..], &["a", "b?"], &["a", "b"]].map(|l| ResourceState::Ready(list(l)))
    );
}

#[test]
fn overlapping_reloads_hold_each_change_until_it_is_loaded() {
    let server = Server::default();
    let (items, setters) = resource(signal(0));
    setters.borrow()[0].resolve(Vec::new());
    let shown = optimistic(items);
    let add = server.mutation().optimistic(shown, push).refresh(items);
    let ready = |l: &[&str]| ResourceState::Ready(list(l));
    add.run("a");
    add.run("b");
    server.reply("a", Ok("a"));
    setters.borrow()[1].resolve(list(&["a"]));
    assert_eq!(shown.get(), ready(&["a", "b?"]));
    server.reply("b", Ok("b"));
    add.run("c");
    assert_eq!(shown.get(), ready(&["a", "b?", "c?"]));
    server.reply("c", Ok("c"));
    setters.borrow()[2].resolve(list(&["a", "b"])); // superseded
    assert_eq!(shown.get(), ready(&["a", "b?", "c?"]));
    setters.borrow()[3].resolve(list(&["a", "b", "c"]));
    assert_eq!(shown.get(), ready(&["a", "b", "c"]));
}

#[test]
fn changes_do_not_leak_into_other_data() {
    let server = Server::default();
    let project = signal(1);
    let (items, setters) = resource(project);
    setters.borrow()[0].resolve(Vec::new());
    let shown = optimistic(items);
    let add = server.mutation().optimistic(shown, push);
    add.run("a");
    project.set(2);
    setters.borrow()[1].resolve(list(&["other"]));
    assert_eq!(shown.get(), ResourceState::Ready(list(&["other"])));
    add.run("b");
    // The first run ends and must not take the change of the second with it.
    server.reply("a", Err("no"));
    assert_eq!(shown.get(), ResourceState::Ready(list(&["other", "b?"])));
    server.reply("b", Err("no"));
    assert_eq!(shown.get(), ResourceState::Ready(list(&["other"])));
}

#[test]
fn a_run_outlives_the_view_that_started_it() {
    let server = Server::default();
    let items = signal(Vec::new());
    let shown = optimistic(items);
    let dialog = Scope::new();
    let add = dialog.run(|| {
        server
            .mutation()
            .optimistic(shown, push)
            .on_success(move |saved, _| items.update(|l| l.push(saved.clone())))
    });
    add.run("a");
    dialog.dispose_all();
    add.run("ignored");
    server.reply("a", Ok("a"));
    assert_eq!(shown.get(), list(&["a"]));
    assert_eq!(items.get(), list(&["a"]));
}

#[test]
fn an_aborted_run_undoes_its_change() {
    let server = Server::default();
    let n = signal(1);
    let shown = optimistic(n);
    let double = computed(move || shown.get() * 2);
    let add = server.mutation().optimistic(shown, |n, _| *n += 1);
    add.run("a");
    run_until_stalled();
    assert_eq!((double.get(), add.pending()), (4, true));
    lumivy::task::__abort_all();
    assert_eq!((double.get(), add.pending()), (2, false));
}

#[test]
fn a_thread_may_end_with_a_running_mutation() {
    std::thread::spawn(|| {
        let shown = optimistic(signal(1));
        let add = mutation(|_: ()| std::future::pending::<Result<(), ()>>())
            .optimistic(shown, |n, _| *n += 1);
        add.run(());
        run_until_stalled();
    })
    .join()
    .unwrap();
}
