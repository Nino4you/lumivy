# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.0] - 2026-12-31

### Changed

- A component tag must name an item. `<Row />` for a local variable
  `let Row = || ..` no longer compiles, write `{Row()}`.
- **Behavior change:** computeds recompute when they are read instead of right
  after every change, at most once per change. They no longer see a mix of old
  and new inputs, are up to date inside `batch`, and run once instead of twice
  at creation. A computed that nobody reads does not run. See
  `docs/migration.md`.
- **Behavior change:** effects and computeds forget signals that their latest
  run did not read.
- **Behavior change:** signals created inside a `dyn_view`, `show` or
  `show_or` branch, a `for_each` / `keyed_list` row, an async region or a
  portal are freed when that branch or row is replaced. Afterwards writes to
  such a signal do nothing and reads panic. Create signals that must outlive
  the branch outside it. Inside an event handler or a `spawn_local` poll they
  stay readable until it returns. `Scope::dispose` still keeps signals
  readable. See `docs/migration.md`.

- An effect that created other effects runs before them, also inside `batch`
  and when it is woken in the middle of an update. Signals read without a
  closure in a `for_each` / `keyed_list` row or a `show` branch no longer
  subscribe the list or condition.
- A form field created inside a `show` branch or list row leaves its `Form`
  when the branch or row is removed. Only fields on the page count for
  `is_valid()` and `submit()`.
- `lumivy dev` also adds its reload script to chunked pages of an app server,
  and only once.
- `lumivy build` counts only snippets the page really imports as `initial`
  and marks the others as not loaded.
- **Behavior change:** `portal` renders nothing in SSR. Before, the content
  appeared inline and hydration rebuilt everything around it. Hydration now
  reuses those nodes and adds the portal to its target.
- SSR writes the text of `<script>` and `<style>` unescaped and only breaks up
  `</script`, `<!--` and `</style`. Escaped code never ran as written.
- Keys of streamed suspense boundaries that contain characters outside
  `[A-Za-z0-9_.:-]` get an encoded label, so `a/b` and `a_b` no longer meet.
- **Behavior change:** route guards also run for the start path. A redirect
  replaces it, a blocked start path renders the 404 view.
- **Behavior change:** `parse_query` reads `+` as a space and keeps keys
  without `=` with an empty value.
- In the browser the router path now includes query and hash everywhere,
  including after back and forward. A new `#hash` alone skips guards and keeps
  the page of `router_view` mounted.
- Navigation scrolls to the top or to the `#hash` target, back and forward
  restore the position. Turn it off with `Router::scroll_on_navigate(false)`.
- A click on a link to the current URL no longer adds a history entry.

### Deprecated

- Two or more props on a component tag whose function has no `#[component]`.
  They are positional, so swapped props go unnoticed. See `docs/migration.md`.

### Added

- **Mutations with optimistic updates**: `mutation` runs a request that saves
  data and tracks `pending()`, `value()` and `error()`. `optimistic` shows the
  expected result of a signal or resource right away. A failure takes back only
  its own change, also when several runs overlap. See `docs/mutations.md`.
- `Resource::revalidate` reloads and keeps the current value until the new one
  arrives. `Mutation::refresh` does that after a success.
- **Forms without WASM**: a plain `<form method="post">` with
  `{my_fn::form_input()}` calls a server function before WASM has loaded or
  without it. `my_fn::rejected()` gives the page the error and the entered
  values, and hydration takes them over. `lumivy-axum` answers these posts,
  other servers use `ServerFns::respond_form`. Forms of other sites are
  refused. See `docs/forms.md`.
- `set_interval(ms, f)` runs a repeating browser timer that stops with the
  view or effect run that started it. It does nothing during SSR. See
  `lumivy guide timers`.
- **Lens Doctor** (feature `lens`): finds reactivity mistakes and names the
  line and the fix. Seven rules, `LUM001` to `LUM007`: writes inside effects
  that run readers again (endless loops panic instead of hanging), effects that
  write what they read, missing `batch`, lists written without a changed key,
  resources that load one after the other, hydration mismatches and values
  read only once. Use `lens::doctor::check` or `assert_healthy!` in tests.
- `lumivy check --doctor` runs the existing tests with Lens Doctor and reports
  its findings, also with `--json`. `lumivy dev --lens` shows Lens and its
  findings in the page.
- Lens in the browser: bindings report the line of their `view!` or `el` call.
- New crate `lumivy-axum`: `LumivyApp` turns an app into an axum router that
  streams pages, answers server functions and serves the files of
  `lumivy build`. See `docs/axum.md`.
- `lumivy::server::context()` gives server functions the request: headers,
  cookies and values shared for the request. They can set status, headers and
  cookies (`Cookie`). Pages read it with `ServerContext::current()` during SSR
  and can redirect.
- `ServerFns::respond` answers a server function request completely, with
  status and headers. It rejects requests that a form of another site could
  send.
- `lumivy::head`: set the page title, meta and link tags from any view, with
  text, signals or closures. Pages override the defaults of the root component
  and give them back when they close. `render_page` returns the tags for SSR,
  `render_page_to_async_writer` for streaming, and hydration takes over the
  tags of the server. See `docs/head.md`.
- `server_fn!` functions can return their own error type. It implements
  `Transfer` and `From<ServerFnError>`, and the browser gets the same variant.
- `ServerFnError::kind()` tells network failures, HTTP errors, unreadable
  arguments or replies and errors of the function apart. `ServerFnError` has a
  private field now, so build it with `new` or `with_kind`.
- `transfer!` supports enum variants with one value or named fields.
- `Signal::is_alive()` tells whether a signal was freed, for example after an
  `.await`.
- `nav_link_prefix` stays active below its target, `query_all` returns repeated
  query keys, `Router::focus_on_navigate` moves the focus after a page change
  and `Router::check_start` runs the guards for the start path.
- `lumivy build --hash` puts a content hash into the names of the main JS and
  WASM files, updates `index.html` and writes `assets.json`.
- `lumivy-i18n`: any language with `Locale::new("fr")`, plurals with
  `t_plural` / `t_tracked_plural` and the CLDR rules in `Plural::of`, and
  `find_locale` for browser language tags.
- `batch` returns the result of its closure, `Key` accepts every integer type
  up to 64 bits, and `Transfer` covers `HashMap<String, T>` and tuples of up
  to eight values.
