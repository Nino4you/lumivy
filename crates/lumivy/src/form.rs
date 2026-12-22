//! Headless form validation.
//!
//! A [`Form`] owns [`Field`]s. Each field has a value signal, rules that
//! produce an error message, and a `touched` flag. Errors become visible
//! once the field was left ([`Field::touch`]) or the form was submitted, so
//! users are not greeted by red text. Everything is reactive and renders no
//! markup: wire the values into your own inputs and messages.
//!
//! ```rust
//! use lumivy::form::{rules, Form};
//! use lumivy::{render_to_string, show, testing, view, with_ssr_scope};
//!
//! with_ssr_scope(|| {
//!     let form = Form::new();
//!     let email = form.field(
//!         String::new(),
//!         [rules::required("Required"), rules::email("Not an e-mail")],
//!     );
//!     let ui = view! {
//!         <form id="f" on:submit={move || { form.submit(); }}>
//!             <input id="email" bind:value={email.value} aria-invalid={move || email.invalid()} />
//!             {show(move || email.invalid(), move || view! {
//!                 <p role="alert">{move || email.visible_error().unwrap_or_default()}</p>
//!             })}
//!         </form>
//!     };
//!     assert!(!render_to_string(&ui).contains("alert"), "quiet before submit");
//!     testing::submit(&ui, "f").unwrap();
//!     assert!(render_to_string(&ui).contains("<p role=\"alert\">Required</p>"));
//!     testing::input(&ui, "email", "ada@example.org").unwrap();
//!     assert!(form.is_valid());
//! });
//! ```

use crate::{current_scope, signal, Computed, Effect, Signal};

/// A validation rule: `Some(message)` when the value is invalid.
pub type Rule<T> = Box<dyn Fn(&T) -> Option<String>>;

/// A group of fields that is submitted together. `Copy`.
///
/// A field created inside a `show` branch or list row leaves the form when
/// that branch or row is removed. Create fields next to the form if their
/// values must survive.
pub struct Form {
    submitted: Signal<bool>,
    /// Validity per field, with an id to remove it again.
    fields: Signal<Vec<(usize, Computed<bool>)>>,
}

impl Clone for Form {
    fn clone(&self) -> Self {
        *self
    }
}

impl Copy for Form {}

impl Default for Form {
    fn default() -> Self {
        Self::new()
    }
}

impl Form {
    pub fn new() -> Self {
        Self {
            submitted: signal(false),
            fields: signal(Vec::new()),
        }
    }

    /// Add a field with an initial value and rules, checked in order.
    pub fn field<T: Clone + PartialEq + 'static>(
        &self,
        init: T,
        rules: impl IntoIterator<Item = Rule<T>>,
    ) -> Field<T> {
        let rules: Vec<Rule<T>> = rules.into_iter().collect();
        self.field_with(init, move |v| rules.iter().find_map(|r| r(v)))
    }

    /// Add a field with one validation function. Signals read inside it are
    /// tracked, so a field can depend on another (e.g. password repeat).
    pub fn field_with<T: Clone + PartialEq + 'static>(
        &self,
        init: T,
        validate: impl Fn(&T) -> Option<String> + 'static,
    ) -> Field<T> {
        let value = signal(init);
        let external: Signal<Option<String>> = signal(None);
        let error = Computed::new(move || external.get().or_else(|| value.with(|v| validate(v))));
        // A new value clears an error reported from outside (e.g. the server).
        let mut first = true;
        let _ = Effect::new(move || {
            value.with(|_| ());
            if !std::mem::take(&mut first) {
                external.set(None);
            }
        });
        let valid = Computed::new(move || error.with(Option::is_none));
        let fields = self.fields;
        let id = fields.with_untracked(|f| f.last().map_or(0, |(id, _)| id + 1));
        fields.update(|f| f.push((id, valid)));
        if let Some(scope) = current_scope() {
            scope.on_cleanup(move || fields.update(|f| f.retain(|(i, _)| *i != id)));
        }
        Field {
            value,
            touched: signal(false),
            error,
            external,
            submitted: self.submitted,
        }
    }

    /// `true` when every field is valid. Reactive.
    pub fn is_valid(&self) -> bool {
        self.fields.with(|f| f.iter().all(|(_, valid)| valid.get()))
    }

    /// `true` after [`submit`](Self::submit). Reactive.
    pub fn submitted(&self) -> bool {
        self.submitted.get()
    }

    /// Show all errors and report whether the form may be sent.
    pub fn submit(&self) -> bool {
        self.submitted.set(true);
        self.fields
            .with_untracked(|f| f.iter().all(|(_, valid)| valid.get_untracked()))
    }

    /// Hide errors again, e.g. after a successful save.
    pub fn reset_submitted(&self) {
        self.submitted.set(false);
    }
}

