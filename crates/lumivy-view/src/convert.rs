#[doc(hidden)]
pub struct __AttrWrap<T>(pub std::cell::Cell<Option<T>>);

#[doc(hidden)]
pub struct __ViewWrap<T>(pub std::cell::Cell<Option<T>>);

#[doc(hidden)]
pub struct __CondWrap<T>(pub std::cell::Cell<Option<T>>);

#[doc(hidden)]
pub struct __StyleWrap<T>(pub std::cell::Cell<Option<T>>);

#[doc(hidden)]
pub mod __view_convert {
    use super::{__AttrWrap, __CondWrap, __StyleWrap, __ViewWrap};
    use crate::attr::AttrValue;
    use crate::event::{Event, EventHandler};
    use crate::text::{
        dyn_computed, dyn_text, reactive, DynamicText, OptDynamicTextSource, PrefixedSource,
        ReactiveFnSource, ReactiveStringFnSource, SignalDisplaySource,
    };
    use crate::view::View;
    use lumivy_core::{Computed, Signal};
    use std::cell::Cell;
    use std::fmt;
    use std::rc::Rc;

    #[inline]
    fn take_once<T>(cell: &Cell<Option<T>>) -> T {
        #[cfg(all(target_arch = "wasm32", not(debug_assertions)))]
        {
            match cell.take() {
                Some(v) => v,
                None => core::arch::wasm32::unreachable(),
            }
        }
        #[cfg(not(all(target_arch = "wasm32", not(debug_assertions))))]
        {
            cell.take().expect("view! expr taken once")
        }
    }

    pub trait IntoViewKind {
        fn __lumivy_into_view(&self) -> View;
    }
    impl<T: Into<View>> IntoViewKind for &&&&__ViewWrap<T> {
        #[inline]
        fn __lumivy_into_view(&self) -> View {
            take_once(&self.0).into()
        }
    }

