//! Serve a Lumivy app with [axum](https://docs.rs/axum): pages rendered on
//! the server and streamed, server functions and the files of `lumivy build`.
//!
//! ```rust,no_run
//! use lumivy::server::{ServerContext, ServerFns};
//! use lumivy::{view, View};
//! use lumivy_axum::LumivyApp;
//!
//! fn app(ctx: &ServerContext) -> View {
//!     let path = ctx.path().to_string();
//!     view! { <h1>"You are at " {path}</h1> }
//! }
//!
//! # #[tokio::main(flavor = "current_thread")]
//! # async fn main() -> std::io::Result<()> {
//! let router = LumivyApp::new(app)
//!     .dist("dist")
//!     .server_fns(ServerFns::new())
//!     .into_router()?;
//! let listener = tokio::net::TcpListener::bind("127.0.0.1:3000").await?;
//! axum::serve(listener, router).await
//! # }
//! ```
//!
//! The crate is empty on `wasm32`.
#![cfg_attr(doctest, doc = include_str!("../README.md"))]
#![cfg(not(target_arch = "wasm32"))]

mod page;
mod template;

use axum::body::Body;
use axum::extract::{FromRequest, Request, State};
use axum::http::{header, Extensions, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::Router;
use lumivy::server::{ServerContext, ServerFnResponse, ServerFns};
use lumivy::View;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use template::Template;
use tower_http::services::ServeDir;

type ViewFn = Box<dyn Fn(&ServerContext) -> View + Send + Sync>;
type Provider = Box<dyn Fn(&ServerContext) + Send + Sync>;

/// A Lumivy app to serve. Finish it with [`into_router`](Self::into_router).
pub struct LumivyApp {
    view: ViewFn,
    fns: ServerFns,
    providers: Vec<Provider>,
    dist: Option<PathBuf>,
    template: Option<String>,
    mount_id: String,
}

/// The finished app, shared by all requests.
struct App {
    view: ViewFn,
    fns: ServerFns,
    providers: Vec<Provider>,
    files: Option<ServeDir>,
    template: Template,
}

impl LumivyApp {
    /// `view` builds the page of a request. It runs in a fresh scope with
    /// [`SsrData`](lumivy::SsrData) provided; entries it inserts are sent with
    /// the page.
    pub fn new(view: impl Fn(&ServerContext) -> View + Send + Sync + 'static) -> Self {
        Self {
            view: Box::new(view),
            fns: ServerFns::new(),
            providers: Vec::new(),
            dist: None,
            template: None,
            mount_id: "app".into(),
        }
    }

    /// The output folder of `lumivy build`. Its files are served, and its
    /// `index.html` is the page around the app unless
    /// [`template`](Self::template) sets another one.
    ///
    /// Link scripts and styles in `index.html` with absolute paths
    /// (`/app.js`), because pages below `/` use the same HTML.
    pub fn dist(mut self, dir: impl Into<PathBuf>) -> Self {
        self.dist = Some(dir.into());
        self
    }

    /// The HTML around the app. The mount element has to be empty.
    pub fn template(mut self, html: impl Into<String>) -> Self {
        self.template = Some(html.into());
        self
    }

    /// The `id` of the mount element in the HTML, `app` by default.
    pub fn mount_id(mut self, id: impl Into<String>) -> Self {
        self.mount_id = id.into();
        self
    }

    /// The server functions of the app.
    pub fn server_fns(mut self, fns: ServerFns) -> Self {
        self.fns = fns;
        self
    }

    /// Put a clone of `value` into the context of every request, for example
    /// a database pool. Read it with `ctx.get::<T>()`.
    pub fn provide<T: Clone + Send + Sync + 'static>(mut self, value: T) -> Self {
        self.providers
            .push(Box::new(move |ctx| ctx.insert(value.clone())));
        self
    }

    /// Build the axum router. Add your own routes and layers to it, or merge
    /// it into yours. It uses the fallback for pages and files.
    ///
    /// # Errors
    ///
    /// If `index.html` cannot be read or has no empty mount element.
    pub fn into_router(self) -> io::Result<Router> {
        let invalid = |message| io::Error::new(io::ErrorKind::InvalidData, message);
        let html = match (self.template, &self.dist) {
            (Some(html), _) => html,
            (None, Some(dir)) => {
                let index = dir.join("index.html");
                std::fs::read_to_string(&index)
                    .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", index.display())))?
            }
            (None, None) => return Err(invalid("set `dist` or `template`".to_string())),
        };
        let app = Arc::new(App {
            view: self.view,
            fns: self.fns,
            providers: self.providers,
            files: self.dist.map(|dir| {
                ServeDir::new(dir)
                    .append_index_html_on_directories(false)
                    .precompressed_br()
                    .precompressed_gzip()
            }),
            template: Template::parse(&html, &self.mount_id).map_err(invalid)?,
        });
        Ok(Router::new()
            .route("/_lumivy/fn/{*name}", any(server_fn))
            .fallback(get(page_or_file).post(form))
            .with_state(app))
    }
}

