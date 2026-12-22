//! Zero-dependency declarative `view!` macro implementation for Lumivy.
//! Expands directly to `lumivy_view::View` data structures with zero
//! builder shuffling and zero external macro crates (`syn`/`quote`).

extern crate proc_macro;

mod bridge;
mod component;
mod lazy;

use lumivy_template::tok;
use proc_macro::TokenStream;

/// Internal proc-macro backing `lumivy_view::view!` and `lumivy::view!`.
#[proc_macro]
pub fn __view_impl(input: TokenStream) -> TokenStream {
    bridge::reset();
    bridge::to_pm(lumivy_template::expand(bridge::to_tok(input)))
}

/// Loads a function's code on first call. `#[lazy] fn f(a: A) -> T` becomes
/// `async fn f(a: A) -> T`.
///
/// With `lumivy build --release --split` the body and the code only it
/// uses move into a WebAssembly chunk (`chunks/<name>.wasm`) that is
/// fetched the first time the function is awaited. Every other build,
/// native and SSR included, calls the body directly and the future is
/// ready on its first poll. `#[lazy(name)]` puts several functions into
/// one chunk; the default chunk name is the function name.
///
/// Lazy functions are free functions without generics, `self` or
/// `where` clauses, and their parameters are plain `name: Type`.
#[proc_macro_attribute]
pub fn lazy(attr: TokenStream, item: TokenStream) -> TokenStream {
    lazy::expand(attr, item)
}

/// Gives a component function named props with defaults.
///
/// In `view!`, the attributes of a `#[component]` tag are matched to the
/// parameters by name, in any order. Unknown, missing and repeated props
/// are compile errors. The content of the tag goes to the parameter
/// `children`. The function itself stays a normal function.
///
/// ```ignore
/// #[component]
/// pub fn Card(
///     title: &str,
///     #[prop(default = 2)] level: u8,
///     #[prop(optional)] note: Option<String>,
///     #[prop(default)] children: View,
/// ) -> View { .. }
///
/// view! { <Card level=3 title="Hi">"Body"</Card> }
/// ```
///
/// | Attribute | Prop left out | Prop given |
/// | --- | --- | --- |
/// | none | compile error | passed as is |
/// | `#[prop(default)]` | `Default::default()` | passed as is |
/// | `#[prop(default = expr)]` | `expr` | passed as is |
/// | `#[prop(optional)]` (type `Option<T>`) | `None` | wrapped in `Some` |
/// | `#[prop(into)]`, can be combined | | converted with `.into()` |
///
/// Doc comments on parameters become a "Props" list in the documentation.
/// With `default = expr` the component's name is also used as a type name.
#[proc_macro_attribute]
pub fn component(attr: TokenStream, item: TokenStream) -> TokenStream {
    component::expand(attr, item)
}

/// Internal target of the macros made by [`macro@component`].
#[proc_macro]
pub fn __component_call(input: TokenStream) -> TokenStream {
    component::call(input)
}
