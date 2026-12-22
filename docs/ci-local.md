# Local CI checks

Run the following commands at the framework root. Use `cargo test -p lumivy-cli`
for the CLI alone, or `cargo test -p lumivy-demo --doc` for the main README, syntax,
agent recipes and tutorials. Run `cargo test --workspace --doc` to also
compile each library's README and API examples.

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
cargo +nightly miri test --locked -p lumivy-core
MIRIFLAGS="-Zmiri-disable-isolation -Zmiri-ignore-leaks" cargo +nightly miri test --locked -p lumivy-view -p lumivy-web -p lumivy-router --lib --tests
cargo doc --locked --workspace --no-deps
cargo build -p lumivy-demo --lib --target wasm32-unknown-unknown --profile wasm-release
cargo package --workspace --exclude lumivy-demo --locked
```

Miri needs a nightly toolchain with `miri` and `rust-src` components
(`rustup toolchain install nightly --component miri --component rust-src`).
The API compatibility report uses `cargo semver-checks --package lumivy
--baseline-rev v0.4.0`; it is informational and does not block CI.
The package check expects a clean working tree. To verify an unpublished
local edit, add `--allow-dirty`. This command builds archives locally.

## Separate workspaces

Run the example checks below with `todo-app`, `fullstack-app` and `dom-bench`.

```sh
cargo clippy --manifest-path examples/todo-app/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path examples/todo-app/Cargo.toml
cargo check --manifest-path examples/todo-app/Cargo.toml --target wasm32-unknown-unknown
cargo fmt --manifest-path website/Cargo.toml --check
cargo clippy --manifest-path website/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path website/Cargo.toml
cargo clippy --manifest-path website/Cargo.toml --lib --target wasm32-unknown-unknown -- -D warnings
```

## Browser tests

Use a Python virtual environment with Playwright and a Chromium browser.
The test builds the example apps and website and serves them on loopback. Install
`wasm-bindgen-cli` matching the project lockfiles first.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130
cargo run -q -p lumivy-cli -- build --example demo --release --no-opt --json
python -m pip install playwright==1.62.0
python -m playwright install chromium
python scripts/browser_smoke.py
```

With Chrome or Edge already installed you can skip the Chromium download
and pass `--channel chrome` or `--channel msedge`. The test creates a fresh
project, checks recovery from a compiler error and a failed assertion, exercises
all five starters in the browser, changes a keyed Todo list and verifies SSR node reuse, data transfer, a portal,
browser history, note submission, a navigation guard, live reload, search and Markdown exports.

## Performance checks

```sh
cargo run -p lumivy-core --example bench_signals --release
cargo run -p lumivy --example bench_all --release
```
