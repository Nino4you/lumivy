# Tutorial

Dieser Leitfaden führt Schritt für Schritt durch die wichtigsten Bausteine von Lumivy:
`view!`, `Copy`-Signale, Komponenten, Listen (`for_each`), Context & Async (`Resource`),
SPA-Routing und den WASM-Dev-Server.

## 1. Counter mit `view!` und `Copy`-Signalen

`Signal<T>` und `Computed<T>` sind `Copy` — `.clone()` in Closures fällt komplett weg.
Reaktive Ausdrücke in `{ ... }` binden sich automatisch als einzelner Textknoten:

```rust
use lumivy::{render_to_string, signal, view, View};

pub fn counter() -> View {
    let count = signal(0i64);

    view! {
        <main class="page">
            <h1>"Counter"</h1>
            <p>{move || format!("Klicks: {}", count.get())}</p>
            <button type="button" on:click={move || count.update(|n| *n += 1)}>
                "Erhöhen"
            </button>
        </main>
    }
}

let html = render_to_string(&counter());
assert!(html.contains("Klicks: 0"));
```

## 2. Komponenten & PascalCase-Syntax

Komponenten sind Rust-Funktionen (`fn(...) -> View`) mit `#[component]`. In `view!`
stehen sie als `<Component>`, ihre Props werden über den Namen zugeordnet:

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
        <Card title="Profil">
            <p>"Komplett design-agnostisch mit eigenem CSS."</p>
        </Card>
    }
}
```

Props mit `#[prop(default)]`, `#[prop(default = wert)]` oder `#[prop(optional)]` dürfen
fehlen. Mehr dazu steht in [syntax.md](syntax.md#9-components).

## 3. Dynamische Klassen, Styles, `show_or` und `for_each`

```rust
use lumivy::{for_each, show_or, signal, view, View};

#[derive(Clone)]
struct Item {
    id: u64,
    label: String,
}

pub fn list_view() -> View {
    let items = signal(vec![
        Item { id: 1, label: "Erster".into() },
        Item { id: 2, label: "Zweiter".into() },
    ]);
    let highlighted = signal(true);

    view! {
        <div class:is-active={highlighted} style:opacity="1">
            {show_or(
                move || items.with(Vec::is_empty),
                || view! { <p>"Leer"</p> },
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

## 4. Context & Async-Resources (`Scope`, `provide_context`, `create_resource`)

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
                // In einer WASM-App z. B. async via spawn_local, hier direkt aufgelöst:
                setter.resolve(format!("{}/users/{id}", api.0));
            },
        );

        suspense_resource(
            user,
            || view! { <p>"Laden..."</p> },
            |err| view! { <p class="error">{err}</p> },
            |data| view! { <p>{data}</p> },
        )
    })
}
```

## 5. SPA-Routing mit `Router`, `nav_link` und `router_view`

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
            {nav_link(&router, "/", "active", "Start")}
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

## 6. Lokal im Browser starten

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130
cargo run -p lumivy-cli -- doctor --wasm --json
cargo run -p lumivy-cli -- dev --example todo-app --port 8080
```

Der Dev-Server baut das WASM-Target bei Änderungen automatisch neu und lädt den Tab neu.
Mit `--release` wird optimiert gebaut. Wenn `wasm-opt` installiert ist, läuft es anschließend automatisch.
