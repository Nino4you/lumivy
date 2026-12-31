# Lumivy for coding agents

Run `lumivy guide <topic>` for one offline recipe. Add `--json` for a single
machine-readable result. The examples use the public `lumivy` crate.
Find related topics with `lumivy guide --search for_each`.

## start

Create, inspect and verify a standalone app.

From a framework checkout, run these commands at the repository root.

```sh
cargo install --path crates/lumivy-cli --locked
lumivy new my-app --lumivy-path crates/lumivy
cd my-app
cargo run --quiet
lumivy check
```

Use `lumivy templates --json` to list starting points. For a validated
form run `lumivy new contact --template form`. Other choices include
`store`, `theme-toggle`, `todo` and the default `counter`.

Edit `app()` in `src/lib.rs` and update `tests/app.rs`. The native binary
prints the same view that the WASM entry mounts. Start with a native test,
then run `lumivy check --wasm --json`. Use `lumivy doctor --wasm` to check
for the target and bundler. `lumivy dev` serves the app until you stop it.

## views

Write components, props and reactive attributes.

```rust
use lumivy::{component, render_to_string, signal, view, View};

#[component]
fn Card(title: &str, #[prop(default = "card")] class: &str, children: View) -> View {
    view! { <section class={class.to_string()}><h2>{title}</h2>{children}</section> }
}

let active = signal(false);
let ui = view! {
    <Card title="Profile">
        <button type="button" class:active={active}
            aria-pressed={move || active.get().to_string()}
            on:click={move || active.update(|v| *v = !*v)}>"Follow"</button>
    </Card>
};
active.set(true);
assert!(render_to_string(&ui).contains("aria-pressed=\"true\""));
```

Put `#[component]` on every component: props are then matched by name, in
any order, and wrong names are compile errors. Nested content becomes the
`children` parameter. `#[prop(default)]`, `#[prop(default = value)]` and
`#[prop(optional)]` (type `Option<T>`, pass the bare `T`) make a prop
optional, `#[prop(into)]` converts it. Without the attribute props are
positional in signature order. Quote literal text, wrap Rust expressions in
braces and close void tags with `/>`. For ARIA booleans use strings.
HTML boolean attributes such as `disabled` use actual booleans.

## signals

Derive values and batch updates without a second source of truth.

```rust
use lumivy::{batch, computed, render_to_string, signal, view, with_ssr_scope};

with_ssr_scope(|| {
    let n = signal(1);
    let price = signal(12);
    let total = computed(move || n.get() * price.get());
    let ui = view! { <p>{n} " items, total " {total}</p> };
    batch(|| { n.set(3); price.set(10); });
    assert_eq!(render_to_string(&ui), "<p>3 items, total 30</p>");
});
```

Signals and computeds are `Copy` handles. `{n.get()}` takes a snapshot.
Use `{n}` for live text or `{move || n.get() + 1}` for a derived expression.
Use `.with(|v| ...)` to borrow large values. End the borrow before writing.

## branches

Switch between reactive branches while keeping state across transitions.

```rust
use lumivy::{show_or, signal, testing, view, with_ssr_scope};

with_ssr_scope(|| {
    let open = signal(false);
    let panel = view! {
        <section>
            <button id="toggle" on:click={move || open.update(|b| *b = !*b)}>"Toggle"</button>
            <div id="status">
                {show_or(move || open.get(),
                    || view! { <p>"Open"</p> },
                    || view! { <p>"Closed"</p> },
                )}
            </div>
        </section>
    };
    assert_eq!(testing::text(&panel, "status").unwrap(), "Closed");
    testing::click(&panel, "toggle").unwrap();
    assert_eq!(testing::text(&panel, "status").unwrap(), "Open");
});
```

Use `show` for a single optional branch. Use `when` for a one-time choice.
A changing condition replaces the branch and disposes its browser scope.
Create any state that must survive this replacement in the parent.

## forms

Bind text and checkbox inputs and submit a form.

```rust
use lumivy::{render_to_string, signal, testing, view};

let name = signal(String::new());
let ready = signal(false);
let saved = signal(String::new());
let ui = view! {
    <form id="profile" on:submit={move || {
        if ready.get() { saved.set(name.get()); }
    }}>
        <label>"Name" <input id="name" bind:value={name} /></label>
        <label><input id="ok" type="checkbox" bind:checked={ready} /> "Ready"</label>
        <button type="submit" disabled={move || !ready.get()}>"Save"</button>
        <output>{saved}</output>
    </form>
};
testing::input(&ui, "name", "Ada").unwrap();
testing::set_checked(&ui, "ok", true).unwrap();
testing::submit(&ui, "profile").unwrap();
assert!(render_to_string(&ui).contains("<output>Ada</output>"));
```

