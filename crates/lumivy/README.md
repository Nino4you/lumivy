# lumivy

Facade crate for Lumivy, a performance-first web frontend framework in Rust.
Use `lumivy` as a single dependency for rendering, interaction tests
and access to the underlying crates.

- `lumivy_core` — `signal`, `Signal`, `Computed`, `Effect`, `Scope`, `Resource`, `batch`, `provide_context`, `use_context`
- `lumivy_view` — `view!`, `View`, `el`, `text`, `show`, `for_each`, `keyed_list`, `error_boundary`, `portal`, `NodeRef`, `render_to_string` / `render_to_writer`
- `lumivy_web` — `mount_app` and `hydrate_app` on WASM, `mount`, `hydrate`, `Mount`
- `lumivy_router` as `lumivy::router` and `lumivy_i18n` as `lumivy::i18n`
- `suspense_stream`, `spawn_local`, `fetch_text` and `Transfer` for async data that streams and hydrates
- `lumivy::server` (`server_fn!`), `lumivy::form` (headless validation) and `hot_signal`

Lumivy uses fine-grained signals instead of a virtual DOM: the renderer
binds one effect per text/attribute node, so an update rewrites only the
nodes that read the changed signal. The same view tree renders on the
server (SSR string rendering) and in the browser (WASM).

## Features

- `wasm-alloc` (default): compact allocator for single-threaded wasm32.
- `web-sys` (default): `mount`/`hydrate` on a `web_sys::Element`,
  `node_ref_element` and `Event::raw`. `mount_app` and `hydrate_app` do not
  need it. Without it the bundle links neither `web-sys` nor `js-sys`
  (about 1.5 KB smaller gzip):

```toml
lumivy = { version = "0.1", default-features = false, features = ["wasm-alloc"] }
```

## Testing and agent tools

On native targets, `lumivy::testing` invokes event handlers by id.
Use `render_app(app)` to render a scoped snapshot. Use `with_ssr_scope` for isolated tests and `render_to_string` to verify
updates. The [agent workflow](../../docs/agents.md) covers the project
generator, JSON checks and browser tests.

## Example

```rust
use lumivy::{signal, view};

let count = signal(0i64);

let ui = view! {
    <main>
        <p>{move || format!("Clicked {} times", count.get())}</p>
        <button type="button" on:click={move || count.update(|n| *n += 1)}>
            "Increment"
        </button>
    </main>
};
```

Components are functions returning a `View`, with named props through `#[component]`; see the root
[`README.md`](../../README.md) and [`docs/`](../../docs/) for the full
workspace layout, routing, hydration, and i18n primitives.
