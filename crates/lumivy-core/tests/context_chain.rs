use lumivy_core::Scope;
use std::cell::Cell;
use std::rc::Rc;

#[derive(Clone)]
struct Tracked(u32, Rc<Cell<u32>>);

impl Drop for Tracked {
    fn drop(&mut self) {
        self.1.set(self.1.get() + 1);
    }
}

#[test]
fn child_shadows_parent_and_sibling_sees_parent() {
    let root = Scope::new();
    let a = root.child();
    let b = root.child();
    root.provide_context(1u32);
    root.provide_context("root");
    a.provide_context(2u32);
    assert_eq!(a.use_context::<u32>(), Some(2));
    assert_eq!(a.use_context::<&str>(), Some("root"));
    assert_eq!(b.use_context::<u32>(), Some(1));
    assert_eq!(root.use_context::<u64>(), None);
    root.dispose();
}

#[test]
fn providing_same_type_replaces_and_drops_old_value() {
    let drops = Rc::new(Cell::new(0));
    let s = Scope::new();
    s.provide_context(Tracked(1, drops.clone()));
    s.provide_context(Tracked(2, drops.clone()));
    assert_eq!(drops.get(), 1);
    assert_eq!(s.use_context::<Tracked>().map(|t| t.0), Some(2));
    assert_eq!(drops.get(), 2, "the clone returned above was dropped");
    s.dispose();
    assert_eq!(drops.get(), 3);
}

#[test]
fn disposed_scope_frees_entries_for_reuse() {
    let drops = Rc::new(Cell::new(0));
    let root = Scope::new();
    for round in 0..3u32 {
        let c = root.child();
        c.provide_context(Tracked(round, drops.clone()));
        c.provide_context(round);
        assert_eq!(c.use_context::<u32>(), Some(round));
        c.dispose();
        assert_eq!(c.use_context::<u32>(), None);
    }
    // Each round: one clone from use_context is not taken; three stored values dropped.
    assert_eq!(drops.get(), 3);
    root.dispose();
}

#[test]
fn many_row_scopes_each_find_their_own_context() {
    let drops = Rc::new(Cell::new(0));
    let root = Scope::new();
    root.provide_context("list");
    let n = if cfg!(miri) { 60 } else { 1000u32 };
    let rows: Vec<Scope> = (0..n)
        .map(|i| {
            let row = root.child();
            row.provide_context(Tracked(i, drops.clone()));
            row
        })
        .collect();
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row.use_context::<Tracked>().map(|t| t.0), Some(i as u32));
        assert_eq!(row.use_context::<&str>(), Some("list"));
    }
    let after_lookups = drops.get();
    root.dispose();
    assert_eq!(drops.get() - after_lookups, n);
}

#[test]
fn context_provided_in_an_effect_reaches_what_it_creates() {
    use lumivy_core::{provide_context, signal, untrack, use_context, Effect, Scope};
    use std::cell::RefCell;
    use std::rc::Rc;

    let source = signal(1u32);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    let _e = Effect::new_in(Scope::new(), move || {
        let n = source.get();
        assert_eq!(use_context::<u32>(), None, "nothing left from the last run");
        provide_context(n * 10);
        let own = use_context::<u32>();
        let quiet = untrack(use_context::<u32>);
        let log = log.clone();
        let _ = Effect::new(move || {
            log.borrow_mut().push((own, quiet, use_context::<u32>()));
        });
    });
    source.set(2);
    let expect = |n| (Some(n), Some(n), Some(n));
    assert_eq!(*seen.borrow(), [expect(10), expect(20)]);
    assert_eq!(use_context::<u32>(), None);
}
