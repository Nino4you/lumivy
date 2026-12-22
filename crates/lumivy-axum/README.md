# lumivy-axum

Serve a [Lumivy](https://github.com/Nino4you/lumivy) app with
[axum](https://docs.rs/axum): pages rendered on the server and streamed, server
functions and the files of `lumivy build`.

```rust,no_run
use lumivy::{view, View};
use lumivy::server::ServerContext;
use lumivy_axum::LumivyApp;

fn app(ctx: &ServerContext) -> View {
    let path = ctx.path().to_string();
    view! { <h1>"You are at " {path}</h1> }
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let router = LumivyApp::new(app).dist("dist").into_router()?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:3000").await?;
    axum::serve(listener, router).await
}
```

See [the guide](https://github.com/Nino4you/lumivy/blob/main/docs/axum.md).
