# Roadmap

## Done on main (after 0.4.0)

- **Branch-owned signals are freed**: replaced `dyn_view` / `show` branches and removed list rows release their signals, and stale handles are checked instead of reading freed memory (issue #29). Behavior change, see the [migration guide](migration.md#04-to-the-next-release).
- **Server and memory safety fixes**: JSON nesting is limited to 128 levels, so a small hostile request can no longer abort a server, and a computed that disposes its own scope no longer frees a borrowed value.
- **Reactive core fixes**: parent effects run before the effects they own, form fields leave the form with their branch, a panicking cleanup no longer skips the rest, `provide_context` works inside effects, and plain reads in list rows no longer subscribe the whole list.
- **SSR and hydration fixes**: portals no longer force the nodes around them to be rebuilt, `<script>` / `<style>` text and leading line breaks in `<pre>` survive SSR, islands registered late still hydrate, and streams support a CSP nonce.
- **Router fixes**: guards cover the start path and ignore extra slashes, modified clicks stay with the browser, query and hash survive back and forward, pages scroll and focus as visitors expect, and active links work below their target.
- **Tooling fixes**: release builds keep `rustflags` from `.cargo/config.toml`, `lumivy build --hash` puts content hashes into file names, deleted assets leave the output folder, and the dev server knows common file types. Miri covers the view, web and router crates.
- **Small API gaps**: any language and plurals in `lumivy-i18n`, `batch` with a result, all integer keys, `Transfer` for `HashMap` and longer tuples. Every `unsafe` block states why it is sound, and a lint keeps it that way. Fresh mounts, hydration and async boundaries share one implementation for replaced regions.

- **Named component props**: `#[component]` matches props by name in any order, with `default`, `optional` and `into`, and reports wrong, missing and repeated props at the prop. Positional props of plain functions keep working, two or more of them warn. See the [syntax guide](syntax.md#9-components).
- **Pull-based computeds**: computeds recompute when they are read, at most once per change, and never see half-updated inputs, also inside `batch`. Dependencies follow the latest run, subscribing takes constant time, and stacked computeds no longer take exponential time. Behavior change, see the [migration guide](migration.md#computeds-run-when-they-are-read).
- **Typed server errors**: `server_fn!` functions return their own error enums, `transfer!` covers enum variants with data, and `ServerFnError::kind()` separates network failures from server errors.
- **Server context**: server functions and server-rendered pages read headers, cookies and shared values of their request and set status, headers and cookies. `ServerFns::respond` answers requests of any HTTP stack. See [server-functions.md](server-functions.md#headers-cookies-and-status).

- **Title and meta tags from views**: `head::title`, `head::meta`, `head::property` and `head::link` work in every component and route page, on the server, with streaming, during hydration and on client navigation. See [head.md](head.md).
- **axum adapter**: the optional crate `lumivy-axum` streams pages with their title and meta tags, answers server functions and serves the built files. `examples/fullstack-app` runs on it. See [axum.md](axum.md).

- **Lens Doctor**: Lens now also says what is wrong with an app's reactivity, on which line and how to fix it. Seven rules with stable codes, in tests (`assert_healthy!`), for all existing tests (`lumivy check --doctor`, also as JSON for coding agents) and in the page (`lumivy dev --lens`). See [lens.md](lens.md#lens-doctor).

- **Mutations and forms without WASM**: `mutation` tracks a save and `optimistic` shows its result before the server replies, with a rollback that leaves other changes alone. Resources can reload without showing `Loading`. Forms call server functions even when WASM has not loaded. See [mutations.md](mutations.md) and [forms.md](forms.md#forms-without-wasm).

## Completed (0.4.0, 17 December 2026)

- **Lumivy Lens**: see why the UI updated. Update contracts (`testing::mount`, `DomOps`, `assert_updates!`) check the DOM operations one interaction causes. The `lens` feature (off by default, zero cost without it) records which signals changed and which effects, computeds and bindings ran, each with its source line, down to the `view!` tag that built the element. In the browser an overlay highlights every changed element and counts the DOM updates since the last input (Alt+Shift+L). See [lens.md](lens.md).
- **`lumivy dev`, phase 1**: build errors in a browser overlay, superseded builds stop and restart, build timings, settings in `[package.metadata.lumivy.dev]` (port, host, open, proxy, headers) and a fullstack mode that runs and restarts the app's SSR server.
- **Template hot reload** (`lumivy dev`, phase 2): when a save changes only `view!` markup (text, attributes, static elements), `dev` compiles the changed templates itself with the shared crate `lumivy-template` and reloads without a cargo build: about a millisecond of work instead of a build; `hot_signal` state survives. Debug builds key every template by its call site; code edits, changed dynamic parts and fullstack pages build as before. Browser smoke test included. Later option: patch mounted templates in place without a reload.
- **Islands and experimental resumability**: `island` / `island_with` mark interactive components in server-rendered pages, and `lumivy::islands()` hydrates only those in the browser, each when its strategy says (load, idle, visible, interaction). The rest of the page stays static HTML. Lazy islands (`add_lazy`) take an async factory, for example a component whose body loads from its own split chunk on first use, and replay the events that happen while they load. `resumable_signal` serializes signal state into `data-state` on the server and resumes it on the client instead of using the initial fallback. See [islands.md](islands.md).
- **Bundle sizes and budgets**: `lumivy build` reports raw and gzip size per file and the initial load, `--breakdown` shows code bytes per crate and the largest functions, and budgets in `[package.metadata.lumivy.budget]` fail release builds that grow past them. CI checks the demo, Todo and fullstack apps. First step toward code splitting.
- **`#[lazy]` functions**: `#[lumivy::lazy] fn f(args) -> T` becomes `async fn f(args) -> T`. `lumivy build --release --split` moves its body, the code only it uses, and address-taken functions/data that only the chunk uses into `chunks/<name>.wasm`, loaded once on first call; every other build calls it directly at no cost. See [code-splitting.md](code-splitting.md).
- **Lazy routes**: `Routes::lazy_route(path, chunk, page, fallback)` loads a page from a split chunk; `lazy_view` renders directly when the future is ready and otherwise shows the fallback. `link` and `nav_link` add `data-lumivy-preload` to lazy routes and the browser loader fetches the chunk on hover, focus or when the link becomes visible. The fullstack example has a lazy `/report` route built with `--split`; the profile is measured and browser-tested. See [code-splitting.md](code-splitting.md) and [routing.md](routing.md).
- **Miri and semver checks**: a separate CI job runs the tests of `lumivy-core`, `lumivy-view`, `lumivy-web` and `lumivy-router` under Miri with nightly Rust (fixing a scheduler pointer-provenance UB), and an informational CI job runs `cargo-semver-checks` for the public `lumivy` API against the last release.
- **Before 1.0, items 1 to 4**: `#[non_exhaustive]` public enums, `Router::current()`, one reactive `error_boundary`, `SsrData` on `Transfer`. See [stability.md](stability.md#before-10).

## More in 0.4.0

Pulled forward from the resumability review and the 0.5/1.1 ideas. Experimental items stay opt-in and feature-gated until measurements justify them.

### Resumability and islands

- **Independently loadable event handlers** (experimental handler-level resumability): name handlers, capture only explicitly serializable state, and load handler code in its own chunk without reconstructing the island component. Compare HTML overhead, chunk requests and interaction latency against ordinary lazy islands, and promote only with a measurable win (experimental prototype done on main; see `docs/handlers.md`).
- **Harden lazy-island event replay and lifecycle** (done on main): preserve input values per queued event instead of re-reading the target after loading, define overflow behavior (64 events, oldest dropped with one warning), browser-test typing, checkboxes, submit and retry, and dispose an island's root scope when it is removed or replaced so effects, event listeners and cleanups are released instead of leaking the mount until page unload.
- **Deployment-safe split chunks**: give chunks build-specific paths or a compatibility check between main and chunk, so an old tab cannot instantiate a chunk from a newer deployment against stale memory or table offsets (done on main).

### Fast pages and tooling

- **Automatic lazy-route hydration**: resolve required route chunks before hydration without an app-level call that builds the page twice. (done on main).
- **Scoped, cancellable resources**: abort in-flight `fetch` requests when the owning scope or route is disposed, not just ignore stale results (done on main).
- **Headless virtualized lists**: fixed-height rows first; expose visible range and spacer calculations, keep all styling in applications, and mount effects and DOM only for visible rows. (done on main).
- **Lens hydration diagnostics**: show reused, replaced and unexpectedly created DOM nodes plus restored signal mismatches with source locations, feature-gated like Lens (done on main).
- **Interaction performance budgets**: extend Lens/testing contracts and browser checks with chunk requests, hydration work and first-interaction latency, with CI-safe tolerances (done on main).

### Release readiness

- **Manually approved release workflow**: release dry run, fixed crate publish order (`lumivy-template` before `lumivy-macros` and `lumivy-cli`), uniform version sync, manual approval and publishing CI (done on main).
- **Community files**: Code of Conduct, Security Policy, issue and PR templates (done on main).
- **Rebase roadmap dates**: align the 0.4 and 0.5 targets (done on main).

## Completed (0.3.0)

- **Hydration of streamed content**: `suspense_stream(key, future, fallback, view)` streams `Transfer` data with its chunk; the browser hydrates swapped regions in place, waits for chunks still in flight, and loads on the client when nothing was streamed. `suspense_future` now runs in the browser too.
- **Server functions**: `server_fn!` keeps the body on the server and turns the call into a `POST` on `wasm32`; `ServerFns` routes requests in any HTTP stack. The dependency-free `Transfer` JSON codec (`transfer!` for structs and unit enums) carries arguments, results and streamed data.
- **Nested routes and layouts**: `Routes`, `Outlet` and `routes_view` keep layouts mounted while only the changed level re-renders.
- **State-preserving hot reload**: `hot_signal` survives `lumivy dev` rebuilds; CSS-only changes swap stylesheets without a reload.
- **Form validation**: headless `Form` / `Field` with rules, touched/submitted visibility and server errors.
- **Async runtime**: `spawn_local`, `TaskHandle`, `fetch_text`, and a native `block_on`.
- **Path to 1.0**: [API stability review](stability.md) and [migration guide](migration.md).

## Completed (0.2.1)

- **Nested async streaming**: boundaries inside a resolved chunk stream their own chunks; `StreamOptions::with_client_swap()` adds the inline `$lumivySwap` helper.
- **Richer headless primitives**: menu typeahead (`MenuState::handle_char`, `Typeahead`) and an ARIA combobox state machine (`ComboboxState`).

## Completed (0.2.0)

- **DX footgun fixes**: `aria-*` booleans serialize to `"true"`/`"false"`, reactive `Option<T>` attributes set/remove values (`Signal`, `Computed`, closures, `attr_opt`), and `view!` warns (deprecated `snapshot_get`) when `.get()` is used directly inside a view expression.
- **Compile-time WASM templates**: `view!` emits static HTML + walk bytecode (`TemplateView`) on `wasm32`, rendered through the arena/bridge runtime with thin-vec storage. Demo bundle is 29,905 B raw / 13,218 B gzip before wasm-opt.
- **Async SSR streaming**: `suspense_future` + `render_to_async_writer` stream fallback shells and out-of-order `<template data-lumivy-chunk>` chunks over the dependency-free `AsyncWrite` trait.
- **Optional headless accessibility crate**: `lumivy-a11y` with `DialogFocus` (focus trap, Tab cycling, Escape, restore), `TabsState` (roving tabindex, automatic/manual activation) and `MenuState` (navigation, activation, close), available through the optional `lumivy` feature `a11y`.
- **Polish**: slim `lumivy new` manifest without `web-sys`, unified `lumivy dev` Rust server (Python wrapper removed), updated website/perf numbers, `.claude/` ignored.

## Completed (0.1.0 + v2 Overhaul)

- **Fine-grained Reactive Core (`lumivy-core`)**: arena-backed `Copy` `Signal<T>` & `Computed<T>`, effects that run once per change with consistent values, `batch()`, `untrack()`, zero-clone `with` / `with_untracked`, hierarchical `Scope` ownership, `with_ssr_scope`, `provide_context` / `use_context`, and stale-guarded `Resource<T, E>`.
- **Declarative Views & Zero-Dep Macro (`lumivy-macros`, `lumivy-view`)**: `view!` macro (`class:`/`style:` toggles, `ref` / `node_ref`, `on:*` events including `on:mount`, PascalCase `<Component>` syntax, zero-alloc `StaticText`/`StaticStr`), `show`/`show_or`, keyed `for_each`/`keyed_list`, `dyn_view`, `suspense`/`suspense_resource`, `error_boundary`/`try_view`, `portal`, single-alloc SSR & streaming `render_to_writer`.
- **WASM DOM & Hydration (`lumivy-web`)**: `Scope`-owned `Mount`, keyed list reconciler, `Portal`, `NodeRef` (`node_ref_element`, `node_ref_focus`), cursor-based `hydrate()`, controlled form/dialog/link elements.
- **SPA Routing (`lumivy-router`)**: zero-alloc misses, specificity priority, percent-decoding, query parsing, typed params, navigation guards & redirect-loop detection, `link`, `nav_link`, `router_view`, `attach_popstate`.
- **i18n (`lumivy-i18n`)**: `Locale` signal, fallback lookup, `{name}` interpolation.
- **Design-Agnostic Core**: the Material 3 crate removed so applications bring their own CSS or component library with zero forced CSS/bundle overhead.
- **Dev Tooling**: auto-rebuild & live-reload `lumivy dev` with optional `wasm-opt -Oz`.
- **crates.io release** — `0.1.0` of `lumivy`, `lumivy-core`, `lumivy-macros`, `lumivy-view`, `lumivy-router`, `lumivy-web`, `lumivy-i18n` and `lumivy-cli`.
- **Agent tooling** — CLI recipes, JSON checks, native interaction helpers and browser smoke tests for the generated app, Todo and SSR hydration.

## Next (toward 1.0)

- Finish [Before 1.0](stability.md#before-10): settle the async APIs (`suspense_stream` keys, `spawn_local`, server function errors) after real use, decide on the lazy `mount` / `hydrate` variants, promote or drop the remaining provisional items.
- Collect feedback on the 0.3 async APIs and on Lens in real apps, then a release candidate and 1.0 with no API changes after it.

## Milestones to 1.0 (plan, December 2026)

Dates are targets, not promises. Each milestone needs the one before it. Releases happen only after the maintainer's go-ahead. Dates are adjusted when a milestone grows; the maintainer can move them.

- **0.4 "Lens, dev and fast pages"** (released on 17 December 2026): template hot reload, code splitting (bundle budgets, `#[lazy]`, the splitter in `lumivy build --split` and lazy routes), islands, resumability (experimental: lazy islands with event replay and serialized signal state resumed from `data-state`, plus handler regions loading their own code and explicit state from chunks), a release workflow that publishes the crates in a fixed order (`lumivy-template` before `lumivy-macros`) after a manual approval, Miri for `lumivy-core` and `cargo-semver-checks` as an informational CI job, community files (code of conduct, security policy, issue and PR templates), and the [further additions](#more-in-040).
- **0.5 "Ready to freeze"** (target end of April 2027): named component props with defaults and optional props (done on main: `#[component]`, positional props warn), an optional axum adapter crate (SSR with streaming, server functions, static files; done on main), head and meta tags from views (done on main), an `unsafe` audit with `// SAFETY:` comments, Miri across all crates and fuzzing for the `Transfer` JSON, the router and the stream parser, Before 1.0 items 5 and 6, removal of `error_boundary_reactive` and the `Router::current` field, `missing_docs` in every crate.
- **0.6 "Prove it"** (target end of June 2027): an entry in the js-framework-benchmark and a comparison page against Leptos, Dioxus, Sycamore, Solid and Svelte, reproducible bundle size and SSR throughput numbers on Linux CI, RealWorld (Conduit) and Hacker News reference apps, the website as a book with "coming from Leptos, Dioxus or React" pages, then a public launch.
- **1.0 release candidate** (target end of August 2027): Before 1.0 item 7, `cargo-semver-checks` blocking, six weeks of fixes only.
- **1.0** (target end of October 2027): no API changes from the last release candidate, migration guide from 0.3, stated MSRV policy.

## Later (1.1 candidate)

- Islands and event-handler resumability shipped in 0.4.0.
- After that, as users ask for them: static site generation (`lumivy build --static`), headless transitions, a `view!` formatter and editor support.
