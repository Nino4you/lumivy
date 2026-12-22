//! Percent-decoding per docs/percent-decoding.md: decode once, per
//! component, after raw splitting; `+` literal; malformed `%` passes
//! through locally; invalid UTF-8 falls back to the raw component.

use lumivy_router::{parse_query, percent_decode, Params, Route, Router};

// ---- percent_decode primitive ----

#[test]
fn decodes_valid_escapes() {
    assert_eq!(percent_decode("Jos%C3%A9"), "José");
    assert_eq!(percent_decode("hello%20world"), "hello world");
    assert_eq!(percent_decode("%2e%2e"), ".."); // lowercase hex
    assert_eq!(percent_decode("%2E%2E"), "..");
    assert_eq!(percent_decode("caf%C3%A9"), "café");
    assert_eq!(percent_decode("%41"), "A");
    // No escape / no '%' / empty: unchanged.
    assert_eq!(percent_decode("plain"), "plain");
    assert_eq!(percent_decode(""), "");
    // Raw non-ASCII already present passes through.
    assert_eq!(percent_decode("café"), "café");
    // Control bytes that are valid UTF-8 decode normally.
    assert_eq!(percent_decode("a%00b").len(), 3);
    assert_eq!(percent_decode("a%00b"), "a\0b");
    assert_eq!(percent_decode("%0A"), "\n");
    assert_eq!(percent_decode("%23"), "#");
}

#[test]
fn decodes_exactly_once_and_plus_is_literal() {
    assert_eq!(percent_decode("%252F"), "%2F");
    assert_eq!(percent_decode("%2520"), "%20");
    assert_eq!(percent_decode("a+b"), "a+b");
    assert_eq!(percent_decode("a%2Bb"), "a+b");
    assert_eq!(percent_decode("a%20b"), "a b");
    assert_eq!(percent_decode("100%25"), "100%");
}

#[test]
fn malformed_escapes_pass_through_resuming_after_percent() {
    // Spec section 4.1 table.
    assert_eq!(percent_decode("100%"), "100%");
    assert_eq!(percent_decode("a%2"), "a%2");
    assert_eq!(percent_decode("a%2Gb"), "a%2Gb");
    assert_eq!(percent_decode("a%GGb"), "a%GGb");
    assert_eq!(percent_decode("%2G%20"), "%2G ");
    assert_eq!(percent_decode("%%20"), "% ");
    assert_eq!(percent_decode("%u0041"), "%u0041");
    assert_eq!(percent_decode("%"), "%");
    assert_eq!(percent_decode("%2"), "%2");
}

#[test]
fn invalid_utf8_falls_back_to_whole_raw_component() {
    // Spec section 4.2 table: no partial decoding, no replacement chars.
    assert_eq!(percent_decode("%FF"), "%FF");
    assert_eq!(percent_decode("%FE"), "%FE");
    assert_eq!(percent_decode("%C3%28"), "%C3%28");
    assert_eq!(percent_decode("%C0%AF"), "%C0%AF"); // overlong, no smuggled '/'
    assert_eq!(percent_decode("%ED%A0%80"), "%ED%A0%80"); // surrogate
    assert_eq!(percent_decode("caf%C3%A9%FF"), "caf%C3%A9%FF");
    assert_eq!(percent_decode("%E9"), "%E9"); // Latin-1, not UTF-8
}

// ---- Params ----

