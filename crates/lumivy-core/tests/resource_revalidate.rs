//! `Resource::revalidate` keeps the current value while it reloads.

use lumivy_core::{batch, create_resource, signal, Resource, ResourceSetter, ResourceState};
use std::cell::RefCell;
use std::rc::Rc;

type Setters = Rc<RefCell<Vec<ResourceSetter<i32, String>>>>;

fn manual() -> (Resource<i32, String>, lumivy_core::Signal<i32>, Setters) {
    let source = signal(0);
    let setters = Setters::default();
    let keep = setters.clone();
    let res = create_resource(
        move || source.get(),
        move |_, setter| keep.borrow_mut().push(setter),
    );
    (res, source, setters)
}

#[test]
fn keeps_the_value_until_the_new_one_arrives() {
    let (res, _, setters) = manual();
    setters.borrow()[0].resolve(1);
    res.revalidate();
    assert_eq!(setters.borrow().len(), 2);
    assert_eq!(res.state(), ResourceState::Ready(1));
    setters.borrow()[1].resolve(2);
    assert_eq!(res.state(), ResourceState::Ready(2));
    res.revalidate();
    setters.borrow()[2].reject("offline".into());
    assert_eq!(res.state(), ResourceState::Error("offline".into()));
    // Nothing to keep, so it shows that it loads.
    res.revalidate();
    assert_eq!(res.state(), ResourceState::Loading);
}

#[test]
fn a_new_source_or_refetch_still_shows_loading() {
    let (res, source, setters) = manual();
    setters.borrow()[0].resolve(1);
    res.revalidate();
    source.set(5);
    assert_eq!(res.state(), ResourceState::Loading);
    setters.borrow()[1].resolve(7);
    assert_eq!(res.state(), ResourceState::Loading, "superseded");
    setters.borrow()[2].resolve(8);
    batch(|| {
        res.refetch();
        res.revalidate();
    });
    assert_eq!(res.state(), ResourceState::Loading);
    assert_eq!(setters.borrow().len(), 4, "one fetch for both");
}

#[test]
fn marks_name_the_fetch_that_contains_a_save() {
    let (res, source, setters) = manual();
    let marks = || res.__fetch_marks().unwrap();
    setters.borrow()[0].resolve(1);
    assert_eq!(marks().settled, marks().latest);
    let first = marks();
    batch(|| {
        res.revalidate();
        assert_eq!(marks().latest, first.latest + 1, "counted before it starts");
    });
    assert_eq!(marks().latest, first.latest + 1);
    assert_eq!(marks().settled, first.settled);
    setters.borrow()[1].resolve(2);
    assert_eq!(marks().settled, marks().latest);
    assert_eq!(marks().source, first.source);
    source.set(1);
    assert_eq!(marks().source, first.source + 1);
    res.set(9);
    assert_eq!(marks().settled, marks().latest);
}
