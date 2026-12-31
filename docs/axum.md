# Serving with axum (`lumivy-axum`)

`lumivy-axum` turns an app into an [axum](https://docs.rs/axum) router. It
renders and streams pages, answers [server functions](server-functions.md) and
serves the files of `lumivy build`. The other Lumivy crates do not depend on
it, so any other HTTP stack works too.

```toml
[target.'cfg(not(target_arch = "wasm32"))'.dependencies]
axum = "0.8"
lumivy-axum = "0.4"
tokio = { version = "1", features = ["macros", "net", "rt-multi-thread"] }
```

```rust,ignore
use lumivy::server::{ServerContext, ServerFns};
use lumivy_axum::LumivyApp;

fn page(ctx: &ServerContext) -> View {
    build_app(ctx.uri())
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let router = LumivyApp::new(page)
        .dist("target/dist-my_app")
        .server_fns(ServerFns::new().with(login::route()))
        .provide(pool)
        .into_router()?
        .route("/health", axum::routing::get(|| async { "ok" }));
    let listener = tokio::net::TcpListener::bind("0.0.0.0:3000").await?;
    axum::serve(listener, router).await
}
```

## The page around the app

The server uses the `index.html` that `lumivy build` puts into the output
folder. It writes the app into the empty element with the id `app`
(`mount_id("root")` picks another) and adds the [SSR
data](wasm-and-hydration.md) after it. Hashed file names from `lumivy build
--hash` are already in that file.

- Keep the mount element empty: `<div id="app"></div>`.
- Link files with absolute paths, `import init from "/my_app.js"`. The same HTML
  also answers `/notes/7`, where `./my_app.js` would point to the wrong place.

Tags that views set with [`lumivy::head`](head.md) go to the end of `<head>`, and
their title replaces the one in the file. Other tags are not compared, so
leave a `description` that views set out of `index.html`.

`template(html)` uses other HTML. The file is read once at start.

## Pages

`LumivyApp::new` takes a function from the request to a view. It runs for every
`GET` that is not a file, in a fresh scope with `SsrData` provided. Read
headers and cookies from the [context](server-functions.md#headers-cookies-and-status):

```rust,ignore
fn page(ctx: &ServerContext) -> View {
    if ctx.path().starts_with("/admin") && ctx.cookie("session").is_none() {
        let _ = ctx.redirect("/login");
        return View::Empty;
    }
    build_app(ctx.uri())
}
```

The first HTML goes out when everything outside of suspense boundaries is
rendered. Status, headers, cookies and redirects have to be set by then. A 404
page sets its own status with `ctx.set_status(404)`.

`suspense_stream` and `suspense_future` follow when their data is ready. They
can use tokio, for example a database client. Rendering stops when the visitor
closes the page. When a view panics, the visitor gets a 500, or a broken
connection if the page had already started.

Views stay on one thread, so each page being rendered occupies a thread of
tokio's blocking pool (512 by default) until its last boundary is done.

## Server functions, state and middleware

- `server_fns(..)` answers `POST /_lumivy/fn/*` with
  `ServerFns::respond`. The body limit is axum's (2 MB), change it with
  `DefaultBodyLimit`.
- A `POST` to a page is a [form without WASM](forms.md#forms-without-wasm). A
  success redirects to the page, an error renders it again.
- `provide(value)` puts a clone of `value` into every request's context.
  Read it with `ctx.get::<Pool>()`.
- `lumivy_axum::extension::<User>()` reads a request extension that axum
  middleware has set, in pages and server functions.

```rust,ignore
let router = app.into_router()?.layer(middleware::from_fn(auth));
```

## Files

Files are served with their type, range requests and `Last-Modified`.
`app.js.br` or `app.js.gz` next to a file is sent to browsers that accept it.
Names with a hash from `lumivy build --hash` are cached for a year, all other
files are checked again on every load.

The full example is `examples/fullstack-app`.
