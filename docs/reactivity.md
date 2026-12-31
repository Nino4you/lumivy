# Reactivity, Scope, Context & Resource (`lumivy-core`)

`lumivy-core` has zero external dependencies and backs Lumivy's thread-local reactive runtime.

## Signals & Derived Values

- **`signal(initial) -> Signal<T>`**: `Copy` handle backed by a thread-local `SignalBox<T>` (its subscribers form a linked list, so subscribing and leaving take constant time).
  - `get()` / `get_untracked()` (`T: Clone`)
  - `with(|v| ...)` / `with_untracked(|v| ...)` (zero-clone borrowed reads)
  - `set(v)` (`T: PartialEq` — skips notification if `*val == v`, `NaN` always notifies)
  - `set_always(v)` (unconditional notify; works without `PartialEq`)
  - `update(|v| ...)` (in-place mutation + notify)
- **`computed(f) -> Computed<T>`** (`Computed::new` / `Computed::new_in(scope, f)`): `Copy` derived value. A change only marks it as stale; it recomputes when it is read, or when an effect behind it needs to know whether the value changed. So it runs at most once per change, never sees a mix of old and new inputs, and is up to date inside `batch` too. Readers run again only if the value differs. Without readers it does not run: put side effects into an `effect`. After its owner is disposed it keeps the last computed value. Exposes `get()`, `get_untracked()`, `with()`, `with_untracked()`, `as_signal()`.
- **`effect(f) -> Effect`** (`Effect::new` / `Effect::new_in(scope, f)`):
  - When created inside an active `Scope`, ownership transfers to the `Scope` (calling `.dispose()` or dropping the `Scope` stops the effect; discarding a scoped `Effect` return value does **not** kill it).
  - When created outside any `Scope`, dropping the `Effect` handle stops it immediately.
- **`batch(f)`**: coalesces bursts of signal writes: each affected effect runs once at the outermost batch exit, if one of its sources really changed.
- Effects and computeds subscribe to what their **latest** run read. A signal behind a branch that was not taken no longer triggers them.
- An effect does not run again for its own writes.
- **`untrack(f)`**: reads signals inside `f` without creating subscriptions.

## Hierarchical Ownership (`Scope`)

`Scope` (`Copy` arena key with generation validation) manages effect, computed, child-scope, cleanup, and context lifetimes:

- `Scope::new()`, `scope.child()`
- `scope.run(|| ...)` — installs `scope` as active owner
- `scope.on_cleanup(|| ...)` — runs LIFO on disposal; a panic in one callback does not skip the others
- `scope.dispose()` — stops child scopes, effects, computeds, cleanups, and contexts (signals stay readable)
- `scope.dispose_all()` — also frees `Signal` allocations owned by `scope`
- Control-flow regions (`dyn_view`, `show`, `for_each`, async regions, portals) free the signals of a branch or row they replace
- Writes to a freed signal do nothing, reads panic; `signal.is_alive()` checks first. During an event handler or a `spawn_local` poll, freed signals stay readable until it returns
- To keep a signal longer than its branch, create it outside or with `outer_scope.run(|| signal(..))`
- `with_ssr_scope(|| ...)` — creates a temporary root scope for one SSR request and calls `dispose_all()` on return

## Context API

Scoped dependency injection without prop drilling:

- `scope.provide_context(val)` / `provide_context(val)` (`T: 'static`) — stores `Rc<T>` on the current `Scope` (replaces same `TypeId` on the same scope). Inside an effect without an active scope the value lasts until the next run.
- `scope.use_context::<T>()` / `use_context::<T>()` (`T: Clone + 'static`) — walks up `Scope` parent links (including from inside an effect/computed via its owning scope). Child scopes can shadow parent values cleanly.

## Async Data Fetching (`Resource<T, E>`)

Defined in `crates/lumivy-core/src/resource.rs` (runtime-agnostic so it works in native tests, SSR, or `wasm-bindgen-futures::spawn_local`):

- `create_resource(source, fetcher) -> Resource<T, E>`
  - `source: impl Fn() -> S + 'static` runs tracked; whenever dependencies read in `source` change (or `res.refetch()` is called), `state` transitions to `ResourceState::Loading` and `fetcher(src, setter)` runs untracked with a version-stamped `ResourceSetter<T, E>`.
  - `ResourceSetter::resolve(val)` / `reject(err)` check `!setter.is_stale()` so out-of-order completions from older requests never overwrite newer state.
- `ResourceSetter::on_cancel(cancel)` registers a cleanup for the current fetch, such as aborting its `TaskHandle`. It runs when a newer fetch, `refetch`, `set`, `dispose` or owning-scope disposal supersedes the request, or immediately if the setter is already stale; `resolve`/`reject` disarm it.
- Accessors on `Resource<T, E>` (`Copy`):
  - `state()`, `with_state(...)`, `loading()`, `ready() -> Option<T>`, `error() -> Option<E>`, `signal()`
  - `revalidate()` reloads like `refetch()` but keeps a ready value until the new one arrives
  - `refetch()`, `set(val)` (optimistic write, bumps version so in-flight fetches become stale), `dispose()`

To save data and show the result before the server replies, see
[mutations](mutations.md).

## Headless Virtualized Lists (`VirtualRange`, `virtual_list`)

`virtual_range(item_count, row_height, viewport_height, scroll_offset, overscan)`
is the headless calculation. It returns `VirtualRange { start, end, before_px,
after_px }` where rows `start..end` are the window to mount (visible rows plus
overscan) and `before_px` / `after_px` are the spacer heights. `len()` and
`is_empty()` describe the mounted window. Negative scroll offsets are clamped
to zero (zero is valid); zero items, non-positive or non-finite sizes and
non-finite offsets return an empty range.

```rust
use lumivy::{signal, view, virtual_list, View};

let items: Vec<_> = (0..10_000).collect();
let scroll = signal(0.0f64);
let list: View = view! {
    <div class="rows">
        {virtual_list(items, scroll, 32.0, 480.0, 4, move |i, item| {
            view! { <div class="row">{format!("#{i}: {item}")}</div> }
        })}
    </div>
};
```

`virtual_list` computes the visible range from `scroll_offset` with `computed`
and renders the visible rows with keyed `for_each`, so overlapping rows keep their DOM identity,
row-local state and focus while scrolling; unchanged ranges do not rerender.
It collects `items` once and always renders the before and after
`<div data-lumivy-virtual-spacer="before|after" style="height:...px">`
spacers (`height:0px` when that side has no space). Markup, CSS and
scroll-container behavior stay in the application; connect `scroll` to the
container's `scrollTop` and give rows the fixed `row_height` from your CSS.
