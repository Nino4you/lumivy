# Lumivy syntax guide

`view!` builds a `View` tree. SSR renders it to a string. The browser renderer mounts or hydrates the same tree. Signals are `Copy` — capture by copy, do not clone. A signal read at build time is read once; a read inside a bound expression updates (one effect per reactive node or attribute).

**Contents** — [1 Quick start](#1-quick-start) · [2 What binds where](#2-what-binds-where) · [3 Children](#3-children) · [4 Attributes](#4-attributes) · [5 Events](#5-events) · [6 Forms](#6-forms) · [7 Lists](#7-lists) · [8 Conditionals](#8-conditionals) · [9 Components](#9-components) · [10 `class` and `style`](#10-class-and-style) · [11 Builder and `lumivy::html`](#11-builder-and-lumivyhtml) · [12 Pitfalls](#12-pitfalls) · [13 Recipes](#13-recipes)

Rust samples are doctests. Samples that must not compile use `compile_fail`.

## 1. Quick start

A counter is a signal, a text binding, and a click handler.

```rust
use lumivy::{render_to_string, signal, view};

let count = signal(0);
let v = view! {
    <div>
        <p>"Count: " {count}</p>
        <button type="button" on:click={move || count.update(|n| *n += 1)}>"Increment"</button>
    </div>
};
assert_eq!(
    render_to_string(&v),
    r#"<div><p>Count: 0</p><button type="button">Increment</button></div>"#
);

count.set(1);
assert_eq!(
    render_to_string(&v),
    r#"<div><p>Count: 1</p><button type="button">Increment</button></div>"#
);
```

SSR reads current signal values. In the browser, the text effect rewrites only that text node when `count` changes.

## 2. What binds where

**Children** — write `"text"` directly for fixed text, `{expr}` for a value:

| You write | Node kind | Updates |
| --- | --- | --- |
| `"text"` (no braces) | `View::StaticText` | No |
| `{"text"}`, `{&str}`, `{String}` | `View::Text` | No |
| `{age}` for `age: i32`, other numbers, `char` | `View::Text`, formatted once at build | No |
| `{Signal<String>}`, `{Computed<String>}` | `View::Dynamic` | Yes |
| `{Signal<T: Display>}`, `{Computed<T>}` | `View::DynamicText` | Yes |
| `{move \|\| expr}` where `expr: Display` | `View::DynamicText` | Yes, when a read signal changes |
| `{view}`, `{el(..).build()}`, a component call | `View::Element` (or the returned view) | Only inner bindings update |
| `{Option<View>}` | The inner view, or `View::Empty` for `None` | Inner bindings only |
| `{Vec<View>}` | `View::Fragment` | Inner bindings only |

`Computed<T>` here requires `T: Display + Clone + PartialEq + 'static`.

**Attributes** accept the same shapes, plus presence semantics for booleans (present or absent, never `="true"`/`"false"`):

| You write | Renders in SSR | Updates |
| --- | --- | --- |
| `title="lit"`, bare numeric literals (§4) | `title="lit"` | No |
| `disabled` (bare name) | `disabled=""` | No |
| `title={&str}`, `title={String}`, `title={&name}` for `name: String` | `title="value"` | No |
| `tabindex={3}`, `data-c={'x'}`, `tabindex={n}` | `tabindex="3"` | No |
| `disabled={true}` / `disabled={false}` | `disabled` / omitted | No |
| `title={None::<&str>}` / `title={Some("x")}` | Omitted / `title="x"` | No, unless the inner value is a signal |
| `title={sig}` for `Signal<String>` / `Computed<String>` | `title="current value"` | Yes |
| `disabled={sig}` for `Signal<bool>` / `Computed<bool>` | `disabled` if true, omitted if false | Yes |
| `title={sig}` for `Signal<T: Display>` / `Computed<T>` | `title="current value"` | Yes |
| `title={move \|\| format!(..)}` | Always present, even if empty | Yes |
| `disabled={move \|\| cond}` | `disabled` if true, omitted if false | Yes |

A bool-valued `class={..}` (`class={true}`, `class={sig}` for `Signal<bool>`) is a compile error pointing to `class:name={cond}` for toggles — see §10.

**Prefixed attributes:**

| Syntax | Takes | Effect |
| --- | --- | --- |
| `on:click={..}`, `on:mount`, `on:blur`, `on:focus`, `on:submit` | `Fn()` | Handler (§5) |
| `on:input={..}`, `on:change={..}`, `on:keydown={..}` | `Fn(String)` | Handler with value / change value / key |
| `on:<other>={..}` (`on:dragstart`, `on:contextmenu`, `on:my-event`, ...) | `Fn(&Event)` | Handler with the event (§5) |
| `bind:value={sig}` | `Signal<String>` | Two-way `value` on `<input>`/`<textarea>`/`<select>` (§6) |
| `bind:checked={sig}` | `Signal<bool>` | Two-way `checked` on `<input>` (§6) |
| `class:name={cond}` | `bool`, `Signal<bool>`, `Computed<bool>`, `Fn() -> bool` | Toggle class `name` (§10) |
| `style:prop={value}` | Literal, `Signal<String>`/`Computed<String>`, numeric signals, or a closure returning `String`, `&'static str`, or a number | One CSS property; empty string omits it (§10) |

## 3. Children

The builder's `.child(..)` accepts the same value shapes, numbers included (`el("p").child(items.len())` renders `2`).

```rust
use lumivy::{computed, render_to_string, signal, view, View};

fn badge(text: &str) -> View {
    view! { <span class="badge">{text}</span> }
}

let label = "World".to_string();
let name = signal("Ada".to_string());
let n = signal(2i32);
let doubled = computed(move || n.get() * 2);
let extra = view! { <b>"extra"</b> };
let opt = Some(view! { <i>"opt"</i> });
let rows: Vec<View> = vec![view! { <u>"a"</u> }];

let v = view! {
    <div>
        "lit"
        <p>{label}</p>
        <p>{name}</p>
        <p>{n}</p>
        <p>{doubled}</p>
        <p>{move || format!("n={}", n.get())}</p>
        {badge("new")}
        {extra}
        {opt}
        {rows}
    </div>
};
assert_eq!(render_to_string(&v), r#"<div>lit<p>World</p><p>Ada</p><p>2</p><p>4</p><p>n=2</p><span class="badge">new</span><b>extra</b><i>opt</i><u>a</u></div>"#);
```

## 4. Attributes

Shapes and rendering: §2. Notes on the underlying variants:

- `Signal<String>`/`Computed<String>` and `Signal<bool>`/`Computed<bool>` keep the fast paths `AttrValue::Bound` and `AttrValue::BoundBool`; other reactive text uses `AttrValue::Dynamic`, a closure returning `bool` uses `AttrValue::DynamicBool`, and a static `bool` uses `AttrValue::StaticBool`.

```rust
use lumivy::{render_to_string, view};

let who = "hi";
let owned = "own".to_string();

let v = view! { <div title="lit" data-who={who} data-owned={owned} disabled>"x"</div> };
assert_eq!(
    render_to_string(&v),
    r#"<div title="lit" data-who="hi" data-owned="own" disabled="">x</div>"#
);
```

```rust
use lumivy::{render_to_string, view};

let n = 3i32;
let ch = 'x';

let v = view! { <div tabindex={n} data-ch={ch} hidden={true} data-off={false}>"x"</div> };
assert_eq!(
    render_to_string(&v),
    r#"<div tabindex="3" data-ch="x" hidden>x</div>"#
);
```

```rust
use lumivy::{computed, render_to_string, signal, view};

let title = signal("hi".to_string());
let count = signal(2i32);
let doubled = computed(move || count.get() * 2);
let off = signal(false);

let v = view! {
    <button
        type="button"
        title={title}
        tabindex={count}
        data-double={doubled}
        data-label={move || format!("n={}", count.get())}
        disabled={off}
    >"x"</button>
};
assert_eq!(render_to_string(&v), r#"<button type="button" title="hi" tabindex="2" data-double="4" data-label="n=2">x</button>"#);

count.set(3);
assert_eq!(render_to_string(&v), r#"<button type="button" title="hi" tabindex="3" data-double="6" data-label="n=3">x</button>"#);
```

```rust
use lumivy::{render_to_string, signal, view};

let off = signal(false);
let v = view! {
    <div hidden={move || off.get()} data-on={off}>"x"</div>
};
assert_eq!(render_to_string(&v), "<div>x</div>");

off.set(true);
assert_eq!(render_to_string(&v), "<div hidden data-on>x</div>");
```

### Bare numeric attribute literals

`tabindex=0`, `data-x=1.5`, and `maxlength=-1` (no braces) are accepted as static text — the same applies after `style:` (`style:opacity=0.5`). Only plain decimal is allowed: hex (`0x10`), octal/binary, and suffixed forms (`1u8`, `1.5f32`) are compile errors, pointed at the literal token:

```rust
use lumivy::{render_to_string, view};

let v = view! { <input tabindex=0 cols=3 maxlength=-1 /> };
assert_eq!(render_to_string(&v), r#"<input tabindex="0" cols="3" maxlength="-1">"#);

let v = view! { <div data-x=1.5 style:opacity=0.5></div> };
assert_eq!(render_to_string(&v), r#"<div data-x="1.5" style="opacity:0.5"></div>"#);
```

```rust,compile_fail
use lumivy::{render_to_string, view};

let v = view! { <div tabindex=0x10></div> };
assert_eq!(render_to_string(&v), "");
```

```text
numeric attribute literals must be plain decimal (e.g. `0`, `1.5`); use "..." or {expr} for other forms
```

Any other value form after `=` is rejected with `expected "string", number, or {expr} after =`:

```rust,compile_fail
use lumivy::{render_to_string, view};

let v = view! { <div title=foo></div> };
assert_eq!(render_to_string(&v), "");
```

```text
expected "string", number, or {expr} after =
```

```rust
use lumivy::{el, render_to_string, view};

let name = "Ada".to_string();

// `&String` works in both spellings; the value is read at build time.
let v = view! { <div title={&name}>"x"</div> };
assert_eq!(render_to_string(&v), r#"<div title="Ada">x</div>"#);

let v = el("div").attr("title", &name).child("x").build();
assert_eq!(render_to_string(&v), r#"<div title="Ada">x</div>"#);
```

## 5. Events

Eight events: `on:mount` (after attach, once), `on:click`, `on:input`, `on:submit` (browser renderer calls `preventDefault()` first), `on:change`, `on:keydown`, `on:blur`, `on:focus`. Builder methods drop the colon (`on_mount`, `on_click`/`onclick`, `on_input`/`oninput`, `on_submit`/`onsubmit`, `on_change`, `on_keydown`, `on_blur`, `on_focus`); argument shapes are in §2. Handlers are stored on the `Element`, so a native test can take one from the tree and call it:

```rust
use lumivy::{render_to_string, signal, view, View};

let clicks = signal(0);
let text_in = signal(String::new());

let v = view! {
    <form on:submit={move || clicks.update(|n| *n += 1)}>
        <input on:input={move |s| text_in.set(s)} />
        <button type="button" on:click={move || clicks.update(|n| *n += 1)}>"Go"</button>
    </form>
};
assert_eq!(render_to_string(&v), r#"<form><input><button type="button">Go</button></form>"#);

let View::Element(form) = &v else { panic!("expected form") };
form.on_submit.as_ref().unwrap()();
assert_eq!(clicks.get_untracked(), 1);

let View::Element(input) = &form.children[0] else { panic!("expected input") };
input.on_input.as_ref().unwrap()("abc".to_string());
assert_eq!(text_in.get_untracked(), "abc");

let View::Element(btn) = &form.children[1] else { panic!("expected button") };
btn.on_click.as_ref().unwrap()();
assert_eq!(clicks.get_untracked(), 2);
```

### Other DOM events and the `Event` type

Every other DOM event works as `on:<name>` with a handler that takes `&Event`: drag and drop (`on:dragstart`, `on:dragover`, `on:drop`, ...), `on:contextmenu`, `on:dblclick`, `on:keyup`, `on:pointerdown`, `on:wheel`, `on:paste`, media and animation events, and so on. A name containing `-` (`on:my-event`) is a custom event. Any other unknown name, such as a typo like `on:clik`, is a compile error. The macro suggests common corrections such as `on:click` and shows the handler signature when the closure takes the wrong number of arguments. The builder form is `.on("dragstart", |ev| ..)`.

`Event` reads the browser event on demand: `key()`, `code()`, `ctrl_key()`, `shift_key()`, `alt_key()`, `meta_key()`, `client_x()`, `client_y()`, `button()`, `value()`, `checked()`, `data(format)` / `set_data(format, data)` (drag data), `prevent_default()`, `stop_propagation()` and `event_type()`. For anything else, `raw()` returns the `web_sys::Event` in the browser (`ev.raw().and_then(|r| r.downcast_ref::<web_sys::Event>())`).

The fixed-signature handlers above (`on:click`, `on:keydown`, ...) keep their shapes. Inside them, `current_event()` returns the event being handled, e.g. for modifiers or `prevent_default()`. Outside a handler it is `None`. Calling `stop_propagation()` in an `on:click` also stops outer Lumivy click handlers.

```rust
use lumivy::{current_event, render_to_string, signal, view};

let dragged = signal(String::new());
let saved = signal(false);

let v = view! {
    <ul>
        <li draggable="true" on:dragstart={move |ev| ev.set_data("text/plain", "row-1")}>"Row 1"</li>
        <li on:dragover={|ev| ev.prevent_default()}
            on:drop={move |ev| dragged.set(ev.data("text/plain").unwrap_or_default())}>"Drop here"</li>
        <li on:contextmenu={|ev| ev.prevent_default()}>"No menu"</li>
        <input on:keydown={move |key| {
            let ctrl = current_event().is_some_and(|ev| ev.ctrl_key());
            if ctrl && key == "s" { saved.set(true) }
        }} />
    </ul>
};
// SSR ignores handlers.
assert_eq!(
    render_to_string(&v),
    r#"<ul><li draggable="true">Row 1</li><li>Drop here</li><li>No menu</li><input></ul>"#
);
```

In native tests, build an `Event` from your own `EventSource` (every method has a default) and call the handler from `Element::events`.

## 6. Forms

### Two-way binding with `bind:`

`bind:value={sig}` writes the signal to `value` and each input event back; `bind:checked={sig}` writes it to the `checked` attribute and property and on each `change` event sets it from the checkbox's real `checked` state.

Limits:

- `bind:value` takes `Signal<String>` only (a `Computed` fails the type check) and works on `<input>`, `<textarea>` and `<select>`. On a `<textarea>` it takes its content from the signal; do not also write children.
- `bind:checked` works on `<input>` only. The macro enforces `type="checkbox"` only when a literal `type` attribute is present: a literal `type="radio"` is rejected, but with no literal `type` attribute there is no type check. A raw-string literal type also counts — `type=r#"checkbox"#` is accepted as `"checkbox"`.
- If the element also has `on:input` (or `on:change` for `bind:checked`), the signal is written first, then your handler runs with the same value.

```rust
use lumivy::{render_to_string, signal, view, View};

let name = signal("Ada".to_string());
let seen = signal(String::new());

let v = view! {
    <input type="text" bind:value={name} on:input={move |s| seen.set(s.clone())} />
};
assert_eq!(render_to_string(&v), r#"<input type="text" value="Ada">"#);

let View::Element(inp) = &v else { panic!("expected input") };
inp.on_input.as_ref().unwrap()("Bob".to_string());
assert_eq!(name.get_untracked(), "Bob");
assert_eq!(seen.get_untracked(), "Bob");
```

```rust
use lumivy::{render_to_string, signal, view, View};

let bio = signal("hi".to_string());
let agree = signal(true);

let v = view! {
    <div>
        <textarea bind:value={bio}></textarea>
        <input type="checkbox" bind:checked={agree} />
    </div>
};
assert_eq!(
    render_to_string(&v),
    "<div><textarea>\nhi</textarea><input type=\"checkbox\" checked></div>"
);

let View::Element(root) = &v else { panic!("expected div") };
let View::Element(box_el) = &root.children[1] else { panic!("expected input") };
box_el.on_change.as_ref().unwrap()(String::new());
assert!(!agree.get_untracked());
```

On `<textarea>`, SSR renders the `value` as text content, preceded by one newline. The HTML parser drops one leading newline in a textarea, so a value that starts with a newline survives.

On `<select>`, `value` (bound or plain) picks the option: SSR marks the first `<option>` whose `value` (or, without one, its text) matches as `selected`, and the browser keeps the selection in sync when options are added later, e.g. after loading them.

```rust
use lumivy::{for_each, render_to_string, signal, view};

let choice = signal("b".to_string());
let options = signal(vec!["a", "b"]);

let v = view! {
    <select bind:value={choice}>
        {for_each(options, |o| *o, |o| view! { <option value={o}>{o}</option> })}
    </select>
};
assert_eq!(
    render_to_string(&v),
    r#"<select value="b"><option value="a">a</option><option value="b" selected>b</option></select>"#
);
```

```rust
use lumivy::{render_to_string, signal, view};

let agree = signal(true);

// A raw-string literal `type` counts as the literal `"checkbox"`.
let v = view! { <input type=r#"checkbox"# bind:checked={agree} /> };
assert_eq!(render_to_string(&v), r#"<input type="checkbox" checked>"#);
```

### The long form

`bind:value` is sugar for the long form — a bound `value` plus `on:input={move |s| name.set(s)}` — which works without `bind:` and is the form to use when you transform the value on the way in.

## 7. Lists

Three list helpers. Pick by where the data lives.

| Helper | Data | When to use |
| --- | --- | --- |
| `for_each(items, key, render)` | `Signal<Vec<T>>`, `T: Clone` | The list changes at runtime and rows are plain values. Only new keys render. Removed rows dispose their subtree. Reorders move DOM nodes. |
| `keyed_list(rows, key, row)` | `Signal<Vec<Signal<T>>>` | Each row owns its own signal. Editing one row updates only that row. The list reconciler does not run. |
| `each(items, key, render)` | Any iterator, built once | A static list. Built once at view construction. No updates. |

Keys give a row its identity across renders. A key is never rendered. Keys must be unique within one list.

```rust
use lumivy::{for_each, render_to_string, signal, view};

let items = signal(vec![1u64, 2]);

let v = view! {
    <ul>{for_each(items, |&x| x, |x| view! { <li>{x.to_string()}</li> })}</ul>
};
assert_eq!(render_to_string(&v), "<ul><li>1</li><li>2</li></ul>");

items.update(|v| v.push(3));
assert_eq!(render_to_string(&v), "<ul><li>1</li><li>2</li><li>3</li></ul>");
```

```rust
use lumivy::{keyed_list, render_to_string, signal, view};

let rows = signal(vec![signal("First".to_string()), signal("Second".to_string())]);

let v = view! {
    <ul>{keyed_list(rows, |s| s.clone(), |row| view! { <li>{row}</li> })}</ul>
};
assert_eq!(render_to_string(&v), "<ul><li>First</li><li>Second</li></ul>");

rows.with_untracked(|list| list[0].set("Renamed".to_string()));
assert_eq!(render_to_string(&v), "<ul><li>Renamed</li><li>Second</li></ul>");
```

```rust
use lumivy::{each, render_to_string, view};

let v = view! {
    <ul>{each(["a", "b"], |x| *x, |x| view! { <li>{x}</li> })}</ul>
};
assert_eq!(render_to_string(&v), "<ul><li>a</li><li>b</li></ul>");
```

## 8. Conditionals

| Helper | Condition | Use |
| --- | --- | --- |
| `show(cond, render)` | `Fn() -> bool` closure | Reactive. Mounts the branch when true, removes and disposes it when false. |
| `show_or(cond, when_true, when_false)` | `Fn() -> bool` closure | Reactive. Two branches, same disposal rules. |
| `when(cond, render)` | Plain `bool`, evaluated at build time | Static. Returns `Option<View>`. Use inside `view!` for a one-time choice. |

```rust
use lumivy::{render_to_string, show, show_or, signal, view, when};

let logged_in = signal(false);

let v = view! {
    <div>
        {show(move || logged_in.get(), || view! { <span>"Welcome"</span> })}
        {show_or(
            move || logged_in.get(),
            || view! { <button>"Logout"</button> },
            || view! { <button>"Login"</button> },
        )}
        {when(true, || view! { <span>"always"</span> })}
    </div>
};
assert_eq!(render_to_string(&v), "<div><button>Login</button><span>always</span></div>");

logged_in.set(true);
assert_eq!(render_to_string(&v), "<div><span>Welcome</span><button>Logout</button><span>always</span></div>");
```

## 9. Components

A component is a function that returns a `View`. Name it in PascalCase, put `#[component]` on it and use it as a tag. Props are matched to the parameters by name, in any order. An unknown, missing or repeated prop is a compile error at that prop.

```rust
use lumivy::{component, render_to_string, view, View};

#[component]
fn Badge(label: &str, #[prop(default = 1)] level: u8) -> View {
    view! { <span class="badge">{label}{level}</span> }
}

#[component]
fn Card(
    title: &str,
    #[prop(optional)] note: Option<String>,
    #[prop(default)] children: View,
) -> View {
    view! {
        <section class="card">
            <h2>{title}</h2>
            {note.map(|n| view! { <small>{n}</small> })}
            {children}
        </section>
    }
}

let v = view! {
    <Card note={"New".to_string()} title="Hi">
        <Badge level=2 label="Neu" />
        <Badge label="Alt" />
    </Card>
};
assert_eq!(render_to_string(&v), r#"<section class="card"><h2>Hi</h2><small>New</small><span class="badge">Neu2</span><span class="badge">Alt1</span></section>"#);
```

| Parameter | Left out | Given |
| --- | --- | --- |
| `n: T` | compile error | passed as is |
| `#[prop(default)] n: T` | `T::default()` | passed as is |
| `#[prop(default = expr)] n: T` | `expr`, evaluated on every call | passed as is |
| `#[prop(optional)] n: Option<T>` | `None` | wrapped in `Some`: pass a `T` |
| `#[prop(into)] n: T` | | converted with `.into()`, can be combined: `#[prop(optional, into)]` |

- A literal passes a Rust value (`label="Neu"` is a `&str`), `title={name}` passes the expression and a bare `open` passes `true`. `aria-label` sets the parameter `aria_label`.
- The content of the tag goes to the parameter `children: View`. Without that parameter content is an error. Use `#[prop(default)]` or `#[prop(optional)]` to allow a self-closing tag.
- To forward an `Option` you already have, use `#[prop(default)] n: Option<T>`.
- The tag becomes a plain function call, so named props and defaults cost nothing at run time. Closures infer their argument types from the signature, also for `impl Fn(..)` parameters. Prop expressions run in signature order.
- `default = expr` needs a parameter type without generic parameters of the function. Names in `expr` are looked up where the component is defined.
- Doc comments on parameters are allowed and become a "Props" list in rustdoc.
- `#[component]` also defines a hidden macro with the component's name, and with `default = expr` a hidden type. A struct or enum of the same name in the same module then conflicts. Older compilers such as Rust 1.81 also reject a component that has the same name as one from a `*` import in its module.
- Paths work too: `<ui::Card title="Hi" />`. A component must be an item, not a local variable. Insert the result of a closure with `{render()}`.

### Without `#[component]`

A plain function works as a tag as well, but its props are positional: they are passed in written order, their names are ignored and the content becomes the last argument. Swapped props go unnoticed, so a tag with two or more of them gives a deprecation warning. Associated functions such as `<Panel::Header />` are always called this way, without the warning, because `#[component]` works on free functions only.

## 10. `class` and `style`

Forms and value shapes: §2. Merge rules: several `class="…"` literals merge (`class="a" class="b"` → `class="a b"`), and at most one `class={expr}` may follow them, its value appended after the literals. In the browser, a dynamic `class={..}` write replaces the whole `class` attribute and a dynamic `style={..}` write replaces the whole `style` attribute, but `lumivy-web` re-applies the current `class:` toggles and `style:` props after each such update — the two forms compose (see Pitfalls).

```rust
use lumivy::{render_to_string, signal, view};

let active = signal(true);
let opacity = signal("0.8".to_string());

let v = view! {
    <div
        class="base"
        class:active={active}
        style:color="red"
        style:opacity={opacity}
    >"ok"</div>
};
assert_eq!(
    render_to_string(&v),
    r#"<div class="base active" style="color:red;opacity:0.8">ok</div>"#
);

active.set(false);
assert_eq!(
    render_to_string(&v),
    r#"<div class="base" style="color:red;opacity:0.8">ok</div>"#
);
```

A bool-valued `class={..}` — `class={true}`, `class={sig}` for `Signal<bool>`/`Computed<bool>`, or a closure returning `bool` — is a compile error pointing to `class:name={cond}` for a toggle:

```rust,compile_fail
use lumivy::{render_to_string, signal, view};

let on = signal(true);
let v = view! { <div class={on}>"x"</div> };
assert_eq!(render_to_string(&v), "");
```

```text
error[E0277]: the trait bound `&&&&...: __ClassExprMustProduceTextUseClassNameCondToToggle` is not satisfied
```

In the builder, `.class(..)` and `.attr("class", ..)` merge into one `class` attribute — empty pieces add no spaces — so the builder never emits two.

```rust
use lumivy::{el, render_to_string, view};

let v = el("p").class("lit").attr("class", "").class("b").build();
assert_eq!(render_to_string(&v), r#"<p class="lit b"></p>"#);

let v = view! { <p style:z-index={3} style:flex-grow={1.5}>"x"</p> };
assert_eq!(render_to_string(&v), r#"<p style="z-index:3;flex-grow:1.5">x</p>"#);
```

## 11. Builder and `lumivy::html`

`view!` is the short form. The builder is plain Rust calls. Both build the same `View` tree.

`el("div")` starts a builder for any tag. `lumivy::html::{div, span, ...}` has one function per HTML element. Each returns an `ElementBuilder` for that tag.

```rust
use lumivy::{html, render_to_string, signal, view, View};

let name = signal("Ada".to_string());

let v: View = html::div()
    .class("wrap")
    .attr("title", name)
    .child(html::p().child("Hello").build())
    .build();
assert_eq!(
    render_to_string(&v),
    r#"<div class="wrap" title="Ada"><p>Hello</p></div>"#
);

let v2 = view! { <div class="wrap" title={name}><p>"Hello"</p></div> };
assert_eq!(render_to_string(&v2), render_to_string(&v));
```

A glob import (`use lumivy::html::*;`) works, but put it inside a function body: at module level of a binary, `fn main` shadows `html::main` and names like `link`/`option`/`i` clash with locals.

What `.attr(name, value)` accepts:

| Value passed to `attr` | Variant |
| --- | --- |
| `&str`, `String` | `AttrValue::Static` |
| `Signal<String>`, `Computed<String>` | `AttrValue::Bound` |
| `Signal<bool>`, `Computed<bool>` | `AttrValue::BoundBool` |
| `bool` | `AttrValue::StaticBool` |
| `Option<A>` where `A` is accepted above | `A`'s variant, or omitted for `None` |
| Numbers (`i8`..`i128`, `u8`..`u128`, `usize`, `isize`, `f32`, `f64`), `char` | `AttrValue::Static` |
| `Signal<N>`, `Computed<N>` for a number type `N`, `Signal<&'static str>`, `Computed<&'static str>` | `AttrValue::Dynamic` |
| `Fn() -> R` where `R` is a text type with `AttrOutput` | `AttrValue::Dynamic` |
| `Fn() -> bool` | `AttrValue::DynamicBool` |

What `.attr` does not accept:

- `Signal<T>` or `Computed<T>` for an arbitrary user type `T: Display`. The builder has no blanket conversion for it. Use a closure: `.attr("title", move || sig.get().to_string())`, or use `view!`, which accepts it directly.
- A closure returning a user `Display` type, unless you opt in with `impl AttrOutput for MyType {}`. In `view!` no opt-in is needed. `AttrOutput` is re-exported as `lumivy::AttrOutput`:

```rust
use lumivy::{html, render_to_string, AttrOutput, View};

struct Badge(u8);

impl std::fmt::Display for Badge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "badge-{}", self.0)
    }
}

impl AttrOutput for Badge {}

let v: View = html::div().attr("data-badge", move || Badge(3)).child("x").build();
assert_eq!(render_to_string(&v), r#"<div data-badge="badge-3">x</div>"#);
```

```rust
use lumivy::{html, render_to_string, signal, View};

let count = signal(2i32);

let v: View = html::div()
    .attr("tabindex", 3)
    .attr("title", move || format!("n={}", count.get()))
    .attr("data-name", Some("x"))
    .attr("hidden", false)
    .child(html::strong().child("Hi").build())
    .build();
assert_eq!(
    render_to_string(&v),
    r#"<div tabindex="3" title="n=2" data-name="x"><strong>Hi</strong></div>"#
);
```

The builder equivalents of `bind:value` and `bind:checked` are `bind_value(sig)` and `bind_checked(sig)`.

```rust
use lumivy::{html, render_to_string, signal, View};

let name = signal("Ada".to_string());

let field: View = html::input()
    .attr("type", "text")
    .bind_value(name)
    .build();
assert_eq!(render_to_string(&field), r#"<input type="text" value="Ada">"#);
```

`lumivy::html` covers 110 elements: `a`, `abbr`, `address`, `area`, `article`, `aside`, `audio`, `b`, `base`, `bdi`, `bdo`, `blockquote`, `body`, `br`, `button`, `canvas`, `caption`, `cite`, `code`, `col`, `colgroup`, `data`, `datalist`, `dd`, `del`, `details`, `dfn`, `dialog`, `div`, `dl`, `dt`, `em`, `embed`, `fieldset`, `figcaption`, `figure`, `footer`, `form`, `h1` to `h6`, `head`, `header`, `hgroup`, `hr`, `html`, `i`, `iframe`, `img`, `input`, `ins`, `kbd`, `label`, `legend`, `li`, `link`, `main`, `map`, `mark`, `menu`, `meta`, `meter`, `nav`, `noscript`, `object`, `ol`, `optgroup`, `option`, `output`, `p`, `picture`, `pre`, `progress`, `q`, `rp`, `rt`, `ruby`, `s`, `samp`, `search`, `section`, `select`, `slot`, `small`, `source`, `span`, `strong`, `sub`, `summary`, `sup`, `table`, `tbody`, `td`, `template`, `textarea`, `tfoot`, `th`, `thead`, `time`, `title`, `tr`, `track`, `u`, `ul`, `var`, `video`, `wbr`.

Excluded: `script` and `style`. They hold code, not text. `svg` and `math` are not HTML elements. Use `el("script")` or `el("svg")` for those tags. See Pitfalls.

## 12. Pitfalls

Macro diagnostics point at the offending token — the second `id="b"`, the void tag name, a duplicate `class={..}`/`class`, the hex literal, or the unsupported `{expr}` — not at the whole `view!` invocation.

### Void elements: no children; an unclosed void element is an error

Void elements are `area`, `base`, `br`, `col`, `embed`, `hr`, `img`, `input`, `link`, `meta`, `source`, `track`, `wbr`. Write them self-closed: `<br />`, `<img src="a.png" />`. An empty explicit close (`<br></br>`) also compiles; an **unclosed** void element (`<img src="a.png">` with no `/>` and no closing tag) is a compile error, as is any content inside one:

```rust,compile_fail
use lumivy::{render_to_string, view};

let v = view! { <br>"x"</br> };
assert_eq!(render_to_string(&v), "");
```

```text
void element `<br>` cannot have children: write `<br />` and move the content outside
```

```rust,compile_fail
use lumivy::{render_to_string, view};

let v = view! { <div><img src="a.png"></div> };
assert_eq!(render_to_string(&v), "");
```

```text
void element `<img>` must be self-closed: end the tag with `/>`
```

### Duplicate attributes

An attribute name may appear once per element. `bind:value` counts as `value`, and `bind:checked` counts as `checked`. `class:` and `style:` names count with their prefix. The one exception is `class`: any number of literals plus at most one `class={expr}` merge into one attribute. A bare `class` is neither a mergeable literal nor the one `{expr}` — it occupies the `class={..}` slot alone, so a second bare `class`, or a bare `class` next to a literal/`{expr}`, is the duplicate-`class={..}` error below (a single bare `class` renders `class=""`).

```rust,compile_fail
use lumivy::{render_to_string, view};

let v = view! { <div id="a" id="b">"x"</div> };
assert_eq!(render_to_string(&v), "");
```

```text
duplicate attribute `id` on `<div>`
```

```rust,compile_fail
use lumivy::{render_to_string, signal, view};

let a = signal("a".to_string());
let b = signal("b".to_string());
let v = view! { <p class={a} class={b}>"x"</p> };
assert_eq!(render_to_string(&v), "");
```

```text
duplicate `class={..}` on `<p>`: use one expression, or `class:name={cond}` per toggled class
```

```rust,compile_fail
use lumivy::{render_to_string, view};

let v = view! { <p class class>"x"</p> };
assert_eq!(render_to_string(&v), "");
```

```text
duplicate `class={..}` on `<p>`: use one expression, or `class:name={cond}` per toggled class
```

### `bind:` on the wrong element or with the wrong type

```rust,compile_fail
use lumivy::{render_to_string, signal, view};

let s = signal("x".to_string());
let v = view! { <section bind:value={s}>"x"</section> };
assert_eq!(render_to_string(&v), "");
```

```text
`bind:value` is only supported on `<input>`, `<textarea>` and `<select>`, not `<section>`
```

```rust,compile_fail
use lumivy::{render_to_string, signal, view};

let s = signal(false);
let v = view! { <div bind:checked={s}>"x"</div> };
assert_eq!(render_to_string(&v), "");
```

```text
`bind:checked` is only supported on `<input type="checkbox">`, not `<div>`
```

```rust,compile_fail
use lumivy::{render_to_string, signal, view};

let s = signal(false);
let v = view! { <input type="radio" bind:checked={s} /> };
assert_eq!(render_to_string(&v), "");
```

```text
`bind:checked` is only supported on `<input type="checkbox">`
```

```rust,compile_fail
use lumivy::{render_to_string, signal, view};

let s = signal(3i32);
let v = view! { <input bind:value={s} /> };
assert_eq!(render_to_string(&v), "");
```

```text
error[E0308]: mismatched types: expected `Signal<String>`, found `Signal<i32>`
```

### Unsupported attribute type

Only the shapes in the attribute table convert. Anything else is a type error at the expression.

```rust,compile_fail
use lumivy::{render_to_string, view};

let bytes: Vec<u8> = vec![1, 2];
let v = view! { <div title={bytes}>"x"</div> };
assert_eq!(render_to_string(&v), "");
```

```text
error[E0599]: the method `__lumivy_into_attr` exists for reference `&&&&lumivy_view::__AttrWrap<Vec<u8>>`, but its trait bounds were not satisfied: method cannot be called on `&&&&lumivy_view::__AttrWrap<Vec<u8>>` due to unsatisfied trait bounds
```

### Reactive `Option` in an attribute

Reactive `Option<T>` attributes (`Signal<Option<T>>`, `Computed<Option<T>>`, or `move || opt.get()` returning `Option<T: Display>`) set the attribute when `Some(v)` and omit or remove it when `None`. In the builder API, pass `Signal<Option<T>>` / `Computed<Option<T>>` directly to `.attr(name, sig)` or use `.attr_opt(name, move || ...)`.

```rust
use lumivy::{render_to_string, signal, view};

let opt = signal(None::<&'static str>);

let v = view! { <div title={opt}>"x"</div> };
assert_eq!(render_to_string(&v), "<div>x</div>");

opt.set(Some("hi"));
assert_eq!(render_to_string(&v), r#"<div title="hi">x</div>"#);

let v = view! { <div title={move || opt.get()}>"x"</div> };
assert_eq!(render_to_string(&v), r#"<div title="hi">x</div>"#);

opt.set(None);
assert_eq!(render_to_string(&v), "<div>x</div>");
```

### `aria-*` booleans serialize to `"true"` and `"false"`

Standard HTML boolean attributes (`disabled`, `checked`, `hidden`, `open`) use presence semantics: `true` renders the bare attribute name, `false` omits it. `aria-*` attributes are enumerated strings, so `bool`, `Signal<bool>`, `Computed<bool>`, and `Fn() -> bool` serialize to `"true"` and `"false"`. Pass `Option<bool>` (or `None::<&str>`) when an `aria-*` attribute should be omitted completely.

```rust
use lumivy::{render_to_string, signal, view};

let open = signal(true);

let v = view! { <div aria-hidden={true} aria-expanded={open} aria-label={None::<&str>}>"x"</div> };
assert_eq!(
    render_to_string(&v),
    r#"<div aria-hidden="true" aria-expanded="true">x</div>"#
);

open.set(false);
assert_eq!(
    render_to_string(&v),
    r#"<div aria-hidden="true" aria-expanded="false">x</div>"#
);
```

### Reactive `class={..}` and `style={..}` preserve `class:` toggles and `style:` props in the browser

SSR merges a reactive `class={..}` value with `class:` toggles into one attribute, and merges a reactive `style={..}` value with `style:` props into one `style` attribute. In the browser, setting a dynamic `class` or `style` attribute replaces the whole attribute, but `lumivy-web` tracks the active `class:` toggles and `style:` props (`DynClassState` / `DynStyleState`) and re-applies the current ones after every dynamic attribute update. Both forms therefore compose: the reactive expression supplies the base value and the toggles/props remain applied. The same applies to a dynamic `style={..}` with `style:prop={val}` props; empty toggle/prop values are not re-applied.

```rust
use lumivy::{render_to_string, signal, view};

let extra = signal("dyn".to_string());
let active = signal(true);

let v = view! { <div class={extra} class:active={active}>"x"</div> };
assert_eq!(render_to_string(&v), r#"<div class="dyn active">x</div>"#);
extra.set("next".to_string());
assert_eq!(render_to_string(&v), r#"<div class="next active">x</div>"#);
```

In the browser, updating `extra` rewrites the base `class` and then re-applies the current `active` toggle, so the element ends up with both the new value and `active` while the toggle is true, and with just the new value once it is false.

### `<script>` and `<style>` text is not escaped

`<script>`/`<style>` are raw-text elements: browsers do not decode entities in them. SSR therefore writes their text as is and only neutralizes sequences that would end the element early (`</script`, `<!--`, `</style`). That keeps the HTML intact but does not make untrusted input safe: never build JavaScript or CSS from user data.

```rust
use lumivy::{el, render_to_string};

let v = el("script").child("if (a < b && c) { x = \"y\"; }").build();
assert_eq!(
    render_to_string(&v),
    r#"<script>if (a < b && c) { x = "y"; }</script>"#
);
```

### Reading a signal outside a closure is not reactive

`{n.get()}` reads once, when the view is built, and `view!` emits a deprecation warning pointing at `.get()`. Pass `{n}` or `{move || n.get()}` for live bindings, or call `.get_untracked()` when a one-time snapshot is intentional.

```rust
use lumivy::{render_to_string, signal, view};

let n = signal(1);

let snapshot = view! { <p>{n.get_untracked().to_string()}</p> };
assert_eq!(render_to_string(&snapshot), "<p>1</p>");

n.set(2);
assert_eq!(render_to_string(&snapshot), "<p>1</p>");

let bound = view! { <p>{move || n.get()}</p> };
assert_eq!(render_to_string(&bound), "<p>2</p>");
```

## 13. Recipes

### Controlled text field with a validation message

`bind:value` owns the field. A `Computed` owns the validity. `show_or` renders exactly one branch.

```rust
use lumivy::{computed, render_to_string, show_or, signal, view};

let name = signal(String::new());
let valid = computed(move || !name.get().trim().is_empty());

let v = view! {
    <form on:submit={move || {}}>
        <label>"Name"
            <input type="text" bind:value={name} />
        </label>
        {show_or(
            move || !valid.get(),
            || view! { <p role="alert">"Name is required"</p> },
            || view! { <p>"OK"</p> },
        )}
        <button type="submit">"Save"</button>
    </form>
};
assert_eq!(render_to_string(&v), r#"<form><label>Name<input type="text" value=""></label><p role="alert">Name is required</p><button type="submit">Save</button></form>"#);

name.set("Ada".to_string());
assert_eq!(render_to_string(&v), r#"<form><label>Name<input type="text" value="Ada"></label><p>OK</p><button type="submit">Save</button></form>"#);
```

### Todo list with add and remove

The list is one `Signal<Vec<(u64, String)>>`. `for_each` keys rows by id. The add and remove handlers only mutate the signal. Row identity and per-row effects are preserved across changes.

```rust
use lumivy::{for_each, render_to_string, signal, view};

let draft = signal(String::new());
let todos = signal(vec![(1u64, "Write docs".to_string())]);

let v = view! {
    <div>
        <input type="text" bind:value={draft} />
        <button
            type="button"
            on:click={move || {
                let text = draft.get_untracked();
                if !text.is_empty() {
                    let id = todos.with_untracked(|t| t.iter().map(|(id, _)| *id).max().unwrap_or(0) + 1);
                    todos.update(|t| t.push((id, text)));
                    draft.set(String::new());
                }
            }}
        >"Add"</button>
        <ul>
            {for_each(todos, |t| t.0, move |t| {
                let id = t.0;
                view! {
                    <li>
                        {t.1}
                        <button
                            type="button"
                            on:click={move || todos.update(|list| list.retain(|(i, _)| *i != id))}
                        >"Remove"</button>
                    </li>
                }
            })}
        </ul>
    </div>
};
assert_eq!(
    render_to_string(&v),
    r#"<div><input type="text" value=""><button type="button">Add</button><ul><li>Write docs<button type="button">Remove</button></li></ul></div>"#
);

todos.update(|t| t.retain(|(id, _)| *id != 1));
assert_eq!(
    render_to_string(&v),
    r#"<div><input type="text" value=""><button type="button">Add</button><ul></ul></div>"#
);
```

### Tab bar with `class:active`

One signal holds the active tab. Each button toggles its own class with a closure.

```rust
use lumivy::{render_to_string, signal, view};

let tab = signal("Home");

let v = view! {
    <nav>
        <button type="button" class:active={move || tab.get() == "Home"} on:click={move || tab.set("Home")}>"Home"</button>
        <button type="button" class:active={move || tab.get() == "Settings"} on:click={move || tab.set("Settings")}>"Settings"</button>
    </nav>
};
assert_eq!(
    render_to_string(&v),
    r#"<nav><button type="button" class="active">Home</button><button type="button">Settings</button></nav>"#
);

tab.set("Settings");
assert_eq!(
    render_to_string(&v),
    r#"<nav><button type="button">Home</button><button type="button" class="active">Settings</button></nav>"#
);
```

### Disabled submit button until valid

`disabled` follows the same validity signal as the validation message. The button cannot be submitted by mouse or keyboard while the field is empty.

```rust
use lumivy::{computed, render_to_string, signal, view};

let name = signal(String::new());
let empty = computed(move || name.get().trim().is_empty());

let v = view! {
    <button type="submit" disabled={move || empty.get()}>"Save"</button>
};
assert_eq!(
    render_to_string(&v),
    r#"<button type="submit" disabled>Save</button>"#
);

name.set("Ada".to_string());
assert_eq!(render_to_string(&v), r#"<button type="submit">Save</button>"#);
```
