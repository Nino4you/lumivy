//! `/islands`: a static page with interactive islands and a handler region. The browser
//! hydrates only the islands; the article around them stays plain HTML.

use lumivy::{
    handler, island, island_with, lazy, resumable_signal, signal, view, virtual_list, Handlers,
    HydrateOn, Islands, View,
};

/// Counter island. Props: the start value. The server computes the start;
/// the browser resumes it from `data-state` instead of using its fallback 0.
pub fn counter(start: i64) -> View {
    let initial = if cfg!(target_arch = "wasm32") {
        0
    } else {
        start
    };
    let n = resumable_signal(initial);
    view! {
        <button class="island-counter" on:click={move || n.update(|v| *v += 1)}>
            "Zähler: " {n}
        </button>
    }
}

/// Text field island that echoes its input. Props: the label.
pub fn echo(label: String) -> View {
    let text = signal(String::new());
    view! {
        <label class="island-echo">
            {label}
            <input bind:value={text}/>
            <output>{text}</output>
        </label>
    }
}

fn form_markup(label: String) -> View {
    let text = signal(String::new());
    let checked = signal(false);
    let submits = signal(0i64);
    view! {
        <form
            class="island-form"
            on:submit={move || {
                if let Some(ev) = lumivy::current_event() {
                    ev.prevent_default();
                }
                submits.update(|v| *v += 1);
            }}
        >
            <label>
                {label}
                <input class="island-form-text" bind:value={text}/>
            </label>
            <label class="island-form-check">
                <input type="checkbox" bind:checked={checked}/>
                "Haken"
            </label>
            <select class="island-form-multi" multiple="multiple">
                <option value="a">"A"</option>
                <option value="b">"B"</option>
                <option value="c">"C"</option>
            </select>
            <input class="island-form-file" type="file"/>
            <button type="submit">"Absenden"</button>
            <output class="island-form-state">{text}"|"{checked}"|"{submits}</output>
        </form>
    }
}

/// SSR side of the cleanup probe island.
pub fn cleanup_probe(_: ()) -> View {
    #[cfg(target_arch = "wasm32")]
    if let Some(scope) = lumivy::current_scope() {
        scope.on_cleanup(|| {
            let _ = lumivy::spawn_local(async {
                let _ = lumivy::fetch_text("GET", "/api/cleaned", None, "").await;
            });
        });
    }
    view! { <span class="cleanup-probe">"cleanup"</span> }
}

/// SSR side of the lazy form island.
pub fn form_island(label: String) -> View {
    form_markup(label)
}

/// Lazy form whose body and handlers load from their own split chunk.
#[lazy]
pub fn lazy_form(label: String) -> View {
    form_markup(label)
}

/// The view code of the slow counter, in its own split chunk. It increments
/// by two so the browser test also proves the deferred code ran; only its
/// body and state setup live here.
#[lazy]
pub fn lazy_counter(start: i64) -> View {
    let initial = if cfg!(target_arch = "wasm32") {
        0
    } else {
        start
    };
    let n = resumable_signal(initial);
    view! {
        <button class="island-counter" on:click={move || n.update(|v| *v += 2)}>
            "Zähler: " {n}
        </button>
    }
}

/// The counter behind a loading step, like a component whose code
/// arrives in its own chunk. In the browser it waits for `/api/notes`,
/// then loads `lazy_counter` from its chunk and binds its events.
pub async fn slow_counter(start: i64) -> View {
    #[cfg(target_arch = "wasm32")]
    let _ = lumivy::fetch_text("GET", "/api/notes", None, "").await;
    lazy_counter(start).await
}

/// The form behind a loading step; `lazy_form` comes from its own chunk.
pub async fn slow_form(label: String) -> View {
    #[cfg(target_arch = "wasm32")]
    let _ = lumivy::fetch_text("GET", "/api/notes", None, "").await;
    lazy_form(label).await
}

/// Virtualized list island: only the visible window of a long fixed-height
/// list is mounted, driven by the container's scroll position.
pub fn virtual_list_island(rows: usize) -> View {
    let scroll = signal(0.0f64);
    let items: Vec<usize> = (0..rows).collect();
    view! {
        <div
            class="virtual-viewport"
            style="height:120px;overflow-y:auto"
            on:scroll={move |ev| {
                let _ = &ev;
                #[cfg(target_arch = "wasm32")]
                if let Some(raw) = ev.raw().and_then(|r| r.downcast_ref::<web_sys::Event>()) {
                    if let Some(el) = raw
                        .target()
                        .and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(t).ok())
                    {
                        scroll.set(el.scroll_top() as f64);
                    }
                }
            }}
        >
            {virtual_list(items, scroll, 20.0, 120.0, 1, |i, _| {
                view! { <div class="virtual-row" style="height:20px">{format!("Zeile {i}")}</div> }
            })}
        </div>
    }
}

/// Experimental handler-level resumability: the body loads from its own chunk
/// and receives only the explicitly serialized `String` state.
#[lazy]
pub fn greet_handler(state: String) -> View {
    view! { <p class="handler-result">"Hallo "{state}"!"</p> }
}

/// Browser registry for handler regions on the islands page.
pub fn handler_registry() -> Handlers {
    lumivy::handlers().add_lazy("greet", greet_handler)
}

/// Every island the page uses, for the browser entry.
pub fn registry() -> Islands {
    lumivy::islands()
        .add("counter", counter)
        .add("echo", echo)
        .add_lazy("slow-counter", slow_counter)
        .add_lazy("slow-form", slow_form)
        .add("cleanup", cleanup_probe)
        .add("virtual-list", virtual_list_island)
}

/// The page body. Static parts never run in the browser.
pub fn islands_page() -> View {
    lumivy::head::title("Islands | Lumivy Fullstack");
    view! {
        <main class="islands">
            <h1>"Islands"</h1>
            <p class="static">"Dieser Text ist reines HTML ohne WASM-Code."</p>
            {island("counter", 5i64, counter)}
            {island_with("echo", "Echo".to_string(), HydrateOn::Interaction, echo)}
            <div class="slow">{island_with("slow-counter", 20i64, HydrateOn::Interaction, counter)}</div>
            <div class="slow-form">
                {island_with("slow-form", "Formular".to_string(), HydrateOn::Interaction, form_island)}
            </div>
            <div class="cleanup">{island("cleanup", (), cleanup_probe)}</div>
            <div class="virtual">{island("virtual-list", 200usize, virtual_list_island)}</div>
            {handler("greet", "Welt".to_string(), view! { <span class="handler-content"><button class="handler-button">"Begrüßen"</button></span> })}
            <div style="height:2000px"></div>
            {island_with("counter", 100i64, HydrateOn::Visible, counter)}
        </main>
    }
}
