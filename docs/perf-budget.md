# Performance Budget & Benchmarks

Priority order across Lumivy: **Performance > Readability > Design-agnostic simplicity**.

## Measured `--release` Baselines

Run directly from the workspace root:

```sh
cargo run -p lumivy-core --example bench_signals --release
cargo run -p lumivy --example bench_all --release
```

Latest measured release results (Windows x86_64):

| Metric | Measured (`--release`) | Budget / Invariant | Verification |
|---|---|---|---|
| `signal_single` (`Signal<u32>` -> `Effect`) | ~9.3 ns/set | <= 1,000 ns/set; exact 1 run/set | `bench_signals`, `bench_all` |
| `signal_batch_100` (100 sets in `batch()`) | ~1.7 ns/set | 1 coalesced run per batch | `bench_signals`, `bench_all` |
| `signal_diamond` (`A -> B(2A) + C(100A) -> E`) | ~47.7 ns/set | one consistent effect run; exact run counts | `bench_signals`, `diamond.rs` |
| `signal_large_batch_500` | ~4.6 us/batch | single flush per batch | `bench_all`, `perf_and_ergonomics.rs` |
| `signal_disposed_1000` (999 disposed + 1 live) | ~5.6 ns/set | dead subscribers pruned lazily | `bench_all`, `perf_and_ergonomics.rs` |
| `signal_fanout_100` / `signal_fanout_1000` | ~494 ns / ~5.4 us | zero per-set heap allocs on fanout | `bench_all`, `perf_and_ergonomics.rs` |
| `ssr_100_dynamic` (100 dynamic `<p>` nodes) | ~2.3 us/render | **1 heap alloc** (`allocs <= 1`) | `bench_all`, `ssr_alloc_count.rs` |
| `ssr_data_json_100` (100-entry JSON roundtrip) | ~7.8 us/roundtrip | flat single-buffer slab + SIMD scan | `bench_all`, `ssr_data.rs` |
| `router_miss_50` / `router_miss_500` / `router_partial_miss_10` | ~12.2 / ~9.7 / ~35.9 ns | **0 heap allocs** on miss | `bench_all`, `zero_alloc_miss.rs` |
| `router_hit_50` / `router_hit_50_zero_alloc` (`resolve_with`) | ~181.6 ns / ~52.4 ns | **0 heap allocs** via `resolve_with` | `bench_all`, `zero_alloc_miss.rs` |
| `lumivy_demo_bg.wasm` (`--profile wasm-release` + `wasm-bindgen`) | **33,424 B raw / 14,618 B gzip** | <= 45,000 B raw / <= 18,000 B gzip | `cargo run -p lumivy-cli -- build --example demo --release --no-opt` |
| Demo initial load (WASM + JS + imported snippets) | **56,000 B raw / 20,361 B gzip** | <= 24,000 B gzip | same, `initial` row |

The first three rows use the median of five runs of `bench_signals` on
Lumivy 0.5.0, with 100,000 warm-up writes and 1,000,000 timed writes per
run. The other rows retain the earlier reference measurements.

The following Linux measurements compare the switch to pull-based computeds
on a Xeon at 2.1 GHz using the best of several runs.

| Metric | Before | After |
|---|---|---|
| `signal_single` | 7.8 ns | 10.4 ns |
| `signal_batch_100` | 3.2 ns | 2.1 ns |
| `signal_diamond` | 32 ns | 56 ns |
| `signal_large_batch_500` | 5.0 us | 6.7 us |
| `signal_fanout_100` / `signal_fanout_1000` | 0.60 / 6.3 us | 0.88 / 8.9 us |
| effect with 100 sources, one changes | 0.10 us | 0.36 us |
| create and dispose 2,000 effects on one signal | 2.5 ms | 0.11 ms |
| 60 stacked computeds in diamonds, one change | 4,194,300 runs | at most 60 runs |

The extra time buys correct values: each run checks its sources against the
previous run and forgets the ones it no longer reads, and a computed is marked
first and calculated when it is needed.

