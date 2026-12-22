//! Page title, meta and link tags set from views.
//!
//! Call these functions while a component, route page or branch is built.
//! A tag lasts as long as the view that set it. When several views set the
//! same tag, the latest wins, and the earlier value returns when that view
//! goes away. So the root component sets defaults and pages override them.
//!
//! Values take what attributes take: text, signals and closures. An
//! `Option` that is `None` counts as not set.
//!
//! On the server [`to_html`] returns the tags for `<head>`. The browser
//! updates `document.head` and takes over tags that are already there.
//!
//! ```rust
//! use lumivy_core::{signal, with_ssr_scope};
//! use lumivy_view::head;
//!
//! with_ssr_scope(|| {
//!     let unread = signal(2);
//!     head::title("Mail");
//!     head::title(move || format!("({}) Mail", unread.get()));
//!     head::meta("description", "Your inbox");
//!     assert_eq!(
//!         head::to_html(),
//!         "<title data-lumivy-head>(2) Mail</title>\
//!          <meta name=\"description\" content=\"Your inbox\" data-lumivy-head>",
//!     );
//! });
//! ```

use crate::attr::AttrValue;
use crate::ssr::escape_into;
#[cfg(target_arch = "wasm32")]
use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

/// The tag name, then attribute names and values, separated by NUL. Tags
/// with the same key replace each other.
type TagKey = Rc<str>;

const TITLE: &str = "title";

struct Entry {
    id: u32,
    key: TagKey,
    value: AttrValue,
    /// Last text of `value`. A signal in `value` may already be freed when
    /// this entry takes over again.
    #[cfg(target_arch = "wasm32")]
    text: Option<String>,
}

#[derive(Default)]
struct Tags {
    entries: Vec<Entry>,
    next_id: u32,
}

/// The tags of one page: one per SSR scope, else one per thread.
#[derive(Clone, Default)]
struct Store(Rc<RefCell<Tags>>);

thread_local! {
    static PAGE: Store = Store::default();
}

fn store() -> Option<Store> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(found) = lumivy_core::use_context::<Store>() {
            return Some(found);
        }
        if let Some(root) = lumivy_core::__ssr_scope() {
            return Some(root.use_context::<Store>().unwrap_or_else(|| {
                let fresh = Store::default();
                root.provide_context(fresh.clone());
                fresh
            }));
        }
    }
    PAGE.try_with(Store::clone).ok()
}

/// Set the page title.
pub fn title(text: impl Into<AttrValue>) {
    set(TITLE.into(), text.into());
}

/// Set `<meta name="..." content="...">`, for example `description` or `robots`.
pub fn meta(name: &str, content: impl Into<AttrValue>) {
    set(format!("meta\0name\0{name}").into(), content.into());
}

/// Set `<meta property="..." content="...">`, for example `og:title`.
pub fn property(property: &str, content: impl Into<AttrValue>) {
    set(format!("meta\0property\0{property}").into(), content.into());
}

/// Set `<link rel="..." href="...">`, for example `canonical`.
pub fn link(rel: &str, href: impl Into<AttrValue>) {
    link_with(rel, href, &[]);
}

