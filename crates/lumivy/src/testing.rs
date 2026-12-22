//! Native handler tests against a current snapshot of a view, and
//! update contracts against a mounted native DOM.
//!
//! # Snapshot helpers
//!
//! Pass an HTML id without a leading `#`. Each call resolves exactly one
//! element, then invokes its handler after releasing list borrows. Like SSR,
//! lookup rebuilds dynamic branches. Keep state that must survive a lookup
//! outside the branch. This does not simulate browser defaults, bubbling,
//! disabled controls, focus, layout, or a mounted DOM.
//!
//! ```rust
//! use lumivy::{render_to_string, signal, testing, view, with_ssr_scope};
//!
//! with_ssr_scope(|| {
//!     let name = signal(String::new());
//!     let form = view! {
//!         <input id="name" bind:value={name} />
//!         <p>{name}</p>
//!     };
//!     testing::input(&form, "name", "Ada & Lin").unwrap();
//!     assert!(render_to_string(&form).contains("<p>Ada &amp; Lin</p>"));
//! });
//! ```

//!
//! # Update contracts
//!
//! [`mount`] renders a view into a native DOM with the same reconciler as
//! the browser and counts every DOM operation as [`DomOps`].
//! [`assert_updates!`](crate::assert_updates) checks the operations one
//! interaction causes. Every counter not named must stay 0, so an
//! interaction that starts to rebuild a list or touch extra nodes fails.
//!
//! ```rust
//! use lumivy::{assert_updates, signal, testing, view};
//!
//! let count = signal(0);
//! let ui = testing::mount(&view! {
//!     <button id="inc" on:click={move || count.update(|n| *n += 1)}>"+"</button>
//!     <p>{count}</p>
//! });
//! assert_updates!(ui, ui.click("inc").unwrap(), text_writes = 1);
//! assert!(ui.html().contains("<p>1</p>"));
//! ```
//!
//! The native DOM builds plain elements where the browser clones compiled
//! templates, so creation counts can differ from the browser. Binding
//! updates match it: one text write per changed text node, one attribute
//! write per changed binding, class writes only on real toggles. A
//! cleared list counts one removal per node, where the browser may clear
//! the parent at once.

use crate::{untrack, Element, Event, EventSource, View};
use lumivy_view::{__view_convert::with_event_checked, event::with_current_event};
use lumivy_web::__native::NativeMount;

pub use lumivy_web::__native::DomOps;

#[derive(Default)]
struct Lookup<'a> {
    id: &'a str,
    matches: usize,
    event: Option<&'a str>,
    handler: Option<Handler>,
    text: String,
}

impl<'a> Lookup<'a> {
    fn find(view: &View, id: &'a str, event: Option<&'a str>) -> Result<Self, String> {
        let mut lookup = Self {
            id,
            event,
            ..Self::default()
        };
        untrack(|| lookup.visit(view, false));
        if lookup.matches != 1 {
            return Err(format!(
                "expected one element with id {id:?}, found {}",
                lookup.matches
            ));
        }
        Ok(lookup)
    }

    // One traversal both detects duplicate ids and reads the selected subtree.
    // Rebuilding a dynamic branch twice could observe two different snapshots.
    fn visit(&mut self, view: &View, mut collect: bool) {
        match view {
            View::Element(el) => {
                if el.attrs.iter().any(|(key, attr)| {
                    key == "id" && attr.text_untracked().as_deref() == Some(self.id)
                }) {
                    self.matches += 1;
                    if let Some(name) = self.event {
                        self.handler = handler(el, name);
                    } else {
                        collect = true;
                    }
                }
                for child in &el.children {
                    self.visit(child, collect);
                }
            }
            View::Fragment(children) => {
                for child in children {
                    self.visit(child, collect);
                }
            }
            View::Template(t) => {
                for hole in t.holes.iter() {
                    if let lumivy_view::TemplateHole::Slot(sub) = hole {
                        self.visit(sub, collect);
                    }
                }
            }
            // Portal children have their own physical parent but remain addressable.
            View::Portal { child, .. } => self.visit(child, false),
            View::Show(show) => self.visit(&show.build_branch(show.eval_cond_untracked()), collect),
            View::DynamicView(dynamic) => self.visit(&dynamic.build_untracked(), collect),
            View::KeyedList(list) => list.for_each_ssr(&mut |row| self.visit(&row, collect)),
            View::StaticText(s) if collect => self.text.push_str(s),
            View::Text(s) if collect => self.text.push_str(s),
            View::Dynamic(s) if collect => s.with_untracked(|v| self.text.push_str(v)),
            View::DynamicText(t) if collect => self.text.push_str(&t.to_string_untracked()),
            _ => {}
        }
    }
}

/// Read the concatenated, unescaped text nodes below a unique HTML id.
/// Includes dynamic branches and list rows in tree order. Excludes attributes
/// (including input values), portal contents rendered elsewhere and CSS.
pub fn text(view: &View, id: &str) -> Result<String, String> {
    Ok(Lookup::find(view, id, None)?.text)
}

