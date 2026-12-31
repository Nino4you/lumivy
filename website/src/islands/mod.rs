//! Islands: the interactive parts of a page. The site generator renders
//! each one to HTML inside `<div data-island="name">`, and the browser
//! hydrates it with the same function and the same props.

pub mod bench;
pub mod chrome;
pub mod hero;
pub mod tour;

use crate::content::Lang;
use crate::demos;
use lumivy::{signal, use_context, Signal, View};

/// What an island gets from its page; written as `data-*` attributes.
#[derive(Clone, Debug)]
pub struct Props {
    /// Site path of the page, e.g. `/docs/syntax/`.
    pub path: String,
    pub lang: Lang,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Toast {
    pub id: u32,
    pub text: String,
}

/// State shared by all islands of a page.
#[derive(Clone, Copy)]
pub struct App {
    pub palette_open: Signal<bool>,
    pub toasts: Signal<Vec<Toast>>,
    next_toast: Signal<u32>,
}

impl App {
    pub fn new() -> Self {
        Self {
            palette_open: signal(false),
            toasts: signal(Vec::new()),
            next_toast: signal(1),
        }
    }

    /// Shows a short status message; it disappears after a few seconds.
    pub fn toast(&self, text: impl Into<String>) {
        let id = self.next_toast.get_untracked();
        self.next_toast.set(id + 1);
        let text = text.into();
        self.toasts.update(|t| {
            t.push(Toast { id, text });
            if t.len() > 3 {
                t.remove(0);
            }
        });
        let toasts = self.toasts;
        crate::platform::after_ms(2800, move || toasts.update(|t| t.retain(|x| x.id != id)));
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

/// The page's shared state; falls back to a fresh one outside a page.
pub fn app() -> App {
    use_context::<App>().unwrap_or_default()
}

/// Builds the island called `name`, or `None` if there is no such island.
pub fn render(name: &str, props: &Props) -> Option<View> {
    Some(match name {
        "chrome" => chrome::chrome(props),
        "vote" => vote(props.lang),
        "hero" => hero::hero(props),
        "tour" => tour::tour(props),
        "bench" => bench::bench(),
        "sortable" => demos::sortable::demo(),
        "settings" => demos::settings::demo(),
        "wave" => demos::wave::demo(),
        _ => return None,
    })
}

/// Simulate the server response locally on the static site.
async fn save_vote(accept: bool) -> Result<(), ()> {
    use std::{cell::Cell, future::poll_fn, rc::Rc, task::Poll};
    let ready = Rc::new(Cell::new(false));
    let mut started = false;
    poll_fn(move |cx| {
        if ready.get() {
            return Poll::Ready(());
        }
        if !started {
            started = true;
            let ready = ready.clone();
            let wake = cx.waker().clone();
            crate::platform::after_ms(900, move || {
                ready.set(true);
                wake.wake();
            });
        }
        Poll::Pending
    })
    .await;
    accept.then_some(()).ok_or(())
}

fn vote(lang: Lang) -> View {
    use lumivy::{mutation, optimistic, view};
    let de = lang == Lang::De;
    let votes = signal(12u32);
    let shown = optimistic(votes);
    let save = mutation(save_vote)
        .optimistic(shown, |count, _| *count += 1)
        .on_success(move |_, _| votes.update(|count| *count += 1));
    let button = |accept, label: &'static str| {
        view! {
            <button type="button" class={if accept { "btn" } else { "btn quiet" }}
                disabled={move || save.pending()} on:click={move || save.run(accept)}>{label}</button>
        }
    };
    let yes = button(true, if de { "Abstimmen" } else { "Vote" });
    let no = button(
        false,
        if de {
            "Fehler simulieren"
        } else {
            "Simulate failure"
        },
    );
    view! {
        <div class="bench-stage">
            <h3>{if de { "Stimmen" } else { "Votes" }}" · "{move || shown.get().to_string()}</h3>
            <div class="actions">{yes}{no}</div>
            <p class="demo-status" role="status">{move || match (save.pending(), save.error(), save.value(), de) {
                (true, _, _, true) => "Stimme wird gespeichert …",
                (true, _, _, false) => "Saving vote…",
                (_, Some(_), _, true) => "Speichern fehlgeschlagen. Die letzte Stimme wurde zurückgenommen.",
                (_, Some(_), _, false) => "Save failed. The last vote was rolled back.",
                (_, _, Some(_), true) => "Stimme gespeichert.",
                (_, _, Some(_), false) => "Vote saved.",
                (_, _, _, true) => "Lokale Demo mit simulierter Serverantwort.",
                _ => "Local demo with a simulated server response.",
            }}</p>
        </div>
    }
}
