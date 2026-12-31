# API Stability and the Road to 1.0

Lumivy is pre-1.0. This page says which parts are settled, which may still
change, and what has to happen before 1.0 freezes the API.

## Versioning rules

- Before 1.0 a minor release (`0.x.0`) may break API marked *provisional*
  below. A patch release (`0.x.y`) never breaks code that compiles.
- *Stable* API changes only with a deprecation first: the old name stays
  for at least one minor release with `#[deprecated]` and a hint.
- Items marked `#[doc(hidden)]` or named `__*` are internals for the macros
  and the facade. They can change in any release. Do not call them.
- All crates share one version and are released together. Depend on
  `lumivy` and let it pick matching crate versions.
- MSRV is Rust 1.81. Raising it is a minor-release change and is listed in
  the changelog.
- Wire formats (stream chunks, island marker `data-island` / `data-props` /
  `data-state` / `data-hydrate` attributes, `data-lumivy-*` attributes,
  server function JSON, `Transfer` encoding) follow the crate version.
  Server and browser must run the same Lumivy version.

## Review per crate

### `lumivy-core` (signals and ownership)

| Status | API |
| --- | --- |
| Stable | `signal`, `Signal`, `Computed`, `Effect`, `batch`, `untrack`, `Scope`, `with_ssr_scope`, `provide_context`, `use_context`, `on_cleanup` |
| Stable | `Resource`, `create_resource`, `create_resource_with_initial` |
| Provisional | `SsrData` (entries are `Transfer` JSON: `insert_value`, `get_value`, `take_value`), `create_hydrated_transfer_resource`. `create_hydrated_resource` stays for custom decoders. |
| Provisional | `task` (`spawn_local`, `TaskHandle`, `run_until_stalled`, `block_on`), `transfer` (`Transfer`, `transfer!`, `JsonReader`) — new in 0.3. |
| Provisional | `resumable_signal` (island state serialization, experimental) — new in 0.4. |

### `lumivy-view` and `lumivy-macros` (views and SSR)

| Status | API |
| --- | --- |
| Stable | `view!` syntax as documented in the [syntax guide](syntax.md), `el`, `ElementBuilder`, `fragment`, `show`, `show_or`, `for_each`, `keyed_list`, `dyn_view`, `portal`, `NodeRef` |
| Stable | `render_to_string`, `render_to_writer`, `render_app` |
| Provisional | `#[component]` and `#[prop(..)]` (named props) — new since 0.4 |
| Deprecated | Two or more positional props on a tag whose function has no `#[component]`. |
| Provisional | `suspense`, `suspense_resource`, `error_boundary`, `ErrorBoundaryOutput`, `try_view`. `error_boundary_reactive` is deprecated and is removed before 1.0. |
| Provisional | `suspense_future`, `suspense_stream`, `render_to_async_writer(_with)`, `StreamOptions`, `AsyncWrite`, `STREAM_SWAP_JS`, `island`, `island_with`, `HydrateOn`, `ISLAND_TAG` |
| Provisional | `head` (`title`, `meta`, `property`, `link`, `link_with`, `to_html`), `render_page_to_async_writer` — new after 0.4 |
| Internal | `View` variants. Match on them only in renderers; `View` is `#[non_exhaustive]`. |

### `lumivy-web` (DOM and hydration)

| Status | API |
| --- | --- |
| Stable | `mount_app`, `hydrate_app`, `Mount` (`forget`, drop to dispose), `node_ref_element`, `node_ref_focus`, `read_ssr_data` |
| Provisional | `mount` / `hydrate` (the facade re-exports lazy variants on `wasm32`), `spawn_local`, `fetch_text`, `FetchResponse`, `set_interval`, `Islands`, `rescan_islands` |
| Internal | `DomBackend`, `__hooks`, `__hot`, the bridge ops |

### `lumivy-router`

| Status | API |
| --- | --- |
| Stable | `Router` (`new`, `with_path`, `navigate`, `navigate_browser`, `try_navigate`, `resolve`, guards), `link`, `nav_link`, `nav_link_prefix`, `router_view`, `Params`, `TypedParams`, `parse_query`, `query_all`, `percent_decode` |
| Provisional | `Routes`, `Outlet`, `routes_view` — new in 0.3 |
| Provisional | `Router::current()` and `CurrentPath` (read-only accessor), `MemoryHistory::back` / `can_go_back` — new in 0.4 |
| Deprecated | The public field `Router::current`; use `Router::current()` to read and `navigate` to write. It is removed before 1.0. |

### `lumivy` (facade)

| Status | API |
| --- | --- |
| Stable | Re-exports of the stable items above, `testing` |
| Provisional | `render_page`, `RenderedPage` — new after 0.4 |
| Provisional | `mutation`, `Mutation`, `optimistic`, `Optimistic`, `Resource::revalidate`, `ServerFns::respond_form`, `Rejected` — new after 0.4 |
| Provisional | `form`, `server` (`ServerFns`, `ServerFnError`, `ServerFnErrorKind`), `server_fn!`, `hot_signal` — new in 0.3 |
| Provisional | `server::context`, `ServerContext`, `Cookie`, `ServerFns::respond` — new after 0.4 |
| Provisional | `testing::mount`, `TestMount`, `DomOps`, `assert_updates!` — new in 0.4 |
| Provisional | `lens` (feature `lens`): `trace`, `Trace`, `TraceEvent`, `Origin`, `RunKind`, `with_binding_origin`, `Element::origin`, `TestMount::trace` — new in 0.4 |
| Provisional | `lens::doctor` (`check`, `Report`, `Finding`, `Code`, `Severity`), `assert_healthy!`, `TemplateView::origin` (feature `lens`) — new after 0.4. The `LUM` codes keep their meaning |

### `lumivy-axum`

`LumivyApp` and `extension` are provisional, new after 0.4. The crate follows
axum: a new major version of axum is a breaking change here.

### `lumivy-i18n`, `lumivy-a11y`, `lumivy-cli`

`I18n`, `Locale` and the a11y state machines (`DialogFocus`, `TabsState`,
`MenuState`, `Typeahead`, `ComboboxState`) are stable. The CLI's JSON
output (`check --json`, `guide --json`) is stable; human-readable output is
not.

## Before 1.0

1. Done for 0.4: `View` and the other public enums are `#[non_exhaustive]`.
2. Done for 0.4: `Router::current()` replaces the field (now deprecated),
   `MemoryHistory::back` restores the previous entry.
3. Done for 0.4: `error_boundary` covers panics and `Result`s and is
   reactive; `error_boundary_reactive` is deprecated and removed before 1.0.
4. Done for 0.4: `SsrData` entries and `create_hydrated_transfer_resource`
   use `Transfer`, so one codec covers SSR data, streaming and server functions.
5. Settle the async API after real use: `suspense_stream` keys,
   `spawn_local`, server function errors.
6. Decide whether the lazy `mount` / `hydrate` variants stay public.
7. Promote the remaining provisional items or drop them, then release 1.0
   with no API changes from the last release candidate.

Changes are recorded in the [changelog](../CHANGELOG.md) and explained in
the [migration guide](migration.md).
