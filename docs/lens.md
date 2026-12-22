# Lumivy Lens

Lens shows what an interaction costs, where that work comes from and what is
wrong with it. Update contracts work in every native test. Traces and Lens
Doctor need the `lens` feature.

## Update contracts

`testing::mount` renders a view into a native DOM with the browser's
reconciler and counts every DOM operation. `assert_updates!` checks the
operations of one interaction. Every counter not named must stay 0.

```rust
use lumivy::{assert_updates, signal, testing, view};

let count = signal(0);
let ui = testing::mount(&view! {
    <button id="inc" on:click={move || count.update(|n| *n += 1)}>"+"</button>
    <p>{count}</p>
});
assert_updates!(ui, ui.click("inc").unwrap(), text_writes = 1);
```

The counters are `elements`, `texts`, `text_writes`, `attr_writes`,
`class_writes`, `style_writes`, `inserts` and `removes`. Update counts
match the browser. Creation counts can differ, because the browser clones
compiled templates where the native DOM builds plain elements.

## Traces

Enable the feature in tests only:

```toml
[dev-dependencies]
lumivy = { version = "0.3", features = ["lens"] }
```

With `lens`, `signal`, `effect`, `Effect::new`, `computed` and
`Computed::new` remember the source line that created them. Every element
built by `view!` remembers the line of its tag, and every element built
with `el` the line of that call. Renderer effects that keep a DOM node in
sync are reported as `binding` with the line of the element they belong
to.
`lens::trace` records which signals changed and which effects and
computeds ran. `TestMount::trace` returns the DOM operations and the trace
of one interaction together. A broken update contract prints the trace.

```text
update contract broken for `ui.click("inc").unwrap()`:
  text_writes: expected 0, got 1
reactive work (lens):
set  signal   tests/app.rs:5:17
run  binding  tests/app.rs:8:10
```

`Trace::to_json` writes a stable format for tools and coding agents:

```json
{"lens":1,"events":[
  {"event":"set","origin":"tests/app.rs:5:17"},
  {"event":"run","kind":"binding","origin":"tests/app.rs:8:10"}
]}
```

In the browser, elements of a compiled template report the line of their
`view!` call instead of their own tag.

## Lens Doctor

Doctor watches the same work and reports mistakes: what is wrong, on which
line, and how to fix it. The fastest way is to run the tests you have:

```sh
lumivy check --doctor
```

This turns the `lens` feature on and watches every view that a test mounts with
`testing::mount`. No test has to change. Doctor sees only what happens while a
view is mounted, so click through the parts you care about.

```text
src/lib.rs:12:18: warning[LUM004]: list changed, but none of its keys did
  2 keys were compared and no row was touched. Rows of `for_each` keep the item they were built with, so a changed item still shows its old content.
  last write at: src/lib.rs:9:55
  fix: use `keyed_list` with one signal per item to update rows in place, or make the changed field part of the key; if nothing changed, do not write the list
```

| Code | Level | What it found |
| --- | --- | --- |
| `LUM001` | warning | An effect writes a signal, so readers that already ran in this update run again. An endless loop panics with this finding instead of hanging |
| `LUM002` | warning | An effect writes a signal it has read. It does not run again for its own write, so it worked with an old value |
| `LUM003` | warning | One event handler or task step writes several signals, and each write runs the same readers. Use `batch` |
| `LUM004` | warning, hint for `keyed_list` | A list was written, but no key changed. Rows of `for_each` still show the old item |
| `LUM005` | hint | A resource starts loading only after another one is done, without reading it in its source |
| `LUM006` | warning | Hydration could not use the server's HTML, or a resumable signal was not restored |
| `LUM007` | warning | A component, row or branch read a signal without a closure, and the signal changed later. The page shows the old value |

A warning fails `lumivy check --doctor`, a hint does not. With `--json` the
findings are the `diagnostics` of the check `doctor`, with `detail`, `fix`,
`related` places and `count` next to the usual fields.

To pin one interaction in a test, use `assert_healthy!`. It returns the value
of the expression and panics on warnings:

```rust,ignore
assert_healthy!(ui.click("save")).unwrap();
```

`lens::doctor::check` returns the value and the `Report` instead, for native
code without a mounted view too.

Doctor reports nothing it did not see happen, and nothing whose line is inside
Lumivy. Some limits: awaiting two requests one after the other inside one
`async` block is not recognized as `LUM005`, and a computed that was read once
counts for `LUM007` only if something else keeps it up to date.

## Browser overlay

A browser build with `lens` shows an overlay after the first `mount_app`,
`hydrate_app`, `mount` or `hydrate`. Every element whose DOM changes
flashes, and a panel in the corner counts the DOM updates since the last
user input and in total. Alt+Shift+L hides and shows it. The overlay
watches the page with a `MutationObserver` and draws into its own fixed
layer, so it does not touch the app's DOM. Below the counts it lists the latest
Lens Doctor findings, and the browser console has their full text. Use it in
development builds only:

```sh
lumivy dev --lens
```

## Cost

Without the feature no Lens code is compiled, and CI fails if a default
build of the demo enables it. With the feature, each signal write and
each effect run checks a few thread-local flags, every element stores its
origin, and `view!` skips its compact constructors for the three most
common element shapes. Work is recorded only inside `trace`, inside
`doctor::check` and in the browser. Signals that a row or branch reads without
a closure are always remembered. Leave the feature off in release builds.
