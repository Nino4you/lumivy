# Tutorial

This guide walks through Lumivy's main building blocks one step at a time:
`view!`, `Copy` signals, components, lists (`for_each`), context and async (`Resource`),
SPA routing and the WASM dev server.

## 1. A counter with `view!` and `Copy` signals

`Signal<T>` and `Computed<T>` are `Copy`, so you never call `.clone()` before moving them into a closure.
A reactive expression in `{ ... }` binds to exactly one text node:

```rust
use lumivy::{render_to_string, signal, view, View};

pub fn counter() -> View {
    let count = signal(0i64);

    view! {
        <main class="page">
            <h1>"Counter"</h1>
            <p>{move || format!("Clicks: {}", count.get())}</p>
            <button type="button" on:click={move || count.update(|n| *n += 1)}>
                "Increment"
            </button>
        </main>
    }
}

let html = render_to_string(&counter());
assert!(html.contains("Clicks: 0"));
```

## 2. Components and PascalCase syntax

Components are Rust functions (`fn(...) -> View`) with `#[component]`. Call them
in `view!` as `<Component>`; props are matched by name:

```rust
use lumivy::{component, view, View};

#[component]
fn Card(title: &str, children: View) -> View {
    view! {
        <section class="card">
            <h2>{title}</h2>
            {children}
        </section>
    }
}

pub fn page() -> View {
    view! {
        <Card title="Profile">
            <p>"No built-in styles: bring your own CSS."</p>
        </Card>
    }
}
```

Props with `#[prop(default)]`, `#[prop(default = value)]` or `#[prop(optional)]` can be
left out. See the [syntax guide](https://github.com/Nino4you/lumivy/blob/main/docs/syntax.md#9-components).

## 3. Dynamic classes, styles, `show_or` and `for_each`

```rust
use lumivy::{for_each, show_or, signal, view, View};

#[derive(Clone)]
struct Item {
    id: u64,
    label: String,
}

pub fn list_view() -> View {
    let items = signal(vec![
        Item { id: 1, label: "First".into() },
        Item { id: 2, label: "Second".into() },
    ]);
    let highlighted = signal(true);

    view! {
        <div class:is-active={highlighted} style:opacity="1">
            {show_or(
                move || items.with(Vec::is_empty),
                || view! { <p>"Empty"</p> },
                move || view! {
                    <ul>
                        {for_each(items, |it| it.id, move |it| {
                            let id = it.id;
                            view! {
                                <li>
                                    <span>{it.label}</span>
                                    <button type="button" on:click={move || items.update(|v| v.retain(|x| x.id != id))}>
                                        "x"
                                    </button>
                                </li>
                            }
                        })}
                    </ul>
                },
            )}
        </div>
    }
}
```

## 4. Context and async resources (`Scope`, `provide_context`, `create_resource`)

```rust
use lumivy::{create_resource, provide_context, signal, suspense_resource, use_context, view, Scope, View};

#[derive(Clone)]
struct ApiBase(&'static str);

pub fn profile_panel(scope: Scope) -> View {
    scope.run(|| {
        provide_context(ApiBase("https://api.example"));
        let user_id = signal(1u32);
        let api = use_context::<ApiBase>().unwrap();

        let user: lumivy::Resource<String, String> = create_resource(
            move || user_id.get(),
            move |id, setter| {
                // In a WASM app this would run async, e.g. via spawn_local. Here it resolves at once:
                setter.resolve(format!("{}/users/{id}", api.0));
            },
        );

        suspense_resource(
            user,
            || view! { <p>"Loading..."</p> },
            |err| view! { <p class="error">{err}</p> },
            |data| view! { <p>{data}</p> },
        )
    })
}
```

## 5. SPA routing with `Router`, `nav_link` and `router_view`

```rust
use lumivy::router::{nav_link, router_view, GuardDecision, Router};
use lumivy::{view, View};

pub fn app_shell() -> View {
    let router = Router::new(&["/", "/users/:id"]);
    router.add_route_guard("/users/:id", |req| {
        if req.params.get("id").map(String::as_str) == Some("0") {
            GuardDecision::Redirect("/".into())
        } else {
            GuardDecision::Allow
        }
    });

    view! {
        <nav>
            {nav_link(&router, "/", "active", "Home")}
            {nav_link(&router, "/users/42", "active", "Ada")}
        </nav>
        {router_view(&router, |matched| match matched.as_ref() {
            Some((pat, _)) if pat == "/" => view! { <h1>"Home"</h1> },
            Some((pat, params)) if pat == "/users/:id" => {
                let id = params.get("id").cloned().unwrap_or_default();
                view! { <h1>"User " {id}</h1> }
            }
            _ => view! { <h1>"404"</h1> },
        })}
    }
}
```

## 6. Run it in the browser

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130
cargo run -p lumivy-cli -- doctor --wasm --json
cargo run -p lumivy-cli -- dev --example todo-app --port 8080
```

The dev server rebuilds the WASM target when a file changes and reloads the tab.
Pass `--release` for an optimized build. If installed, `wasm-opt` runs automatically.