type Handler = Box<dyn FnOnce(&Event)>;

fn typed_handler(el: &Element, name: &str) -> Option<Handler> {
    match name {
        "click" | "submit" | "focus" | "blur" => {
            let f = match name {
                "click" => &el.on_click,
                "submit" => &el.on_submit,
                "focus" => &el.on_focus,
                _ => &el.on_blur,
            }
            .clone()?;
            Some(Box::new(move |_| f()))
        }
        "input" | "change" | "keydown" => {
            let f = match name {
                "input" => &el.on_input,
                "change" => &el.on_change,
                _ => &el.on_keydown,
            }
            .clone()?;
            let key = name == "keydown";
            Some(Box::new(move |ev| {
                let value = if key { ev.key() } else { ev.value() };
                f(value.unwrap_or_default());
            }))
        }
        _ => None,
    }
}

fn handler(el: &Element, name: &str) -> Option<Handler> {
    let typed = typed_handler(el, name);
    let listeners: Vec<_> = el
        .events
        .iter()
        .filter(|(kind, _)| *kind == name)
        .map(|(_, f)| f.clone())
        .collect();
    if listeners.is_empty() {
        return typed;
    }
    // Typed clicks are delegated to the document. Other typed handlers
    // are installed on the element before generic listeners.
    let delegated = name == "click";
    Some(Box::new(move |ev| {
        let mut typed = typed;
        if !delegated {
            if let Some(run) = typed.take() {
                run(ev);
            }
        }
        for f in listeners {
            f(ev);
        }
        if let Some(run) = typed {
            run(ev);
        }
    }))
}

/// Deliver an event, including custom events created with [Event::new].
/// Missing and duplicate ids or missing handlers return an error before dispatch.
pub fn dispatch(view: &View, id: &str, event: Event) -> Result<(), String> {
    let name = event.event_type();
    let found = Lookup::find(view, id, Some(&name))?.handler;
    let run = found.ok_or_else(|| format!("element {id:?} has no on:{name} handler"))?;
    run_handler(run, &event);
    Ok(())
}

fn run_handler(run: Handler, event: &Event) {
    lumivy_core::__turn(|| {
        with_current_event(event, || with_event_checked(event.checked(), || run(event)))
    });
}

#[derive(Default)]
struct TestEvent {
    kind: &'static str,
    value: Option<String>,
    key: Option<String>,
    checked: Option<bool>,
}

impl EventSource for TestEvent {
    fn event_type(&self) -> String {
        self.kind.to_owned()
    }
    fn value(&self) -> Option<String> {
        self.value.clone()
    }
    fn key(&self) -> Option<String> {
        self.key.clone()
    }
    fn checked(&self) -> Option<bool> {
        self.checked
    }
}

fn test_event(
    kind: &'static str,
    value: Option<&str>,
    key: Option<&str>,
    checked: Option<bool>,
) -> Event {
    Event::new(TestEvent {
        kind,
        value: value.map(Into::into),
        key: key.map(Into::into),
        checked,
    })
}

/// Call `on:click`.
pub fn click(view: &View, id: &str) -> Result<(), String> {
    dispatch(view, id, test_event("click", None, None, None))
}

/// Call `on:submit`.
pub fn submit(view: &View, id: &str) -> Result<(), String> {
    dispatch(view, id, test_event("submit", None, None, None))
}

/// Send text through `on:input`, including `bind:value` on text fields.
pub fn input(view: &View, id: &str, value: &str) -> Result<(), String> {
    dispatch(view, id, test_event("input", Some(value), None, None))
}

/// Send a value through `on:change`.
pub fn change(view: &View, id: &str, value: &str) -> Result<(), String> {
    dispatch(view, id, test_event("change", Some(value), None, None))
}

/// Send a checkbox change with explicit checked state and default value `on`.
pub fn set_checked(view: &View, id: &str, checked: bool) -> Result<(), String> {
    dispatch(
        view,
        id,
        test_event("change", Some("on"), None, Some(checked)),
    )
}

/// Send a key name through `on:keydown`.
pub fn keydown(view: &View, id: &str, key: &str) -> Result<(), String> {
    dispatch(view, id, test_event("keydown", None, Some(key), None))
}

/// Mount `view` into a native DOM that counts DOM operations.
///
/// Unlike the snapshot helpers above, the view is built once and stays
/// mounted: handlers, dynamic branches and list rows keep their state
/// between calls, as in the browser. Drop the handle to dispose the view.
pub fn mount(view: &View) -> TestMount {
    #[cfg(feature = "lens")]
    let doctor = DoctorFile::open();
    TestMount {
        inner: NativeMount::new(view),
        #[cfg(feature = "lens")]
        _doctor: doctor,
    }
}

/// Collects what Lens Doctor finds while a view is mounted and appends it to
/// the file named by `LUMIVY_DOCTOR_OUT`, for `lumivy check --doctor`.
#[cfg(feature = "lens")]
struct DoctorFile {
    session: crate::lens::doctor::Session,
    path: std::ffi::OsString,
}

