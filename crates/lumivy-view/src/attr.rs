use crate::text::{
    ConcatSource, DynamicText, OptDynamicTextSource, PrefixedOwnedSource, ReactiveFnSource,
    SignalDisplaySource, SuffixedSource,
};
use lumivy_core::{untrack, Computed, Signal};
use std::any::Any;
use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

/// Whether boolean values on `name` serialize to `"true"`/`"false"`
/// instead of HTML presence/absence (`aria-*` attributes).
#[inline]
pub fn is_aria_bool_attr(name: &str) -> bool {
    name.len() > 5 && name.as_bytes()[..5].eq_ignore_ascii_case(b"aria-")
}

/// Reference handle attached to a rendered DOM element via `node_ref` / `view! { <input ref={r} /> }`.
#[derive(Clone, Default)]
pub struct NodeRef(Rc<RefCell<Option<Rc<dyn Any>>>>);

impl NodeRef {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_loaded(&self) -> bool {
        self.0.borrow().is_some()
    }

    #[doc(hidden)]
    pub fn set_raw(&self, val: Rc<dyn Any>) {
        *self.0.borrow_mut() = Some(val);
    }

    #[doc(hidden)]
    pub fn get_raw(&self) -> Option<Rc<dyn Any>> {
        self.0.borrow().as_ref().map(Rc::clone)
    }

    pub fn clear(&self) {
        *self.0.borrow_mut() = None;
    }
}

/// An attribute value: fixed, or bound to a signal (renderer updates
/// just this attribute when the signal changes).
#[derive(Clone)]
#[non_exhaustive]
pub enum AttrValue {
    Static(String),
    /// Static string literal without heap allocation at view construction.
    StaticStr(&'static str),
    Bound(Signal<String>),
    /// Boolean attribute (e.g. `disabled`, `checked`, `hidden`, `open`)
    /// bound to a signal.
    ///
    /// Semantics — HTML boolean attributes are presence-based, so the
    /// value is never rendered as `"true"`/`"false"` (`disabled="false"`
    /// still disables):
    ///
    /// - SSR ([`render_to_string`](crate::render_to_string)/[`render_to_writer`](crate::render_to_writer)):
    ///   `true` renders the bare attribute name with a leading space and no
    ///   value (` disabled`); `false` omits the attribute entirely.
    /// - DOM renderer (`lumivy-web`, the later consumer): mirror this —
    ///   `true` means `set_attribute(name, "")`, `false` means
    ///   `remove_attribute(name)`, as one effect per binding. Never
    ///   `set_attribute(name, "false")`.
    BoundBool(Signal<bool>),
    /// Reactive text value: closure, `Signal<T: Display>`, `Computed<T: Display>`.
    Dynamic(DynamicText),
    /// Reactive presence from a closure; renders like `BoundBool`.
    DynamicBool(Rc<dyn Fn() -> bool>),
    /// Static presence: `true` renders the bare name, `false` omits the attribute
    /// (for `aria-*` attributes, renders `"true"` / `"false"`).
    StaticBool(bool),
    /// Statically omitted attribute (e.g. `None` from `Option<A>`). Always omitted,
    /// including on `aria-*` attributes.
    Omitted,
    /// Reactive optional text value: `Some(v)` sets `name="v"`, `None` omits/removes `name`.
    DynamicOption(Rc<dyn Fn() -> Option<String>>),
}

impl AttrValue {
    /// Construct a reactive optional attribute from a closure returning `Option<R>`.
    #[inline]
    pub fn dynamic_option<F, R>(f: F) -> Self
    where
        F: Fn() -> Option<R> + 'static,
        R: fmt::Display,
    {
        Self::DynamicOption(Rc::new(move || f().map(|v| v.to_string())))
    }

    /// Untracked text form shared by SSR and hydration; `None` for bool/omitted kinds.
    #[doc(hidden)]
    #[inline]
    pub fn text_untracked(&self) -> Option<String> {
        match self {
            AttrValue::Static(s) => Some(s.clone()),
            AttrValue::StaticStr(s) => Some((*s).to_string()),
            AttrValue::Bound(sig) => Some(sig.with_untracked(|s| s.clone())),
            AttrValue::Dynamic(dt) => Some(dt.to_string_untracked()),
            AttrValue::DynamicOption(f) => untrack(|| f()),
            AttrValue::BoundBool(_)
            | AttrValue::DynamicBool(_)
            | AttrValue::StaticBool(_)
            | AttrValue::Omitted => None,
        }
    }