`bind:value` takes `Signal<String>` for input, select and textarea.
`bind:checked` takes `Signal<bool>` for a checkbox. Bindings update the
signal before the corresponding user handler. Native tests send `input`
for `bind:value`, including select. The browser prevents default form submission.

## lists

Show a branch and render rows with stable keys.

```rust
use lumivy::{for_each, render_to_string, show, signal, view};

let rows = signal(vec![(7u64, "Read")]);
let ui = view! {
    {show(move || rows.with(Vec::is_empty), || view! { <p>"Empty"</p> })}
    <ul>{for_each(rows, |row| row.0, |(_, label)| view! { <li>{label}</li> })}</ul>
};
assert_eq!(render_to_string(&ui), "<ul><li>Read</li></ul>");
rows.update(Vec::clear);
assert_eq!(render_to_string(&ui), "<p>Empty</p><ul></ul>");
```

Keys must be unique and stable across reorders. The DOM keeps rows with
unchanged keys. Put editable row fields in signals. `show_or` takes two
branch builders. `when` chooses once when building the view.

## events

Choose the right handler signature and inspect an event.

```rust
use lumivy::{signal, testing, view};

let sent = signal(false);
let ui = view! {
    <input id="search" on:keydown={move |key| {
        if key == "Enter" { sent.set(true); }
    }} />
};
testing::keydown(&ui, "search", "Enter").unwrap();
assert!(sent.get());
```

- `move || ...` handles `click`, `submit`, `blur`, `focus` and `mount`.
- `move |s| ...` receives a `String` for `input`, `change` and `keydown`.
- `move |ev| ...` receives `&Event` for other DOM events like `keyup` or
  `dragstart` and hyphenated custom events. Use `current_event()` to read
  modifiers inside a fixed-signature handler.

## routing

Resolve path parameters and render a reactive route outlet.

```rust
use lumivy::router::{router_view, Router};
use lumivy::{render_to_string, view};

let router = Router::with_path(&["/", "/users/:id"], "/");
let page = router_view(&router, |matched| match matched {
    Some((route, params)) if route == "/users/:id" => {
        let id = params["id"].clone();
        view! { <p>{id}</p> }
    }
    Some(_) => view! { <p>"Home"</p> },
    None => view! { <p>"Missing"</p> },
});
router.navigate("/users/7");
assert_eq!(render_to_string(&page), "<p>7</p>");
```

In the browser use `lumivy::router::link` and `router.attach_popstate(scope)`
for history. On the server initialize the router with the requested path.

## testing

Exercise handlers by HTML id in a native Rust test.

```rust
use lumivy::{render_to_string, signal, testing, view, with_ssr_scope};

with_ssr_scope(|| {
    let n = signal(0);
    let ui = view! {
        <button id="add" on:click={move || n.update(|x| *x += 1)}>{n}</button>
    };
    testing::click(&ui, "add").unwrap();
    assert_eq!(testing::text(&ui, "add").unwrap(), "1");
    assert_eq!(render_to_string(&ui), r#"<button id="add">1</button>"#);
});
```

`testing` is available on native targets. Pass the id without `#`. A missing
handler or a missing or duplicate id returns an error. Use `testing::text`
for unescaped text inside one element and `render_to_string` for attributes
and HTML escaping. Dynamic branches
are rebuilt during lookup. Keep state outside those branches. For browser
defaults, disabled controls, focus, bubbling and hydration use a browser test.

## context

Share typed state with children in the current app scope.

```rust
use lumivy::{provide_context, render_app, use_context, view, View};

#[derive(Clone)]
struct User(&'static str);

fn greeting() -> View {
    let user = use_context::<User>().expect("User provided by app");
    view! { <p>"Hello " {user.0}</p> }
}

let html = render_app(|| {
    provide_context(User("Ada"));
    greeting()
});
assert_eq!(html, "<p>Hello Ada</p>");
```

`provide_context` needs an active scope. The app entry helpers create one.
For shared mutable state put a `Signal<T>` inside the context. Read context
while building the view and capture the handle in handlers.

## cleanup

Release external resources when a component or request scope ends.

