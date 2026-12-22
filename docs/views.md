# Views, `view!` Macro & SSR (`lumivy-view`, `lumivy-macros`)

Task-oriented syntax, with compiled samples: [Syntax guide](syntax.md).

`View` is plain data describing UI. Both SSR (`render_to_string`, `render_to_writer`, `render_into_buf`) and DOM rendering/hydration (`lumivy-web`) walk the same tree.

## Declarative `view!` Macro

Backed by zero-dependency proc-macro `crates/lumivy-macros`:

- **Static literals without view-build allocations**: text literals emit `View::StaticText(&'static str)` and static attributes (including merged `class="..."` attributes) emit `AttrValue::StaticStr(&'static str)`.
- **Fragments & multi-root**: `<><span>"a"</span><span>"b"</span></>` or implicit multi-root inside `view!`.
- **Single-evaluation `{expr}` via 4-tier autoref specialization**:
  1. `T: Into<View>` (`View`, `&str`, `String`, `Signal<String>`, `Computed<String>`, `Option<View>`, `Vec<View>`, `ElementBuilder`, primitive `Signal<i32..bool>` / `Computed<...>`)
  2. `Signal<T: Display + 'static>` -> `View::DynamicText`
  3. `Computed<T: Display + Clone + PartialEq + 'static>` -> `View::DynamicText`
  4. `Fn() -> R + 'static` (`R: Display`) -> `View::DynamicText`
- **Reactive `class:` & `style:`**:
  - `class:active={cond}` accepts `bool`, `Signal<bool>`, `Computed<bool>`, or `Fn() -> bool + 'static`.
  - `style:opacity={val}` / `style:background-color="red"` accepts `&'static str`, `String`, `Signal<String>`, `Computed<String>`, numeric signals/computeds (`Signal<N>`/`Computed<N>`), or closures returning `String`, `&'static str`, or a number (`Fn() -> String` / `Fn() -> &'static str` / `Fn() -> N`). Empty string omits the property. Bare numeric literals (`style:opacity=0.5`) are static text too.
- **Attributes**: `name={expr}` accepts literals, `&str`/`String`/`&String` (e.g. `title={&name}`), numbers and `char`, `bool`, `Option<A>`, `Signal<T: Display>`, `Computed<T: Display>`, and closures. `ElementBuilder::attr` accepts `&str`/`String`/`&String`, numbers/`char`, `bool`, `Option<A>`, `Signal<String>`/`Signal<bool>`, `Computed<String>`/`Computed<bool>`, the explicit numeric/`&'static str` signal shapes, and closures whose output implements `AttrOutput`; numeric or other `Display` `Signal<T>`/`Computed<T>` beyond those shapes are accepted only via `view!` or a closure. Bare numeric literals (`tabindex=0`, `data-x=1.5`, `maxlength=-1`) are accepted as static text, but only plain decimal — hex/suffixed forms (`0x10`, `1u8`) are compile errors (`numeric attribute literals must be plain decimal (e.g. \`0\`, \`1.5\`); use "..." or {expr} for other forms`); any other value after `=` gives `expected "string", number, or {expr} after =`. `Signal<String>`/`Computed<String>` stay `AttrValue::Bound` and `Signal<bool>`/`Computed<bool>` stay `AttrValue::BoundBool`; other reactive text uses `AttrValue::Dynamic`, a closure returning `bool` uses `AttrValue::DynamicBool`, and a static `bool` uses `AttrValue::StaticBool` (presence semantics: bare name or omitted). Builder closures returning a user `Display` type opt in with `impl AttrOutput for MyType {}`, re-exported as `lumivy::AttrOutput`. Literals plus at most one `class={expr}` merge into one `class` attribute; a bool-valued `class={..}` is a compile error pointing to `class:name={cond}`.
- **Two-way binding**: `bind:value={sig}` on `<input>`/`<textarea>`/`<select>` and `bind:checked={sig}` on `<input>`, sugar over `value`/`checked` plus `on:input`/`on:change` (`Signal<String>` / `Signal<bool>` only). For `bind:checked` the macro enforces `type="checkbox"` only when a literal `type` attribute is present — a raw-string literal counts too (`type=r#"checkbox"#`); with no literal `type` there is no type check. Builder equivalents: `ElementBuilder::bind_value` / `bind_checked`. A user `on:input`/`on:change` handler on the same element still runs, after the signal write.
- **Compile-time checks**: void elements (`area base br col embed hr img input link meta source track wbr`) with children, or an **unclosed** void element (an empty explicit closing tag such as `<br></br>` is accepted), duplicate attributes (`bind:value` counts as `value`; a second bare `class`, or a bare `class` next to a literal/`class={expr}`, is a duplicate `class={..}`), and `bind:` on a wrong element or with a wrong type are compile errors. Diagnostics point at the offending token (the duplicate attribute, void tag name, bad numeric literal, or unsupported expression), not the whole invocation. See [Syntax guide](syntax.md) section 12 for the exact messages.
- **Events**: `on:mount`, `on:click`, `on:input`, `on:submit`, `on:change`, `on:keydown`, `on:blur`, `on:focus` with fixed argument shapes, plus any other DOM event (`on:dragstart`, `on:drop`, `on:contextmenu`, `on:keyup`, ...) or custom event (`on:my-event`) with a `Fn(&Event)` handler. `Event` gives keys, modifiers, pointer position, drag data, `prevent_default()` and `stop_propagation()`; `current_event()` exposes it inside the fixed-shape handlers. Unknown names without `-` are compile errors. See [Syntax guide](syntax.md) section 5.
- **Refs**: `ref={node_ref}` or `node_ref={node_ref}`.
- **PascalCase components**: `<Card title="Hi"><p>"Body"</p></Card>` or `<ui::Box flag>{child}</ui::Box>` expands to a function call `Card("Hi", child).into()`.