#[cfg(feature = "lens")]
impl DoctorFile {
    fn open() -> Option<Self> {
        let path = std::env::var_os("LUMIVY_DOCTOR_OUT")?;
        let session = crate::lens::doctor::Session::start();
        Some(Self { session, path })
    }
}

#[cfg(feature = "lens")]
impl Drop for DoctorFile {
    fn drop(&mut self) {
        use std::io::Write as _;
        // One line per mount, written at once: tests run in parallel.
        let line = self.session.report().to_json() + "\n";
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path);
        if let Err(e) = file.and_then(|mut f| f.write_all(line.as_bytes())) {
            eprintln!("lens doctor cannot write {:?}: {e}", self.path);
        }
    }
}

/// A view mounted by [`mount`].
pub struct TestMount {
    inner: NativeMount,
    #[cfg(feature = "lens")]
    _doctor: Option<DoctorFile>,
}

impl TestMount {
    /// All operations since the mount started, including building it.
    pub fn ops(&self) -> DomOps {
        self.inner.ops()
    }

    /// Run `action` and return the DOM operations it caused.
    pub fn measure(&self, action: impl FnOnce()) -> DomOps {
        let before = self.inner.ops();
        action();
        self.inner.ops().since(&before)
    }

    /// Run `action` and return its DOM operations together with the
    /// signals that changed and the effects that ran.
    #[cfg(feature = "lens")]
    pub fn trace(&self, action: impl FnOnce()) -> (DomOps, crate::lens::Trace) {
        crate::lens::trace(|| self.measure(action))
    }

    /// The mounted tree as HTML with tags, classes, styles and text.
    /// Other attributes are left out; read them with [`TestMount::attr`].
    pub fn html(&self) -> String {
        self.inner.html()
    }

    /// Current value of attribute `name` on the mounted element `id`.
    pub fn attr(&self, id: &str, name: &str) -> Result<Option<String>, String> {
        self.inner.attr(id, name)
    }

    /// Deliver an event to the mounted element `id`.
    pub fn dispatch(&self, id: &str, event: Event) -> Result<(), String> {
        let name = event.event_type();
        let listeners = self.inner.listeners(id)?;
        let run = listeners
            .and_then(|el| handler(&el, &name))
            .ok_or_else(|| format!("element {id:?} has no on:{name} handler"))?;
        run_handler(run, &event);
        Ok(())
    }

    /// Call `on:click` on the mounted element `id`.
    pub fn click(&self, id: &str) -> Result<(), String> {
        self.dispatch(id, test_event("click", None, None, None))
    }

    /// Call `on:submit` on the mounted element `id`.
    pub fn submit(&self, id: &str) -> Result<(), String> {
        self.dispatch(id, test_event("submit", None, None, None))
    }

    /// Send text through `on:input` of the mounted element `id`.
    pub fn input(&self, id: &str, value: &str) -> Result<(), String> {
        self.dispatch(id, test_event("input", Some(value), None, None))
    }

    /// Send a value through `on:change` of the mounted element `id`.
    pub fn change(&self, id: &str, value: &str) -> Result<(), String> {
        self.dispatch(id, test_event("change", Some(value), None, None))
    }

    /// Send a checkbox change to the mounted element `id`.
    pub fn set_checked(&self, id: &str, checked: bool) -> Result<(), String> {
        self.dispatch(id, test_event("change", Some("on"), None, Some(checked)))
    }

    /// Send a key name through `on:keydown` of the mounted element `id`.
    pub fn keydown(&self, id: &str, key: &str) -> Result<(), String> {
        self.dispatch(id, test_event("keydown", None, Some(key), None))
    }
}

#[doc(hidden)]
#[track_caller]
pub fn __assert_updates(mount: &TestMount, action: &str, expected: DomOps, run: impl FnOnce()) {
    #[cfg(feature = "lens")]
    let (actual, trace) = crate::lens::trace(|| mount.measure(run));
    #[cfg(not(feature = "lens"))]
    let actual = mount.measure(run);
    if actual == expected {
        return;
    }
    let fields = [
        ("elements", actual.elements, expected.elements),
        ("texts", actual.texts, expected.texts),
        ("text_writes", actual.text_writes, expected.text_writes),
        ("attr_writes", actual.attr_writes, expected.attr_writes),
        ("class_writes", actual.class_writes, expected.class_writes),
        ("style_writes", actual.style_writes, expected.style_writes),
        ("inserts", actual.inserts, expected.inserts),
        ("removes", actual.removes, expected.removes),
    ];
    let mut msg = format!("update contract broken for `{action}`:");
    for (name, got, want) in fields {
        if got != want {
            msg.push_str(&format!("\n  {name}: expected {want}, got {got}"));
        }
    }
    #[cfg(feature = "lens")]
    msg.push_str(&format!("\nreactive work (lens):\n{trace}"));
    #[cfg(not(feature = "lens"))]
    msg.push_str("\nenable the `lens` feature to see which signals and effects ran");
    panic!("{msg}");
}