    /// Like [`text_untracked`](Self::text_untracked), subscribing the running effect.
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn text_tracked(&self) -> Option<String> {
        match self {
            AttrValue::Bound(sig) => Some(sig.get()),
            AttrValue::Dynamic(dt) => {
                let mut text = String::new();
                dt.fmt_tracked(&mut text);
                Some(text)
            }
            AttrValue::DynamicOption(f) => f(),
            _ => self.text_untracked(),
        }
    }
}

impl From<&str> for AttrValue {
    fn from(s: &str) -> Self {
        Self::Static(s.to_string())
    }
}
impl From<String> for AttrValue {
    fn from(s: String) -> Self {
        Self::Static(s)
    }
}
impl From<&String> for AttrValue {
    fn from(s: &String) -> Self {
        Self::Static(s.clone())
    }
}
impl From<Signal<String>> for AttrValue {
    fn from(s: Signal<String>) -> Self {
        Self::Bound(s)
    }
}
impl From<Signal<bool>> for AttrValue {
    fn from(s: Signal<bool>) -> Self {
        Self::BoundBool(s)
    }
}
impl From<Computed<String>> for AttrValue {
    fn from(c: Computed<String>) -> Self {
        Self::Bound(c.as_signal())
    }
}
impl From<Computed<bool>> for AttrValue {
    fn from(c: Computed<bool>) -> Self {
        Self::BoundBool(c.as_signal())
    }
}
impl From<bool> for AttrValue {
    fn from(v: bool) -> Self {
        Self::StaticBool(v)
    }
}
impl<A: Into<AttrValue>> From<Option<A>> for AttrValue {
    fn from(opt: Option<A>) -> Self {
        match opt {
            Some(v) => v.into(),
            None => Self::Omitted,
        }
    }
}

impl From<Signal<Option<String>>> for AttrValue {
    #[inline]
    fn from(s: Signal<Option<String>>) -> Self {
        Self::DynamicOption(Rc::new(move || s.with(|opt| opt.clone())))
    }
}
impl From<Computed<Option<String>>> for AttrValue {
    #[inline]
    fn from(c: Computed<Option<String>>) -> Self {
        let s = c.as_signal();
        Self::DynamicOption(Rc::new(move || s.with(|opt| opt.clone())))
    }
}
impl From<Signal<Option<&'static str>>> for AttrValue {
    #[inline]
    fn from(s: Signal<Option<&'static str>>) -> Self {
        Self::DynamicOption(Rc::new(move || s.get().map(str::to_string)))
    }
}
impl From<Computed<Option<&'static str>>> for AttrValue {
    #[inline]
    fn from(c: Computed<Option<&'static str>>) -> Self {
        let s = c.as_signal();
        Self::DynamicOption(Rc::new(move || s.get().map(str::to_string)))
    }
}

/// Return types a reactive attribute closure may have.
/// Implemented for `String`, `&'static str`, `char`, all integer and float
/// primitives (text value) and `bool` (presence).
/// Opt a `Display` type in with `impl AttrOutput for MyType {}`.
pub trait AttrOutput: fmt::Display + Sized + 'static {
    #[doc(hidden)]
    fn __lumivy_attr<F: Fn() -> Self + 'static>(f: F) -> AttrValue {
        AttrValue::Dynamic(DynamicText(Rc::new(ReactiveFnSource(f))))
    }
}

impl AttrOutput for String {}
impl AttrOutput for &'static str {}

impl AttrOutput for bool {
    fn __lumivy_attr<F: Fn() -> Self + 'static>(f: F) -> AttrValue {
        AttrValue::DynamicBool(Rc::new(f))
    }
}

impl<F, R> From<F> for AttrValue
where
    F: Fn() -> R + 'static,
    R: AttrOutput,
{
    fn from(f: F) -> Self {
        R::__lumivy_attr(f)
    }
}

