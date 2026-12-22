use crate::attr::{AttrValue, NodeRef};
use crate::builder::ElementBuilder;
use crate::control::{DynamicView, KeyedListView, ShowView};
use crate::event::EventHandler;
use crate::stream::AsyncSuspenseView;
use crate::template::TemplateView;
use crate::text::{dyn_computed, dyn_text, fast_signal_text, DynamicText};
use lumivy_core::{Computed, Signal};
use std::rc::Rc;

/// A DOM element description, before rendering.
pub struct Element {
    pub tag: String,
    pub attrs: Vec<(String, AttrValue)>,
    pub dyn_classes: Vec<(String, Rc<dyn Fn() -> bool>)>,
    pub dyn_styles: Vec<(String, Rc<dyn Fn() -> String>)>,
    pub children: Vec<View>,
    pub node_ref: Option<NodeRef>,
    pub on_mount: Option<Rc<dyn Fn()>>,
    pub on_click: Option<Rc<dyn Fn()>>,
    pub on_input: Option<Rc<dyn Fn(String)>>,
    pub on_submit: Option<Rc<dyn Fn()>>,
    pub on_change: Option<Rc<dyn Fn(String)>>,
    pub on_keydown: Option<Rc<dyn Fn(String)>>,
    pub on_blur: Option<Rc<dyn Fn()>>,
    pub on_focus: Option<Rc<dyn Fn()>>,
    /// Other DOM events (`on:<name>`): event type and handler.
    pub events: Vec<(&'static str, EventHandler)>,
    /// The `view!` or `el` call that built this element (feature `lens`).
    #[cfg(feature = "lens")]
    pub origin: Option<lumivy_core::lens::Origin>,
}

/// The whole view tree.
///
/// `#[non_exhaustive]`: new variants can arrive in a minor release. Only
/// renderers should match on it, with a `_` arm.
#[allow(clippy::large_enum_variant)]
#[derive(Default)]
#[non_exhaustive]
pub enum View {
    Element(Element),
    /// Fixed text.
    Text(String),
    /// Fixed static string literal without heap allocation at view construction.
    StaticText(&'static str),
    /// Text bound to a `Signal<String>` — the renderer creates ONE text node
    /// and an effect that rewrites its value. No re-render of siblings.
    Dynamic(Signal<String>),
    /// Type-erased reactive text (`Signal<T: Display>`, `Computed<T>`, or closure).
    DynamicText(DynamicText),
    /// Reactive subtree replacement (`dyn_view`).
    DynamicView(DynamicView),
    /// Reactive conditional subtree (`show` / `show_or`).
    Show(ShowView),
    /// Reactive keyed list (`for_each` / `keyed_list`).
    KeyedList(KeyedListView),
    /// Portal mounting its child subtree into an external CSS-selector target.
    Portal {
        target: String,
        child: Box<View>,
    },
    Fragment(Vec<View>),
    /// Precompiled static HTML template with dynamic holes (emitted by `view!` on `wasm32`).
    Template(TemplateView),
    /// Async streaming suspense boundary (`suspense_future`).
    AsyncSuspense(AsyncSuspenseView),
    #[default]
    Empty,
}

impl From<&str> for View {
    fn from(s: &str) -> Self {
        View::Text(s.to_string())
    }
}
impl From<String> for View {
    fn from(s: String) -> Self {
        View::Text(s)
    }
}
impl From<Signal<String>> for View {
    fn from(s: Signal<String>) -> Self {
        View::Dynamic(s)
    }
}
impl From<Computed<String>> for View {
    fn from(c: Computed<String>) -> Self {
        View::Dynamic(c.as_signal())
    }
}
impl From<ElementBuilder> for View {
    fn from(b: ElementBuilder) -> Self {
        b.build()
    }
}
impl From<Option<View>> for View {
    fn from(opt: Option<View>) -> Self {
        opt.unwrap_or(View::Empty)
    }
}
impl From<Vec<View>> for View {
    fn from(children: Vec<View>) -> Self {
        View::Fragment(children)
    }
}

macro_rules! impl_fast_signal_views {
    ($($t:ty),* $(,)?) => {
        $(
            impl From<Signal<$t>> for View {
                #[inline]
                fn from(s: Signal<$t>) -> Self {
                    fast_signal_text(s)
                }
            }
            impl From<Computed<$t>> for View {
                #[inline]
                fn from(c: Computed<$t>) -> Self {
                    fast_signal_text(c.as_signal())
                }
            }
        )*
    };
}

impl_fast_signal_views!(i32, i64, u32, u64, usize, isize, bool);

macro_rules! impl_float_signal_views {
    ($($t:ty),* $(,)?) => {
        $(
            impl From<Signal<$t>> for View {
                #[inline]
                fn from(s: Signal<$t>) -> Self {
                    dyn_text(s)
                }
            }
            impl From<Computed<$t>> for View {
                #[inline]
                fn from(c: Computed<$t>) -> Self {
                    dyn_computed(c)
                }
            }
        )*
    };
}

impl_float_signal_views!(f32, f64);

macro_rules! impl_static_numeric_views {
    ($($t:ty),* $(,)?) => {
        $(
            impl From<$t> for View {
                #[inline]
                fn from(v: $t) -> Self {
                    View::Text(v.to_string())
                }
            }
        )*
    };
}

impl_static_numeric_views!(
    char, i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize, f32, f64
);

pub fn text(s: impl Into<String>) -> View {
    View::Text(s.into())
}

/// Zero-allocation static text node.
#[inline]
pub fn static_text(s: &'static str) -> View {
    View::StaticText(s)
}

pub fn fragment(children: impl IntoIterator<Item = View>) -> View {
    View::Fragment(children.into_iter().collect())
}

#[cfg(test)]
mod variant_guard {
    use super::View;

    // Renderers outside this crate need a `_` arm and lose the exhaustiveness
    // check. This match fails to compile when a variant is added: then update
    // lumivy-web (`hydrate.rs`, `web/mod.rs`, `web/template.rs`,
    // `tests/mock_dom.rs`).
    fn every_variant_is_handled(v: &View) -> &'static str {
        match v {
            View::Element(_) => "Element",
            View::Text(_) => "Text",
            View::StaticText(_) => "StaticText",
            View::Dynamic(_) => "Dynamic",
            View::DynamicText(_) => "DynamicText",
            View::DynamicView(_) => "DynamicView",
            View::Show(_) => "Show",
            View::KeyedList(_) => "KeyedList",
            View::Portal { .. } => "Portal",
            View::Fragment(_) => "Fragment",
            View::Template(_) => "Template",
            View::AsyncSuspense(_) => "AsyncSuspense",
            View::Empty => "Empty",
        }
    }

    #[test]
    fn guard_compiles() {
        assert_eq!(every_variant_is_handled(&View::Empty), "Empty");
    }
}