/// Like [`link`] with more attributes. Links replace each other only when
/// `rel` and all of `attrs` are the same.
///
/// ```rust
/// use lumivy_view::head;
/// head::link_with("alternate", "/de/", &[("hreflang", "de")]);
/// head::link_with("alternate", "/en/", &[("hreflang", "en")]);
/// assert_eq!(head::to_html().matches("<link").count(), 2);
/// ```
pub fn link_with(rel: &str, href: impl Into<AttrValue>, attrs: &[(&'static str, &str)]) {
    let mut key = format!("link\0rel\0{rel}");
    for (name, value) in attrs {
        for part in [*name, *value] {
            key.push('\0');
            key.push_str(part);
        }
    }
    set(key.into(), href.into());
}

fn set(key: TagKey, value: AttrValue) {
    let Some(store) = store() else { return };
    let id = {
        let mut tags = store.0.borrow_mut();
        let id = tags.next_id;
        tags.next_id = id.wrapping_add(1);
        tags.entries.push(Entry {
            id,
            key: key.clone(),
            #[cfg(not(target_arch = "wasm32"))]
            value,
            #[cfg(target_arch = "wasm32")]
            value: value.clone(),
            #[cfg(target_arch = "wasm32")]
            text: None,
        });
        id
    };
    let owner = lumivy_core::__owner_scope();
    #[cfg(target_arch = "wasm32")]
    {
        let store = store.clone();
        let key = key.clone();
        let update = move || {
            let text = value.text_tracked();
            if let Some(e) = store.0.borrow_mut().entries.iter_mut().find(|e| e.id == id) {
                e.text = text;
            }
            apply(&store, &key);
        };
        match owner {
            Some(scope) => lumivy_core::Effect::__spawn_in(scope, update),
            None => std::mem::forget(lumivy_core::Effect::new(update)),
        }
    }
    if let Some(scope) = owner {
        scope.on_cleanup(move || {
            let removed = {
                let mut tags = store.0.borrow_mut();
                let at = tags.entries.iter().rposition(|e| e.id == id);
                at.map(|i| tags.entries.remove(i))
            };
            // Dropping user closures may run any code, so not under the borrow.
            drop(removed);
            #[cfg(target_arch = "wasm32")]
            apply(&store, &key);
        });
    }
}

/// The current tags as HTML, ready for `<head>`. The title comes first, the
/// others in the order they were first set.
///
/// Call it after rendering, because branches and routes set their tags while
/// they render. `lumivy::render_page` and
/// [`render_page_to_async_writer`](crate::render_page_to_async_writer) do that.
pub fn to_html() -> String {
    let Some(store) = store() else {
        return String::new();
    };
    // Reading a value runs user code, so not under the borrow.
    let all: Vec<(TagKey, AttrValue)> = {
        let tags = store.0.borrow();
        let entries = tags.entries.iter();
        entries.map(|e| (e.key.clone(), e.value.clone())).collect()
    };
    let mut out = String::new();
    write_tag(TITLE, &all, &mut out);
    for (i, (key, _)) in all.iter().enumerate() {
        if &**key != TITLE && all[..i].iter().all(|(k, _)| k != key) {
            write_tag(key, &all, &mut out);
        }
    }
    out
}

fn write_tag(key: &str, all: &[(TagKey, AttrValue)], out: &mut String) {
    let mut same = all.iter().rev().filter(|(k, _)| &**k == key);
    let Some(text) = same.find_map(|(_, value)| value.text_untracked()) else {
        return;
    };
    let mut parts = key.split('\0');
    let tag = parts.next().unwrap_or_default();
    out.push('<');
    out.push_str(tag);
    if tag == TITLE {
        out.push_str(" data-lumivy-head>");
        escape_into(&text, out);
        out.push_str("</title>");
        return;
    }
    while let (Some(name), Some(value)) = (parts.next(), parts.next()) {
        push_attr(name, value, out);
    }
    push_attr(if tag == "link" { "href" } else { "content" }, &text, out);
    out.push_str(" data-lumivy-head>");
}

fn push_attr(name: &str, value: &str, out: &mut String) {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    escape_into(value, out);
    out.push('"');
}

/// Writes one tag to the document. `None` gives the tag up.
#[cfg(target_arch = "wasm32")]
type Sink = fn(&str, Option<&str>);

#[cfg(target_arch = "wasm32")]
lumivy_core::__local_storage! {
    static SINK: Cell<Option<Sink>> = const { Cell::new(None) };
}

#[cfg(target_arch = "wasm32")]
#[doc(hidden)]
#[inline]
pub fn __set_sink(sink: Sink) {
    SINK.with(|s| s.set(Some(sink)));
}

/// Write tags that were set before there was a sink.
#[cfg(target_arch = "wasm32")]
#[doc(hidden)]
pub fn __sync() {
    let Some(store) = store() else { return };
    let keys: Vec<TagKey> = {
        let tags = store.0.borrow();
        tags.entries.iter().map(|e| e.key.clone()).collect()
    };
    for key in keys {
        apply(&store, &key);
    }
}

#[cfg(target_arch = "wasm32")]
fn apply(store: &Store, key: &TagKey) {
    let Some(sink) = SINK.with(Cell::get) else {
        return;
    };
    let tags = store.0.borrow();
    let mut same = tags.entries.iter().rev().filter(|e| e.key == *key);
    sink(key, same.find_map(|e| e.text.as_deref()));
}
