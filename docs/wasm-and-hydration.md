# WASM, Hydration, `lumivy-cli` & Size Optimization (`lumivy-web`)

`lumivy-web` mounts or hydrates a `View` once inside an owned `Scope`, binding one `Effect` per reactive node or attribute. Dropping the returned `Mount` disposes the root `Scope` and removes all effects, DOM event listeners, portals, and `NodeRef` handles.

## App entry points

Write `fn app() -> View` once. For SSR, `lumivy::render_app(app)` builds
and renders the view inside a fresh `with_ssr_scope`. Insert that owned
HTML into the root. On WASM use `lumivy::hydrate_app("app", app)` for
pre-rendered HTML or `lumivy::mount_app("app", app)` for an empty root.

The browser helpers look up the HTML id without `#` and run the builder
inside the new scope, so context and effects work from the first line
of `app()`. They return `Result<Mount, String>`. Dropping the handle
disposes listeners and effects. A page root can use
`.expect("mount #app").forget()` to stay live until page unload. For
removable widgets keep the handle and drop it on teardown.

## Mounting vs. Hydrating

- **`mount(view, &container) -> Mount`** (`wasm32`; native takes `container_selector: &str` and exercises `render_to_string`):
  - Builds DOM elements/text nodes, attaches listeners and reactive effects, appends to `container`, and flushes queued `on_mount` callbacks after DOM insertion.
- **`hydrate(view, &container) -> Mount`**:
  - Walks existing SSR child nodes inside `container` using a sibling cursor (`first_child` / `next_sibling`):
    - Matching `Element` tags are reused in place (attaching dynamic bindings, `class:`, `style:`, listeners, `NodeRef`, and `on_mount`).
    - Merged SSR text nodes (e.g. `"prefix: 5"` rendered for `"prefix: " {count}`) are split with `Text::split_text` so the dynamic suffix binds cleanly without recreating nodes.
    - `Show`, `DynamicView`, and `KeyedList` hydrate their initial SSR branch/rows from the cursor, insert a thin text anchor, and attach their reconcilers pre-seeded with the hydrated state. Subsequent keyed list updates use longest-increasing-subsequence (LIS) reconciliation for minimal DOM moves (e.g. `swap(1, 998)` across 1,000 rows performs only 2 `insertBefore` calls).
    - Any mismatched subtree falls back to fresh DOM creation at the cursor.

## SSR Data Transfer (`SsrData` + Hydrated Resources)

Skip duplicate initial client fetches after SSR by serializing preloaded payloads into HTML (`examples/fullstack-app` demonstrates the full flow):

- **Server**: populate `SsrData::new()` with `insert_value(key, &value)` for any `Transfer` type (or `insert(key, text)` for plain strings), provide it inside `with_ssr_scope(|| { provide_ssr_data(ssr.clone()); ... })`, and embed `ssr.to_script_tag()` (`<script id="__lumivy_ssr_data__" type="application/json">...</script>` with `<`/`>`/`&` JSON-escaped against `</script>` breakout).
- **Client**: read with `lumivy::read_ssr_data()`, call `provide_ssr_data(ssr)` in the hydration `Scope`, and create resources via `create_hydrated_transfer_resource(key, source, fetcher)`. It decodes the entry with `Transfer`, the codec that `suspense_stream` and server functions use. `create_hydrated_resource(key, source, decode, fetcher)` remains for custom decoders: `decode` gets the text of a string entry or the raw JSON of any other entry. The first read consumes the entry and skips `fetcher`, while subsequent `source` changes or `.refetch()` fetch normally.

## Async Work in the Browser

- `lumivy::spawn_local(future)` runs a future on the page's microtask queue
  and returns a `TaskHandle` (`abort()`, `is_pending()`). Native code uses
  the same executor from `lumivy::task` (`run_until_stalled`, `block_on`).
- `lumivy::fetch_text(method, url, body, content_type)` is a small `fetch`
  wrapper returning `FetchResponse { status, body }`. Server functions use it. Dropping the future or aborting its `TaskHandle` aborts the browser request with `AbortController`.
