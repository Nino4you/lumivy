//! Guestbook page: server functions, a hydratable streamed list and
//! validated form input that shows at once and also works without WASM.

use lumivy::form::{rules, Form};
#[cfg(not(target_arch = "wasm32"))]
use lumivy::server::{context, Cookie};
use lumivy::server::{ServerContext, ServerFnError};
use lumivy::{
    for_each, mutation, optimistic, server_fn, show, signal, suspense_stream, transfer,
    use_ssr_data, view, View,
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
    let shown = optimistic(entries);
    // Set when the form was sent without WASM and the server refused it.
    let rejected = sign_guestbook::rejected();
    let sent = |field: &str| rejected.as_ref().map(|r| r.value(field));
    let form = Form::new();
    let name = form.field(
        sent("name").unwrap_or_else(last_name),
        [
            rules::required("Bitte einen Namen angeben."),
            rules::max_len(40, "Höchstens 40 Zeichen."),
        ],
    );
    let message = form.field(
        sent("message").unwrap_or_default(),
        [
            rules::required("Bitte eine Nachricht schreiben."),
            rules::max_len(140, "Höchstens 140 Zeichen."),
        ],
    );
    if let Some(r) = rejected {
        message.set_error(r.error.message);
    }
    // Set once the browser took over the form (tests wait for it).
    let ready = signal(false);

    let sign = mutation(|(name, message)| sign_guestbook(name, message))
        .optimistic(shown, |list, (name, message): &(String, String)| {
            list.push(Entry {
                id: u64::MAX - list.len() as u64,
                name: name.clone(),
                message: message.clone(),
            });
        })
        .on_success(move |entry, _| entries.update(|list| list.push(entry.clone())))
        .on_error(move |e, (_, text)| {
            // The visitor may have left the page or typed something new.
            if message.value.is_alive() && message.value.with_untracked(String::is_empty) {
                message.value.set(text.clone());
            }
            message.set_error(&*e.message);
        });
    let submit = move || {
        if form.submit() && !sign.pending() {
            sign.run((name.value.get_untracked(), message.value.get_untracked()));
            message.reset(String::new());
            form.reset_submitted();
        }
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
                        {for_each(shown.as_signal(), |e| e.id, |e| view! {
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
                method="post"
                class:ready={ready}
                on:mount={move || ready.set(true)}
                on:submit={submit}
            >
                {sign_guestbook::form_input()}
                <label>"Name"
                    <input
                        id="gb-name"
                        name="name"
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
                        name="message"
                        bind:value={message.value}
                        on:blur={move || message.touch()}
                        aria-invalid={move || message.invalid()}
                    />
                </label>
                {show(move || message.invalid(), move || view! {
                    <p class="err" role="alert">{move || message.visible_error().unwrap_or_default()}</p>
                })}
                <button type="submit" class="primary" disabled={move || sign.pending()}>"Eintragen"</button>
            </form>
        </section>
    }
}
