#![cfg_attr(doctest, doc = include_str!("../README.md"))]

//! Tiny, dependency-light routing: pattern matching + a reactive
//! current-path signal. Matching scans borrowed segments with zero
//! allocations on misses and allocates `Params` only for the winner.

#![warn(clippy::undocumented_unsafe_blocks)]

#[cfg(target_arch = "wasm32")]
pub mod browser;
mod encoding;
mod guard;
mod nested;
mod route;
mod router;
mod trie;
pub mod typed;

use std::collections::BTreeMap;

pub type Params = BTreeMap<String, String>;

pub use encoding::{parse_query, percent_decode, query_all};
pub use guard::{GuardDecision, NavOutcome, NavRequest};
pub use nested::{routes_view, Outlet, Routes};
pub use route::Route;
pub use router::{
    link, nav_link, nav_link_prefix, router_view, CurrentPath, MemoryHistory, Router,
};
pub use typed::{get_bool, get_i64, get_str, TypedParams};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_and_static() {
        let r = Route::new("/users/:id/posts/:post");
        let m = r.match_path("/users/42/posts/7").unwrap();
        assert_eq!(m["id"], "42");
        assert_eq!(m["post"], "7");
        assert!(r.match_path("/users/42").is_none());
        assert!(r.match_path("/users/42/posts/7/x").is_none());
    }

    #[test]
    fn wildcard_captures_rest() {
        let r = Route::new("/files/*");
        assert_eq!(r.match_path("/files/a/b.txt").unwrap()["*rest"], "a/b.txt");
    }

    #[test]
    fn query_parsing() {
        let q = parse_query("?a=1&b=two&empty=");
        assert_eq!(q["a"], "1");
        assert_eq!(q["b"], "two");
        assert_eq!(q["empty"], "");
    }

    #[test]
    fn router_resolves_most_specific() {
        let r = Router::new(&["/", "/users/:id", "/users/new"]);
        assert_eq!(r.resolve("/users/new").unwrap().0, "/users/new");
        assert_eq!(r.resolve("/users/42").unwrap().0, "/users/:id");
        assert_eq!(r.resolve("/").unwrap().0, "/");
        assert!(r.resolve("/nope").is_none());
    }
}