/// A value that axum middleware put into the extensions of the current
/// request, for example the signed-in user.
pub fn extension<T: Clone + Send + Sync + 'static>() -> Option<T> {
    ServerContext::current()?
        .get::<Extensions>()?
        .get::<T>()
        .cloned()
}

impl App {
    fn context(&self, req: &Request) -> ServerContext {
        let uri = req.uri();
        let path = uri.path_and_query().map_or("/", |p| p.as_str());
        let headers = req.headers().iter().filter_map(|(name, value)| {
            let value = std::str::from_utf8(value.as_bytes()).ok()?;
            Some((name.as_str(), value))
        });
        // HTTP/2 sends the host as part of the URI.
        let host = match uri.authority() {
            Some(a) if !req.headers().contains_key(header::HOST) => Some(("host", a.as_str())),
            _ => None,
        };
        let ctx = ServerContext::new(req.method().as_str(), path, headers.chain(host));
        ctx.insert(req.extensions().clone());
        for provide in &self.providers {
            provide(&ctx);
        }
        ctx
    }
}

async fn server_fn(State(app): State<Arc<App>>, req: Request) -> Response {
    let ctx = app.context(&req);
    let body = match String::from_request(req, &()).await {
        Ok(body) => body,
        Err(rejection) => return rejection.into_response(),
    };
    fn_response(app.fns.respond(ctx, body).await)
}

fn fn_response(res: ServerFnResponse) -> Response {
    let body = Body::from(res.body);
    page::with_head(Some(res.status), res.headers, "application/json", body)
}

/// A plain HTML form that calls a server function from its page.
async fn form(State(app): State<Arc<App>>, req: Request) -> Response {
    let ctx = app.context(&req);
    let body = match String::from_request(req, &()).await {
        Ok(body) => body,
        Err(rejection) => return rejection.into_response(),
    };
    match app.fns.respond_form(&ctx, body).await {
        Some(res) => fn_response(res),
        None => page::respond(app, ctx).await,
    }
}

async fn page_or_file(State(app): State<Arc<App>>, req: Request) -> Response {
    if let Some(files) = &app.files {
        let path = req.uri().path();
        let name = path.rsplit('/').next().unwrap_or_default();
        // Pages have no dot in their last segment, so they skip the disk.
        if name.contains('.') && path != "/index.html" {
            let res = file(files.clone(), file_request(&req)).await;
            if res.status() != StatusCode::NOT_FOUND || !wants_html(req.headers()) {
                return res;
            }
        }
    }
    let ctx = app.context(&req);
    page::respond(app, ctx).await
}

/// Browsers ask for HTML when they open a page, not when they load a file.
fn wants_html(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::ACCEPT)
        .iter()
        .any(|v| v.to_str().is_ok_and(|v| v.contains("text/html")))
}

/// The request without its body, which stays for the page.
fn file_request(req: &Request) -> Request {
    let mut ask = Request::new(Body::empty());
    *ask.method_mut() = req.method().clone();
    *ask.uri_mut() = req.uri().clone();
    *ask.headers_mut() = req.headers().clone();
    ask
}

async fn file(mut files: ServeDir, req: Request) -> Response {
    let hashed = is_hashed(req.uri().path());
    match files.try_call(req).await {
        Ok(res) => {
            let mut res = res.map(Body::new);
            if res.status() != StatusCode::NOT_FOUND {
                let cache = if hashed {
                    "public, max-age=31536000, immutable"
                } else {
                    // Ask again each time, so WASM and JS of two builds never mix.
                    "no-cache"
                };
                res.headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
            }
            res
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// `lumivy build --hash` names files `<name>-<10 hex digits>.<js|wasm>`.
fn is_hashed(path: &str) -> bool {
    let stem = path
        .strip_suffix(".js")
        .or_else(|| path.strip_suffix(".wasm"));
    stem.and_then(|s| s.rsplit_once('-')).is_some_and(|(_, h)| {
        h.len() == 10 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}
