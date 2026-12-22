//! Guestbook page: server functions, a hydratable streamed list and
//! validated form input.

use lumivy::form::{rules, Form};
#[cfg(not(target_arch = "wasm32"))]
use lumivy::server::{context, Cookie};
use lumivy::server::{ServerContext, ServerFnError};
use lumivy::{
    for_each, server_fn, show, signal, spawn_local, suspense_stream, transfer, use_ssr_data, view,
    View,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: u64,
    pub name: String,
    pub message: String,
}
transfer!(Entry { id, name, message });

#[cfg(not(target_arch = "wasm32"))]
static ENTRIES: std::sync::Mutex<Vec<Entry>> = std::sync::Mutex::new(Vec::new());

#[cfg(not(target_arch = "wasm32"))]
fn with_entries<R>(f: impl FnOnce(&mut Vec<Entry>) -> R) -> R {
    let mut list = ENTRIES.lock().unwrap_or_else(|e| e.into_inner());
    if list.is_empty() {
        list.push(Entry {
            id: 1,
            name: "Ada".into(),
            message: "Gestreamt und hydriert.".into(),
        });
    }
    f(&mut list)
}

server_fn! {
    /// All entries, oldest first.
    pub async fn list_entries() -> Result<Vec<Entry>, ServerFnError> {
        Ok(with_entries(|list| list.clone()))
    }
}

server_fn! {
    /// Store an entry. The server checks the input again.
    pub async fn sign_guestbook(name: String, message: String) -> Result<Entry, ServerFnError> {
        let name = name.trim().to_string();
        let message = message.trim().to_string();
        if name.is_empty() || message.is_empty() {
            return Err("Name und Nachricht sind Pflicht.".into());
        }
        if message.chars().count() > 140 {
            return Err("Nachricht ist zu lang.".into());
        }
        if message.contains("spam") {
            return Err("Der Server lehnt diese Nachricht ab.".into());
        }
        if let Ok(ctx) = context() {
            ctx.set_cookie(Cookie::new("name", &*name))?;
        }
        Ok(with_entries(|list| {
            let entry = Entry { id: list.len() as u64 + 1, name, message };
            list.push(entry.clone());
            entry
        }))
    }
}

/// Routes the server must answer.
#[cfg(not(target_arch = "wasm32"))]
pub fn server_fns() -> lumivy::server::ServerFns {
    lumivy::server::ServerFns::new()
        .with(list_entries::route())
        .with(sign_guestbook::route())
}

/// The visitor's name from their last entry. The server reads the cookie and
/// sends the name with the page, so the browser hydrates the same value.
fn last_name() -> String {
    let ssr = use_ssr_data();
    if let Some(name) = ServerContext::current().and_then(|ctx| ctx.cookie("name")) {
        if let Some(ssr) = &ssr {
            ssr.insert("guestbook_name", name.as_str());
        }
        return name;
    }
    ssr.and_then(|s| s.take("guestbook_name"))
        .unwrap_or_default()
}

pub fn guestbook_page() -> View {
    lumivy::head::title("Gästebuch | Lumivy Fullstack");
    let entries = signal(Vec::<Entry>::new());
    let form = Form::new();
    let name = form.field(
        last_name(),
        [
            rules::required("Bitte einen Namen angeben."),
            rules::max_len(40, "Höchstens 40 Zeichen."),
        ],
    );
    let message = form.field(
        String::new(),
        [
            rules::required("Bitte eine Nachricht schreiben."),
            rules::max_len(140, "Höchstens 140 Zeichen."),
        ],
    );
    let sending = signal(false);
    // Set once the browser took over the form (tests wait for it).
    let ready = signal(false);

    let submit = move || {
        if !form.submit() || sending.get_untracked() {
            return;
        }
        sending.set(true);
        let (n, m) = (name.value.get_untracked(), message.value.get_untracked());
        spawn_local(async move {
            match sign_guestbook(n, m).await {
                Ok(entry) => {
                    entries.update(|list| list.push(entry));
                    name.reset(String::new());
                    message.reset(String::new());
                    form.reset_submitted();
                }
                Err(e) => message.set_error(e.message),
            }
            sending.set(false);
        });
    };

    let list = suspense_stream(
        "guestbook",
        list_entries(),
        || view! { <p class="loading">"Lade Einträge..."</p> },
        move |loaded: Result<Vec<Entry>, ServerFnError>| match loaded {
            Ok(list) => {
                entries.set(list);
                view! {
                    <ul class="entries">
                        {for_each(entries, |e| e.id, |e| view! {
                            <li><b>{e.name}</b>": " {e.message}</li>
                        })}
                    </ul>
                }
            }
            Err(e) => view! { <p class="err">{e.message}</p> },
        },
    );

    view! {
        <section class="page">
            <div class="card">
                <h1>"Gästebuch"</h1>
                {list}
            </div>
            <form
                class="card"
                id="guestbook-form"
                class:ready={ready}
                on:mount={move || ready.set(true)}
                on:submit={submit}
            >
                <label>"Name"
                    <input
                        id="gb-name"
                        bind:value={name.value}
                        on:blur={move || name.touch()}
                        aria-invalid={move || name.invalid()}
                    />
                </label>
                {show(move || name.invalid(), move || view! {
                    <p class="err" role="alert">{move || name.visible_error().unwrap_or_default()}</p>
                })}
                <label>"Nachricht"
                    <input
                        id="gb-message"
                        bind:value={message.value}
                        on:blur={move || message.touch()}
                        aria-invalid={move || message.invalid()}
                    />
                </label>
                {show(move || message.invalid(), move || view! {
                    <p class="err" role="alert">{move || message.visible_error().unwrap_or_default()}</p>
                })}
                <button type="submit" class="primary" disabled={move || sending.get()}>"Eintragen"</button>
            </form>
        </section>
    }
}