```rust
use lumivy::{current_scope, render_app, view};
use std::cell::Cell;
use std::rc::Rc;

let stopped = Rc::new(Cell::new(false));
let html = render_app(|| {
    let flag = Rc::clone(&stopped);
    current_scope().unwrap().on_cleanup(move || flag.set(true));
    view! { <p>"Ready"</p> }
});
assert_eq!(html, "<p>Ready</p>");
assert!(stopped.get());
```

Register `on_cleanup` inside a scoped builder. A browser cleanup can cancel
a subscription. For repeated work use `set_interval`, see `timers`. Dropping a `Mount` stops bindings and listeners.
`Scope::dispose` leaves signal handles readable. `Scope::dispose_all` also
frees the signals it owns. Avoid returning those handles from `with_ssr_scope`.
A replaced `dyn_view` or `show` branch and a removed list row also free their
signals: later writes do nothing, reads panic. Create signals that must
outlive a branch outside it, and check `Signal::is_alive` after an `.await`.

## timers

Poll or tick with `set_interval` while a view is shown.

```rust
use lumivy::{render_app, set_interval, signal, view};

let html = render_app(|| {
    let seconds = signal(0);
    set_interval(1_000, move || seconds.update(|n| *n += 1));
    view! { <p>{seconds}" s"</p> }
});
assert_eq!(html, "<p>0 s</p>");
```

The timer stops when its view is removed. SSR and native tests start none.
Call it while building a view or inside an `effect`, not in an event handler:
without a scope it only logs a warning. An effect that reads the delay from a
signal restarts the timer when the delay changes. Ticks do not wait for async
work started by the previous one, and browsers slow timers in hidden tabs.

## resources

Connect a changing source to loading, success and error views.

```rust
use lumivy::{create_resource, render_to_string, signal, suspense_resource, view, Resource};

let id = signal(1);
let user: Resource<String, String> = create_resource(
    move || id.get(),
    |n, setter| {
        if n == 1 { setter.resolve("Ada".to_owned()); }
        else { setter.reject("Missing".to_owned()); }
    },
);
let panel = suspense_resource(user,
    || view! { <p>"Loading"</p> },
    |err| view! { <p role="alert">{err}</p> },
    |name| view! { <h2>{name}</h2> },
);
assert_eq!(render_to_string(&panel), "<h2>Ada</h2>");
id.set(2);
assert!(render_to_string(&panel).contains("Missing"));
```

For deferred work, complete the same setter later on the UI thread.
Late completions from a superseded request are ignored. Use
`create_hydrated_transfer_resource` to reuse an initial SSR value that the
server stored with `SsrData::insert_value`.

## i18n

Switch language without rebuilding the view.

```rust
use lumivy::i18n::{I18n, Locale};
use lumivy::{render_to_string, view};

let messages = I18n::with_entries(Locale::En, Locale::En, &[
    (Locale::En, "save", "Save"), (Locale::De, "save", "Speichern"),
]);
let locale = messages.locale;
let label = view! { <span>{move || messages.t_tracked("save")}</span> };
locale.set(Locale::De);
assert_eq!(render_to_string(&label), "<span>Speichern</span>");
```

Use `t_tracked` inside bindings and `t` when you need a snapshot.
The dictionary falls back to the configured locale and then to the key.

## hydration

Share a view between the HTML response and the browser.

```rust
use lumivy::{render_app, view, View};

fn app() -> View { view! { <main>"Ready"</main> } }
let html = render_app(app);
assert_eq!(html, "<main>Ready</main>");
```

`render_app` runs the builder and renderer in a fresh SSR scope per call.
Insert the HTML into `<div id="app">`. In the WASM entry call
`lumivy::hydrate_app("app", app)` with the same initial state, or
`lumivy::mount_app("app", app)` for an empty root. Both take a builder
and return `Result<Mount, String>`. Keep the handle for temporary views.
For the page root, use `.unwrap_or_else(|e| panic!("{e}")).forget()`. See
`examples/fullstack-app` for data transfer with `SsrData`.

## validation

Validate form fields and show errors after blur or submit.

```rust
use lumivy::form::{rules, Form};
use lumivy::{render_to_string, show, testing, view};

let form = Form::new();
let email = form.field(
    String::new(),
    [rules::required("Required"), rules::email("Not an e-mail")],
);
let ui = view! {
    <form id="f" on:submit={move || { form.submit(); }}>
        <input id="email" bind:value={email.value} on:blur={move || email.touch()}
            aria-invalid={move || email.invalid()} />
        {show(move || email.invalid(), move || view! {
            <p role="alert">{move || email.visible_error().unwrap_or_default()}</p>
        })}
    </form>
};
assert!(!render_to_string(&ui).contains("alert"));
testing::submit(&ui, "f").unwrap();
assert!(render_to_string(&ui).contains("Required"));
testing::input(&ui, "email", "ada@example.org").unwrap();
assert!(form.is_valid());
```

