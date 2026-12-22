# Form Validation (`lumivy::form`)

`lumivy::form` is headless: it tracks values, rules, errors and the
touched/submitted state, and renders no markup. Your own inputs and messages
read from it.

```rust
use lumivy::form::{rules, Form};
use lumivy::{show, view, View};

fn signup() -> View {
    let form = Form::new();
    let email = form.field(
        String::new(),
        [rules::required("Required"), rules::email("Not an e-mail address")],
    );
    let age = form.field(18u32, [rules::range(18, 130, "18 or older")]);
    let terms = form.field(false, [rules::checked("Please accept")]);

    view! {
        <form on:submit={move || if form.submit() { /* send */ }}>
            <input
                bind:value={email.value}
                on:blur={move || email.touch()}
                aria-invalid={move || email.invalid()}
            />
            {show(move || email.invalid(), move || view! {
                <p role="alert">{move || email.visible_error().unwrap_or_default()}</p>
            })}
            <input type="checkbox" bind:checked={terms.value} />
            <button disabled={move || !form.is_valid()}>"Sign up"</button>
            <p>{move || age.value.get()}</p>
        </form>
    }
}
```

## `Form`

`Form` is `Copy`, so closures can capture it.

| Method | Meaning |
| --- | --- |
| `field(init, rules)` | New field with a list of rules. The first failing rule wins. |
| `field_with(init, check)` | New field with one closure `Fn(&T) -> Option<String>`. It may read other signals, for example a password confirmation. |
| `is_valid()` | All fields valid (reactive). |
| `submit()` | Marks the form submitted and returns `is_valid()`. |
| `submitted()` / `reset_submitted()` | The submitted flag. |

A field created inside a `show` branch or a list row belongs to the form only
while that branch or row exists: closing it removes the field, so it no longer
affects `is_valid()` and `submit()`. Create the field next to the form if its
value must survive.

## `Field<T>`

`Field` is `Copy`. `value: Signal<T>` and `touched: Signal<bool>` are public,
so `bind:value={field.value}` works directly.

| Method | Meaning |
| --- | --- |
| `error()` | Current error, shown or not. |
| `visible_error()` | The error once the field is touched or the form submitted. Use it for messages. |
| `invalid()` | `visible_error().is_some()`. Use it for `aria-invalid` and classes. |
| `is_valid()` | No error. |
| `touch()` | Mark as touched, usually `on:blur`. |
| `set_error(msg)` | Show an error from the server. It is cleared when the value changes. |
| `reset(value)` | New value, untouched, no server error. |

## Rules

Messages are arguments, so they can come from `lumivy-i18n`.

- `required(msg)` — not empty after trimming.
- `checked(msg)` — `bool` must be `true`.
- `min_len(n, msg)` / `max_len(n, msg)` — length in characters; `min_len` lets an empty value pass.
- `email(msg)` — `name@domain.tld` shape, empty passes (combine with `required`).
- `range(min, max, msg)` — any `PartialOrd` type.
- `custom(check, msg)` — any predicate.

## Server errors

Validate on the server again and show its answer on a field:

```rust,ignore
match sign_guestbook(name, message).await {
    Ok(_) => form.reset_submitted(),
    Err(e) => message_field.set_error(e.message),
}
```

See [server functions](server-functions.md) and the guestbook in
`examples/fullstack-app`.
