//! Start path guards, hash handling and active links.

use lumivy_router::{
    nav_link, nav_link_prefix, router_view, routes_view, GuardDecision, NavOutcome, Router, Routes,
};
use lumivy_view::{render_to_string, text, View};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn page(m: Option<(String, lumivy_router::Params)>) -> View {
    text(m.map_or("404".to_string(), |(p, _)| p))
}

#[test]
fn a_guard_pattern_ignores_extra_slashes() {
    for (route, guard) in [("/admin", "/admin/"), ("/admin/", "admin"), ("/", "")] {
        let r = Router::with_path(&["/start", route], "/start");
        r.add_route_guard(guard, |_| GuardDecision::Block);
        assert_eq!(r.try_navigate(route), NavOutcome::Blocked, "{guard}");
    }
}

#[test]
fn a_duplicate_route_runs_its_guard_once() {
    let r = Router::with_path(&["/", "/a", "/a"], "/");
    let runs = Rc::new(Cell::new(0));
    let slot = runs.clone();
    r.add_route_guard("/a", move |_| {
        slot.set(slot.get() + 1);
        GuardDecision::Allow
    });
    r.navigate("/a");
    assert_eq!(runs.get(), 1);
}

#[test]
fn the_start_path_is_guarded_once() {
    let r = Router::with_path(&["/", "/admin", "/login"], "/admin");
    let froms = Rc::new(RefCell::new(Vec::new()));
    let slot = froms.clone();
    r.add_route_guard("/admin", move |req| {
        slot.borrow_mut().push(req.from.to_string());
        GuardDecision::Redirect("/login".into())
    });
    let v = router_view(&r, page);
    assert_eq!(render_to_string(&v), "/login");
    assert_eq!(r.path(), "/login");
    let _second = router_view(&r, page);
    assert_eq!(froms.borrow().as_slice(), [""]);
}

#[test]
fn a_blocked_start_path_shows_nothing_until_it_is_allowed() {
    let routes = Routes::new()
        .route("/admin", |_| text("secret"))
        .route("/", |_| text("home"))
        .fallback(|| text("404"));
    let r = routes.router_at("/admin#top");
    let open = Rc::new(Cell::new(false));
    let slot = open.clone();
    r.add_guard(move |req| match req.pattern.as_deref() {
        Some("/admin") if !slot.get() => GuardDecision::Block,
        _ => GuardDecision::Allow,
    });
    let v = routes_view(&r, &routes);
    let v2 = router_view(&r, page);
    assert_eq!(render_to_string(&v), "404");
    assert_eq!(render_to_string(&v2), "404");
    // A hash on the blocked page is no way around the guard.
    assert_eq!(r.try_navigate("/admin#x"), NavOutcome::Blocked);
    assert_eq!(render_to_string(&v), "404");

    open.set(true);
    r.navigate("/admin#top");
    assert_eq!(render_to_string(&v), "secret");
    assert_eq!(render_to_string(&v2), "/admin");
}

#[test]
fn a_hash_is_not_part_of_the_match() {
    let r = Router::with_path(&["/docs/:id", "/docs", "/files/*", "/"], "/");
    for (path, want) in [
        ("/docs#intro", "/docs"),
        ("/docs/#a/b?c", "/docs"),
        ("/docs/7#x", "/docs/:id"),
        ("/#x", "/"),
        ("#x", "/"),
        ("/docs/7?q=1#x", "/docs/:id"),
    ] {
        assert_eq!(r.match_pattern(path), Some(want), "{path}");
        assert_eq!(r.resolve(path).unwrap().0, want, "{path}");
    }
    assert_eq!(r.resolve("/docs/7#x").unwrap().1["id"], "7");
    assert_eq!(r.resolve("/files/a/b#c/d").unwrap().1["*rest"], "a/b");
}

#[test]
fn a_new_hash_skips_guards() {
    let r = Router::with_path(&["/a", "/b"], "/a");
    let _v = router_view(&r, page);
    r.add_guard(|_| GuardDecision::Block);
    assert_eq!(
        r.try_navigate("/a#x"),
        NavOutcome::Allowed("/a#x".to_string())
    );
    assert_eq!(r.path(), "/a#x");
    assert_eq!(r.try_navigate("/a?p=2#x"), NavOutcome::Blocked);
    assert_eq!(r.try_navigate("/b#x"), NavOutcome::Blocked);
}

fn marks(v: &View) -> (bool, &'static str) {
    let html = render_to_string(v);
    let aria = if html.contains(r#"aria-current="page""#) {
        "page"
    } else if html.contains(r#"aria-current="true""#) {
        "true"
    } else {
        ""
    };
    (html.contains(r#"class="on""#), aria)
}

#[test]
fn active_links_compare_pages_not_strings() {
    let r = Router::with_path(&["/", "/docs", "/docs/:id", "/docsx", "/list"], "/");
    let docs = nav_link(&r, "/docs", "on", "Docs");
    let below = nav_link_prefix(&r, "/docs/", "on", "Docs");
    let two = nav_link(&r, "/list?page=2", "on", "2");
    let list = nav_link(&r, "/list", "on", "List");

    for (path, d, b) in [
        ("/docs", (true, "page"), (true, "page")),
        ("/docs/", (true, "page"), (true, "page")),
        ("/docs?x=1#y", (true, "page"), (true, "page")),
        ("/docs/7", (false, ""), (true, "true")),
        ("/docsx", (false, ""), (false, "")),
        ("/", (false, ""), (false, "")),
    ] {
        r.navigate(path);
        assert_eq!(marks(&docs), d, "{path}");
        assert_eq!(marks(&below), b, "{path}");
    }
    r.navigate("/list?page=1");
    assert_eq!((marks(&two).0, marks(&list).0), (false, true));
    r.navigate("/list?page=2#row");
    assert_eq!((marks(&two).0, marks(&list).0), (true, true));
}
