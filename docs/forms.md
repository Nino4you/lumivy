# Forms and Validation (`lumivy::form`)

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

[`mutation`](mutations.md) keeps track of the pending state for you.

## Forms without WASM

A form can send itself before WASM has loaded, or if it never does. It posts to
the page it is on, and the server calls the function:

```rust
use lumivy::form::{rules, Form};
use lumivy::server::ServerFnError;
use lumivy::{mutation, server_fn, show, view, View};

server_fn! {
    pub async fn subscribe(email: String) -> Result<(), ServerFnError> {
        if email.ends_with("@example.org") { Ok(()) } else { Err("Unknown domain".into()) }
    }
}

fn newsletter() -> View {
    let rejected = subscribe::rejected();
    let form = Form::new();
    let email = form.field(
        rejected.as_ref().map(|r| r.value("email")).unwrap_or_default(),
        [rules::required("Required")],
    );
    if let Some(r) = rejected {
        email.set_error(r.error.message);
    }
    let send = mutation(subscribe).on_error(move |e, _| email.set_error(&*e.message));

    view! {
        <form method="post" on:submit={move || if form.submit() {
            send.run(email.value.get_untracked());
        }}>
            {subscribe::form_input()}
            <input name="email" bind:value={email.value} />
            {show(move || email.invalid(), move || view! {
                <p role="alert">{move || email.visible_error().unwrap_or_default()}</p>
            })}
            <button disabled={move || send.pending()}>"Subscribe"</button>
        </form>
    }
}

fn main() {
    assert!(lumivy::render_app(newsletter).contains("name=\"_lumivy_fn\""));
}
```

1. `method="post"` without `action` posts to the current page.
2. `{subscribe::form_input()}` is a hidden input that names the function.
3. Every input has the `name` of a function argument.
4. `subscribe::rejected()` is `Some` when the page answers a refused form. It has
   the `error` and what the visitor entered. Call it once per page.

With WASM, `on:submit` takes over and the page stays. Without it, a success
redirects to the same page, so a reload does not send the form again. An error
renders the page again with status 422 or the one the function set. When WASM
then loads, it takes over the page with the same error and values.

| Argument type | Input |
| --- | --- |
| `String`, `char`, unit enums | The text, for example of a `<select>` |
| Numbers | The text. Text that is not a number is an error. |
| `bool` | A checkbox. Unchecked is `false`. |
| `Option<T>` | An empty number or a missing input is `None`. An empty text is `Some("")`. |
| `Vec<T>` | All inputs with this name |

- Browser rules do not run without WASM. Check everything on the server.
- `value(name)` puts the text into the page. Do not use it for passwords.
- Only forms of your own origin are accepted, see
  [server functions](server-functions.md#wiring-the-server).
- File uploads (`multipart/form-data`) are not supported.
- `rejected()` needs the page's SSR data, so it is always `None` inside an
  island in the browser. Pass the error as a prop there.

[`lumivy-axum`](axum.md) handles these posts by itself. Other servers call
`ServerFns::respond_form`.

See [server functions](server-functions.md) and the guestbook in
`examples/fullstack-app`.