#[test]
fn param_values_are_decoded() {
    let r = Route::new("/users/:id");
    assert_eq!(r.match_path("/users/Jos%C3%A9").unwrap()["id"], "José");
    assert_eq!(r.match_path("/users/a%20b").unwrap()["id"], "a b");
    assert_eq!(r.match_path("/users/a+b").unwrap()["id"], "a+b");
    assert_eq!(r.match_path("/users/a%2Bb").unwrap()["id"], "a+b");
    assert_eq!(r.match_path("/users/%252F").unwrap()["id"], "%2F");
    assert_eq!(r.match_path("/users/%2e%2e").unwrap()["id"], "..");
    assert_eq!(r.match_path("/users/café").unwrap()["id"], "café");
    let m = r.match_path("/users/a%00b").unwrap();
    assert_eq!(m["id"].len(), 3);
    assert_eq!(m["id"], "a\0b");
    // %2F stays data inside one segment; it never re-splits.
    assert_eq!(r.match_path("/users/a%2Fb").unwrap()["id"], "a/b");
    assert_eq!(r.match_path("/users/%2F").unwrap()["id"], "/");
    // Encoded '?' is data; the raw '?' still starts the stripped query.
    assert_eq!(r.match_path("/users/a%3Fb?x=1").unwrap()["id"], "a?b");
    // Encoded delimiters in a param stay data.
    assert_eq!(
        r.match_path("/users/%2E%2E%2Fsecret").unwrap()["id"],
        "../secret"
    );
}

#[test]
fn param_invalid_sequences_still_match_with_raw_value() {
    let r = Route::new("/users/:id");
    for raw in ["%FF", "%C3%28", "%C0%AF", "%E9", "100%", "a%2Gb", "%2G%20"] {
        let m = r
            .match_path(&format!("/users/{raw}"))
            .unwrap_or_else(|| panic!("{raw} should still match"));
        assert_eq!(m["id"], percent_decode(raw), "{raw}");
    }
    assert_eq!(r.match_path("/users/%2G%20").unwrap()["id"], "%2G ");
    assert_eq!(r.match_path("/users/%%20").unwrap()["id"], "% ");
}

#[test]
fn param_names_are_not_decoded_only_values() {
    // Branching is on the raw pattern segment; the name stays raw.
    let r = Route::new("/users/:i%64");
    let m = r.match_path("/users/Jos%C3%A9").unwrap();
    assert_eq!(m["i%64"], "José");
    assert!(!m.contains_key("id"));

    // A pattern segment %3Aid is a static segment, not a param named id:
    // it matches the literal segment ":id" (decoded on both sides), and
    // captures nothing.
    let r = Route::new("/%3Aid");
    assert_eq!(r.match_path("/:id"), Some(Params::new()));
    assert_eq!(r.match_path("/%3Aid"), Some(Params::new()));
    assert_eq!(r.match_path("/other"), None);
    assert_eq!(r.match_path("/42"), None);
}

// ---- Wildcard ----

#[test]
fn wildcard_decodes_per_segment_then_joins() {
    let r = Route::new("/files/*");
    assert_eq!(
        r.match_path("/files/a%20b/c%2Fd").unwrap()["*rest"],
        "a b/c/d"
    );
    assert_eq!(r.match_path("/files/a/b.txt").unwrap()["*rest"], "a/b.txt");
    // Empty rest unchanged.
    assert_eq!(r.match_path("/files").unwrap()["*rest"], "");
    assert_eq!(r.match_path("/files/").unwrap()["*rest"], "");
}

#[test]
fn wildcard_invalid_segment_stays_raw_others_decode() {
    let r = Route::new("/files/*");
    let m = r.match_path("/files/a%20b/%FF/c%2Fd").unwrap();
    assert_eq!(m["*rest"], "a b/%FF/c/d");
    let m = r.match_path("/files/%FF/%FE").unwrap();
    assert_eq!(m["*rest"], "%FF/%FE");
}

// ---- Static segments ----

#[test]
fn static_segments_compare_decoded_on_both_sides() {
    // Decoded pattern, encoded path.
    let r = Route::new("/café");
    assert!(r.match_path("/caf%C3%A9").is_some());
    assert!(r.match_path("/café").is_some());
    // Encoded pattern matches both spellings.
    let r = Route::new("/caf%C3%A9");
    assert!(r.match_path("/caf%C3%A9").is_some());
    assert!(r.match_path("/café").is_some());
    // Digit-encoded static.
    let r = Route::new("/new");
    assert!(r.match_path("/n%65w").is_some());
    assert!(r.match_path("/old").is_none());
    assert!(r.match_path("/n%65x").is_none());
    // Encoded-pattern param lookalike is static (see param-name test),
    // and "%2A" is a static "*" segment, not the wildcard.
    let r = Route::new("/%2A");
    assert_eq!(r.match_path("/*"), Some(Params::new()));
    assert_eq!(r.match_path("/a/b"), None);
}

