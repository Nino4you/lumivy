# Routing & SPA UI (`lumivy-router`)

`lumivy-router` provides pattern matching, specificity ordering, percent-decoding, query parsing, typed params, navigation guards, and reactive SPA UI helpers.

## Patterns & Specificity

- Static segments (`/users/new`), named params (`/users/:id`), trailing wildcards (`/files/*` capturing `*rest`).
- Specificity priority (left to right): `static > :param > *`. Exhausted routes beat wildcard continuations (`/` over `/*`).
- Matching parses segments onto a stack-allocated `[&str; 16]` (`StackSegs`), so unmatched `resolve()` scans take **0 heap allocations**.
- The query and a `#hash` are not part of the match: `/docs?x=1#intro` resolves like `/docs`.
- Percent-decoding (`percent_decode`) handles `%XX` once (`+` stays literal); malformed escapes fall back safely.
- `parse_query("?a=1&b=two")` yields `Params` (`BTreeMap<String, String>`). `+` is a space, a key without `=` has an empty value, and the last of repeated keys wins; `query_all(qs, "tag")` returns all of them. `TypedParams` exposes `get_str`, `get_i64`, `get_bool`.

## Reactive `Router` & Navigation Guards

`Router` (`Clone`) holds `routes: Rc<Vec<Route>>`, the current path, and shared guard state:

- `current()` returns a read-only `CurrentPath` (`get`, `get_untracked`, `with`, `with_untracked`); reads inside an `Effect` subscribe. The public `current` field is deprecated.

- `Router::new(&[...])` / `Router::with_path(&[...], "/initial")`
- `resolve(path)` / `resolve_current()`
- `add_guard(|req: &NavRequest<'_>| GuardDecision)` — global guard evaluated before per-route guards
- `add_route_guard("/pattern", |req| GuardDecision)` — runs when the target resolves to that pattern. Extra slashes do not matter; a pattern without a route is reported on the console.
- `check_start()` — runs the guards for the start path, once, with an empty `req.from`. `router_view` and `routes_view` call it, so register guards before you create them. A redirect replaces the start path; a blocked one renders the 404 view.
- `GuardDecision::{Allow, Block, Redirect(next)}` — multi-hop redirects are evaluated up to `MAX_REDIRECTS = 8` before committing a single `current.set(final_path)` (loops return `NavOutcome::RedirectLoop`)
- `try_navigate(to) -> NavOutcome::{Allowed(String), Blocked, RedirectLoop}`
- `navigate(to)` / `navigate_browser(to)` (on `wasm32`, plans guards first, then adds a history entry; the current URL is replaced instead)
- `attach_popstate(scope)` — follows the back and forward buttons until `scope.dispose()`. A blocked step returns to the entry it came from.
- A target that differs only in its `#hash` skips the guards and keeps the page mounted.

**Guards do not protect data.** They only decide what is shown, and anyone can call your server directly. Check permissions in every server function and route. In SSR the guards run on the server as well: if `router.path()` differs from the requested path after building the page, answer with an HTTP redirect.

### Scrolling and focus

`navigate_browser` and links start a new page at the top or at the `#hash` target; back and forward restore the old position, also after a reload. `router.scroll_on_navigate(false)` leaves scrolling to you.

`router.focus_on_navigate("h1")` moves the focus to the first match after every page change, so screen readers announce the new page. It is off by default.

With `Router::with_path` in the browser pass `lumivy::router::browser::current_path()`, which includes query and hash.

## SPA UI Helpers

- `link(&router, "/about", "About")` — renders `<a href="/about" data-lumivy-link="">About</a>`; `lumivy-web` prevents full-page reload on click and calls `router.navigate_browser`. Clicks with Ctrl, Cmd, Shift or Alt and links with `target` or `download` stay with the browser. Links to lazy routes also carry `data-lumivy-preload="<chunk>"`, which fetches the chunk on hover, focus or when visible in a split build.
- `nav_link(&router, "/users/42", "active", "Ada")` — like `link`, plus reactively toggles `active` class and `aria-current="page"`. Trailing slashes and the hash do not matter, the query only if the link has one.
- `nav_link_prefix(&router, "/docs", "active", "Docs")` — also active below its target, for example on `/docs/7`, there with `aria-current="true"`.
- `router_view(&router, |matched| ...)` — mounts the active route view inside a child `Scope` and disposes the previous page's `Scope` on navigation.

## Lazy routes

`Routes::lazy_route(path, chunk, page, fallback)` registers a page whose
future loads from `chunk` in a `lumivy build --split` build. `page`
receives `Params` and returns a future of `View`; `lazy_view` renders it
directly when ready on first poll, otherwise shows `fallback` until it
resolves. Links built from the resulting router preload the chunk. Server
rendering wraps each lazy route in `<lumivy-route data-lumivy-preload="<chunk>"
style="display:contents">`; during hydration `hydrate_app_auto` finds these markers,
waits for the required split chunks, and then builds and hydrates the view,
so a direct SSR load reuses the server HTML without application code. It
returns the `Mount` immediately and hydrates in a spawned task; if a chunk
fails to load it throws asynchronously and leaves the server HTML unhydrated.
`router.lazy_chunk(path)` stays available for manual preloads.

```rust
use lumivy::router::{routes_view, Routes};
use lumivy::{lazy, render_to_string, view, View};

#[lazy(report)]
fn report_page() -> View {
    view! { <h1>"Bericht"</h1> }
}

let routes = Routes::new().lazy_route(
    "/report",
    "report",
    |_| report_page(),
    || view! { <p>"Lade..."</p> },
);
let router = routes.router_at("/report");
assert_eq!(render_to_string(&routes_view(&router, &routes)), "<lumivy-route data-lumivy-preload=\"report\" style=\"display:contents\"><h1>Bericht</h1></lumivy-route>");
```

## Nested Routes & Layouts

`Routes` describes a route tree. A layout renders once for every path below
it and shows the matched child through its `Outlet`:

```rust
use lumivy::router::{routes_view, Outlet, Routes};
use lumivy::view;

let routes = Routes::new()
    .route("/", |_| view! { <h1>"Home"</h1> })
    .layout(
        "/settings",
        |outlet: Outlet| view! { <section><nav>"Menu"</nav>{outlet}</section> },
        Routes::new()
            .route("", |_| view! { <p>"Overview"</p> })
            .route("users/:id", |p| view! { <p>"User " {p["id"].clone()}</p> }),
    )
    .fallback(|| view! { <h1>"404"</h1> });

let router = routes.router_at("/settings/users/7");
let page = routes_view(&router, &routes);
```

- Child paths are relative to the layout; `""` is the layout's own page.
  Layouts nest to any depth.
- `routes.router()` / `routes.router_at(path)` build a `Router` with all
  patterns, so guards, `link` and `nav_link` work as before.
- `routes_view` keeps one reactive level per depth. Navigating from
  `/settings/users/7` to `/settings/users/8` re-renders the page only; the
  layout and its signals stay mounted. A layout is rebuilt only when the path
  leaves it.
- `Outlet::params()` gives the layout the params of the full match.
- The fallback renders when nothing matches.