`Form` and `Field` are `Copy`. Rules return the first message that fails.
`field_with` takes one closure for checks across fields. Show server
errors with `field.set_error(msg)`; the next edit clears them.

## server

Call server code from the browser with `server_fn!`.

```rust
use lumivy::server::{ServerFnError, ServerFns};
use lumivy::server_fn;

server_fn! {
    pub async fn greet(name: String) -> Result<String, ServerFnError> {
        if name.is_empty() {
            return Err("name missing".into());
        }
        Ok(format!("Hello {name}"))
    }
}

fn main() {
    let fns = ServerFns::new().with(greet::route());
    let reply = fns.call(greet::PATH, r#"{"name":"Ada"}"#.into()).unwrap();
    assert_eq!(lumivy::task::block_on(reply), r#"{"ok":"Hello Ada"}"#);
}
```

Native builds keep the body; `wasm32` builds send a `POST` to the
function's `PATH`. On the server pass `POST /_lumivy/fn/*` requests to
`ServerFns::respond` with a `ServerContext`. Inside the function
`lumivy::server::context()?` reads headers and cookies (`ctx.cookie("session")`)
and sets status and cookies (`ctx.set_cookie(Cookie::new("session", token))?`).
With axum, `lumivy_axum::LumivyApp::new(page).dist(dir).server_fns(fns).into_router()?`
serves pages, functions and files. Arguments and results implement `Transfer`; derive it
with `transfer!(Entry { id, name })` or
`transfer!(enum SaveError { Taken, TooLong { max }, Call(message) })`. A
function may return its own error type if it also implements
`From<ServerFnError>`. In the browser run calls
with `lumivy::spawn_local(async move { ... })`.

## mutations

Save data, show the result at once and undo it if the server refuses.

```rust
use lumivy::{for_each, mutation, optimistic, render_to_string, signal, task, view};

async fn save(tag: String) -> Result<String, String> {
    if tag == "spam" { Err("rejected".into()) } else { Ok(tag) }
}

let tags = signal(vec!["rust".to_string()]);
let shown = optimistic(tags);
let add = mutation(save)
    .optimistic(shown, |list, tag| list.push(tag.clone()))
    .on_success(move |saved, _| tags.update(|list| list.push(saved.clone())));
let ui = view! {
    <ul>{for_each(shown.as_signal(), |t| t.clone(), |t| view! { <li>{t}</li> })}</ul>
    <button disabled={move || add.pending()} on:click={move || add.run("wasm".into())}>"Add"</button>
};
add.run("spam".into());
assert!(render_to_string(&ui).contains("spam"));
task::run_until_stalled(); // only in tests, the browser does this
assert!(!render_to_string(&ui).contains("spam"));
assert_eq!(add.error().as_deref(), Some("rejected"));
```

Pass a server function directly, several arguments as a tuple:
`mutation(|(id, title)| rename(id, title))`. Display `shown`, write to the
source. For a `Resource` use `.refresh(resource)` instead of `on_success`.
A form also works without WASM with `method="post"`, `{save::form_input()}`,
a `name` per argument and the error from `save::rejected()`.

## streaming

Stream slow data with the page and hydrate it without a second request.

```rust
use lumivy::{render_to_string, suspense_stream, view};

async fn load() -> Vec<String> { vec!["Ada".into()] }

let page = suspense_stream(
    "names",
    load(),
    || view! { <p>"Loading"</p> },
    |names: Vec<String>| view! { <p>{names.join(", ")}</p> },
);
assert!(render_to_string(&page).contains("Loading"));
```

Serve it with `render_to_async_writer_with(&page, &mut out,
StreamOptions::with_client_swap())`. The data is any `Transfer` type and
travels with the chunk. Keys must be unique per page. Without streaming
the browser shows the fallback and runs the future itself.

## head

Set the page title and meta tags from a component or route page.

```rust
use lumivy::{head, render_page, view, View};

fn app() -> View {
    head::title("Tea shop");
    head::meta("description", "Loose leaf tea");
    head::link("canonical", "https://shop.example/");
    view! { <h1>"Tea"</h1> }
}

let page = render_page(app);
assert!(page.head.contains("Tea shop</title>"));
assert_eq!(page.body, "<h1>Tea</h1>");
```

