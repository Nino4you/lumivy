//! SSR server for `fullstack-app` on axum: streamed pages, server functions
//! and the files of `lumivy build`.
//! The server is native only; the `wasm32` build of this binary is empty.

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::main]
async fn main() -> std::io::Result<()> {
    server::main().await
}

#[cfg(not(target_arch = "wasm32"))]
mod server {
    use axum::routing::get;
    use lumivy::server::ServerContext;
    use lumivy::View;
    use lumivy_axum::LumivyApp;
    use lumivy_fullstack_app::app::build_app;
    use lumivy_fullstack_app::guestbook::server_fns;
    use lumivy_fullstack_app::islands::islands_page;
    use std::env;
    use std::io;

    fn page(ctx: &ServerContext) -> View {
        // Static HTML plus island markers, no SSR data.
        if ctx.path() == "/islands" {
            return islands_page();
        }
        if let Some(ssr) = lumivy::use_ssr_data() {
            ssr.insert(
                "api_status",
                "API bereit (per SSR übertragen, 0 Client-Fetches)",
            );
        }
        build_app(ctx.path(), true).0
    }

    async fn notes() -> ([(&'static str, &'static str); 1], &'static str) {
        (
            [("content-type", "application/json; charset=utf-8")],
            r#"[{"id":1,"text":"SSR Note"},{"id":2,"text":"Hydrated Note"}]"#,
        )
    }

    pub async fn main() -> io::Result<()> {
        let args: Vec<String> = env::args().skip(1).collect();
        let arg = |name: &str| {
            args.windows(2)
                .find(|w| w[0] == name)
                .map(|w| w[1].as_str())
        };
        let port: u16 = arg("--port").and_then(|p| p.parse().ok()).unwrap_or(8090);
        let dist =
            arg("--dist").unwrap_or("examples/fullstack-app/target/dist-lumivy_fullstack_app");

        let router = LumivyApp::new(page)
            .dist(dist)
            .server_fns(server_fns())
            .into_router()?
            .route("/api/notes", get(notes));
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
        println!(
            "Lumivy fullstack SSR server listening on http://{}",
            listener.local_addr()?
        );
        axum::serve(listener, router).await
    }
}
