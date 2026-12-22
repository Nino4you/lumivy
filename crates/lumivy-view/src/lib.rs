#![cfg_attr(doctest, doc = include_str!("../README.md"))]

//! The view tree: plain data describing UI, built with `view!` or builders.
//!
//! A `View` is just data. The WASM renderer (`lumivy-web`) turns it into
//! DOM nodes once and then updates only signal-bound text/attributes,
//! conditional [`show`] regions, and keyed [`for_each`]/[`keyed_list`]
//! sequences; [`render_to_string`] turns it into HTML for SSR/tests — both
//! walk the same tree, so what you test is what you ship.
//!
//! ```rust
//! use lumivy_core::signal;
//! use lumivy_view::{render_to_string, view};
//! let name = signal("Welt".to_string());
//! let v = view! { <p class="greeting">"Hallo " {name}</p> };
//! assert_eq!(render_to_string(&v), "<p class=\"greeting\">Hallo Welt</p>");
//! ```

#![warn(clippy::undocumented_unsafe_blocks)]

mod attr;
mod builder;
mod control;
mod convert;
pub mod each;
pub mod event;
mod handler;
pub mod head;
pub mod html;
pub mod interpolate;
mod island;
mod ssr;
mod stream;
pub mod template;
mod text;
mod view;
mod virtual_list;

pub use attr::{is_aria_bool_attr, AttrOutput, AttrValue, NodeRef};
pub use builder::{el, ElementBuilder};
#[allow(deprecated)]
pub use control::error_boundary_reactive;
pub use control::{
    dyn_view, error_boundary, for_each, keyed_list, portal, show, show_or, suspense,
    suspense_resource, try_view, when, DynamicView, ErrorBoundaryOutput, Key, KeyedListView,
    KeyedRowBuilder, ShowView,
};
#[doc(hidden)]
pub use convert::{__AttrWrap, __CondWrap, __StyleWrap, __ViewWrap, __view_convert};
pub use each::each;
pub use event::{current_event, Event, EventHandler, EventSource};
pub use handler::{handler, handler_on, HANDLER_TAG};
pub use interpolate::{interpolate, TextPart};
pub use island::{island, island_with, HydrateOn, ISLAND_TAG};
pub use ssr::{render_into_buf, render_to_string, render_to_writer};
pub use stream::{
    lazy_view, render_page_to_async_writer, render_to_async_writer, render_to_async_writer_with,
    suspense_future, suspense_stream, AsyncSuspenseView, AsyncWrite, StreamOptions, ViewThunk,
    STREAM_SWAP_JS,
};
pub use template::{TemplateHole, TemplateView};
pub use text::{bound_text, dyn_computed, dyn_text, reactive, DynamicText};
pub use view::{fragment, static_text, text, Element, View};
pub use virtual_list::{virtual_list, virtual_range, VirtualRange};

#[doc(hidden)]
pub use lumivy_macros::__component_call;
#[doc(hidden)]
pub use lumivy_macros::__view_impl;
#[doc(inline)]
pub use lumivy_macros::component;
#[doc(hidden)]
pub use lumivy_macros::lazy as __lazy_attr;

/// Calls a component without `#[component]`: props in written order, then
/// the children. See `emit_component` in `lumivy-template`.
#[doc(hidden)]
#[macro_export]
macro_rules! __positional_call {
    ($krate:tt $path:tt $props:tt [empty] $wrap:tt) => {
        $crate::__positional_call! { $krate $path $props [($crate::View::Empty)] $wrap }
    };
    ($krate:tt ($($path:tt)*) { $($name:tt ($($value:tt)*))* } [$(($($children:tt)*))?] ()) => {
        $($path)*($($($value)*,)* $($($children)*)?)
    };
    ($krate:tt $path:tt $props:tt $children:tt ($($wrap:tt)+)) => {
        $($wrap)+($crate::__positional_call! { $krate $path $props $children () })
    };
}

/// Declarative HTML-like syntax expanding directly to [`View`] trees.
#[macro_export]
macro_rules! view {
    ($($tt:tt)*) => {
        $crate::__view_impl! { @crate ($crate) $($tt)* }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumivy_core::signal;

    #[test]
    fn builder_and_classes_merge() {
        let v = el("button")
            .class("md-btn")
            .class("filled")
            .attr("type", "button")
            .child("OK")
            .build();
        assert_eq!(
            render_to_string(&v),
            r#"<button class="md-btn filled" type="button">OK</button>"#
        );
    }

    #[test]
    fn escapes_text_and_attrs() {
        let v = el("p").attr("title", "\"x\"").child("<script>").build();
        assert_eq!(
            render_to_string(&v),
            r#"<p title="&quot;x&quot;">&lt;script&gt;</p>"#
        );
    }

    #[test]
    fn dynamic_text_uses_current_value() {
        let s = signal("a".to_string());
        let v = fragment([text("v="), s.into()]);
        assert_eq!(render_to_string(&v), "v=a");
        s.set("b".into());
        assert_eq!(render_to_string(&v), "v=b");
    }

    #[test]
    fn void_elements_have_no_close_tag() {
        let v = el("input").attr("type", "text").build();
        assert_eq!(render_to_string(&v), r#"<input type="text">"#);
    }
}