Values can be signals or closures. Set defaults in the root component; the
latest view wins and gives the tag back when it closes. Put `page.head` into
the document's `<head>` without another `<title>`. For streaming use
`render_page_to_async_writer`. `head::property("og:title", ..)` sets
Open Graph tags.

## layouts

Share a layout between nested routes.

```rust
use lumivy::router::{routes_view, Outlet, Routes};
use lumivy::{render_to_string, view};

let routes = Routes::new()
    .route("/", |_| view! { <h1>"Home"</h1> })
    .layout(
        "/admin",
        |outlet: Outlet| view! { <main><nav>"Admin"</nav>{outlet}</main> },
        Routes::new()
            .route("", |_| view! { <p>"Overview"</p> })
            .route("users/:id", |p| view! { <p>{p["id"].clone()}</p> }),
    )
    .fallback(|| view! { <h1>"404"</h1> });
let router = routes.router_at("/admin/users/7");
let page = routes_view(&router, &routes);
assert_eq!(render_to_string(&page), "<main><nav>Admin</nav><p>7</p></main>");
router.navigate("/admin");
assert_eq!(render_to_string(&page), "<main><nav>Admin</nav><p>Overview</p></main>");
```

Child paths are relative; `""` is the layout's own page. Navigating between
children keeps the layout and its state mounted.

## hot

Keep state across `lumivy dev` rebuilds.

```rust
let count = lumivy::hot_signal("counter", 0i32);
count.set(2);
assert_eq!(count.get(), 2);
```

Under `lumivy dev` the value survives the automatic reload after a rebuild.
A manual reload and production builds start from the initial value. Keys
must be unique. CSS changes are applied without a reload.

## lazy

Load code on first use and keep the start bundle small.

```rust
use lumivy::{lazy, view, View};

#[lazy]
fn report(rows: Vec<u32>) -> View {
    let total: u32 = rows.iter().sum();
    view! { <p>"Total " {total}</p> }
}

let v = lumivy::task::block_on(report(vec![1, 2, 3]));
assert_eq!(lumivy::render_to_string(&v), "<p>Total 6</p>");
```

`#[lazy]` makes the function `async`. `lumivy build --release --split` puts
its body, plus address-taken functions and data used only by it, in
`chunks/<name>.wasm`, fetched on the first `.await`; other builds call it
directly. Check sizes with `lumivy build --release --breakdown` and set
limits in `[package.metadata.lumivy.budget]` (`chunk-gzip` for each
chunk).

## lazy-routes

Load a page from a split chunk and preload it from links.

```rust
use lumivy::router::{link, routes_view, Routes};
use lumivy::{lazy, render_to_string, view, View};

#[lazy(report)]
fn report_page() -> View {
    view! { <p>"Bericht"</p> }
}

let routes = Routes::new().lazy_route(
    "/report",
    "report",
    |_| report_page(),
    || view! { <p>"Lade..."</p> },
);
let router = routes.router_at("/report");
assert_eq!(render_to_string(&routes_view(&router, &routes)), "<lumivy-route data-lumivy-preload=\"report\" style=\"display:contents\"><p>Bericht</p></lumivy-route>");
assert!(render_to_string(&link(&router, "/report", "Plan"))
    .contains(r#"data-lumivy-preload="report""#));
```

`lazy_view(future, fallback)` uses the fallback only while the future is
pending. In a split build, `link` and `nav_link` add
`data-lumivy-preload="<chunk>"` to lazy routes; the loader fetches the
chunk on hover, focus or when the link becomes visible.

## errors

Diagnose common compile errors and stale UI.

- Start with the first file and line in `lumivy check --json`. Use
  `cargo test` for the full compiler explanation.
- `__lumivy_into_attr` means the expression has an unsupported attribute
  type. Convert complex values to text. For an optional attribute use
  a static `Option` or choose a branch with `show_or`.
- If the message mentions `ClassExprMustProduceText`, use
  `class:active={enabled}` for a boolean toggle.
- If a click does nothing, check the `Mount` lifetime and confirm the
  displayed expression reads its signal inside a binding.
- If the page shows an old value or updates too much, run
  `lumivy check --doctor` with a test that uses `testing::mount`, or
  `lumivy dev --lens` in the browser. Lens Doctor names the line and the fix.
- If bundling reports a schema mismatch, match `wasm-bindgen-cli` to the
  `wasm-bindgen` version in the application's `Cargo.lock`.