- `StreamOptions::nonce` puts a CSP nonce on the inline scripts of a stream.
- `#[component]` gives component functions named props. `view!` matches them
  by name in any order and reports unknown, missing and repeated props at the
  prop, with a suggestion for typos. `#[prop(default)]`,
  `#[prop(default = expr)]` and `#[prop(optional)]` let a prop be left out,
  `#[prop(into)]` converts it. The tag still compiles to a plain function call.
  See `docs/syntax.md`.
- `View` implements `Default` (`View::Empty`).

### Security

- `JsonReader`, and with it every `Transfer` type and server function,
  rejects JSON nested deeper than 128 arrays and objects. Before, a request
  of about 100 KB could overflow the stack and abort the server process.
  Affects 0.3.0 and 0.4.0.
- A `computed` that disposed its own scope while its value was borrowed by
  `with` / `with_untracked` freed that value under the borrow. The release now
  waits until the borrow ends.

### Fixed

- On WASM, an effect panic no longer stops unrelated effects. See the
  [recovery limits and panic hook setup](docs/wasm-and-hydration.md#panics-on-wasm).
- Event handlers can trigger synchronous events. Dialogs can start open,
  and Escape updates their bound signal without undoing a later reopen.
- Static SVG children use the SVG namespace. Nested dynamic views remove
  their current nodes, and removed branches release DOM references promptly.
- Lens traces no longer report app effects inside list rows and branches as
  bindings of the element around them.
- Stacked diamonds of computeds took exponential time: 60 nodes needed four
  million runs, now at most 60.
- Creating many effects on one signal took quadratic time. 2,000 effects now
  take 0.1 ms instead of 2.5 ms, including their disposal.
- A cleanup that wrote a signal while its thread ended could use the runtime
  while it was being dropped.
- A child effect could run before the parent that was about to dispose it and
  read outdated state, for example `opt.get().unwrap()` after `opt.set(None)`.
- `Form::submit()` and `is_valid()` panicked after a branch with a field was
  closed.
- `add_route_guard("/admin/")` never ran for the route `/admin`. Extra slashes
  no longer matter and an unknown pattern is reported on the console.
- Ctrl, Cmd, Shift and Alt clicks and links with `target` or `download` open
  the way the browser does it instead of navigating in place.
- `/docs#intro` matched no route.
- A guard that blocks the back button returned the wrong history entry.
- `nav_link` was inactive on `/docs/` for a link to `/docs`.
- `lumivy build --release` and `--split` ignored `rustflags` from
  `.cargo/config.toml`.
- `lumivy build` removes assets from the output folder that were deleted in the
  project, and warns clearly when `wasm-opt` fails.
- `lumivy dev` sends the right type for JPEG, WebP, icons, fonts, media and
  more, and finds files with spaces or umlauts in their names.
- A `show` or `dyn_view` region whose signal changed while the page was being
  built or hydrated kept the old content.
- An island whose component is registered after `islands().start()` hydrates
  on the next start instead of staying static.
- A text that starts with a line break keeps it inside `<pre>`, `<textarea>`
  and `<listing>`.
- Event listener slots are reused, so their table no longer grows with every
  replaced branch.
- A panic in an `on_cleanup` callback no longer skips the other callbacks,
  effects and signals of the scope. The first panic is passed on at the end.
- `provide_context` inside an effect or computed did nothing. It now lasts
  until the next run and reaches everything created in this run.
- WebAssembly memory no longer grows with every branch switch or replaced
  list row (#29).
- Using a signal after `Scope::dispose_all` is no longer a use-after-free:
  handles carry a generation that is checked on every access.

## [0.4.0] - 2026-12-17

### Added

- Lazy-island event replay now snapshots input values and checkbox state
  per held event, lets checkbox/radio clicks run natively, and bounds the
  queue at 64 events (oldest dropped with one warning). Lazy forms replay
  typing, changes and submits. Removing an island marker disposes its root
  scope (effects, listeners, cleanups) and cancels a pending lazy load
  instead of leaking the mount until page unload. See `docs/islands.md`.

- Automatic lazy-route hydration: SSR wraps lazy routes in `<lumivy-route data-lumivy-preload="<chunk>" style="display:contents">`; split builds wait for those chunks before `hydrate_app_auto` builds the view, so direct loads reuse SSR HTML without app-level loading logic. `hydrate_app_auto` returns the root immediately and hydrates in a spawned task; a chunk failure throws asynchronously and leaves the SSR markup unhydrated. See `docs/routing.md`.
- Lens hydration diagnostics (feature `lens`): `lumivy::lens::hydration_report()` records reused, replaced and unexpectedly created DOM nodes and restored-signal mismatches with source locations; the overlay shows the summary after hydration. Browser smoke also checks chunk request counts and first-interaction latency budgets.
- Deployment-safe split chunks: chunks carry a build identifier checked before instantiation, so an old page rejects chunks from a newer build instead of running against stale offsets.
- Experimental handler-level resumability: `handler(name, state, view)` / `handler_on` render a `<lumivy-handler>` region with explicit `Transfer` state; `handlers().add_lazy(name, factory).start()` loads the handler's `#[lazy]` chunk on interaction and replaces the region without reconstructing an island component. See `docs/handlers.md`.
- Release workflow: `lumivy release [--dry-run]` checks workspace and member version sync and publishes crates in dependency order; a manually approved GitHub workflow runs tests, a dry run or publishing, and tags the release. Community files (Code of Conduct, Security Policy, issue and PR templates) and rebased 0.4-1.0 roadmap dates are included. See `docs/ROADMAP.md`.
- Scoped, cancellable resources: `ResourceSetter::on_cancel` registers a per-fetch cleanup callback that runs when a newer fetch, `refetch`, `set`, `dispose` or scope disposal supersedes the request (and immediately if the setter is already stale). `resolve`/`reject` disarm it. Dropping a browser `fetch_text` future or aborting its `TaskHandle` now aborts the HTTP request with `AbortController`.
- Headless virtualized lists: `virtual_range(item_count, row_height, viewport_height, scroll_offset, overscan)` returns the visible `VirtualRange` with `before_px`/`after_px` spacer sizes, and `virtual_list(items, scroll_offset, row_height, viewport_height, overscan, row)` renders only the visible rows through a reactive effect and keyed rows that preserve row-local state and focus while scrolling. Top and bottom `data-lumivy-virtual-spacer` divs always reserve off-screen height (`height:0px` when empty). Styling stays in the app; see `docs/reactivity.md`.

- CI runs Miri for `lumivy-core` in its own nightly job and runs
  informational `cargo-semver-checks` for the public `lumivy` API against
  the `v0.3.0` tag. The task scheduler now stores its callback in an
  `AtomicPtr` instead of casting a function pointer through `usize`,
  fixing pointer-provenance undefined behavior reported by Miri.

- `lumivy build --split` also moves address-taken functions (trait
  objects, closures in vtables) and data (strings, statics) used only by
  one chunk. Shared or main-used code and data stay in the main module;
  original table slots and memory addresses stay valid, with chunks
  initializing their table entries and data ranges on load. See
  `docs/code-splitting.md`.

- Lazy routes: `Routes::lazy_route(path, chunk, page, fallback)` renders a
  page future through `lazy_view(future, fallback)`, showing the fallback
  only while pending. `link` and `nav_link` mark lazy destinations with
  `data-lumivy-preload="<chunk>"`; split builds preload the chunk on hover,
  focus or when the link enters the viewport (`preload_chunk` also starts
  it manually), and a failed speculative load is retried on the next
  trigger. `Router::lazy_chunk(path)` returns the chunk name for a path.
  The fullstack example has a lazy `/report` route with split-bundle
  measurement and browser tests for preload, navigation and direct SSR
  hydration.

- `lumivy build --split` moves `#[lazy]` bodies and the code only they use
  into `chunks/<name>.wasm` and writes `chunks.json`. A dependency-free
  splitter in the CLI works on cargo's output (linked with
  `--emit-relocs`) before `wasm-bindgen`; the browser loader in
  `lumivy-web` (feature `split`, set by the CLI) fetches each chunk once on
  first use. New example `examples/lazy-report` with a browser smoke test.

- `#[lumivy::lazy]` turns `fn f(args) -> T` into `async fn f(args) -> T`
  whose body can load from a WebAssembly chunk on first call. Without a
  split build the body runs directly and the future is ready on its first
  poll. `#[lazy(name)]` groups functions into one chunk. See
  `docs/code-splitting.md`.
- Resumable islands: `resumable_signal(initial)` saves an island signal's
  value at server render time into `data-state` and restores it when the
  island hydrates, instead of using the browser's initial fallback. Works
  for nested islands (sharing the outer state sequence) and lazy islands
  whose state is restored across async factory polls; the component body
  can live in its own split chunk through `#[lumivy::lazy]`. Malformed
  state warns and falls back to initial values. See `docs/islands.md`.
- Islands: `island(name, props, component)` and `island_with(..., HydrateOn)`
  render a component inside a `<lumivy-island>` marker with its props as
  `Transfer` JSON. In the browser `lumivy::islands().add(name, component).start()`
  hydrates each island on its own root scope; the static page around it
  never runs as WebAssembly and only registered components are linked.
  Strategies: `Load`, `Idle`, `Visible` and `Interaction` (the triggering
  event reaches the new handlers). `rescan_islands()` picks up markers
  added later. See `docs/islands.md`; the fullstack example has an
  `/islands` page with a browser smoke test.
- Lazy islands: `Islands::add_lazy(name, factory)` takes an async factory
  (`Fn(Props) -> impl Future<Output = View>`, for example a
  `#[lumivy::lazy]` component). Events inside the island while it loads
  (`click`, `input`, `change`, `keydown`, `keyup`, `submit`, `dblclick`)
  are held and replayed in order after hydration.
- `lumivy build` reports the size of every `.wasm`, `.js` and `.css` file in
  the bundle, raw and gzip, plus the initial load (everything except
  `chunks/`). Gzip sizes come from a built-in encoder equal to zlib level 9,
  so the numbers match on every platform. `--json` adds them as `sizes`.
- Size budgets in `[package.metadata.lumivy.budget]` (`wasm`, `wasm-gzip`,
  `initial-gzip`, `chunk-gzip`; bytes or strings such as `"18 kB"`).
  `lumivy build --release` fails when one is exceeded. CI checks budgets for
  the demo, the Todo app and the fullstack app and writes the sizes to the
  job summary.
- `lumivy build --breakdown` lists code bytes per crate and the largest
  functions of the `wasm32` build, with demangled names.
- `lumivy dev` settings in `[package.metadata.lumivy.dev]` (`port`, `host`,
  `open`, `proxy`, `headers`) with matching flags `--host`, `--open`,
  `--proxy PREFIX=URL` and `--header 'Name: value'`. The proxy forwards
  requests under a path prefix to an `http://` server, WebSocket upgrades
  included.
- `lumivy dev` fullstack mode (`server` setting or `--server <bin>`): builds
  and runs the app's native SSR server, forwards pages to it with the
  live-reload snippet added, and restarts it after Rust changes.
  `examples/fullstack-app` is set up for it.
- `lumivy dev` shows build errors in a browser overlay and clears it on the
  next good build, also when the first build fails. A save during a build
  stops it and starts over; saves within about 50 ms are one change.
  Stylesheet-only changes skip cargo. Each build logs its time, split into
  cargo and wasm-bindgen.
- `Router::current()` returns `CurrentPath`, a read-only `Copy` handle to
  the current path (`get`, `get_untracked`, `with`, `with_untracked`).
- `MemoryHistory::back` restores the entry before the last `push`;
  `MemoryHistory::can_go_back` reports whether one exists.
- `SsrData` stores any `Transfer` value: `insert_value`, `get_value` and
  `take_value`. `from_json` accepts any JSON value per key, so SSR data,
  streamed suspense and server functions share one codec.
- `create_hydrated_transfer_resource(key, source, fetcher)`: a hydrated
  resource that decodes its SSR value with `Transfer`, no `decode` function
  needed.
- Update contracts, the first part of Lumivy Lens: `testing::mount` renders
  a view into a native DOM with the browser's reconciler and counts every
  DOM operation as `testing::DomOps`. `assert_updates!(ui, action, ...)`
  checks the operations one interaction causes; every counter not named
  must stay 0. `TestMount` dispatches `click`, `input`, `change`,
  `set_checked`, `keydown`, `submit` and custom events to the mounted
  elements. Native only: `wasm32` builds are byte-identical.
- Lumivy Lens traces behind the new `lens` feature (off by default):
  `signal`, `effect`, `Effect::new`/`new_in`, `computed` and
  `Computed::new`/`new_in` remember their source location, and
  `lens::trace` records which signals changed and which effects and
  computeds ran, with `Trace::to_json` for tools and agents.
  `TestMount::trace` combines DOM operations and the trace, and a broken
  update contract prints the trace. Without the feature nothing changes;
  CI checks that default builds do not enable it.
- With `lens`, elements remember where they were built: `view!` records
  the line of each tag, `el` the line of its call (`Element::origin`).
  Renderer effects for an element are reported as `RunKind::Binding` with
  that line instead of a renderer source location. `lumivy-view`,
  `lumivy-web` and `lumivy-macros` get a `lens` feature;
  `lumivy/lens` enables all of them.
- Lens overlay: browser builds with `lens` highlight every element whose
  DOM changes and count the DOM updates since the last user input
  (Alt+Shift+L toggles). It observes the page with a `MutationObserver`
  and draws into its own layer. Browser smoke test included.
- Debug builds key every `view!` template by its call site (`file!()`,
  `line!()`, `column!()`) and its index in the invocation. In a page from
  `lumivy dev`, the renderer looks those keys up in `window.$lumivyTpl` and
  uses the HTML and walk found there instead of the compiled ones; the
  holes stay as compiled. Groundwork for template hot reload; release
  builds are byte-identical.
- Template hot reload in `lumivy dev`: when a save changes only `view!`
  markup (text, attributes, static elements) and no code, `dev` compiles
  the changed templates itself, serves them with the page and reloads
  without running cargo. Any other change, including expressions inside
  `view!`, new or removed dynamic parts, and fullstack mode, builds as
  before. The log says `templates updated in N ms (no cargo build)`;
  `hot_signal` values survive the reload. The browser smoke test covers
  both paths.

### Changed

- New internal crate `lumivy-template` holds the `view!` front end (parser,
  template compiler, code generator) and a lexer for Rust source, so
  `lumivy dev` can run it on source files. `lumivy-macros` is now a thin
  wrapper that depends on it; at the next release it is published before
  `lumivy-macros`. All 313 `view!` invocations in the repository expand
  through the lexer without the compiler (test `repo_views`).

- `view!` front end (parser, template compiler, code generator) runs on its
  own token model instead of `proc_macro`; the macro converts at its
  boundary and keeps every span. Groundwork for template hot reload in
  `lumivy dev`. Generated code is unchanged: release bundles of todo-app and
  fullstack-app are byte-identical.

- **Breaking:** all public enums are `#[non_exhaustive]`: `View`,
  `AttrValue`, `TextPart`, `TemplateHole`, `Key` (lists), `ResourceState`,
  `Locale`, `GuardDecision`, `NavOutcome` and the a11y enums `Key`,
  `Orientation`, `Activation`, `ComboboxAction`, `MenuAction`,
  `DialogAction`. A `match` on them outside Lumivy needs a `_` arm. New
  variants are no longer breaking changes.
- `error_boundary` is now the single error boundary. `render` may return a
  `View` or a `Result<View, E: Display>` (new trait `ErrorBoundaryOutput`);
  an `Err` reaches the fallback on every target, and panics are still caught
  on native/SSR. The boundary is reactive and re-runs when signals read in
  `render` change. Breaking for this provisional API: `render` and
  `fallback` are now `Fn + 'static` instead of `FnOnce`.
- `SsrData::get`, `take` and the `decode` function of
  `create_hydrated_resource` return the raw JSON text for entries that are
  not JSON strings. String entries and the payload format are unchanged.

- The roadmap lists the milestones to 1.0 (0.4 to 0.6, release candidate,
  1.0) and plans islands as the stable part of 1.1, with resumability as an
  experimental feature.

### Deprecated

- The public field `Router::current`. Read with `Router::current()`, write
  with `navigate`; it is removed before 1.0.
- `error_boundary_reactive`: use `error_boundary` with a closure that
  returns `Result<View, String>`.

## [0.3.0] - 2026-12-15

### Added

- Hydratable streaming: `suspense_stream(key, future, fallback, view)` sends
  its data as JSON with the chunk (`data-lumivy-value`). The browser
  hydrates a swapped region in place, hydrates a late chunk when it arrives,
  and runs the future itself when nothing was streamed.
- Server functions: `server_fn!`, `ServerFns`, `ServerFnError` and the
  `/_lumivy/fn/` route prefix (`lumivy::server`).
- `Transfer` (`lumivy::transfer`): a dependency-free JSON codec for std
  types, with `transfer!` for structs and unit enums.
- Async runtime: `spawn_local`, `TaskHandle`, `lumivy::task` with
  `run_until_stalled` and native `block_on`; `fetch_text` in the browser.
- Nested routes with layouts: `Routes`, `Outlet`, `routes_view`.
- Headless form validation: `lumivy::form` (`Form`, `Field`, `rules`).
- `hot_signal`: state that survives `lumivy dev` rebuilds.
- Guides for server functions, forms, API stability and migration; the
  fullstack example gained a guestbook that uses all of the above.

### Changed

- `suspense_future` boundaries run their future in the browser after mount
  or hydration instead of keeping the fallback.
- Stream protocol: `$lumivySwap` takes a string label (`$lumivySwap("1")`)
  and keeps the boundary markers for hydration.
- `lumivy dev` swaps stylesheets on CSS-only changes instead of reloading.

## [0.2.1] - 2026-12-15

### Added

- Nested async streaming: a `suspense_future` inside a resolved chunk streams
  its own chunk instead of keeping its fallback.
- `render_to_async_writer_with` and `StreamOptions`. With
  `StreamOptions::with_client_swap()` the stream carries the inline
  `$lumivySwap` helper (`STREAM_SWAP_JS`), so resolved chunks replace their
  fallbacks without other client code.
- `lumivy-a11y`: `MenuState::handle_char` for menu typeahead, the reusable
  `Typeahead` search and `ComboboxState` for the ARIA combobox pattern.

### Fixed

- Release builds in directories with spaces: the CLI passes
  `--remap-path-prefix` through `CARGO_ENCODED_RUSTFLAGS`.
- The site lists and exports the streaming and accessibility guides.

## [0.2.0] - 2026-12-15

### Added

- `lumivy-a11y`: optional, dependency-free headless accessibility primitives
  (`DialogFocus`, `TabsState`, `MenuState`) with the optional `lumivy` feature
  `a11y`.
- Async SSR streaming: `suspense_future` and `render_to_async_writer` stream
  fallback shells and resolved `<template data-lumivy-chunk>` chunks over the
  new dependency-free `AsyncWrite` trait.
- Compile-time static HTML templates (`TemplateView`) and walk bytecode for
  `wasm32` views, plus thin-vec storage and arena bridge support.
- Reactive `Option<T>` attributes (`Signal<Option<T>>`, `Computed<Option<T>>`,
  closures, `ElementBuilder::attr_opt`) and `aria-*` booleans serialized as
  `"true"`/`"false"`.
- `view!` deprecation warning for snapshot `.get()` inside view expressions.

### Changed

- `lumivy new` scaffolds depend on `lumivy` with `default-features = false`
  and `features = ["wasm-alloc"]`, keeping `web-sys`/`js-sys` out of starter
  bundles.
- Unified the dev server on the built-in Rust `lumivy dev`; the standalone
  Python dev-server wrapper was removed.
- Updated bundle, SSR and browser benchmark numbers across docs and website.

### Removed

- `scripts/dev_server.py`, `scripts/dev.ps1` and `scripts/dev.sh`; use
  `lumivy dev --example <name> --port <port>` instead.

## [0.1.0] - 2026-12-14

First release on crates.io. The repository moved to
<https://github.com/Nino4you/lumivy> and the website to
<https://nino4you.github.io/lumivy/>. New apps from `lumivy new` depend
on the published `lumivy` crate.

### Framework rename and agent support

- The workspace and example manifests now declare Rust 1.81, matching
  the minimum required by the locked browser dependencies.
- Added `render_app`, `mount_app` and `hydrate_app` to run the same view
  builder in a scope on both targets. A discarded `Mount` now warns at
  compile time. Use `Mount::forget` for a page-lifetime root.
- Renamed Lumen to Lumivy across the package family, CLI, website and
  examples. See the [migration notes](docs/agents.md#migrating-from-lumen)
  for imports, CLI flags, browser markers and build artifacts.
- Added offline `guide` recipes, `doctor`, `check`, and single-result JSON
  output with source locations for compiler diagnostics. The CLI handles
  Unicode build paths and uses the library target for browser bundles.
- New apps use a shared SSR and WASM view, include an `AGENTS.md` and
  exercise a real click with `lumivy::testing`. Local scaffolding resolves
  the facade from the caller's working directory. `lumivy templates` lists
  five runnable starters selectable with `new --template`.
- Added event-name suggestions, handler examples, native interaction
  tests and Chromium checks for the starter, Todo and fullstack hydration.
- Added a searchable agent guide and Markdown exports for the website.

### Added

- `lumivy-core`: arena-backed `Copy` `Signal<T>` & `Computed<T>`, hierarchical
  `Scope` ownership (`provide_context` / `use_context`, `with_ssr_scope`),
  stale-guarded `create_resource` / `create_resource_with_initial` /
  `create_hydrated_resource`, and zero-dep XSS-safe JSON `SsrData` transfer.
- `lumivy-macros` & `lumivy-view`: zero-dependency `view!` proc-macro (including
  `class:name={cond}`, `style:prop={val}`, `ref={node_ref}`, `on:mount={..}`,
  PascalCase `<Component>` syntax, zero-alloc `View::StaticText`/`AttrValue::StaticStr`),
  `show` / `show_or`, `for_each` / `keyed_list`, `dyn_view`, `suspense` /
  `suspense_resource`, `error_boundary` / `try_view`, and `portal`.
- `lumivy-web`: `Scope`-owned `Mount`, LIS-based minimal-move keyed DOM
  reconciliation, `Portal`, `NodeRef` / post-attach `on_mount`, dynamic
  `class:`/`style:` DOM effects, cursor-based `hydrate()` over existing SSR HTML,
  and `read_ssr_data()`.
- `lumivy-router`: zero-allocation route miss matching, navigation guards
  (`add_guard`, `add_route_guard`, `try_navigate` with redirect loop
  detection), and SPA UI helpers (`link`, `nav_link`, `router_view`,
  `attach_popstate`).
- `lumivy-cli`: zero-dependency Rust CLI (`lumivy new`, `lumivy dev` with SSE
  live-reload `/__lumivy_events`, `lumivy build` with `--release` / `--no-opt`
  and `wasm-opt -Oz` byte-savings reporting).
- `[profile.wasm-release]` in root `Cargo.toml` (`opt-level = "z"`, `lto = true`,
  `strip = "debuginfo"`). The CLI strips names after binding in release mode.
- `examples/fullstack-app`: fullstack SSR HTTP server + WASM cursor `hydrate()`
  showcase combining `Scope` context, `SsrData` transfer, auth route guard,
  `create_hydrated_resource` + `suspense`, `for_each`, `Portal` modal, `NodeRef`,
  and DE/EN `lumivy-i18n`.
- `examples/dom-bench`: `js-framework-benchmark` style browser DOM benchmark
  harness verifying live Chromium execution with zero console errors.
- `scripts/dev_server.py`, `scripts/dev.ps1`, `scripts/dev.sh`: WASM dev
  server with auto-rebuild, live reload, and optional `wasm-opt -Oz`.
- `lumivy-i18n` added to the root workspace and re-exported as `lumivy::i18n`,
  plus workspace publish metadata and per-crate `README.md` files.

- `lumivy-view`: new attribute value kinds — `AttrValue::Dynamic` (closures,
  `Signal<T: Display>`, `Computed<T: Display>`), `AttrValue::DynamicBool`
  (closures returning `bool`), `AttrValue::StaticBool` (static `bool`, presence
  semantics), and `Option<A>` for any accepted `A`. `view!` attributes accept
  `Signal<T: Display>` and `Computed<T: Display>` directly; `ElementBuilder::attr`
  accepts `&str`/`String`/`&String`, numbers/`char`, `bool`, `Option<A>`,
  `Signal<String>`/`Signal<bool>`, `Computed<String>`/`Computed<bool>`,
  numeric/`&'static str` signal shapes, and closures whose output implements
  `AttrOutput` — numeric or other `Display` `Signal<T>`/`Computed<T>` beyond
  those shapes are accepted only via `view!` or a closure. Additive `From` impls
  cover `bool`, numbers, `char`, `&String`, `Option<A>`, closures, and the
  numeric/`&'static str` signal shapes; `AttrOutput` (re-exported as
  `lumivy::AttrOutput`) opts a user `Display` type into builder closures.
- `view!` forms binding: `bind:value={sig}` on `<input>`/`<textarea>` and
  `bind:checked={sig}` on `<input>` (a literal `type`, if present, must be
  `"checkbox"`; raw-string types such as `type=r#"checkbox"#` count), plus
  builder methods `ElementBuilder::bind_value` / `bind_checked`.
- `view!` / `ElementBuilder::attr` accept `&String` values (`title={&name}`,
  `.attr("title", &name)`) and bare numeric attribute literals (`tabindex=0`,
  `data-x=1.5`, `maxlength=-1`, also after `style:`) as static text.
- `lumivy::html`: 86 new tag helpers (110 total), covering the standard HTML
  elements; `script`/`style` stay excluded (raw-text elements, SSR escapes text).
- `docs/syntax.md`: task-oriented syntax guide (children, attributes, events,
  forms, lists, conditionals, components, `class:`/`style:`, builder, pitfalls,
  recipes) whose samples compile alongside the agent recipes and tutorials
  in `cargo test -p lumivy-demo --doc`.
- Generic DOM events: `view!` accepts `on:<event>` for any DOM event
  (`on:dragstart`, `on:drop`, `on:contextmenu`, `on:keyup`, `on:pointerdown`,
  `on:wheel`, `on:paste`, ...) and custom events with `-` in the name, with a
  `Fn(&Event)` handler; other unknown names stay compile errors. Builder:
  `ElementBuilder::on(name, f)`. New `lumivy::Event` (keys, modifiers, pointer
  position, drag data, `prevent_default`, `stop_propagation`, `raw()`),
  `lumivy::EventSource` for test doubles, and `lumivy::current_event()` for the
  fixed-shape handlers. `Element` gains the field `events`.
- `bind:value` works on `<select>`.
- `lumivy build` / `lumivy dev` copy static assets to the output folder: asset
  files next to `index.html` (`style.css`, images, fonts, ...) and the whole
  `public/` folder. Changes to them trigger a live reload.
- `website/`: the Lumivy website, built with Lumivy. Pages are prerendered to
  static HTML (start page in English and German, docs from `docs/`,
  playground, performance, changelog, 404); the interactive parts hydrate as
  islands: search palette (Ctrl/Cmd+K), live cart demo with a DOM-write
  counter, code tour, drag-and-drop list, form, SVG chart and the keyed-list
  benchmark. `cargo run --release -- dev` in `website/` builds and serves it.

### Removed

- Removed `lumen-material` and all built-in Material 3 theme/design coupling;
  Lumivy is now 100% design-agnostic (bring your own CSS, Tailwind, or components).


- Initial workspace scaffold (workspace version `0.1.0`, edition 2021,
  rust-version 1.74, MIT license) with six crates under `crates/` plus the
  `examples/demo` counter demo; no release has been tagged yet.
- `lumivy-core` — fine-grained reactivity without a virtual DOM:
  `signal()`/`Signal` (`get`, `get_untracked`, `set`, `update`), `Effect`
  (`new`, `dispose`; dropping an effect stops it), `Computed`, and `batch()`
  to coalesce bursts of notifications into one run per effect. Update cost
  is O(affected), not O(page).
- `lumivy-view` — the `View` tree (`Element`, `Text`, `Dynamic`, `Fragment`,
  `Empty`) shared by SSR and WASM rendering, with the `el(tag)` builder
  (`attr`, `class`, `bound_attr`, `onclick`, `child`, `children`,
  `child_opt`, `build`), plus `text()`, `fragment()`, `when()`, the `each()`
  snapshot list helper, and `interpolate()`/`TextPart` for mixing static and
  signal-bound text parts. `render_to_string()` renders the tree to HTML
  with escaping and void-element handling.
- `lumivy-web` — WASM DOM renderer: `mount()` builds the DOM once, then one
  effect per signal-bound text node or attribute updates only that
  node/attribute (click handlers wired via `wasm-bindgen` closures). On
  native targets `mount()` falls back to `render_to_string()` so the same
  code path is testable without a browser.
- `lumivy-router` — path-pattern routing: `Route` with `:param` segments and
  a trailing `*` wildcard capturing `*rest`, query parsing via
  `parse_query()`, a first-match `Router` with a reactive `current` path
  signal (`resolve`, `navigate`, `path`), `MemoryHistory`, and typed
  parameter accessors (`TypedParams`, `get_str`, `get_i64`, `get_bool`).
  On `wasm32` the `browser` module adds pushState navigation and popstate
  handling (`navigate_browser`, `on_popstate`).
- `lumen-material` — Material 3 tokens and components generated from the
  Mitschrift seed `#4F5BD5` (`BRAND_SEED`, `SchemeTonalSpot`): static
  light/dark `Palette` tables covering all 33 colour roles, emitted as
  `--md-*` CSS variables via `Palette::to_css_vars()`, layered surfaces
  (screen/item/raised) via `surfaces()`, and the `SUCCESS_SEED` (`#2E7D4F`),
  `MARKER_SEED` (`#E8A317`) and `SUBJECT_COLORS` constants. Components
  `button()`/`ButtonVariant` (filled, tonal, outlined, text), `card()`,
  `chip()`, `app_bar()`, `text_field()`, `headline()`, `body()`,
  `checkbox()`, `switches()`, `list()`/`list_item()`, styled by
  `MATERIAL_CSS` using only `var(--md-*)` tokens.
- `lumivy` — facade crate re-exporting the public API (`signal`, `Signal`,
  `Effect`, `Computed`, `batch`, `el`, `text`, `fragment`, `when`, `each`,
  `render_to_string`, `AttrValue`, `ElementBuilder`, `View`, `mount`) plus
  the `material` and `router` crate namespaces.
- `examples/demo` (`lumivy-demo`) — counter demo with a signal-bound label
  and M3 components (`app_bar`, `headline`, `card`, filled `button`):
  `cargo run -p lumivy-demo` prints the complete HTML page via SSR, and the
  `wasm32` library entry mounts the same view into `#app`.
- WASM build support: `cargo build -p lumivy-demo --lib --target
  wasm32-unknown-unknown --release` (after `rustup target add
  wasm32-unknown-unknown`), with `cdylib`/`rlib` crate types for
  `lumivy-web` and `lumivy-demo` and `web-sys`/`wasm-bindgen` dependencies
  gated behind `cfg(target_arch = "wasm32")`.
- Forms wiring (`lumivy-view`, `lumivy-web`, `lumen-material`):
  `ElementBuilder::oninput(...)`/`onsubmit(...)` store `on_input`/
  `on_submit` handlers on the `Element` (SSR output is unaffected).
  The WASM renderer wires `input` events (reading the target
  `HtmlInputElement`/`HtmlTextAreaElement` value) and `submit` events
  (calling `prevent_default()` first). `text_field(label, value, on_input)`
  forwards its handler via `.oninput(on_input)`; new
  `bound_text_field(label, value: Signal<String>)` is the two-way
  variant — the signal drives `value` and typing writes back into the
  signal — and new `submit_button(label, variant, on_click)` renders
  `type="submit"` (vs. `button()`'s `type="button"`). Both
  `bound_text_field` and `submit_button` are re-exported from
  `lumen-material`.
- Percent-decoding (`lumivy-router`): new public `percent_decode()`
  decodes one component exactly once — `%XX` with case-insensitive hex
  becomes that byte, `+` stays literal, a malformed `%` passes through
  literally with scanning resuming right after it, and a component
  whose decoded bytes are not valid UTF-8 is returned unchanged
  (internal `Cow` fast path allocates only at the first valid escape).
  `Route::match_path()` applies it per segment after raw splitting to
  `:param` values, to each `*rest` segment before joining, and to both
  sides of static-segment comparison; `parse_query()` percent-decodes
  keys and values after splitting on the raw `&`/`=` separators.
- `lumen-material` snackbar: `snackbar(message, action_label, on_action)`
  renders a `role="status"` `md-snackbar` view with an optional
  `md-snackbar-action` button wired to `on_action`;
  `snackbar_host()` renders the always-mounted empty
  `aria-live="polite"` placeholder for a future queue-driven host.
  Pure queue logic now exists in `snackbar_queue` (below); the
  timer/signal host integration is follow-up work.
- `lumen-material` dialog: `dialog(title, title_id, content, actions)`
  renders a native `<dialog class="md-dialog">` with
  `aria-labelledby="{title_id}"`, an `<h2 id="{title_id}">` headline,
  the caller-supplied content, and an `md-dialog-actions` row.
  `dialog()` itself emits markup only (no `open` binding), but the
  WASM renderer (`lumivy-web`) now syncs a caller-supplied
  `AttrValue::BoundBool` `open` attribute on a `<dialog>`: an effect
  calls `show_modal()` when the signal is true and the dialog is not
  open, and `close()` when it is false and the dialog is open,
  without ever setting/removing the `open` attribute (that would
  show a non-modal dialog). Pending: scrim dismissal and focus
  trap/entry/return are not yet implemented.
- `lumen-material` layout: `page(content)` renders the single
  `<main id="md-main" class="md-page">` (with `tabindex="-1"`),
  `sidebar(label, items)` renders an `<aside>`/`<nav aria-label>`/
  `<ul class="md-sidebar-list">` navigation pane, and
  `sidebar_item(label, href, active)` renders a list item whose link
  gets `md-sidebar-item-active` and `aria-current="page"` only when
  active; all of these are re-exported from `lumen-material`. The
  `layout(LayoutParts)` shell composes them into exactly one
  `<main>`: a `md-skip-link` anchor to `#md-main` (label from
  `skip_label`), the optional `header` slot, then a
  `md-layout-body` row holding the optional `sidebar` slot plus
  `page(content)`; `layout` and `LayoutParts` are re-exported at
  the crate root, and `md-skip-link`/`md-layout-body` are in
  `MATERIAL_CSS`.
- CI workflow: `.github/workflows/ci.yml` (`ci` job on
  `ubuntu-latest`, triggered by `push`/`pull_request` with
  `contents: read` permissions and cancel-in-progress concurrency)
  installs stable Rust with `rustfmt`, `clippy`, and the
  `wasm32-unknown-unknown` target, then runs `cargo fmt --check`,
  `cargo clippy --workspace --all-targets`, `cargo test --workspace`,
  and a release WASM build of `lumivy-demo`, uploading
  `lumivy_demo.wasm` as the `lumivy_demo-wasm` artifact.
- Serve script: `scripts/serve-demo.sh` builds `lumivy-demo` for
  `wasm32-unknown-unknown` in release mode, requires the
  `wasm-bindgen` CLI (exiting with an install hint if missing),
  generates the web bundle into `dist/` together with
  `examples/demo/index.html`, and serves it via
  `python3 -m http.server` on `${PORT:-8080}`.
- Guarded signal writes and borrowed reads (`lumivy-core`):
  `Signal::set` (for `T: Clone + PartialEq`) assigns and notifies
  only when the new value differs — an equal write is a no-op,
  compared by borrow without cloning (`NaN != NaN`, so NaN writes
  always notify) — while `set_always` notifies unconditionally and
  is, besides `update`, the only named write for types without
  `PartialEq`. `Signal::with`/`with_untracked` read `&T` without
  cloning (tracked / untracked; the closure runs under the borrow,
  so the same signal must not be written inside it). `Computed`
  gains `get_untracked`, `with`, `with_untracked`, and `as_signal`
  (a clone of the inner signal, for binding a `Computed` wherever
  a `Signal` is expected) alongside `get`.
- Route specificity priority (`lumivy-router`): `Router::with_path`
  stable-sorts the route table most-specific first before matching.
  Segment ranks are compared lexicographically left to right
  (static > `:param` > `*` wildcard); an exhausted pattern beats a
  wildcard continuation (`/` over `/*`, `/files` over `/files/*`)
  but not a static/param continuation, and equal specificity keeps
  registration order. `resolve()` returns the first match in that
  order, so `/users/new` beats `/users/:id` regardless of the order
  patterns were registered in.
- Boolean bound attributes and streaming SSR (`lumivy-view`,
  `lumivy-web`): `AttrValue::BoundBool(Signal<bool>)` (with
  `From<Signal<bool>>` and `ElementBuilder::bound_bool_attr`) is
  presence-based — SSR renders the bare ` name` when true and omits
  the attribute when false, never `"true"`/`"false"`, and the DOM
  renderer mirrors it with `set_attribute(name, "")` /
  `remove_attribute(name)` per binding. New `render_to_writer(view,
  w)` streams the tree to any `std::io::Write` in document order
  with the same escaping and current-value reads as
  `render_to_string` (byte-identical output, flushed once on
  success, first write error aborts the walk), and
  `render_to_string` now presizes its buffer via
  `estimate_capacity` (exact for static parts, current lengths for
  dynamic values, saturating arithmetic) with
  `String::with_capacity`.
- `lumen-material` snackbar queue (`snackbar_queue` module, wired
  as `pub mod snackbar_queue`): pure FIFO queue logic with no
  signals, timers, or `View` — `SnackbarQueue` with one visible
  `Entry` (`id`, `message`, `action_label`, `duration`),
  `show()`/`current()`/`pending_len()`/`dismiss_current()`/
  `next_after_current()`, and `dismiss_if_current(id)` as a
  generation guard so stale timer firings are no-ops.
  `SnackbarDuration` is `Short` (default, 4 s) / `Long` (10 s) /
  `Indefinite` (no auto-dismiss) via `span()`; ids are monotonic
  and never reused, and overflow beyond `MAX_QUEUED_PENDING` (5
  waiting entries) drops the oldest queued entry, never the
  visible one. Wrapping it behind signal bindings and an injected
  timer for `snackbar_host()` is follow-up work.
- `lumen-material` `text_field_with_error()` and `chip_button()`:
  `text_field_with_error(label, value, on_input, error)` behaves
  like `text_field()` (which now delegates with `None`) and, for
  `Some(error)`, adds `aria-invalid="true"` and `aria-describedby`
  to the input plus a `md-field-error` span (`role="alert"`)
  rendered after it, whose id is the label slug (every
  non-alphanumeric character becomes `-`) suffixed with `-error`.
  `chip_button(label, selected, on_click)` is the interactive
  counterpart to the static `chip()`: a native
  `<button type="button">` with `aria-pressed` for the selected
  state. Both are re-exported from `lumen-material`.
- Signal bench example: `crates/lumivy-core/examples/bench_signals.rs`
  (std-only; `cargo run -p lumivy-core --example bench_signals
  --release`) reports the median ns/set over 5 timed runs for three
  scenarios — a single `Signal` feeding an `Effect`, 100 sets per
  `batch()` coalescing, and a diamond (`A` -> `B` = 2A and `C` =
  100A computeds -> effect) — asserting its run-count invariants.
- `lumivy-i18n` crate: new workspace member (depending only on
  `lumivy-core`, re-exported as `lumivy::i18n` by the facade) with a
  `Locale` signal as the single source of truth. `Locale` is
  `En` (default) / `De` with `ALL`, BCP 47 primary-subtag `parse()`
  (case-insensitive, `-`/`_` separators, unknown input is `None`),
  `as_str()`/`Display`, and `FromStr` (`ParseLocaleError`). `I18n`
  owns the locale signal, a fallback locale, and a
  `(Locale, key) -> template` dictionary (`new`/`with_entries`/
  `empty`/`insert`/`set_locale`/`current_locale`); `t()` is an
  untracked lookup, `t_tracked()` subscribes inside an
  effect/computed, and `t_with()`/`t_tracked_with()` add
  `interpolate_tpl()` `{name}` substitution (first matching param
  wins; unknown or unclosed placeholders stay verbatim). Resolution
  falls back active locale -> fallback locale -> the key itself and
  never panics on missing data; dictionary computeds, plurals, and
  locale formatting are not included.
- Pending (not yet counted as added): keyed lists. At edit time
  `View::KeyedList(Signal<Vec<(String, View)>>)` and the
  `each_signal()` constructor exist in `lumivy-view` (including SSR
  rendering and capacity estimation; keys are identity only and
  never rendered), but there is no `KeyedList` handling in
  `lumivy-web` yet, so end-to-end keyed rendering has not landed.

### Changed

- Compatibility: `AttrValue` gained three variants (`Dynamic`, `DynamicBool`,
  `StaticBool`), so downstream exhaustive `match`es on it need new arms.
- `view!` now rejects void elements with children, **unclosed** void elements
  (an empty explicit closing tag such as `<br></br>` is still accepted), and
  duplicate attributes (including a second `class={..}` and a second bare
  `class`) at compile time. Migration: write void elements as `<br />`, move
  content out of them, and merge repeated attributes — class literals still
  merge, and one `class={expr}` may follow them.
- `view!` macro diagnostics now point at the offending token (duplicate
  attribute, void tag name, bad numeric literal, unsupported expression)
  instead of the whole invocation. The attribute-value error text is now
  `expected "string", number, or {expr} after =`, and bare numeric attribute
  literals must be plain decimal: hex/suffixed forms (`0x10`, `1u8`) are
  compile errors (`numeric attribute literals must be plain decimal (e.g.
  \`0\`, \`1.5\`); use "..." or {expr} for other forms`) — write them as
  strings or `{expr}` instead.
- A bool-valued `class={..}` (`class={true}`, `class={sig}` for
  `Signal<bool>`) is now a compile error pointing to `class:name={cond}`.
  Migration: toggle classes with `class:name={cond}` instead.
- SSR renders a `value` attribute on `<textarea>` as text content (preceded by
  one newline) instead of an invisible attribute. Migration: none needed for
  `bind:value`; code that read the old `<textarea value="..">` output must now
  read the text content, and a textarea must not carry both `bind:value` and
  children.
- A bound `checked` attribute now also writes the DOM `checked` property on
  mount, hydration, and every update. Migration: none for signal-driven code;
  third-party script that writes `.checked` directly can now be overwritten
  by the next signal-driven update.

### Fixed

- `lumivy-web` creates `<svg>` and its descendants in the SVG namespace
  (`createElementNS`), also for nodes added later by regions inside an SVG
  and for portals into an SVG target; `<foreignObject>` content is HTML again.
  Inline styles on SVG elements now work too.
- `<select value=..>` / `bind:value` now selects the option: SSR marks the
  first matching `<option>` as `selected`, and the browser renderer re-applies
  the value after the options are built and when a region inside the
  `<select>` adds options.
- Dynamic `class={..}` / `style={..}` attribute updates in `lumivy-web` now
  preserve `class:` toggles and `style:` props (`DynClassState` /
  `DynStyleState`): after writing the whole attribute, currently active toggles
  and non-empty style props are re-applied.
- Diamond dependencies are now glitch-free (`lumivy-core`):
  computeds settle immediately during propagation while leaf effects
  are queued (deduped) and flushed only once after propagation
  settles, so an effect reading two computeds derived from the same
  signal never observes a new/stale mix; `batch()` flushes queued
  computeds first, then the queued effects, coalescing repeated sets
  in one batch into a single recompute/flush.
