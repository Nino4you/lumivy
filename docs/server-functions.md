# Server Functions (`lumivy::server`)

A server function is one `async fn` that runs on the server. The browser
calls it like a local function; the call goes over HTTP.

```rust
use lumivy::server::{ServerFnError, ServerFns};
use lumivy::server_fn;

server_fn! {
    /// Adds two numbers on the server.
    pub async fn add(a: i32, b: i32) -> Result<i32, ServerFnError> {
        a.checked_add(b).ok_or_else(|| ServerFnError::new("overflow"))
    }
}

fn main() {
    let fns = ServerFns::new().with(add::route());
    let reply = fns.call(add::PATH, r#"{"a":2,"b":40}"#.into()).unwrap();
    assert_eq!(lumivy::task::block_on(reply), r#"{"ok":42}"#);
}
```

## What the macro generates

- **Native builds** keep the body. Calling `add(2, 40).await` on the server
  runs it directly, for example during SSR.
- **`wasm32` builds** drop the body. The function sends a `POST` to
  `add::PATH` with the arguments as a JSON object and decodes the reply.
  Server-only code and secrets in the body never reach the bundle; put
  server-only imports behind `#[cfg(not(target_arch = "wasm32"))]`.
- A module `add` with `PATH` (`/_lumivy/fn/<module path>::add`) and, on
  native builds, `route()` for the server registry. `form_input()` and
  `rejected()` are for [forms without WASM](forms.md#forms-without-wasm).

Rules:

- The return type is `Result<T, E>`. Use `ServerFnError` for plain messages or
  [your own error type](#your-own-error-type).
- Arguments, `T` and `E` implement [`Transfer`](#data-transfer).
- One `server_fn!` block holds one function. Doc comments and `pub` are kept.
- Use the macro at module level, not inside a function body.

## Your own error type

`E` can be any type that implements `Transfer` and `From<ServerFnError>`. The
browser gets the same variant the server returned. The `From` impl turns
failures of the call itself, such as a lost connection, into your type:

```rust
use lumivy::server::ServerFnError;
use lumivy::{server_fn, transfer};

#[derive(Clone, Debug, PartialEq)]
pub enum RenameError {
    NotFound,
    TooLong { max: u32 },
    Call(String),
}
transfer!(enum RenameError { NotFound, TooLong { max }, Call(message) });

impl From<ServerFnError> for RenameError {
    fn from(e: ServerFnError) -> Self {
        Self::Call(e.message)
    }
}

server_fn! {
    pub async fn rename(id: u32, title: String) -> Result<(), RenameError> {
        if id != 1 {
            return Err(RenameError::NotFound);
        }
        if title.chars().count() > 40 {
            return Err(RenameError::TooLong { max: 40 });
        }
        Ok(())
    }
}

fn main() {
    let result = lumivy::task::block_on(rename(2, "Notes".into()));
    assert_eq!(result, Err(RenameError::NotFound));
}
```

`ServerFnError::kind()` says what went wrong: `Network`, `Status(502)` for a
reply that did not come from a server function, `InvalidArguments`,
`InvalidReply`, or `Server` for an error from the body. Only the message
travels, so `InvalidArguments` is visible in the `From` impl on the server, and
a plain `ServerFnError` from the server always arrives as `Server`.

## Headers, cookies and status

`context()` gives a server function its request. It is an error outside a
request, so `?` works in every server function:

```rust
use lumivy::server::{context, Cookie, ServerFnError};
use lumivy::server_fn;
use std::time::Duration;

server_fn! {
    pub async fn login(name: String, password: String) -> Result<(), ServerFnError> {
        let ctx = context()?;
        if password != "correct horse" {
            ctx.set_status(401)?;
            return Err("wrong password".into());
        }
        let session = format!("token-for-{name}"); // store a random token instead
        ctx.set_cookie(Cookie::new("session", session).max_age(Duration::from_secs(86_400)))?;
        Ok(())
    }
}

fn main() {}
```

| Method | Purpose |
| --- | --- |
| `method()`, `uri()`, `path()`, `query()` | The request line |
| `header(name)`, `headers()`, `cookie(name)` | Request headers and cookies |
| `get::<T>()`, `insert(value)` | Values shared for this request, such as a pool or the user |
| `set_status(code)`, `set_header`, `append_header` | The response head |
| `set_cookie(Cookie)` | `Set-Cookie`. `Cookie::removal(name)` deletes one |
| `redirect(location)` | Redirect a page (303). Not for server functions |

`Cookie::new` is `HttpOnly`, `Secure`, `SameSite=Lax` and valid for the whole
site. Change that with its builder methods.

View code can read the request during SSR with `ServerContext::current()`. It
is `None` in the browser, so pass what the browser also needs as
[SSR data](wasm-and-hydration.md) or both sides render different HTML. A
streamed page sends its head with the first HTML. Status, headers and cookies
set later, inside a suspense boundary, return an error.

To test a server function that uses the context, run it in one:

```rust,ignore
let ctx = ServerContext::new("POST", "/", [("cookie", "session=abc")]);
let user = block_on(ctx.scope(current_user()));
```

## Wiring the server

With axum, [`lumivy-axum`](axum.md) does all of this.

Collect the routes in `ServerFns`. For a request below `/_lumivy/fn/`, create a
`ServerContext` and pass it to `ServerFns::respond`. It returns a `Send` future
with status, headers and body. Any HTTP stack works:

```rust,ignore
let fns = ServerFns::new()
    .with(list_entries::route())
    .with(sign_guestbook::route());

if path.starts_with(lumivy::server::SERVER_FN_PREFIX) {
    let ctx = ServerContext::new(method, uri, headers);
    ctx.insert(pool.clone());
    let res = block_on(fns.respond(ctx, body));
    respond(res.status, res.headers, res.body);
}
```

`respond` accepts only `POST` with `Content-Type: application/json`, which is
what the browser side sends. Forms of other sites cannot send that type, so
they cannot act with the visitor's cookies. Unknown functions reply with 404,
unreadable arguments with 400.

A `POST` to a page comes from a [form without WASM](forms.md#forms-without-wasm).
Pass it to `respond_form`. It returns a finished response, or `None` when the
page has to be rendered again with the error:

```rust,ignore
if method == "POST" {
    if let Some(res) = block_on(fns.respond_form(&ctx, body)) {
        return respond(res.status, res.headers, res.body);
    }
}
render_page_in(ctx); // as for GET, inside ctx.run(..)
```

It refuses forms of other sites with 403. It checks `Sec-Fetch-Site`, or
`Origin` against `Host` where browsers do not send that header. A proxy in
front of a plain HTTP server therefore has to keep `Host`.

`ServerFns::call(path, body)` is the lower level: it only runs the function and
returns the JSON, without a context or these checks.

For pages, wrap the rendering in `ctx.run(|| ..)`, then send the head from
`ctx.take_response()` with the first HTML.

Validate input in the body again: the browser checks are a convenience, not a
guard.

## Calling from the browser

Server functions are plain futures. Run them with [`mutation`](mutations.md),
which tracks the state and can show the result early, with `spawn_local`, or
load them in a boundary:

```rust,ignore
spawn_local(async move {
    match sign_guestbook(name, message).await {
        Ok(entry) => entries.update(|list| list.push(entry)),
        Err(e) => field.set_error(e.message),
    }
});

suspense_stream("guestbook", list_entries(), fallback, |loaded| render(loaded));
```

During SSR the same `list_entries()` runs on the server, and its result is
streamed with the page. The browser hydrates it without a second request
(see [streaming](streaming.md#hydrating-streamed-content)).

Network failures and non-JSON replies become a `ServerFnError`. Its `kind()`
tells them apart, see [your own error type](#your-own-error-type).

## Data transfer

`Transfer` (`lumivy::transfer`) is a small JSON codec without dependencies. It
is implemented for strings, numbers, `bool`, `char`, `()`, `Option`, `Box`,
`Vec`, `BTreeMap<String, T>`, `HashMap<String, T>`, `Result` and tuples up to
eight. For your own
types use `transfer!`:

```rust
use lumivy::{transfer, Transfer};

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    id: u64,
    name: String,
    note: Option<String>,
}
transfer!(Entry { id, name, note });

#[derive(Clone, Copy, Debug, PartialEq)]
enum Level {
    Low,
    High,
}
transfer!(enum Level { Low, High });

let e = Entry { id: 1, name: "Ada".into(), note: None };
assert_eq!(Entry::from_transfer(&e.to_transfer()), Some(e));
assert_eq!(Level::from_transfer("\"High\""), Some(Level::High));
```

Enum variants can carry one value or named fields. Name the value in the
macro:

```rust
use lumivy::{transfer, Transfer};

enum Shape {
    Empty,
    Circle(f64),
    Rect { w: f64, h: f64 },
}
transfer!(enum Shape { Empty, Circle(radius), Rect { w, h } });

assert_eq!(Shape::Empty.to_transfer(), r#""Empty""#);
assert_eq!(Shape::Circle(1.5).to_transfer(), r#"{"Circle":1.5}"#);
assert_eq!(Shape::Rect { w: 1.0, h: 2.0 }.to_transfer(), r#"{"Rect":{"w":1,"h":2}}"#);
```

Unknown keys are skipped and missing `Option` fields read as `None`, so a
newer server can add fields. The JSON escapes `<`, `>` and `&`, so values are
safe inside HTML attributes and `<script>` tags.

Input nested deeper than 128 arrays and objects is rejected, including values
of recursive types. The body size limit is still up to your HTTP stack.

The full example is the guestbook in `examples/fullstack-app`.