The bundle measurements use Rust 1.97 on Linux, `wasm-bindgen` 0.2.130
and gzip level 9 without a filename. Release builds preserve target features
until `wasm-bindgen` removes symbol names and producer metadata. The limits
live in each app's `[package.metadata.lumivy.budget]` and `lumivy build
--release` enforces them (see [Bundle budgets](#bundle-budgets)).
The demo disables the default `web-sys` feature, so neither `web-sys` nor
`js-sys` is linked. Keeping that feature on adds about 4 KB raw / 1.5 KB gzip,
even if the app never calls into `web-sys`.
For historical comparison it also checks a fully stripped intermediate with
`CARGO_PROFILE_WASM_RELEASE_STRIP=true` (950,000 B before `wasm-bindgen`).

*Tip:* For minimal production bundles, use `--profile wasm-release` + `wasm-bindgen` (and optionally `wasm-opt -Oz`, integrated into `lumivy build` / `lumivy dev --release`) and serve with gzip/brotli compression.

## Bundle Budgets

`lumivy build` prints every `.wasm`, `.js` and `.css` file of the bundle
with its raw and gzip size. `initial` is what the page loads before any
chunk from `chunks/` (code loaded on demand). Snippets that no loaded script
imports are marked `(not loaded)` and do not count. The gzip numbers come from a
built-in encoder equal to zlib level 9, so they are the same on Windows,
macOS and Linux and within about 2 % of GNU `gzip -9n`.

```text
file                         raw        gzip
lumivy_demo.js             8,795       2,450
lumivy_demo_bg.wasm       33,424      14,618
snippets/...                 ...         ...
initial                   56,000      20,361
```

Budgets go in the app's `Cargo.toml`. Values are bytes or strings with
`B`, `kB` (1000), `KiB` (1024), `MB` or `MiB`:

```toml
[package.metadata.lumivy.budget]
wasm = 45000            # main _bg.wasm, raw
wasm-gzip = "18 kB"     # main _bg.wasm, gzip
initial-gzip = "24 kB"  # everything loaded with the page, gzip
chunk-gzip = "8 kB"     # each chunk loaded on demand, gzip
```

`lumivy build --release` fails with the exceeded limits and by how much.
Debug builds only report, because they are not optimized. With `--json`
the result has `sizes.files` and `sizes.initial`.

`--breakdown` shows where the code comes from: code bytes per crate and the
largest functions of cargo's `wasm32` output, before `wasm-bindgen` removes
its descriptor functions and before `wasm-opt`. Use it to find what to move
behind a lazy boundary or out of the app.

CI builds the demo, the Todo app and the fullstack app with `--release
--no-opt --breakdown`, writes the output to the job summary and fails on a
broken budget. Measured in December 2026 (gzip, before `wasm-opt`):

fullstack-app is built with `--split`, so on-demand chunks do not count
toward the initial load.

| App | Main WASM | Initial load | Budget (initial) |
|---|---:|---:|---:|
| demo | 14,740 B | 20,660 B | 24,000 B |
| todo-app | 48,523 B | 55,258 B | 62,000 B |
| fullstack-app (`--split`) | 193,795 B | 210,078 B | 212,000 B |

Title and meta tags (`lumivy::head`) add about 3 KB to the fullstack app,
including the texts of its seven pages. The demo does not use them and stays
the same size. The optimistic guestbook form that also works without WASM adds
about 6 KB to the fullstack app. Apps without a mutation do not pay for it.

## Live Browser DOM Benchmark (`examples/dom-bench`)

Measured in headless Chromium on `lumivy-dom-bench` (`wasm32-unknown-unknown`, `opt-level = 3`, `lto = "thin"`, cached `<template>` cloner + batched binary command buffer + JS flat node arena + LIS/swap keyed reconciliation, median of 3 runs after warmup):

| Operation | Sync Median (ms) | Notes |
|---|---:|---|
| `create_1k` (1,000 rows) | **5.0** | Batched `<template>.cloneNode(true)` + single WASM->JS flush |
| `update_every_10th` (100 of 1,000 rows) | **0.3** | Direct arena-ID text writes, 0 list reconciliation |
| `select_row` (1,000 rows) | **0.1** | O(1) per-row `Signal<bool>` class toggle (2 DOM nodes) |
| `swap_rows` (index 1 <-> 998 of 1,000 rows) | **0.2** | Zero-alloc 2-element swap fast path (**2 DOM moves**) |
| `remove_row` (from 1,000 rows) | **0.1** | Leaf-scope disposal + single-row DOM removal |
| `append_1k` (1,000 -> 2,000 rows) | **4.3** | Appends 1,000 keyed rows while preserving existing 1,000 |
| `clear_2k` (2,000 -> 0 rows) | **5.2** | Bulk `textContent = ""` + generational click release + batched ID frees |
| `create_10k` (10,000 rows) | **38.2** | Full 10,000-row reactive table creation in one command flush |

Run locally via `cargo run -p lumivy-cli -- dev --example dom-bench --release --port 8092` and click **Run Benchmark Suite**.

## Update Contracts in Apps

Apps can pin the DOM cost of an interaction in a native test. The
framework's own invariants above work the same way.

```rust
use lumivy::{assert_updates, signal, testing, view};

let count = signal(0);
let ui = testing::mount(&view! {
    <button id="inc" on:click={move || count.update(|n| *n += 1)}>"+"</button>
    <p>{count}</p>
});
assert_updates!(ui, ui.click("inc").unwrap(), text_writes = 1);
```

Counters not named must stay 0. The native DOM is not compiled for
`wasm32`, so browser bundles do not change.

## Regression Gate

1. Hard invariants (`ssr_alloc_count <= 1`, `zero_alloc_miss == 0`, diamond/batch run counts) are enforced deterministically by `cargo test --workspace`.
2. Latency or allocation regressions exceeding **+20%** against the current `main` baseline on the same machine (`--release`, median of 5 runs) block changes until explained or optimized.

## Interaction budgets

Browser smoke tests also bound runtime behavior with CI-safe tolerances:

- **Chunk requests:** each lazy island or route chunk is requested at most once
  per page (the fullstack smoke checks `lazy_form.wasm` and
  `lazy_counter.wasm` individually).
- **Hydration work:** with the `lens` feature enabled,
  `lumivy::lens::hydration_report()` reports reused, replaced and unexpected
  DOM nodes plus restored-signal mismatches with their source locations. The
  Lens overlay shows the same summary after hydration.
- **First-interaction latency:** the islands smoke test requires the eager
  counter click to update within 1500 ms and the slow form's hydration after
  its chunk arrives to finish within 3000 ms. These are regression bounds for
  CI, not benchmark targets; tighten them only after measuring on the runner.
