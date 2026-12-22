# Migration Guide

Each section lists what you have to change when you upgrade. Releases not
listed need no changes. See [API stability](stability.md) for what may still
change before 1.0, and the [changelog](../CHANGELOG.md) for everything new.

## 0.4 to the next release

### Signals end with their branch

A signal created while building a `dyn_view` / `show` branch or a
`for_each` row is freed when that branch or row is replaced. Before, it
stayed in memory until the page was closed. Writes to a freed signal do
nothing, reads panic.

Code that keeps such a signal in a global, an outer signal or a context has
to create it outside the branch:

```rust,ignore
// before: `draft` is stored outside but created inside the branch
dyn_view(move || { let draft = signal(String::new()); last.set(Some(draft)); .. })

// after
let draft = signal(String::new());
dyn_view(move || { last.set(Some(draft)); .. })
```

Event handlers may close their own view and still read its signals until
they return. In async code check `Signal::is_alive` before a read that
follows an `.await`; writes need no check.

### Computeds run when they are read

A computed used to run right after every change of its sources, twice at
creation. Now it runs once at creation and then only when somebody reads it
or an effect depends on it. Move side effects out of computeds:

```rust,ignore
// before: logged on every change
let total = computed(move || { let t = sum(items); log(t); t });

// after
let total = computed(move || sum(items));
effect(move || log(total.get()));
```

Effects and computeds also forget signals that their latest run did not
read. An effect that should react to a signal has to read it in every run:

```rust,ignore
// before: kept reacting to `b` after the first run
effect(move || { if first.replace(false) { b.get(); } work(); });

// after
effect(move || { b.get(); work(); });
```

### Named component props

Props of a plain function are still passed in written order, but a tag with
two or more props now gives a deprecation warning, because swapped props go
unnoticed. Add `#[component]` to the function and name the parameter for the
tag's content `children`:

```rust,ignore
// before
#[allow(non_snake_case)]
fn Card(title: &str, level: u8, body: View) -> View { .. }

// after
#[component]
fn Card(title: &str, #[prop(default = 2)] level: u8, children: View) -> View { .. }
```

Attribute names in `view!` must then match the parameter names. Direct calls
such as `Card("Hi", 2, body)` keep working.

A tag must name an item. A local variable with an uppercase name
(`let Row = || ..; view! { <Row /> }`) no longer compiles, write `{Row()}`.

### Portals are not in the server HTML

`portal` renders nothing in SSR, the browser adds the content during
hydration. Content that has to be in the first HTML, for search engines or
without JavaScript, belongs outside a portal.

### `ServerFnError`

`ServerFnError { message }` no longer compiles as a literal or a full
pattern. Use `ServerFnError::new(message)`, and `e.message` or
`ServerFnError { message, .. }` to read it.

### Router

- Guards also run for the start path, when `router_view` or `routes_view` is
  created. Register them before. `req.from` is empty in that run.
- `router.path()` includes query and hash after back and forward too. Compare
  with `router.resolve_current()` or `match_pattern` instead of `==`.
- `parse_query` returns `flag` for `?flag` and a space for `+`.
- The router scrolls after navigation. Remove your own code for it or call
  `router.scroll_on_navigate(false)`.

## 0.3 to 0.4

The old `Router::current` field only warns. Exhaustive `match`es on
public enums need a `_` arm.

### `Router::current` is a method

The public field `Router::current` is deprecated. Read the path through
the accessor and change it only by navigating:

```rust,ignore
// before
let cur = router.current;
let _ = cur.get();
router.current.set("/a".into());

// after
let cur = router.current();
let _ = cur.get();
router.navigate("/a");
```

Writing the field skipped guards; `navigate` runs them.

### `MemoryHistory::back`

`back` now returns to the entry before the last `push` (it did nothing
before). `can_go_back` tells whether there is one.

### One `error_boundary`

`error_boundary` and `error_boundary_reactive` are merged into
`error_boundary`. Its `render` closure returns a `View` or a
`Result<View, E>` with `E: Display`, and the boundary re-runs when signals
read in `render` change.

- `error_boundary_reactive(render, fallback)` still compiles with a
  deprecation warning. Rename the call to `error_boundary`; the closures
  stay the same.