/// One form value with its validation state. `Copy`.
pub struct Field<T: 'static> {
    /// The value. Bind it with `bind:value` / `bind:checked`.
    pub value: Signal<T>,
    /// Set once the user left the field.
    pub touched: Signal<bool>,
    error: Computed<Option<String>>,
    external: Signal<Option<String>>,
    submitted: Signal<bool>,
}

impl<T: 'static> Clone for Field<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: 'static> Copy for Field<T> {}

impl<T: Clone + PartialEq + 'static> Field<T> {
    /// The current error, shown or not. Reactive.
    pub fn error(&self) -> Option<String> {
        self.error.get()
    }

    /// The error once the field was touched or the form submitted. Reactive.
    pub fn visible_error(&self) -> Option<String> {
        if self.touched.get() || self.submitted.get() {
            self.error.get()
        } else {
            None
        }
    }

    /// `true` when an error is visible; fits `aria-invalid`. Reactive.
    pub fn invalid(&self) -> bool {
        self.visible_error().is_some()
    }

    /// `true` when the value passes all rules. Reactive.
    pub fn is_valid(&self) -> bool {
        self.error.with(Option::is_none)
    }

    /// Mark as visited, typically from `on:blur`.
    pub fn touch(&self) {
        self.touched.set(true);
    }

    /// Report an error from outside the rules, e.g. a server reply. It stays
    /// until the value changes.
    pub fn set_error(&self, message: impl Into<String>) {
        self.external.set(Some(message.into()));
        self.touched.set(true);
    }

    /// Set a new value and forget `touched`.
    pub fn reset(&self, value: T) {
        self.value.set(value);
        self.touched.set(false);
        self.external.set(None);
    }
}

/// Common rules. Messages are passed in, so they can come from i18n.
pub mod rules {
    use super::Rule;

    fn msg(m: impl Into<String>) -> String {
        m.into()
    }

    /// Not empty after trimming.
    pub fn required<T: AsRef<str>>(message: impl Into<String>) -> Rule<T> {
        let m = msg(message);
        Box::new(move |v: &T| v.as_ref().trim().is_empty().then(|| m.clone()))
    }

    /// `true`, e.g. an accepted checkbox.
    pub fn checked(message: impl Into<String>) -> Rule<bool> {
        let m = msg(message);
        Box::new(move |v: &bool| (!*v).then(|| m.clone()))
    }

    /// At least `n` characters. Empty values pass; combine with [`required`].
    pub fn min_len<T: AsRef<str>>(n: usize, message: impl Into<String>) -> Rule<T> {
        let m = msg(message);
        Box::new(move |v: &T| {
            let s = v.as_ref();
            (!s.is_empty() && s.chars().count() < n).then(|| m.clone())
        })
    }

    /// At most `n` characters.
    pub fn max_len<T: AsRef<str>>(n: usize, message: impl Into<String>) -> Rule<T> {
        let m = msg(message);
        Box::new(move |v: &T| (v.as_ref().chars().count() > n).then(|| m.clone()))
    }

    /// A plausible e-mail address (`local@domain.tld`, no spaces). Empty
    /// values pass.
    pub fn email<T: AsRef<str>>(message: impl Into<String>) -> Rule<T> {
        let m = msg(message);
        Box::new(move |v: &T| {
            let s = v.as_ref().trim();
            if s.is_empty() {
                return None;
            }
            let ok = s.split_once('@').is_some_and(|(local, domain)| {
                !local.is_empty()
                    && !domain.contains('@')
                    && domain.contains('.')
                    && !domain.starts_with('.')
                    && !domain.ends_with('.')
                    && !s.contains(char::is_whitespace)
            });
            (!ok).then(|| m.clone())
        })
    }

    /// Within `min..=max`.
    pub fn range<T: PartialOrd + 'static>(min: T, max: T, message: impl Into<String>) -> Rule<T> {
        let m = msg(message);
        Box::new(move |v: &T| (*v < min || *v > max).then(|| m.clone()))
    }

    /// Valid when `check` returns `true`.
    pub fn custom<T>(check: impl Fn(&T) -> bool + 'static, message: impl Into<String>) -> Rule<T> {
        let m = msg(message);
        Box::new(move |v: &T| (!check(v)).then(|| m.clone()))
    }
}
