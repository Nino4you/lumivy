# Lumivy

[![CI](https://github.com/Nino4you/lumivy/actions/workflows/ci.yml/badge.svg)](https://github.com/Nino4you/lumivy/actions/workflows/ci.yml)

**A performance-first web frontend framework in Rust.**

Lumivy renders your UI once and then updates *only* what changed: fine-grained
signals instead of a virtual DOM, one effect per text node or attribute,
100% design-agnostic (bring your own CSS, Tailwind, or custom components),
and the same view tree for server rendering and for the browser.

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

Signals and computeds are `Copy` handles — no `.clone()` noise inside closures, and reactive expressions bind directly inside `view!` without manual mirror effects. Components are plain functions returning a view (and the `el(...)` builder API remains available whenever you prefer pure Rust chaining):

```rust
use lumivy::{view, View};

#[allow(non_snake_case)]
fn Card(children: View) -> View {
    view! { <div class="card">{children}</div> }
}

fn page() -> View {
    view! {
        <main>
            <header><h1>"My App"</h1></header>
            <Card>
                <button type="button">"Save"</button>
            </Card>
        </main>
    }
}
```

## Start an app with a coding agent

Run from the framework checkout. These commands use the local source and
need only Cargo and Rust 1.81 or later for the first native test.

```sh
cargo run -q -p lumivy-cli -- guide --json
cargo run -q -p lumivy-cli -- new my-app
cargo run -q -p lumivy-cli -- check --manifest-path my-app/Cargo.toml --json
cargo run -q --manifest-path my-app/Cargo.toml
```

Use `--template form`, `--template todo`, `--template store` or
`--template theme-toggle` after the directory name to start with a
different interaction. The default is `counter`.

The generated `AGENTS.md` points to `app()` in `src/lib.rs` and a native
interaction test in `tests/app.rs`. The browser uses that same view. To use
the CLI inside any app, install it with `cargo install lumivy-cli --locked`.

Read the [agent workflow](docs/agents.md), [offline recipes](crates/lumivy-cli/guide.md)
or [plain-text documentation index](llms.txt). If you used the old crate
names, see [migrating from Lumen](docs/agents.md#migrating-from-lumen).

## Why Lumivy is fast

- **No virtual DOM.** There is no diffing pass. A signal remembers the
  effects that read it; when the value changes, exactly those effects run —
  typically one DOM text-node write or one attribute set.
- **Glitch-free propagation.** Derived values (`Computed`) recompute when
  they are read, at most once per change. Neither effects nor other computeds
  observe a half-updated diamond of dependencies. `batch()` coalesces bursts
  into one run per effect.
- **Measured, not promised.** A `set()` that reaches one effect costs
  roughly **10 ns** (`~2–3 ns/set` batched), SSR over 100 dynamic nodes
  takes **~2.3 µs** with **1 allocation**, and router misses take
  **~10–12 ns** with **0 allocations** (release builds; see
  [performance budget](docs/perf-budget.md) for Chromium DOM numbers). Both
  benchmark suites ship with the repo:
  `cargo run -p lumivy-core --example bench_signals --release` and
  `cargo run -p lumivy --example bench_all --release`.
- **Design-agnostic.** No built-in design system or CSS opinionation is
  forced on your bundle — write plain classes, Tailwind, or CSS variables
  and attach dynamic `class:active={cond}` / `style:opacity={val}`
  toggles directly in `view!`.

## Features

- **Reactivity & Data** — `signal`, `Effect`, `Computed`, `batch()`, hierarchical
  `Scope` (`provide_context` / `use_context`), `create_resource` with stale-write
  protection + `suspense`, async SSR streaming via `suspense_future` /
  `render_to_async_writer`, and allocation-free borrowed reads (`with` / `with_untracked`)
- **Views** — declarative `view!` macro (`class:active={cond}`, `style:opacity={val}`,
  `ref={node_ref}`, `on:mount={..}`, PascalCase `<Card>...</Card>` syntax, zero-alloc
  static literals), builder API, `show`/`show_or`, keyed `for_each`/`keyed_list`,
  `error_boundary`, `portal`, single-alloc SSR string rendering and streaming writer
- **WASM & Hydration** — `mount` and cursor-based `hydrate` over SSR DOM, fine-grained
  text/attribute/class/style updates, automatic `Scope` listener & portal cleanup
- **Forms** — two-way bound text fields, text areas, selects, validation error states,
  submit/change/keydown/blur/focus handling
- **Routing** — path patterns with `:params` and `*wildcards`, specificity
  priority (static > param > wildcard), percent-decoding, query parsing,
  typed params, SPA `link` / `nav_link` / `router_view` / `attach_popstate`
- **Design-agnostic** — pure semantic HTML/SVG with fine-grained `class:` and
  `style:` bindings; bring any CSS framework or component library
- **i18n** — a small, dependency-free localization crate (`lumivy-i18n`)
- **Accessibility** — optional headless `lumivy-a11y` crate (dialog focus trap, tabs, menu) behind the `a11y` feature

## Quick start

```sh
cargo test --workspace        # run the test suite
cargo run -p lumivy-demo       # print the demo app as a static HTML page
```

Serve the demo in a real browser (requires the
`wasm32-unknown-unknown` target and `wasm-bindgen-cli`):

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130
cargo run -p lumivy-cli -- dev --example todo-app --port 8080   # auto-rebuild + live reload
cargo run -p lumivy-cli -- build --example demo --release       # ~29 KiB raw / ~13 KiB gzip WASM before wasm-opt
```

Or run the fullstack SSR + Hydration app (`examples/fullstack-app`):

```sh
cargo run -p lumivy-cli -- build --example fullstack-app --release
cargo run --manifest-path examples/fullstack-app/Cargo.toml -- --port 8090
```

## Workspace layout

| Crate | Contents |
|---|---|
| `lumivy-core` | Signals, effects, computed values, batching |
| `lumivy-template` | Internal `view!` front end (parser, template compiler, code generator), shared by the macro and the CLI |
| `lumivy-macros` | Zero-dependency declarative `view!` proc-macro (thin wrapper around `lumivy-template`) |
| `lumivy-view` | View tree, builders, server rendering |
| `lumivy-web` | WASM DOM renderer (native builds use SSR) |
| `lumivy-router` | Routing, params, query strings, SPA outlets |
| `lumivy-i18n` | Localization primitives |
| `lumivy-a11y` | Optional headless accessibility state machines (dialog, tabs, menu) |
| `lumivy-cli` | Zero-dependency Rust CLI (`new`, `templates`, `guide`, `doctor`, `check`, `dev`, `build`) |
| `lumivy` | Facade re-exporting the crates above |
| `lumivy-axum` | Optional axum adapter: streamed pages, server functions, files |
| `examples/demo` | Counter demo (native SSR + WASM) |
| `examples/todo-app` | Todo demo with two-way bound input & keyed list |
| `examples/fullstack-app` | Fullstack SSR server on axum + WASM cursor `hydrate()`, `SsrData` transfer, Auth-Guard, Resource, Portal |
| `examples/dom-bench` | Browser DOM benchmark (`create_1k`, `create_10k`, `update_every_10th`, `select_row`, `swap_rows`, `remove_row`) |

## Status

Lumivy is at **0.4.0**: the core (`Copy` signals, `Scope`, contexts,
resources, `view!`, compile-time WASM templates, single-alloc SSR, async SSR
streaming with hydration, server functions, nested routes, form validation,
i18n, optional a11y primitives)
is tested and builds for both native and `wasm32-unknown-unknown`. See the
[documentation index](docs/README.md), [tutorial](docs/tutorial.md), [syntax guide](docs/syntax.md),
[roadmap](docs/ROADMAP.md), [API stability](docs/stability.md), and [performance budget](docs/perf-budget.md).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) and [local CI checks](docs/ci-local.md).
In short: performance first, readability second, design-agnostic by choice —
and run `cargo test --workspace` before opening a pull request.

## License

MIT — see [LICENSE](LICENSE).
