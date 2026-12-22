//! Route priority: most specific pattern wins regardless of
//! registration order (static > param > wildcard, compared segment
//! by segment left to right). Equal specificity keeps registration
//! order. See `docs/route-priority.md`.

use lumivy_router::Router;

fn router(patterns: &[&str]) -> Router {
    Router::with_path(patterns, "/")
}

#[test]
fn static_beats_param_regardless_of_registration_order() {
    for patterns in [
        &["/users/:id", "/users/new"][..],
        &["/users/new", "/users/:id"][..],
    ] {
        let r = router(patterns);
        let (pattern, params) = r.resolve("/users/new").unwrap();
        assert_eq!(pattern, "/users/new");
        assert!(params.is_empty());

        let (pattern, params) = r.resolve("/users/42").unwrap();
        assert_eq!(pattern, "/users/:id");
        assert_eq!(params["id"], "42");
    }
    // `Router::new` delegates to `with_path`, so it sorts too.
    let r = Router::new(&["/users/:id", "/users/new"]);
    assert_eq!(r.resolve("/users/new").unwrap().0, "/users/new");
}

#[test]
fn param_and_static_beat_wildcard_wildcard_is_fallback() {
    // Wildcard registered first must not shadow more specific routes.
    let r = router(&["/*", "/users/:id", "/users/new", "/files/*"]);
    assert_eq!(r.resolve("/users/new").unwrap().0, "/users/new");

    let (pattern, params) = r.resolve("/users/42").unwrap();
    assert_eq!(pattern, "/users/:id");
    assert_eq!(params["id"], "42");

    let (pattern, params) = r.resolve("/files/a/b.txt").unwrap();
    assert_eq!(pattern, "/files/*");
    assert_eq!(params["*rest"], "a/b.txt");

    // Nothing else matches: the catch-all is the fallback.
    let (pattern, params) = r.resolve("/anything/else").unwrap();
    assert_eq!(pattern, "/*");
    assert_eq!(params["*rest"], "anything/else");

    let (pattern, params) = r.resolve("/").unwrap();
    assert_eq!(pattern, "/*");
    assert_eq!(params["*rest"], "");
}

#[test]
fn param_beats_wildcard_at_same_position() {
    let r = router(&["/files/*", "/files/:name"]);
    let (pattern, params) = r.resolve("/files/readme").unwrap();
    assert_eq!(pattern, "/files/:name");
    assert_eq!(params["name"], "readme");

    // Only the wildcard matches a deeper path.
    let (pattern, params) = r.resolve("/files/a/b").unwrap();
    assert_eq!(pattern, "/files/*");
    assert_eq!(params["*rest"], "a/b");
}

#[test]
fn leftmost_differing_segment_decides() {
    // Lexicographic left-to-right, not a sum/tie: `/static/:b` is
    // [static, param] = [2, 1] and `/:a/static` is [param, static]
    // = [1, 2]. Both match `/static/static`, but the first segment
    // already decides (static > param), so `/static/:b` wins even
    // though `/:a/static` has a static second segment.
    for patterns in [
        &["/:a/static", "/static/:b"][..],
        &["/static/:b", "/:a/static"][..],
    ] {
        let r = router(patterns);
        let (pattern, params) = r.resolve("/static/static").unwrap();
        assert_eq!(pattern, "/static/:b");
        assert_eq!(params["b"], "static");
        assert!(!params.contains_key("a"));
    }

    // Same rule from the spec example: the static first segment
    // `users` beats a static second segment in the other pattern.
    let r = router(&["/:section/new", "/users/:id"]);
    let (pattern, params) = r.resolve("/users/new").unwrap();
    assert_eq!(pattern, "/users/:id");
    assert_eq!(params["id"], "new");
}

#[test]
fn exhausted_beats_wildcard_continuation() {
    for patterns in [&["/*", "/"][..], &["/", "/*"][..]] {
        let r = router(patterns);
        let (pattern, params) = r.resolve("/").unwrap();
        assert_eq!(pattern, "/");
        assert!(params.is_empty());
    }

    for patterns in [&["/files/*", "/files"][..], &["/files", "/files/*"][..]] {
        let r = router(patterns);
        let (pattern, params) = r.resolve("/files").unwrap();
        assert_eq!(pattern, "/files");
        assert!(params.is_empty());

        let (pattern, params) = r.resolve("/files/a/b").unwrap();
        assert_eq!(pattern, "/files/*");
        assert_eq!(params["*rest"], "a/b");
    }
}

#[test]
fn equal_specificity_keeps_registration_order() {
    // `/users/:id` and `/users/:name` have identical rank sequences;
    // the stable sort must keep whichever was registered first.
    let r = router(&["/users/:id", "/users/:name"]);
    let (pattern, params) = r.resolve("/users/42").unwrap();
    assert_eq!(pattern, "/users/:id");
    assert_eq!(params["id"], "42");
    assert!(!params.contains_key("name"));

    let r = router(&["/users/:name", "/users/:id"]);
    let (pattern, params) = r.resolve("/users/42").unwrap();
    assert_eq!(pattern, "/users/:name");
    assert_eq!(params["name"], "42");
    assert!(!params.contains_key("id"));

    let r = router(&["/:a/static", "/:b/static"]);
    let (pattern, params) = r.resolve("/x/static").unwrap();
    assert_eq!(pattern, "/:a/static");
    assert_eq!(params["a"], "x");
}

#[test]
fn trie_backtracks_when_static_branch_misses_deeper() {
    let r = router(&["/users/:id/settings", "/:section/new/other"]);
    let (pattern, params) = r.resolve("/users/new/other").unwrap();
    assert_eq!(pattern, "/:section/new/other");
    assert_eq!(params["section"], "users");
    assert!(!params.contains_key("id"));
}

#[test]
fn large_500_route_table_hits_and_misses_accurately() {
    // Miri needs a minute for all 500.
    let n = if cfg!(miri) { 60 } else { 500 };
    let hit = n - 13;
    let patterns: Vec<String> = (0..n)
        .map(|i| format!("/section-{i}/item/:id/detail"))
        .collect();
    let refs: Vec<&str> = patterns.iter().map(String::as_str).collect();
    let r = router(&refs);

    let (pat, params) = r
        .resolve(&format!("/section-{hit}/item/99/detail"))
        .unwrap();
    assert_eq!(pat, format!("/section-{hit}/item/:id/detail"));
    assert_eq!(params["id"], "99");

    assert!(r.resolve(&format!("/section-{n}/item/99/detail")).is_none());
    assert!(r.resolve("/no/such/route").is_none());
}