- `lumivy::set_interval(ms, f)` calls `f` repeatedly until the surrounding
  view is removed or the surrounding effect runs again. SSR starts no timer.
- `suspense_future` and `suspense_stream` boundaries load in the browser after
  mount, and streamed regions hydrate in place (see
  [streaming](streaming.md#hydrating-streamed-content)).

## DOM Features

- **`NodeRef` + `on:mount`**:
  - Attach via `view! { <input ref={nr} on:mount={...} /> }` or `ElementBuilder`.
  - On `wasm32`: `node_ref_element(&nr) -> Option<web_sys::Element>`, `node_ref_focus(&nr) -> bool`.
  - `on:mount` fires after elements are attached to the container/parent; `Scope::dispose()` clears `NodeRef`.
- **Portals**: `portal("#modal-root", child)` mounts `child` into the matching selector (or `body`), flushes its `on_mount` hooks, and removes portaled nodes when the owning `Scope` disposes. SSR leaves portals out; hydration creates them.
- **Controlled Elements**:
  - `<input>`, `<textarea>`, `<select>` support `value` two-way sync via a bound `value` attribute plus `on:input` / `on:change` handlers, or `bind:value={sig}` (`<input>`/`<textarea>`/`<select>`, `Signal<String>` only), which writes the signal on each input event and syncs the `value` property on updates.
  - `<input type="checkbox">` supports `bind:checked={sig}` (`Signal<bool>` only): the signal drives the `checked` attribute and the `checked` property, and each `change` event reads the target's checked state. A bound `checked` attribute (`checked={sig}`) also syncs the `checked` property on every update, so programmatic changes apply after user interaction and after `form.reset()`.
  - `<dialog>` with `BoundBool` `"open"` syncs via `showModal()` / `close()`.
  - `<a data-lumivy-link>` (from `lumivy::router::link` / `nav_link`) automatically calls `prevent_default()` on click.

## Panics on WASM

`wasm32` builds use `panic = "abort"`, so a panic traps without running
destructors. Lumivy installs a panic hook that resets the scheduler before
the trap: after the caller catches the error, unrelated effects and later
writes keep working. A panic inside a signal borrow (`Signal::update` /
`Signal::with`) or a cleanup can still leave that guard stuck; treat such
panics as fatal and reload the page.

Debug builds chain the previous panic hook. Release builds replace it to
keep Rust's default panic formatter out of small WASM bundles. If the app
reports panics, install its hook after creating the first signal. Use
`std::panic::take_hook()` then call the captured hook from the app's hook
so the scheduler still resets.

## Rust CLI (`lumivy-cli`) & Dev-Server

Requires `wasm32-unknown-unknown` target and `wasm-bindgen-cli`:

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130

# Built-in zero-dependency Rust CLI (new / dev / build):
cargo run -p lumivy-cli -- new my-app
cargo run -p lumivy-cli -- dev --example todo-app --port 8080
cargo run -p lumivy-cli -- build --example demo --release

# Or run the fullstack SSR + Hydration showcase:
cargo run -p lumivy-cli -- build --example fullstack-app --release
cargo run --manifest-path examples/fullstack-app/Cargo.toml -- --port 8090
```

Passing `--release` selects `[profile.wasm-release]` when available and
falls back to Cargo's release profile elsewhere. The CLI removes debug names
and producer metadata at the wasm-bindgen step. With `wasm-opt` on `PATH`
it also runs `wasm-opt -Oz` unless you pass `--no-opt`. See the
[measured bundle sizes](perf-budget.md). Rust flags from `RUSTFLAGS` or
`.cargo/config.toml` apply to debug and release builds alike.

`lumivy build --release --hash` puts a content hash into the names of the
main JS and WASM files, so you can serve them with a long cache lifetime and
a deployment never mixes old and new files. `index.html` gets the new names.
A server that renders its own HTML reads them from `assets.json`:
`{"app.js":"app-1f0c….js","app_bg.wasm":"app_bg-93ab….wasm"}`. Assets you
delete from the project also leave the output folder with the next build.

`lumivy dev` uses Server-Sent Events (`/__lumivy_events` with `/__lumivy_version` polling fallback) for instant browser reload after rebuilds. When only CSS files changed, `dev` skips cargo, copies the assets and the page reloads its stylesheets without a full reload.

Template hot reload: when a save changes only `view!` markup (text, attributes, static elements and their order) and no Rust code, `dev` skips cargo. It compiles the changed templates with `lumivy-template`, adds them to the served page as `window.$lumivyTpl` and reloads; debug builds use them in place of the compiled ones. Expressions, handlers, `class:` toggles and other dynamic parts must stay as they are, and every other file change builds as usual, as does fullstack mode (the server renders and hydrates the old markup). After the next build the templates are compiled in again. Elements that `view!` does not compile to templates (for example `svg`, `table`, `select`, elements with `bind:` or `on:` other than `click`) count as code.

When a build fails, the browser shows the compiler error in an overlay (Esc hides it); the next good build removes it. `dev` keeps serving even if the first build fails. Saving again while a build runs stops that build and starts over, and saves that land within about 50 ms count as one change. Each rebuild prints its time, split into cargo and wasm-bindgen.

Dev server settings live in the app's `Cargo.toml`; flags override them:

```toml
[package.metadata.lumivy.dev]
port = 8080                 # --port
host = "127.0.0.1"          # --host, "0.0.0.0" to test from a phone on the LAN
open = true                 # --open
server = "my-app-server"    # --server, see below
proxy = { "/api" = "http://127.0.0.1:3000" }                  # --proxy /api=http://127.0.0.1:3000
headers = { "Cross-Origin-Opener-Policy" = "same-origin" }   # --header 'Name: value'
```

A proxy forwards every request whose path is the prefix or below it, with
the path unchanged (a target path such as `http://host:3000/v1` is put in
front), `Host` set to the target, and WebSocket upgrades passed through.
Only `http://` targets are supported. The longest matching prefix wins.
Headers apply to everything `dev` serves itself, not to proxied responses.

For SSR apps, `server` (or `--server <bin>`) turns on fullstack mode: `dev`
builds the client bundle and the native server binary, runs the server on a
free port and sends every request that is not a built file to it. The
live-reload snippet is added after `<head>` of its HTML pages, so streaming,
hydration and `server_fn!` run in the same loop as plain apps. A change to
Rust code rebuilds both and restarts the server before the page reloads.
The server gets the port as `PORT` and the bundle folder as `LUMIVY_DIST`
(plus `LUMIVY_DEV=1`); `args` may use `{port}` and `{dist}` instead:

```toml
[package.metadata.lumivy.dev]
server = { bin = "lumivy-fullstack-app", args = ["--port", "{port}", "--dist", "{dist}"] }
```

`examples/fullstack-app` ships this setting: `lumivy dev --example fullstack-app`.
Stop `dev` with Ctrl-C, which also stops the server.

State that should survive the reload after a rebuild goes into
`lumivy::hot_signal("key", init)`. Under `lumivy dev` its value is kept in
`sessionStorage`; a manual reload, production builds and native code start
from `init`. Keys must be unique.

Template overrides (groundwork for template hot reload, debug builds only):
`view!` keys every compiled template by its call site and its position in
the invocation, `"file:line:column:index"` with the values of `file!()`,
`line!()` and `column!()`. When a page from `lumivy dev` defines
`window.$lumivyTpl = { "<key>": [html, [walk bytes], first_tag] }` before
the app starts, the renderer uses that HTML and walk for the key. The
dynamic parts (expressions, handlers, `class:` toggles) stay compiled, so
an override must keep their number, kinds and order and the root count.
`lumivy_template::expand_with_templates` returns the templates of one
`view!` body in key order. Hydration and release builds do not use it.

`lumivy build` and `lumivy dev` copy static assets into the output folder: files next to `index.html` with an asset extension (`style.css`, images, fonts, `.webmanifest`, `.txt`, `.xml`) and regular files in `public/`, preserving subfolders and skipping symbolic links. Link them as usual, e.g. `<link rel="stylesheet" href="style.css">`; changes to them trigger a live reload.

`lumivy dev` is the single dev server entry point; the standalone Python wrapper has been removed.