- `error_boundary(render, fallback)` now takes `Fn + 'static` closures
  instead of `FnOnce`. A closure that moved a value out of its capture has
  to clone it, or build the value inside the closure.
- An `Err(...)` literal needs a known error type, e.g.
  `|| -> Result<View, String> { ... }`; any `E: Display` works.

### Public enums are `#[non_exhaustive]`

`View`, `AttrValue`, `TextPart`, `TemplateHole`, `Key`, `ResourceState`,
`Locale`, `GuardDecision`, `NavOutcome` and the a11y enums (`Key`,
`Orientation`, `Activation`, `ComboboxAction`, `MenuAction`,
`DialogAction`) can gain variants in a minor release. A `match` on them
needs a `_` arm:

```rust,ignore
match res.state() {
    ResourceState::Loading => fallback(),
    ResourceState::Ready(v) => content(v),
    ResourceState::Error(e) => on_error(e),
    _ => fallback(),
}
```

`matches!`, `==` and building variants work as before.

### `SsrData` values use `Transfer`

Nothing to change: the payload format stays the same, and `insert`,
`get`, `take` and `create_hydrated_resource` work as before for string
entries. To drop hand-written decoders, store values with
`ssr.insert_value(key, &value)` and read them with
`create_hydrated_transfer_resource(key, source, fetcher)`. For a non-string
entry, `get` and the `decode` function of `create_hydrated_resource` receive
the raw JSON text.


## 0.2 to 0.3

Most apps only bump the version. Check these points if you stream SSR or
write your own client code.

### `suspense_future` runs in the browser

Before 0.3 the browser rendered the fallback of every `suspense_future`
forever. Now it runs the future after mount or hydration and replaces the
fallback. If a boundary used a server-only future, gate it with
`#[cfg(not(target_arch = "wasm32"))]`, or move the work into a
[server function](server-functions.md) and load it with `suspense_stream`.

### Stream protocol

- Swap calls quote their label: `$lumivySwap("1")` instead of
  `$lumivySwap(1)`. Labels are strings because `suspense_stream` boundaries
  use their key (`<!--lumivy:b:names-->`).
- `$lumivySwap` keeps the `<!--lumivy:b:..-->` markers after the swap so
  hydration can find the region. Code that looked for missing markers to
  detect a finished swap should check for the template instead.
- Chunks of `suspense_stream` carry `data-lumivy-value` with JSON.

Server and browser must run the same version. If you wrote your own swap
code, compare it with `STREAM_SWAP_JS`.

### Hydrating streamed regions

The 0.2 advice "do not hydrate streamed content" no longer applies. Replace
`suspense_future` with `suspense_stream` where the data should survive
hydration:

```rust,ignore
// 0.2
suspense_future(async { view_for(load().await) }, fallback)
// 0.3
suspense_stream("key", load(), fallback, view_for)
```

The data type implements `Transfer`; for your own structs add
`transfer!(MyType { field_a, field_b })`.

### `lumivy dev`

- CSS changes no longer reload the page; the dev server swaps stylesheets.
- The live-reload snippet sets `window.$lumivyHot`. Production builds do not.

### New API, no changes needed

`suspense_stream`, `spawn_local`, `fetch_text`, `server_fn!`, `form`,
`hot_signal`, nested `Routes`/`Outlet`/`routes_view`, `Transfer`.

## 0.1 to 0.2

- `lumivy new` projects depend on `lumivy` with
  `default-features = false, features = ["wasm-alloc"]`. Older projects keep
  working; switch to drop `web-sys` from the bundle.
- The Python dev server and `scripts/dev.*` were removed. Use
  `lumivy dev --example <name> --port <port>`.
- `aria-*` attributes with `bool` values now render `"true"` / `"false"`
  instead of being present or absent.
- `view!` warns when a view expression calls `.get()` directly. Pass the
  signal or a closure (`{count}` or `{move || count.get()}`) so the value
  stays reactive.

## Lumen to Lumivy

See [migrating from Lumen](agents.md#migrating-from-lumen).

## Toward 1.0

The planned breaking changes are listed under
[Before 1.0](stability.md#before-10). Each will land in a minor release with
a deprecation period and a section here.