    pub trait SignalDisplayKind {
        fn __lumivy_into_view(&self) -> View;
    }
    impl<T: fmt::Display + 'static> SignalDisplayKind for &&&__ViewWrap<Signal<T>> {
        #[inline]
        fn __lumivy_into_view(&self) -> View {
            dyn_text(take_once(&self.0))
        }
    }

    pub trait ComputedDisplayKind {
        fn __lumivy_into_view(&self) -> View;
    }
    impl<T: fmt::Display + Clone + PartialEq + 'static> ComputedDisplayKind
        for &&__ViewWrap<Computed<T>>
    {
        #[inline]
        fn __lumivy_into_view(&self) -> View {
            dyn_computed(take_once(&self.0))
        }
    }

    pub trait FnStringKind {
        fn __lumivy_into_view(&self) -> View;
    }
    impl<F: Fn() -> String + 'static> FnStringKind for &__ViewWrap<F> {
        #[inline]
        fn __lumivy_into_view(&self) -> View {
            View::DynamicText(DynamicText(Rc::new(ReactiveStringFnSource(take_once(
                &self.0,
            )))))
        }
    }

    pub trait FnDisplayKind {
        fn __lumivy_into_view(&self) -> View;
    }
    impl<F, R> FnDisplayKind for __ViewWrap<F>
    where
        F: Fn() -> R + 'static,
        R: fmt::Display,
    {
        #[inline]
        fn __lumivy_into_view(&self) -> View {
            reactive(take_once(&self.0))
        }
    }

    #[deprecated(
        note = "`.get()` directly inside `view!` reads a one-time snapshot and will not update reactively. Pass `{sig}`, wrap in `{move || ...}`, or use `.get_untracked()` for an intentional snapshot."
    )]
    #[inline(always)]
    pub fn snapshot_get<T>(v: T) -> T {
        v
    }

    #[deprecated(
        note = "props of a function without `#[component]` are positional: names are not checked, so swapped props go unnoticed. Put `#[component]` on the function."
    )]
    #[inline(always)]
    pub fn positional_props<T>(v: T) -> T {
        v
    }

    pub trait IntoAttrKind {
        fn __lumivy_into_attr(&self) -> AttrValue;
    }
    impl<T: Into<AttrValue>> IntoAttrKind for &&&&&&__AttrWrap<T> {
        #[inline]
        fn __lumivy_into_attr(&self) -> AttrValue {
            take_once(&self.0).into()
        }
    }

    pub trait SignalOptionDisplayAttrKind {
        fn __lumivy_into_attr(&self) -> AttrValue;
    }
    impl<T: fmt::Display + 'static> SignalOptionDisplayAttrKind for &&&&&__AttrWrap<Signal<Option<T>>> {
        #[inline]
        fn __lumivy_into_attr(&self) -> AttrValue {
            let s = take_once(&self.0);
            AttrValue::DynamicOption(Rc::new(move || {
                s.with(|opt| opt.as_ref().map(ToString::to_string))
            }))
        }
    }

    pub trait ComputedOptionDisplayAttrKind {
        fn __lumivy_into_attr(&self) -> AttrValue;
    }
    impl<T: fmt::Display + Clone + PartialEq + 'static> ComputedOptionDisplayAttrKind
        for &&&&__AttrWrap<Computed<Option<T>>>
    {
        #[inline]
        fn __lumivy_into_attr(&self) -> AttrValue {
            let s = take_once(&self.0).as_signal();
            AttrValue::DynamicOption(Rc::new(move || {
                s.with(|opt| opt.as_ref().map(ToString::to_string))
            }))
        }
    }

    pub trait SignalDisplayAttrKind {
        fn __lumivy_into_attr(&self) -> AttrValue;
    }
    impl<T: fmt::Display + 'static> SignalDisplayAttrKind for &&&__AttrWrap<Signal<T>> {
        #[inline]
        fn __lumivy_into_attr(&self) -> AttrValue {
            let s = take_once(&self.0);
            AttrValue::Dynamic(DynamicText(Rc::new(SignalDisplaySource(s))))
        }
    }

    pub trait ComputedDisplayAttrKind {
        fn __lumivy_into_attr(&self) -> AttrValue;
    }
    impl<T: fmt::Display + Clone + PartialEq + 'static> ComputedDisplayAttrKind
        for &&__AttrWrap<Computed<T>>
    {
        #[inline]
        fn __lumivy_into_attr(&self) -> AttrValue {
            let c = take_once(&self.0);
            AttrValue::Dynamic(DynamicText(Rc::new(SignalDisplaySource(c.as_signal()))))
        }
    }

    pub trait FnOptionDisplayAttrKind {
        fn __lumivy_into_attr(&self) -> AttrValue;
    }
    impl<F, R> FnOptionDisplayAttrKind for &__AttrWrap<F>
    where
        F: Fn() -> Option<R> + 'static,
        R: fmt::Display,
    {
        #[inline]
        fn __lumivy_into_attr(&self) -> AttrValue {
            let f = take_once(&self.0);
            AttrValue::DynamicOption(Rc::new(move || f().map(|v| v.to_string())))
        }
    }

    pub trait FnDisplayAttrKind {
        fn __lumivy_into_attr(&self) -> AttrValue;
    }
    impl<F, R> FnDisplayAttrKind for __AttrWrap<F>
    where
        F: Fn() -> R + 'static,
        R: fmt::Display,
    {
        #[inline]
        fn __lumivy_into_attr(&self) -> AttrValue {
            let f = take_once(&self.0);
            AttrValue::Dynamic(DynamicText(Rc::new(ReactiveFnSource(f))))
        }
    }

    // `class={..}` tiers. The macro emits one extra `&` for class
    // expressions, freeing the closest autoref slot for the bool catcher:
    // a bool carries no class text, so `class={..}` with a bool value is a
    // compile error (toggle one class with `class:name={cond}` instead).
    // The catcher's method requires this hint trait, which is implemented
    // for nothing, so the failure names it at the user expression and does
    // not fall through to the text tiers below.
    #[doc(hidden)]
    pub trait __ClassExprMustProduceTextUseClassNameCondToToggle {}

    #[doc(hidden)]
    pub trait __BoolClassValue {}
    impl __BoolClassValue for bool {}
    impl __BoolClassValue for Signal<bool> {}
    impl __BoolClassValue for Computed<bool> {}
    impl __BoolClassValue for Signal<Option<bool>> {}
    impl __BoolClassValue for Computed<Option<bool>> {}
    impl<F> __BoolClassValue for F where F: Fn() -> bool + 'static {}
    impl<A: __BoolClassValue> __BoolClassValue for Option<A> {}

    pub trait BoolClassExprKind {
        fn __lumivy_into_class_attr(&self) -> AttrValue
        where
            Self: __ClassExprMustProduceTextUseClassNameCondToToggle;
    }
    impl<T: __BoolClassValue> BoolClassExprKind for &&&&&&&__AttrWrap<T> {
        fn __lumivy_into_class_attr(&self) -> AttrValue
        where
            Self: __ClassExprMustProduceTextUseClassNameCondToToggle,
        {
            unreachable!("bool-valued `class={{..}}` is rejected at compile time")
        }
    }

    pub trait IntoClassAttrKind {
        fn __lumivy_into_class_attr(&self) -> AttrValue;
    }
    impl<T: Into<AttrValue>> IntoClassAttrKind for &&&&&&__AttrWrap<T> {
        #[inline]
        fn __lumivy_into_class_attr(&self) -> AttrValue {
            take_once(&self.0).into()
        }
    }

    pub trait SignalOptionDisplayClassAttrKind {
        fn __lumivy_into_class_attr(&self) -> AttrValue;
    }
    impl<T: fmt::Display + 'static> SignalOptionDisplayClassAttrKind
        for &&&&&__AttrWrap<Signal<Option<T>>>
    {
        #[inline]
        fn __lumivy_into_class_attr(&self) -> AttrValue {
            let s = take_once(&self.0);
            AttrValue::DynamicOption(Rc::new(move || {
                s.with(|opt| opt.as_ref().map(ToString::to_string))
            }))
        }
    }

    pub trait ComputedOptionDisplayClassAttrKind {
        fn __lumivy_into_class_attr(&self) -> AttrValue;
    }
    impl<T: fmt::Display + Clone + PartialEq + 'static> ComputedOptionDisplayClassAttrKind
        for &&&&__AttrWrap<Computed<Option<T>>>
    {
        #[inline]
        fn __lumivy_into_class_attr(&self) -> AttrValue {
            let s = take_once(&self.0).as_signal();
            AttrValue::DynamicOption(Rc::new(move || {
                s.with(|opt| opt.as_ref().map(ToString::to_string))
            }))
        }
    }

    pub trait SignalDisplayClassAttrKind {
        fn __lumivy_into_class_attr(&self) -> AttrValue;
    }
    impl<T: fmt::Display + 'static> SignalDisplayClassAttrKind for &&&__AttrWrap<Signal<T>> {
        #[inline]
        fn __lumivy_into_class_attr(&self) -> AttrValue {
            let s = take_once(&self.0);
            AttrValue::Dynamic(DynamicText(Rc::new(SignalDisplaySource(s))))
        }
    }

    pub trait ComputedDisplayClassAttrKind {
        fn __lumivy_into_class_attr(&self) -> AttrValue;
    }
    impl<T: fmt::Display + Clone + PartialEq + 'static> ComputedDisplayClassAttrKind
        for &&__AttrWrap<Computed<T>>
    {
        #[inline]
        fn __lumivy_into_class_attr(&self) -> AttrValue {
            let c = take_once(&self.0);
            AttrValue::Dynamic(DynamicText(Rc::new(SignalDisplaySource(c.as_signal()))))
        }
    }

    pub trait FnOptionDisplayClassAttrKind {
        fn __lumivy_into_class_attr(&self) -> AttrValue;
    }
    impl<F, R> FnOptionDisplayClassAttrKind for &__AttrWrap<F>
    where
        F: Fn() -> Option<R> + 'static,
        R: fmt::Display,
    {
        #[inline]
        fn __lumivy_into_class_attr(&self) -> AttrValue {
            let f = take_once(&self.0);
            AttrValue::DynamicOption(Rc::new(move || f().map(|v| v.to_string())))
        }
    }

    pub trait FnDisplayClassAttrKind {
        fn __lumivy_into_class_attr(&self) -> AttrValue;
    }
    impl<F, R> FnDisplayClassAttrKind for __AttrWrap<F>
    where
        F: Fn() -> R + 'static,
        R: fmt::Display,
    {
        #[inline]
        fn __lumivy_into_class_attr(&self) -> AttrValue {
            let f = take_once(&self.0);
            AttrValue::Dynamic(DynamicText(Rc::new(ReactiveFnSource(f))))
        }
    }

    pub fn merge_class(prefix: &'static str, v: AttrValue) -> AttrValue {
        match v {
            AttrValue::Static(s) if prefix.is_empty() => AttrValue::Static(s),
            AttrValue::Static(s) if s.is_empty() => AttrValue::StaticStr(prefix),
            AttrValue::Static(s) => AttrValue::Static(format!("{prefix} {s}")),
            AttrValue::StaticStr(s) if prefix.is_empty() => AttrValue::StaticStr(s),
            AttrValue::StaticStr("") => AttrValue::StaticStr(prefix),
            AttrValue::StaticStr(s) => AttrValue::Static(format!("{prefix} {s}")),
            AttrValue::Bound(sig) => AttrValue::Dynamic(DynamicText(Rc::new(PrefixedSource(
                prefix,
                DynamicText(Rc::new(SignalDisplaySource(sig))),
            )))),
            AttrValue::Dynamic(dt) => {
                AttrValue::Dynamic(DynamicText(Rc::new(PrefixedSource(prefix, dt))))
            }
            AttrValue::DynamicOption(f) if prefix.is_empty() => AttrValue::DynamicOption(f),
            AttrValue::DynamicOption(f) => AttrValue::Dynamic(DynamicText(Rc::new(
                PrefixedSource(prefix, DynamicText(Rc::new(OptDynamicTextSource(f)))),
            ))),
            AttrValue::Omitted if prefix.is_empty() => AttrValue::Omitted,
            AttrValue::BoundBool(_)
            | AttrValue::DynamicBool(_)
            | AttrValue::StaticBool(_)
            | AttrValue::Omitted => AttrValue::StaticStr(prefix),
        }
    }

    pub trait BoolCondKind {
        fn __lumivy_into_cond(&self) -> Rc<dyn Fn() -> bool>;
    }
    impl BoolCondKind for &&&__CondWrap<bool> {
        #[inline]
        fn __lumivy_into_cond(&self) -> Rc<dyn Fn() -> bool> {
            let v = self.0.take().expect("class cond taken once");
            Rc::new(move || v)
        }
    }

    pub trait SignalBoolCondKind {
        fn __lumivy_into_cond(&self) -> Rc<dyn Fn() -> bool>;
    }
    impl SignalBoolCondKind for &&__CondWrap<Signal<bool>> {
        #[inline]
        fn __lumivy_into_cond(&self) -> Rc<dyn Fn() -> bool> {
            let s = self.0.take().expect("class cond taken once");
            Rc::new(move || s.get())
        }
    }

    pub trait ComputedBoolCondKind {
        fn __lumivy_into_cond(&self) -> Rc<dyn Fn() -> bool>;
    }
    impl ComputedBoolCondKind for &__CondWrap<Computed<bool>> {
        #[inline]
        fn __lumivy_into_cond(&self) -> Rc<dyn Fn() -> bool> {
            let c = self.0.take().expect("class cond taken once");
            Rc::new(move || c.get())
        }
    }

    pub trait FnBoolCondKind {
        fn __lumivy_into_cond(&self) -> Rc<dyn Fn() -> bool>;
    }
    impl<F: Fn() -> bool + 'static> FnBoolCondKind for __CondWrap<F> {
        #[inline]
        fn __lumivy_into_cond(&self) -> Rc<dyn Fn() -> bool> {
            Rc::new(self.0.take().expect("class cond taken once"))
        }
    }

    pub trait StrStyleKind {
        fn __lumivy_into_style(&self) -> Rc<dyn Fn() -> String>;
    }
    impl StrStyleKind for &&&&__StyleWrap<&'static str> {
        #[inline]
        fn __lumivy_into_style(&self) -> Rc<dyn Fn() -> String> {
            let s = self.0.take().expect("style expr taken once");
            Rc::new(move || s.to_string())
        }
    }

    pub trait StringStyleKind {
        fn __lumivy_into_style(&self) -> Rc<dyn Fn() -> String>;
    }
    impl<T: fmt::Display + 'static> StringStyleKind for &&&__StyleWrap<T> {
        #[inline]
        fn __lumivy_into_style(&self) -> Rc<dyn Fn() -> String> {
            let s = self.0.take().expect("style expr taken once");
            Rc::new(move || s.to_string())
        }
    }

    pub trait SignalStyleKind {
        fn __lumivy_into_style(&self) -> Rc<dyn Fn() -> String>;
    }
    impl<T: fmt::Display + Clone + 'static> SignalStyleKind for &&__StyleWrap<Signal<T>> {
        #[inline]
        fn __lumivy_into_style(&self) -> Rc<dyn Fn() -> String> {
            let s = self.0.take().expect("style expr taken once");
            // Borrowed read: one allocation per update, as before.
            Rc::new(move || s.with(|v| v.to_string()))
        }
    }

    pub trait ComputedStyleKind {
        fn __lumivy_into_style(&self) -> Rc<dyn Fn() -> String>;
    }
    impl<T: fmt::Display + Clone + PartialEq + 'static> ComputedStyleKind
        for &__StyleWrap<Computed<T>>
    {
        #[inline]
        fn __lumivy_into_style(&self) -> Rc<dyn Fn() -> String> {
            let c = self.0.take().expect("style expr taken once");
            Rc::new(move || c.with(|v| v.to_string()))
        }
    }

    // Move a `String` result through unchanged instead of copying it; the
    // type check is resolved at compile time.
    #[inline]
    fn into_style_string<R: fmt::Display + 'static>(v: R) -> String {
        let mut slot = Some(v);
        if let Some(s) = (&mut slot as &mut dyn std::any::Any).downcast_mut::<Option<String>>() {
            return s.take().unwrap_or_default();
        }
        slot.map_or_else(String::new, |v| v.to_string())
    }

    pub trait FnStyleKind {
        fn __lumivy_into_style(&self) -> Rc<dyn Fn() -> String>;
    }
    impl<F, R> FnStyleKind for __StyleWrap<F>
    where
        F: Fn() -> R + 'static,
        R: fmt::Display + 'static,
    {
        #[inline]
        fn __lumivy_into_style(&self) -> Rc<dyn Fn() -> String> {
            let f = self.0.take().expect("style expr taken once");
            Rc::new(move || into_style_string(f()))
        }
    }

    pub fn event_handler(f: impl Fn(&Event) + 'static) -> EventHandler {
        Rc::new(f)
    }

    pub fn bind_value_signal(s: Signal<String>) -> Signal<String> {
        s
    }

    pub fn bind_checked_signal(s: Signal<bool>) -> Signal<bool> {
        s
    }

    pub fn bind_value(sig: Signal<String>) -> Rc<dyn Fn(String)> {
        Rc::new(move |v: String| sig.set(v))
    }

    pub fn bind_value_with(
        sig: Signal<String>,
        user: impl Fn(String) + 'static,
    ) -> Rc<dyn Fn(String)> {
        Rc::new(move |v: String| {
            sig.set(v.clone());
            user(v);
        })
    }

    lumivy_core::__local_storage! {
        // `checked` of the change event's target while its handler runs.
        static EVENT_CHECKED: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    }

    /// Run a change handler with the target's real `checked` state visible
    /// to `bind:checked` (set by the DOM renderer for checkbox targets).
    pub fn with_event_checked<R>(checked: Option<bool>, f: impl FnOnce() -> R) -> R {
        struct Restore(Option<bool>);
        impl Drop for Restore {
            fn drop(&mut self) {
                let _ = EVENT_CHECKED.try_with(|c| c.set(self.0));
            }
        }
        let _restore = Restore(EVENT_CHECKED.with(|c| c.replace(checked)));
        f()
    }

    // Prefer the DOM's state, so a `form.reset()` or other silent change
    // cannot invert the binding; toggle only when no state is known.
    #[inline]
    fn sync_checked(sig: Signal<bool>) {
        match EVENT_CHECKED.with(std::cell::Cell::get) {
            Some(on) => sig.set(on),
            None => sig.update(|b| *b = !*b),
        }
    }

    pub fn bind_checked(sig: Signal<bool>) -> Rc<dyn Fn(String)> {
        Rc::new(move |_: String| sync_checked(sig))
    }

    pub fn bind_checked_with(
        sig: Signal<bool>,
        user: impl Fn(String) + 'static,
    ) -> Rc<dyn Fn(String)> {
        Rc::new(move |v: String| {
            sync_checked(sig);
            user(v);
        })
    }

    // Compact element constructors emitted by `view!`.
    // Non-inlined on wasm32 so every tag avoids repeating 14 empty field inits.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn el_new(tag: &'static str) -> crate::Element {
        crate::Element {
            tag: String::from(tag),
            attrs: Vec::new(),
            dyn_classes: Vec::new(),
            dyn_styles: Vec::new(),
            children: Vec::new(),
            node_ref: None,
            on_mount: None,
            on_click: None,
            on_input: None,
            on_submit: None,
            on_change: None,
            on_keydown: None,
            on_blur: None,
            on_focus: None,
            events: Vec::new(),
            #[cfg(feature = "lens")]
            origin: Some(lumivy_core::lens::Origin::caller()),
        }
    }

    /// Set the origin `view!` reports for this element (feature `lens`).
    #[cfg(feature = "lens")]
    pub fn el_origin(el: &mut crate::Element, file: &'static str, line: u32, column: u32) {
        el.origin = Some(lumivy_core::lens::Origin::new(file, line, column));
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn el_attr_str(el: &mut crate::Element, name: &'static str, val: &'static str) {
        el.attrs
            .push((String::from(name), AttrValue::StaticStr(val)));
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn el_attr(el: &mut crate::Element, name: &'static str, val: AttrValue) {
        el.attrs.push((String::from(name), val));
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn el_dyn_class(el: &mut crate::Element, cls: &'static str, f: Rc<dyn Fn() -> bool>) {
        el.dyn_classes.push((String::from(cls), f));
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn el_dyn_style(el: &mut crate::Element, prop: &'static str, f: Rc<dyn Fn() -> String>) {
        el.dyn_styles.push((String::from(prop), f));
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn el_text(tag: &'static str, text: &'static str) -> View {
        let mut el = el_new(tag);
        el.children.push(View::StaticText(text));
        View::Element(el)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn el_child(tag: &'static str, child: View) -> View {
        let mut el = el_new(tag);
        el.children.push(child);
        View::Element(el)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn el_attr1_child(
        tag: &'static str,
        name: &'static str,
        val: &'static str,
        child: View,
    ) -> View {
        let mut el = el_new(tag);
        el_attr_str(&mut el, name, val);
        el.children.push(child);
        View::Element(el)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn tpl_holes() -> lumivy_core::__Buf<crate::TemplateHole> {
        lumivy_core::__Buf::new()
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn tpl_slot(holes: &mut lumivy_core::__Buf<crate::TemplateHole>, v: View) {
        holes.push(crate::TemplateHole::Slot(Box::new(v)));
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn tpl_click(
        holes: &mut lumivy_core::__Buf<crate::TemplateHole>,
        is_spa_link: bool,
        f: Rc<dyn Fn()>,
    ) {
        holes.push(crate::TemplateHole::Click(is_spa_link, f));
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    pub fn tpl_class(
        holes: &mut lumivy_core::__Buf<crate::TemplateHole>,
        cls: &'static str,
        f: Rc<dyn Fn() -> bool>,
    ) {
        holes.push(crate::TemplateHole::ClassToggle(cls, f));
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    #[cfg_attr(not(target_arch = "wasm32"), inline)]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn tpl_view(
        html: &'static str,
        walk: &'static [u8],
        first_tag: &'static str,
        root_count: u8,
        holes: lumivy_core::__Buf<crate::TemplateHole>,
    ) -> View {
        View::Template(crate::TemplateView {
            html,
            walk,
            first_tag,
            root_count,
            holes,
            #[cfg(feature = "lens")]
            origin: Some(lumivy_core::lens::Origin::caller()),
        })
    }

    /// Debug-build variant of [`tpl_view`]: `view!` passes the
    /// template's key, and `lumivy dev` may swap HTML and walk for edited ones.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    #[cfg_attr(feature = "lens", track_caller)]
    pub fn tpl_view_hot(
        file: &'static str,
        line: u32,
        col: u32,
        idx: u32,
        html: &'static str,
        walk: &'static [u8],
        first_tag: &'static str,
        root_count: u8,
        holes: lumivy_core::__Buf<crate::TemplateHole>,
    ) -> View {
        let (html, walk, first_tag) =
            crate::template::__hot::lookup(file, line, col, idx).unwrap_or((html, walk, first_tag));
        tpl_view(html, walk, first_tag, root_count, holes)
    }
}