macro_rules! impl_primitive_attr_values {
    ($($t:ty),* $(,)?) => {
        $(
            impl AttrOutput for $t {}
            impl From<$t> for AttrValue {
                #[inline]
                fn from(v: $t) -> Self {
                    Self::Static(v.to_string())
                }
            }
            impl From<Signal<$t>> for AttrValue {
                #[inline]
                fn from(s: Signal<$t>) -> Self {
                    Self::Dynamic(DynamicText(Rc::new(SignalDisplaySource(s))))
                }
            }
            impl From<Computed<$t>> for AttrValue {
                #[inline]
                fn from(c: Computed<$t>) -> Self {
                    Self::Dynamic(DynamicText(Rc::new(SignalDisplaySource(c.as_signal()))))
                }
            }
            impl From<Signal<Option<$t>>> for AttrValue {
                #[inline]
                fn from(s: Signal<Option<$t>>) -> Self {
                    Self::DynamicOption(Rc::new(move || s.get().map(|v| v.to_string())))
                }
            }
            impl From<Computed<Option<$t>>> for AttrValue {
                #[inline]
                fn from(c: Computed<Option<$t>>) -> Self {
                    let s = c.as_signal();
                    Self::DynamicOption(Rc::new(move || s.get().map(|v| v.to_string())))
                }
            }
        )*
    };
}

impl_primitive_attr_values!(
    char, i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize, f32, f64
);

impl From<Signal<Option<bool>>> for AttrValue {
    #[inline]
    fn from(s: Signal<Option<bool>>) -> Self {
        Self::DynamicOption(Rc::new(move || {
            s.get()
                .map(|v| if v { "true" } else { "false" }.to_string())
        }))
    }
}
impl From<Computed<Option<bool>>> for AttrValue {
    #[inline]
    fn from(c: Computed<Option<bool>>) -> Self {
        let s = c.as_signal();
        Self::DynamicOption(Rc::new(move || {
            s.get()
                .map(|v| if v { "true" } else { "false" }.to_string())
        }))
    }
}

impl From<Signal<&'static str>> for AttrValue {
    #[inline]
    fn from(s: Signal<&'static str>) -> Self {
        Self::Dynamic(DynamicText(Rc::new(SignalDisplaySource(s))))
    }
}
impl From<Computed<&'static str>> for AttrValue {
    #[inline]
    fn from(c: Computed<&'static str>) -> Self {
        Self::Dynamic(DynamicText(Rc::new(SignalDisplaySource(c.as_signal()))))
    }
}

// Merge two class values into one attribute (builder only, at build time).
fn class_static_piece(v: &AttrValue) -> Option<&str> {
    match v {
        AttrValue::Static(s) => Some(s),
        AttrValue::StaticStr(s) => Some(s),
        _ => None,
    }
}

fn is_bool_class(v: &AttrValue) -> bool {
    matches!(
        v,
        AttrValue::BoundBool(_)
            | AttrValue::DynamicBool(_)
            | AttrValue::StaticBool(_)
            | AttrValue::Omitted
    )
}

fn class_as_dynamic(v: AttrValue) -> Option<DynamicText> {
    match v {
        AttrValue::Bound(sig) => Some(DynamicText(Rc::new(SignalDisplaySource(sig)))),
        AttrValue::Dynamic(dt) => Some(dt),
        AttrValue::DynamicOption(f) => Some(DynamicText(Rc::new(OptDynamicTextSource(f)))),
        _ => None,
    }
}

pub(crate) fn merge_class_attr(old: AttrValue, new: AttrValue) -> AttrValue {
    // Bool and omitted class values contribute no class text (as in merge_class).
    if is_bool_class(&old) && is_bool_class(&new) {
        return AttrValue::Omitted;
    }
    if is_bool_class(&old) {
        return new;
    }
    if is_bool_class(&new) {
        return old;
    }
    if let (Some(o), Some(n)) = (class_static_piece(&old), class_static_piece(&new)) {
        if o.is_empty() {
            return new;
        }
        if n.is_empty() {
            return old;
        }
        return AttrValue::Static(format!("{o} {n}"));
    }
    if let Some(o) = class_static_piece(&old) {
        if o.is_empty() {
            return new;
        }
        let o = o.to_string();
        return match class_as_dynamic(new) {
            Some(dt) => AttrValue::Dynamic(DynamicText(Rc::new(PrefixedOwnedSource(o, dt)))),
            None => AttrValue::Static(o),
        };
    }
    if let Some(n) = class_static_piece(&new) {
        if n.is_empty() {
            return old;
        }
        let n = n.to_string();
        return match class_as_dynamic(old) {
            Some(dt) => AttrValue::Dynamic(DynamicText(Rc::new(SuffixedSource(dt, n)))),
            None => AttrValue::Static(n),
        };
    }
    match (class_as_dynamic(old), class_as_dynamic(new)) {
        (Some(o), Some(n)) => AttrValue::Dynamic(DynamicText(Rc::new(ConcatSource(o, n)))),
        (Some(dt), None) | (None, Some(dt)) => AttrValue::Dynamic(dt),
        (None, None) => AttrValue::Omitted,
    }
}