## Builder API (`el`) & HTML Tag Helpers (`html::*`)

`el("button").class("btn").attr("type", "button").bound_bool_attr("disabled", sig).class_toggle("on", move || ok.get()).style_prop("color", move || c.get()).node_ref(nr).on_mount(|| ...).on_click(|| ...).on("contextmenu", |ev| ev.prevent_default()).child("OK").build()`

Tag shorthands live in `lumivy::html`: 110 functions, one per standard HTML element (`div`, `span`, `p`, `button`, `input`, `section`, `table`, ...). `script` and `style` are excluded because they hold code, not text; use `el("script")` for them (SSR writes their text unescaped), and `el("svg")`/`el("math")` for non-HTML tags. In the browser, `<svg>` and everything inside it (except the content of `<foreignObject>`) is created in the SVG namespace, including nodes that regions (`show`, `dyn_view`, `for_each`, ...) add later.

## Control Flow, Async, Errors & Portals

- **Conditional**: `show(cond, render)`, `show_or(cond, when_true, when_false)` — memoizes branch bool and disposes old branch `Scope` before removing DOM nodes.
- **Keyed lists**:
  - `for_each(items: Signal<Vec<T>>, key, render)`
  - `keyed_list(rows: Signal<Vec<Signal<T>>>, key, row)` — O(1) per-row updates; minimal DOM moves, preserves node identity and child state across reorders/inserts/deletes.
  - Static lists: `each(items, key, render)`, `fragment(...)`, `when(cond, f)`.
- **Dynamic subtree**: `dyn_view(|| ...)` — replaces subtree and disposes old child `Scope` on signal change.
- **Suspense**: `suspense(is_loading, fallback, content)` and `suspense_resource(resource, fallback, on_error, content)`. Async streaming: `suspense_future(future, fallback)` with `render_to_async_writer(&view, &mut async_writer).await`; see [streaming.md](streaming.md).
- **Error boundaries**:
  - `error_boundary(render, fallback)` — one boundary for both error styles. `render` returns a `View` or a `Result<View, E: Display>`; an `Err` reaches `fallback(message)` on every target, and on native/SSR a panic inside `render` is caught too. On `wasm32` (`panic = "abort"`) return a `Result`. The boundary is reactive: signals read in `render` re-run it and swap between content and fallback.
  - `try_view(Result<View, E>, fallback)` — one-shot helper for a `Result` you already have.
  - `error_boundary_reactive` is deprecated since 0.4; use `error_boundary`.
- **Portals**: `portal(target_selector, child)` — mounts `child` into `target_selector` (e.g. `"#modal-root"`, fallback `body`) on WASM and cleans it up on `Scope::dispose()`; renders nothing in SSR, the browser adds it during hydration.

## Server-Side Rendering (SSR)

`render_page(app)` also returns the title and meta tags the views set, see
[head.md](head.md).

- `render_to_string(&view) -> String` (pre-sizes buffer via `estimate_capacity`, escapes text/attrs, skips closing tags on void elements, merges `dyn_classes`/`dyn_styles`).
- `<textarea>` rule: an attribute named `value` on a `<textarea>` renders as text content, preceded by one newline (`<textarea>\n` + escaped value + children + `</textarea>`), because the HTML parser drops exactly one leading newline. This makes `bind:value` on a textarea correct in SSR.
- `render_to_writer(&view, &mut writer) -> std::io::Result<()>` (streaming writer, byte-identical output to `render_to_string`).
- `render_into_buf(&view, &mut String)` (appends into caller-owned reusable buffer).
- `render_to_async_writer(&view, &mut writer).await` streams the shell and resolved `suspense_future` chunks over `AsyncWrite`; see [streaming.md](streaming.md).
- `crates/lumivy-view/tests/ssr_alloc_count.rs` verifies a single allocation when rendering 100 dynamic nodes. See the [performance budget](perf-budget.md) for router and SSR measurements.