#[test]
fn static_raw_equal_malformed_pair_matches_itself() {
    let r = Route::new("/%FF");
    assert_eq!(r.match_path("/%FF"), Some(Params::new()));
    assert_eq!(r.match_path("/%FE"), None);
    // Raw non-% mismatch still fails; case is not folded.
    let r = Route::new("/New");
    assert_eq!(r.match_path("/new"), None);
    assert_eq!(r.match_path("/%4Eew"), Some(Params::new())); // %4E = 'N'
}

#[test]
fn static_route_wins_after_decoding() {
    // Specificity priority: static /users/new beats /users/:id, and the
    // decoded path segment "new" (from n%65w) matches the static route.
    let router = Router::new(&["/users/:id", "/users/new"]);
    let (pattern, params) = router.resolve("/users/n%65w").unwrap();
    assert_eq!(pattern, "/users/new");
    assert!(params.is_empty());
}

// ---- Query ----

#[test]
fn query_keys_and_values_are_decoded() {
    let q = parse_query("?q=hello%20world&lang=de");
    assert_eq!(q["q"], "hello world");
    assert_eq!(q["lang"], "de");

    let q = parse_query("?%71=Jos%C3%A9&x=%2B");
    assert_eq!(q["q"], "José");
    assert_eq!(q["x"], "+");
}

#[test]
fn query_encoded_delimiters_are_data() {
    let q = parse_query("a=x%26y%3Db");
    assert_eq!(q["a"], "x&y=b");
    // Splitting happens on raw '=' first: raw key is "%3D" -> "=".
    let q = parse_query("%3D=v");
    assert_eq!(q["="], "v");
    let q = parse_query("a=b%3Dc");
    assert_eq!(q["a"], "b=c");
}

#[test]
fn query_duplicate_collision_is_post_decode_last_wins() {
    let q = parse_query("a=1&%61=2");
    assert_eq!(q.len(), 1);
    assert_eq!(q["a"], "2");
    let q = parse_query("%61=1&a=2");
    assert_eq!(q["a"], "2");
}

#[test]
fn query_plus_is_a_space_and_decode_is_once() {
    assert_eq!(parse_query("a=b+c")["a"], "b c");
    assert_eq!(parse_query("a=b%2Bc")["a"], "b+c");
    assert_eq!(parse_query("a=%2520")["a"], "%20");
    assert_eq!(parse_query("a=100%25")["a"], "100%");
}

#[test]
fn query_invalid_sequences_keep_pair_with_raw_value() {
    let q = parse_query("a=%FF&b=100%&c=%2G%20&d=caf%C3%A9%FF");
    assert_eq!(q["a"], "%FF");
    assert_eq!(q["b"], "100%");
    assert_eq!(q["c"], "%2G ");
    assert_eq!(q["d"], "caf%C3%A9%FF");
}

#[test]
fn query_existing_edge_semantics_unchanged() {
    // Pinned by tests/query_edge.rs; inputs without '%' are unaffected.
    assert_eq!(parse_query(""), Params::new());
    assert_eq!(parse_query("?"), Params::new());
    assert_eq!(parse_query("flag&b=2").len(), 2);
    assert_eq!(parse_query("a=")["a"], "");
    assert_eq!(parse_query("a=b=c")["a"], "b=c");
    assert_eq!(parse_query("?a=1&b=two&empty=")["b"], "two");
}

// ---- Router::with_path ----

#[test]
fn with_path_starts_at_initial_and_resolves_decoded_paths() {
    let router = Router::with_path(&["/", "/users/:id"], "/users/Jos%C3%A9");
    // The current path is stored raw, never rewritten by decoding.
    assert_eq!(router.path(), "/users/Jos%C3%A9");
    let (pattern, params) = router.resolve("/users/Jos%C3%A9").unwrap();
    assert_eq!(pattern, "/users/:id");
    assert_eq!(params["id"], "José");
    assert_eq!(router.resolve("/").unwrap().0, "/");
    assert!(router.resolve("/nope").is_none());
}
