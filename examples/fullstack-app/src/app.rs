//! Shared UI between the native SSR HTTP server (`main.rs`) and the
//! browser WASM hydrator (`lib.rs`).

use lumivy::i18n::{I18n, Locale};
use lumivy::router::{nav_link, routes_view, GuardDecision, Router, Routes};
use lumivy::{
    create_hydrated_transfer_resource, error_boundary, for_each, head, portal, provide_context,
    show, show_or, signal, suspense_resource, use_context, view, NodeRef, Resource, ResourceSetter,
    Scope, Signal, View,
};
use std::cell::Cell;
use std::rc::Rc;

pub const APP_CSS: &str = r#"
:root{--bg:#f8fafc;--card:#ffffff;--fg:#0f172a;--muted:#475569;--border:#e2e8f0;--accent:#2563eb;--accent-fg:#ffffff}
.shell.dark{--bg:#0b1120;--card:#111827;--fg:#f1f5f9;--muted:#94a3b8;--border:#1f2937;--accent:#60a5fa;--accent-fg:#0b1120}
*{box-sizing:border-box}
body{margin:0;font-family:system-ui,-apple-system,sans-serif}
.shell{min-height:100vh;background:var(--bg);color:var(--fg);transition:background .15s,color .15s}
.topbar{display:flex;justify-content:space-between;align-items:center;gap:1rem;padding:.85rem 1.5rem;background:var(--card);border-bottom:1px solid var(--border)}
.nav{display:flex;gap:.5rem;align-items:center;flex-wrap:wrap}
.nav a{padding:.4rem .75rem;border-radius:.5rem;text-decoration:none;color:var(--muted);font-weight:500}
.nav a.active{background:var(--accent);color:var(--accent-fg)}
.actions{display:flex;gap:.5rem;align-items:center}
.page{max-width:46rem;margin:0 auto;padding:1.5rem 1rem;display:grid;gap:1rem}
.card{background:var(--card);border:1px solid var(--border);border-radius:.75rem;padding:1rem 1.25rem;display:grid;gap:.75rem}
.row{display:flex;gap:.6rem;align-items:center;justify-content:space-between;flex-wrap:wrap}
input{font:inherit;padding:.55rem .8rem;border:1px solid var(--border);border-radius:.5rem;background:var(--bg);color:var(--fg);flex:1;min-width:12rem}
button{font:inherit;padding:.5rem .95rem;border-radius:.5rem;border:1px solid var(--border);background:var(--card);color:var(--fg);cursor:pointer}
button.primary{background:var(--accent);color:var(--accent-fg);border-color:transparent}
.err{padding:.75rem;border-radius:.5rem;border:1px solid #ef4444;color:#ef4444}
.entries{margin:0;padding-left:1.2rem;display:grid;gap:.35rem}
label{display:grid;gap:.3rem}
.modal-backdrop{position:fixed;inset:0;background:rgba(0,0,0,.45);display:grid;place-items:center;padding:1rem;z-index:50}
.modal-card{background:var(--card);color:var(--fg);border:1px solid var(--border);border-radius:.75rem;padding:1.25rem;max-width:24rem;width:100%;display:grid;gap:.75rem}
"#;

#[derive(Clone, PartialEq, Eq)]
pub struct Note {
    pub id: u64,
    pub text: String,
}

#[derive(Clone)]
pub struct AppCtx {
    pub logged_in: Signal<bool>,
    pub dark: Signal<bool>,
    pub count: Signal<i64>,
    pub i18n: Rc<I18n>,
    pub notes: Signal<Vec<Note>>,
    pub next_id: Signal<u64>,
    pub modal_open: Signal<bool>,
    pub mounted_flag: Signal<bool>,
    pub fetch_count: Signal<u64>,
    pub api_status: Resource<String, String>,
    pub api_setter_for_test: Rc<Cell<Option<ResourceSetter<String, String>>>>,
}

fn build_i18n() -> Rc<I18n> {
    Rc::new(I18n::with_entries(
        Locale::De,
        Locale::En,
        &[
            (Locale::De, "nav.home", "Start"),
            (Locale::En, "nav.home", "Home"),
            (Locale::De, "nav.notes", "Notizen"),
            (Locale::En, "nav.notes", "Notes"),
            (Locale::De, "nav.admin", "Admin"),
            (Locale::En, "nav.admin", "Admin"),
            (Locale::De, "home.title", "Lumivy Fullstack SSR + Hydration"),
            (Locale::En, "home.title", "Lumivy Fullstack SSR + Hydration"),
            (
                Locale::De,
                "home.subtitle",
                "Diese Seite wird per SSR gerendert und im Browser ohne VDOM hydriert.",
            ),
            (
                Locale::En,
                "home.subtitle",
                "Server-rendered HTML hydrated seamlessly in WebAssembly with zero VDOM.",
            ),
            (Locale::De, "notes.title", "Notizen (for_each + Context)"),
            (Locale::En, "notes.title", "Notes (for_each + Context)"),
            (Locale::De, "login.title", "Anmeldung erforderlich"),
            (Locale::En, "login.title", "Login required"),
            (Locale::De, "admin.title", "Geschützter Admin-Bereich"),
            (Locale::En, "admin.title", "Protected Admin Area"),
        ],
    ))
}

#[allow(non_snake_case)]
fn NavBar(router: Router) -> View {
    let ctx = use_context::<AppCtx>().expect("AppCtx provided");
    let i18n = ctx.i18n.clone();
    let i_home = ctx.i18n.clone();
    let i_notes = ctx.i18n.clone();
    let i_admin = ctx.i18n.clone();
    let i18n_lang = ctx.i18n.clone();

    view! {
        <header class="topbar">
            <nav class="nav">
                {nav_link(&router, "/", "active", lumivy::reactive(move || i_home.t_tracked("nav.home")))}
                {nav_link(&router, "/notes", "active", lumivy::reactive(move || i_notes.t_tracked("nav.notes")))}
                {nav_link(&router, "/report", "active", "Bericht")}
                {nav_link(&router, "/admin", "active", lumivy::reactive(move || i_admin.t_tracked("nav.admin")))}
                {nav_link(&router, "/guestbook", "active", "Gästebuch")}
            </nav>
            <div class="actions">
                <button
                    type="button"
                    on:click={move || {
                        let next = match i18n_lang.current_locale() {
                            Locale::En => Locale::De,
                            _ => Locale::En,
                        };
                        i18n_lang.set_locale(next);
                    }}
                >
                    {move || i18n.locale.get().as_str().to_uppercase()}
                </button>
                <button
                    type="button"
                    on:click={move || ctx.dark.update(|d| *d = !*d)}
                >
                    {move || if ctx.dark.get() { "Light" } else { "Dark" }}
                </button>
                <button
                    type="button"
                    on:click={move || ctx.modal_open.set(true)}
                >
                    "Info"
                </button>
            </div>
        </header>
    }
}

#[allow(non_snake_case)]
fn NoteCard(item: Note, on_delete: impl Fn(u64) + 'static) -> View {
    let id = item.id;
    view! {
        <div class="card row">
            <span>{item.text}</span>
            <button type="button" on:click={move || on_delete(id)}>"Löschen"</button>
        </div>
    }
}

/// Page title from the dictionary; follows the language switch.
fn page_title(i18n: &Rc<I18n>, key: &'static str) {
    let i18n = i18n.clone();
    head::title(move || format!("{} | Lumivy Fullstack", i18n.t_tracked(key)));
}

fn home_page() -> View {
    let ctx = use_context::<AppCtx>().expect("AppCtx provided");
    page_title(&ctx.i18n, "nav.home");
    let i18n_h = ctx.i18n.clone();
    let i18n_p = ctx.i18n.clone();

    view! {
        <section class="page">
            <div class="card">
                <h1>{move || i18n_h.t_tracked("home.title")}</h1>
                <p>{move || i18n_p.t_tracked("home.subtitle")}</p>
                <div class="row">
                    <span>{move || format!("Klicks: {}", ctx.count.get())}</span>
                    <button
                        type="button"
                        class="primary"
                        on:click={move || ctx.count.update(|n| *n += 1)}
                    >
                        "+1"
                    </button>
                </div>
            </div>

            <div class="card">
                <h3>"Resource + Suspense"</h3>
                {suspense_resource(
                    ctx.api_status,
                    || view! { <p>"Lade Server-Status..."</p> },
                    |e| view! { <p class="err">{e}</p> },
                    |msg| view! { <p>{msg}</p> },
                )}
                <div class="row">
                    <span>{move || format!("Client-Fetches: {}", ctx.fetch_count.get())}</span>
                    <span>{move || if ctx.mounted_flag.get() { "DOM gemounted" } else { "SSR / Bereit" }}</span>
                    <button type="button" on:click={move || ctx.api_status.refetch()}>"Refetch"</button>
                </div>
            </div>
        </section>
    }
}

fn notes_page() -> View {
    let ctx = use_context::<AppCtx>().expect("AppCtx provided");
    page_title(&ctx.i18n, "nav.notes");
    head::meta("description", "Notizen anlegen und löschen, ohne Server.");
    let i18n = ctx.i18n.clone();
    let draft = signal(String::new());
    let input_ref = NodeRef::new();

    let add_note = move || {
        let text = draft.get_untracked().trim().to_string();
        if !text.is_empty() {
            let id = ctx.next_id.get_untracked();
            ctx.next_id.set(id + 1);
            ctx.notes.update(|list| list.push(Note { id, text }));
            draft.set(String::new());
        }
    };

    view! {
        <section class="page">
            <div class="card">
                <h1>{move || i18n.t_tracked("notes.title")}</h1>
                <form class="row" on:submit={add_note}>
                    <input
                        type="text"
                        ref={input_ref}
                        placeholder="Neue Notiz..."
                        value={draft}
                        on:input={move |v| draft.set(v)}
                    />
                    <button type="submit" class="primary">"Speichern"</button>
                </form>
                {error_boundary(
                    move || {
                        if draft.with(|d| d.contains("panic!")) {
                            Err("Ungültige Eingabe abgefangen")
                        } else {
                            Ok(View::Empty)
                        }
                    },
                    |msg| view! { <div class="err">{msg}</div> },
                )}
            </div>

            {show_or(
                move || ctx.notes.with(Vec::is_empty),
                || view! { <div class="card"><p>"Noch keine Notizen."</p></div> },
                move || {
                    view! {
                        <div class="page" style:padding="0">
                            {for_each(ctx.notes, |n| n.id, move |note| {
                                NoteCard(note, move |id| {
                                    ctx.notes.update(|list| list.retain(|x| x.id != id));
                                })
                            })}
                        </div>
                    }
                },
            )}
        </section>
    }
}

fn login_page() -> View {
    let ctx = use_context::<AppCtx>().expect("AppCtx provided");
    page_title(&ctx.i18n, "login.title");
    let router = use_context::<Router>().expect("Router provided");
    let i18n = ctx.i18n.clone();
    view! {
        <section class="page">
            <div class="card">
                <h1>{move || i18n.t_tracked("login.title")}</h1>
                <p>"Der Route-Guard hat /admin geschützt und auf /login umgeleitet."</p>
                <button
                    type="button"
                    class="primary"
                    on:click={move || {
                        ctx.logged_in.set(true);
                        router.navigate_browser("/admin");
                    }}
                >
                    "Jetzt einloggen & zu /admin"
                </button>
            </div>
        </section>
    }
}

fn admin_page() -> View {
    let ctx = use_context::<AppCtx>().expect("AppCtx provided");
    page_title(&ctx.i18n, "nav.admin");
    let router = use_context::<Router>().expect("Router provided");
    let i18n = ctx.i18n.clone();
    view! {
        <section class="page">
            <div class="card">
                <h1>{move || i18n.t_tracked("admin.title")}</h1>
                <p>"Authentifizierung aktiv. Context & Guard arbeiten zusammen."</p>
                <button
                    type="button"
                    on:click={move || {
                        ctx.logged_in.set(false);
                        router.navigate_browser("/login");
                    }}
                >
                    "Abmelden"
                </button>
            </div>
        </section>
    }
}

pub fn app_routes() -> Routes {
    Routes::new()
        .route("/", |_| home_page())
        .route("/notes", |_| notes_page())
        .route("/login", |_| login_page())
        .route("/admin", |_| admin_page())
        .route("/guestbook", |_| crate::guestbook::guestbook_page())
        .lazy_route(
            "/report",
            "report",
            |_| crate::report::report_page(),
            || {
                view! {
                    <section class="page">
                        <div class="card"><p>"Lade Bericht..."</p></div>
                    </section>
                }
            },
        )
        .fallback(|| {
            head::title("404 | Lumivy Fullstack");
            head::meta("robots", "noindex");
            view! { <section class="page"><div class="card"><h1>"404"</h1></div></section> }
        })
}

/// Chunk needed before hydrating `path`, using the same matching as the app.
pub fn lazy_chunk_for(path: &str) -> Option<String> {
    let scope = lumivy::Scope::new();
    let chunk = scope.run(|| {
        app_routes()
            .router_at(path)
            .lazy_chunk(path)
            .map(str::to_owned)
    });
    scope.dispose_all();
    chunk
}

/// Build the full application view tree and return `(View, Router, AppCtx)`.
/// Must be called inside a live `Scope::run(...)` (or `with_ssr_scope(...)`).
pub fn build_app(initial_path: &str, auto_resolve_resource: bool) -> (View, Router, AppCtx) {
    // Defaults for every page; pages override them.
    head::title("Lumivy Fullstack SSR + Hydration");
    head::meta(
        "description",
        "SSR, Streaming und Hydration mit Lumivy in einer App.",
    );

    let logged_in = signal(false);
    let dark = signal(false);
    let count = signal(0i64);
    let i18n = build_i18n();
    let notes = signal(vec![
        Note {
            id: 1,
            text: "SSR rendert HTML direkt in <div id=\"app\">".into(),
        },
        Note {
            id: 2,
            text: "WASM übernimmt das bestehende DOM per hydrate()".into(),
        },
    ]);
    let next_id = signal(3u64);
    let modal_open = signal(false);
    let mounted_flag = signal(false);
    let fetch_count = signal(0u64);
    let setter_cell = Rc::new(Cell::new(None));
    let setter_cell_c = setter_cell.clone();

    let api_status = create_hydrated_transfer_resource(
        "api_status",
        || (),
        move |_, setter| {
            fetch_count.update(|n| *n += 1);
            let n = fetch_count.get_untracked();
            setter_cell_c.set(Some(setter));
            if auto_resolve_resource {
                setter.resolve(format!("API neu geladen (Fetch #{n})"));
            }
        },
    );

    let ctx = AppCtx {
        logged_in,
        dark,
        count,
        i18n,
        notes,
        next_id,
        modal_open,
        mounted_flag,
        fetch_count,
        api_status,
        api_setter_for_test: setter_cell,
    };
    provide_context(ctx.clone());

    let routes = app_routes();
    let router = routes.router_at(initial_path);
    provide_context(router.clone());
    router.add_route_guard("/admin", move |_| {
        if logged_in.get_untracked() {
            GuardDecision::Allow
        } else {
            GuardDecision::Redirect("/login".to_string())
        }
    });
    // Guards also run for the start path, for example a direct GET /admin.
    router.check_start();

    let router_outlet = router.clone();
    let router_nav = router.clone();

    let modal_view = show(
        move || modal_open.get(),
        move || {
            portal(
                "#modal-root",
                view! {
                    <div class="modal-backdrop">
                        <div class="modal-card" role="dialog" aria-label="App Info">
                            <h2>"Über Lumivy"</h2>
                            <p>"Design-agnostisches Rust-Framework mit Fine-Grained Signals, SSR & Hydration."</p>
                            <button type="button" class="primary" on:click={move || modal_open.set(false)}>
                                "Schließen"
                            </button>
                        </div>
                    </div>
                },
            )
        },
    );

    let root = view! {
        <div class="shell" class:dark={dark} on:mount={move || mounted_flag.set(true)}>
            <NavBar router={router_nav} />
            {routes_view(&router_outlet, &routes)}
            {modal_view}
        </div>
    };

    (root, router, ctx)
}

/// Convenience helper returning `(View, Router, AppCtx)` inside an owned `Scope`.
pub fn mount_in_scope(scope: Scope, initial_path: &str) -> (View, Router, AppCtx) {
    scope.run(|| build_app(initial_path, true))
}
