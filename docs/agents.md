# Building Lumivy apps with coding agents

Use the [short recipes](../crates/lumivy-cli/guide.md) for a single task.
The [syntax guide](syntax.md) covers accepted types and compile errors.
All Rust blocks in both guides run as doctests in the framework workspace.

## Start in a local checkout

Run these commands from the repository root. The CLI uses the local
`crates/lumivy` automatically here. You can also pass `--lumivy-path`
explicitly, relative to the directory where you invoke the CLI. For an
agent working in several directories, set `LUMIVY_PATH` to the absolute path
of `crates/lumivy` in its process environment. The flag overrides the
environment variable. Both take precedence over automatic checkout detection.

```sh
cargo run -p lumivy-cli -- new my-app --json
cargo test --manifest-path my-app/Cargo.toml
cargo run --quiet --manifest-path my-app/Cargo.toml
```

The scaffold is a standalone workspace. It uses an absolute path for local
development. For work on another machine, point that dependency at the
corresponding checkout. Outside the framework repository, `new` depends
on the published `lumivy` crate from crates.io.

## Pick a starter

Run `cargo run -q -p lumivy-cli -- templates --json` for the installed list.
Select one with `cargo run -q -p lumivy-cli -- new inbox --template form`.
All starters include a native test exercising their interactions.

| Template | Behavior | Related guide |
| --- | --- | --- |
| `counter` (default) | Reactive text and a click handler | `lumivy guide signals` |
| `form` | Bound fields, validation alerts and a batched reset | `lumivy guide forms` |
| `todo` | Add and remove keyed rows with a stable id | `lumivy guide lists` |
| `store` | Typed context shared between components | `lumivy guide context` |
| `theme-toggle` | Class, style and ARIA bindings | `lumivy guide views` |

Use `cargo run --example form`, `store`, `theme-toggle` or `todo` to print
a starter's HTML from the repository root without creating an app.

## Iterate in the app

Install the CLI once with `cargo install lumivy-cli --locked`, or from a
checkout with `cargo install --path crates/lumivy-cli --locked`. Change
into your app.

```sh
lumivy guide
lumivy guide --search bind:value
lumivy guide forms
lumivy check --json
cargo run --quiet
```

1. Read the generated `AGENTS.md` and `tests/app.rs`. Put UI and state in
   `src/lib.rs`. The browser and `src/main.rs` call the same `app()`.
2. Add a native test in `tests/` for the behavior you want. Use
   `lumivy::testing` to call handlers by HTML id. Use `testing::text`
   for one element's unescaped text or `render_to_string` for HTML. See `lumivy guide testing` for the limits of
   native event simulation.
3. Run `lumivy check --json`. On failure, look at the first failing step
   and its `output`. Run `cargo test` to expand compiler messages.
4. Run `lumivy check --doctor --json` when tests mount views with
   `testing::mount`. It reports reactivity mistakes such as stale list rows or
   missing batches with the line and a `fix`. See [Lens Doctor](lens.md#lens-doctor).
5. Verify the browser target and bundle. Check real interactions in
   `lumivy dev` if you changed mounting, focus, history or hydration.

## Browser prerequisites

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130
lumivy doctor --wasm --json
lumivy check --wasm --json
lumivy build --release --json
```

Match the CLI to the `wasm-bindgen` version in your app's lockfile.
`doctor` checks tool availability. If the current directory has a
`Cargo.lock` with one `wasm-bindgen` version, it also compares that
version with the installed bundler. `check --wasm` compiles the browser
library after tests pass. `build` runs the bundler. `dev` starts a
long-running server on loopback. Use `lumivy dev --port 0` for an
OS-assigned port. The first stdout line prints the actual server URL.
Choose a separate output directory outside `public/`. Use `public/` for files copied verbatim.

## JSON contract

Pass `--json` to a one-shot command. Read exactly one JSON object from
stdout. Build progress goes to stderr. Success exits with 0. A failed
command exits with 1 and sets `ok` to `false`. Check `schema` before using
fields. `version` identifies the CLI.

```json
{"schema":1,"version":"0.4.0","command":"check","ok":true,"checks":[{"name":"native","ok":true,"output":"","diagnostics":[]}],"manifest":"Cargo.toml","tests":{"passed":1,"failed":0,"ignored":0}}
```

| Command | Result fields in schema 1 |
| --- | --- |
| `guide [topic]` | `markdown` and the requested `topic`, or a `topics` array in the index |
| `guide --search <term>` | Matching `topics` and a short `markdown` index. An empty list means no matches |
| `doctor [--wasm]` | `checks` with `name`, `ok` and `output` |
| `templates` | `templates` array of available names |
| `new <dir> [--template <name>]` | `directory`, `manifest` and `template` |
| `check [--wasm] [--doctor]` | `manifest` and `checks` in execution order. Stops after the first failed step. `--doctor` adds the check `doctor`, whose `diagnostics` also have `detail`, `fix`, `count` and `related` |
| `build` | `manifest`, `out_dir`, `js`, `wasm`, final file sizes in `js_bytes` and `wasm_bytes`, and `sizes` (raw and gzip per file plus `initial`). A broken budget sets `ok` to `false` with `error` |
| Invalid arguments, unreadable manifests or build failures | `error` with the cause. Check stderr for Cargo and bundler output |

When Rust prints standard test summaries, `check` also returns a top-level
`tests` object with `passed`, `failed` and `ignored` counts. A missing summary
means the count is unknown, for example after a compile error.

Each check also has a `diagnostics` array. For located compiler errors and
warnings, read `file`, `line`, `column`, `level`, nullable `code` and `message`.
Paths are relative to the selected package when Cargo prints relative
paths. Standard Rust test panics include `test`, the panic location and the
first message line. See `output` for full assertion values, stack traces
and diagnostics without a source location. If `ok` is false, check `output` even when the array is empty.

When invoking the CLI via Cargo, put arguments after the separator, e.g.
`cargo run -q -p lumivy-cli -- check --example demo --wasm --json`.
From the framework root, `check`, `build` and `dev` default to the Todo
example. Use `cargo test --workspace` for all framework crates.

## Migrating from Lumen

Change the dependency to `lumivy`, replace imports such as `lumen::view`
with `lumivy::view`, and use `lumivy-cli` and the `lumivy` executable.
Crate folders now start with `crates/lumivy`. For path overrides use
`--lumivy-path`.

Rebuild server and browser together. Update any hardcoded SSR data id to
`__lumivy_ssr_data__` or use `lumivy::SSR_DATA_SCRIPT_ID`. Router links
carry `data-lumivy-link`. Handwritten shells that load renamed example
bundles must use their new `lumivy_*.js` filenames.
