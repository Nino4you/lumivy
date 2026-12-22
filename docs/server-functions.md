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
  native builds, `route()` for the server registry.

Rules:

- The return type is `Result<T, ServerFnError>`.
- Arguments and `T` implement [`Transfer`](#data-transfer).
- One `server_fn!` block holds one function. Doc comments and `pub` are kept.
- Use the macro at module level, not inside a function body.

## Wiring the server

Collect the routes in `ServerFns` and pass matching requests to
`ServerFns::call(path, body)`. It returns `None` for unknown paths and
otherwise a `Send` future with the JSON reply. Any HTTP stack works:

```rust,ignore
let fns = ServerFns::new()
    .with(list_entries::route())
    .with(sign_guestbook::route());

if method == "POST" && path.starts_with(lumivy::server::SERVER_FN_PREFIX) {
    match fns.call(&path, body) {
        Some(reply) => respond(200, "application/json", block_on(reply)),
        None => respond(404, "text/plain", "unknown server function".into()),
    }
}
```

Bad arguments reply with `{"err":"invalid arguments"}`. Validate input in the
body again: the browser checks are a convenience, not a guard.

## Calling from the browser

Server functions are plain futures. Run them with `spawn_local`, or load them
in a boundary:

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

Network failures and non-JSON replies become `ServerFnError` with the HTTP
status in the message.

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

Unknown keys are skipped and missing `Option` fields read as `None`, so a
newer server can add fields. The JSON escapes `<`, `>` and `&`, so values are
safe inside HTML attributes and `<script>` tags.

Input nested deeper than 128 arrays and objects is rejected, including values
of recursive types. The body size limit is still up to your HTTP stack.

The full example is the guestbook in `examples/fullstack-app`.
