#![cfg(not(target_arch = "wasm32"))]

use axum::body::{Body, Bytes};
use axum::http::{Request, StatusCode};
use axum::middleware::{self, Next};
use axum::Router;
use http_body_util::BodyExt;
use lumivy::server::{context, Cookie, ServerContext, ServerFnError, ServerFns};
use lumivy::{server_fn, spawn_local, suspense_stream, use_ssr_data, view, View};
use lumivy_axum::{extension, LumivyApp};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use tower::ServiceExt;

const HTML: &str = "<html><head><title>Default</title></head><body><div id=\"app\"></div><script></script></body></html>";

#[derive(Clone)]
struct User(&'static str);

#[derive(Clone)]
struct Gate(Arc<Semaphore>);

/// Counts drops, to see that an abandoned page ends.
struct Guard(Arc<AtomicUsize>);
impl Drop for Guard {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

server_fn! {
    async fn login(name: String) -> Result<String, ServerFnError> {
        tokio::time::sleep(Duration::from_millis(1)).await;
        let ctx = context()?;
        ctx.set_cookie(Cookie::new("session", &*name))?;
        Ok(format!("{} {name}", extension::<User>().map_or("nobody", |u| u.0)))
    }
}

server_fn! {
    async fn order(item: String, count: Option<u32>, gift: bool, tags: Vec<String>)
        -> Result<(), ServerFnError> {
        let ctx = context()?;
        if item.is_empty() {
            return Err("item <missing>".into());
        }
        ctx.set_cookie(Cookie::new("order", format!("{item}|{count:?}|{gift}|{}", tags.join("+"))))
    }
}

fn order_page() -> View {
    let rejected = order::rejected();
    let count = rejected.as_ref().map(|r| r.value("count"));
    view! {
        <form method="post">
            {order::form_input()}
            <input name="count" value={count.unwrap_or_default()} />
            {rejected.map(|r| view! { <p>{r.error.message}</p> })}
        </form>
    }
}

fn app(ctx: &ServerContext) -> View {
    match ctx.path() {
        "/order" | "//evil.example/order" => order_page(),
        "/old" => {
            ctx.redirect("/new").unwrap();
            View::Empty
        }
        "/panic" => panic!("expected by the test"),
        "/empty" => View::Empty,
        "/titled" => {
            lumivy::head::title("Own <title>");
            lumivy::head::meta("robots", "noindex");
            view! { <p>"titled"</p> }
        }
        "/data" => {
            use_ssr_data().unwrap().insert("greeting", "hi");
            view! { <p>"data"</p> }
        }
        "/task" => {
            spawn_local(async { std::future::pending::<()>().await });
            view! { <p>"task"</p> }
        }
        "/slow" => {
            let gate = ctx.get::<Gate>().unwrap();
            let dropped = Guard(ctx.get::<Arc<AtomicUsize>>().unwrap());
            suspense_stream(
                "slow",
                async move {
                    let _dropped = dropped;
                    // Needs the tokio timer on the rendering thread.
                    tokio::time::sleep(Duration::from_millis(1)).await;
                    // Panics when the test closes the gate.
                    gate.0.acquire().await.unwrap().forget();
                    ServerContext::current().unwrap().cookie("user").unwrap()
                },
                || view! { <i>"wait"</i> },
                |user: String| view! { <b>{user}</b> },
            )
        }
        path if path.starts_with("/hello") => {
            let user = ctx.cookie("user").unwrap_or_default();
            view! { <p>"Hello " {user}</p> }
        }
        _ => {
            ctx.set_status(404).unwrap();
            view! { <p>"Not found"</p> }
        }
    }
}

fn router() -> Router {
    LumivyApp::new(app)
        .template(HTML)
        .server_fns(ServerFns::new().with(login::route()).with(order::route()))
        .into_router()
        .unwrap()
}

fn get(uri: &str) -> Request<Body> {
    let req = Request::get(uri).header("cookie", "user=Ada");
    req.body(Body::empty()).unwrap()
}

async fn text(res: axum::response::Response) -> String {
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn renders_pages_into_the_template() {
    let res = router().oneshot(get("/hello?x=1")).await.unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(res.headers()["content-type"], "text/html; charset=utf-8");
    assert_eq!(
        text(res).await,
        HTML.replace("\"app\">", "\"app\"><p>Hello Ada</p>")
    );
    let res = router().oneshot(get("/empty")).await.unwrap();
    assert_eq!(text(res).await, HTML);
}

#[tokio::test]
async fn pages_set_status_and_redirect() {
    let res = router().oneshot(get("/nope")).await.unwrap();
    assert_eq!(res.status(), 404);
    assert!(text(res).await.contains("Not found"));
    let res = router().oneshot(get("/old")).await.unwrap();
    assert_eq!(res.status(), 303);
    assert_eq!(res.headers()["location"], "/new");
    assert_eq!(text(res).await, "");
}

#[tokio::test]
async fn tags_from_views_go_into_the_head() {
    let html = text(router().oneshot(get("/titled")).await.unwrap()).await;
    let head = &html[..html.find("</head>").unwrap()];
    assert!(head.contains("Own &lt;title&gt;</title>"), "{head}");
    assert!(
        head.contains("noindex") && !head.contains("Default"),
        "{head}"
    );
    // The tags belong to one page only.
    let html = text(router().oneshot(get("/hello")).await.unwrap()).await;
    assert!(html.contains("<title>Default</title>") && !html.contains("noindex"));
}

#[tokio::test]
async fn ssr_data_travels_with_the_page() {
    let html = text(router().oneshot(get("/data")).await.unwrap()).await;
    let data = html.find("__lumivy_ssr_data__").expect("data script");
    assert!(html.find("</div>").unwrap() < data && data < html.find("<script></script>").unwrap());
}

fn slow_router() -> (Router, Gate, Arc<AtomicUsize>) {
    let gate = Gate(Arc::new(Semaphore::new(0)));
    let dropped = Arc::new(AtomicUsize::new(0));
    let router = LumivyApp::new(app)
        .template(HTML)
        .provide(gate.clone())
        .provide(dropped.clone())
        .into_router()
        .unwrap();
    (router, gate, dropped)
}

async fn frame(body: &mut Body) -> Option<Result<Bytes, axum::Error>> {
    let frame = body.frame().await?;
    Some(frame.map(|f| f.into_data().unwrap()))
}

#[tokio::test]
async fn streams_the_shell_before_slow_data() {
    let (router, gate, _) = slow_router();
    let mut body = router.oneshot(get("/slow")).await.unwrap().into_body();
    let shell = frame(&mut body).await.unwrap().unwrap();
    let shell = std::str::from_utf8(&shell).unwrap();
    assert!(
        shell.contains("<i>wait</i>") && shell.ends_with("</div>"),
        "{shell}"
    );
    gate.0.add_permits(1);
    let rest = body.collect().await.unwrap().to_bytes();
    let rest = std::str::from_utf8(&rest).unwrap();
    assert!(
        rest.contains("<b>Ada</b>") && rest.ends_with("</html>"),
        "{rest}"
    );
}

#[tokio::test]
async fn rendering_stops_when_the_client_leaves() {
    let (router, _gate, dropped) = slow_router();
    let mut body = router.oneshot(get("/slow")).await.unwrap().into_body();
    frame(&mut body).await.unwrap().unwrap();
    assert_eq!(dropped.load(Ordering::SeqCst), 0);
    drop(body);
    for _ in 0..500 {
        if dropped.load(Ordering::SeqCst) == 1 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the page still waits");
}

#[tokio::test]
async fn panics_are_errors_not_short_pages() {
    let res = router().oneshot(get("/panic")).await.unwrap();
    assert_eq!(res.status(), 500);

    // After the head only a broken body can tell the client.
    let (router, gate, _) = slow_router();
    let mut body = router.oneshot(get("/slow")).await.unwrap().into_body();
    frame(&mut body).await.unwrap().unwrap();
    gate.0.close();
    assert!(frame(&mut body).await.unwrap().is_err());
    assert!(frame(&mut body).await.is_none());
}

#[test]
fn tasks_of_a_page_do_not_reach_the_next_one() {
    // One blocking thread serves both pages.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    runtime.block_on(async {
        for _ in 0..2 {
            let html = text(router().oneshot(get("/task")).await.unwrap()).await;
            assert!(html.contains("<p>task</p>"));
        }
        let left = tokio::task::spawn_blocking(lumivy::task::run_until_stalled);
        assert_eq!(left.await.unwrap(), 0);
    });
}

fn post(body: &str, mime: &str) -> Request<Body> {
    Request::post(login::PATH)
        .header("content-type", mime)
        .body(Body::from(body.to_string()))
        .unwrap()
}

#[tokio::test]
async fn server_functions_see_middleware_values_and_set_cookies() {
    async fn auth(mut req: axum::extract::Request, next: Next) -> axum::response::Response {
        req.extensions_mut().insert(User("hello"));
        next.run(req).await
    }
    let router = router().layer(middleware::from_fn(auth));
    let call = |body: &str, mime: &str| router.clone().oneshot(post(body, mime));

    let res = call(r#"{"name":"Ada"}"#, "application/json").await.unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(res.headers()["content-type"], "application/json");
    let cookie = res.headers()["set-cookie"].to_str().unwrap();
    assert!(cookie.starts_with("session=Ada;"), "{cookie}");
    assert_eq!(text(res).await, r#"{"ok":"hello Ada"}"#);

    let res = call("{}", "application/json").await.unwrap();
    assert_eq!(res.status(), 400);
    let res = call(r#"{"name":"Ada"}"#, "text/plain").await.unwrap();
    assert_eq!(res.status(), 415);
    let big = "x".repeat(3 << 20);
    let res = call(&big, "application/json").await.unwrap();
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let res = router
        .clone()
        .oneshot(get("/_lumivy/fn/nope"))
        .await
        .unwrap();
    assert_eq!(res.status(), 404);
}

struct Dist(PathBuf);
impl Drop for Dist {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn serves_built_files() {
    let dir = std::env::temp_dir().join(format!("lumivy_axum_{}", std::process::id()));
    let dist = Dist(dir.join("dist"));
    std::fs::create_dir_all(&dist.0).unwrap();
    std::fs::write(dir.join("secret.txt"), "secret").unwrap();
    for (name, text) in [
        ("index.html", HTML),
        ("app.js", "plain"),
        ("app-0123456789.js", "hashed"),
        ("app_bg.wasm", "wasm"),
        ("app_bg.wasm.gz", "packed"),
    ] {
        std::fs::write(dist.0.join(name), text).unwrap();
    }
    let router = LumivyApp::new(app).dist(&dist.0).into_router().unwrap();
    let ask = |uri: &str, name: &'static str, value: &'static str| {
        let req = Request::get(uri).header(name, value);
        router.clone().oneshot(req.body(Body::empty()).unwrap())
    };

    let res = ask("/app.js", "accept", "*/*").await.unwrap();
    assert_eq!(res.headers()["cache-control"], "no-cache");
    assert!(res.headers()["content-type"]
        .to_str()
        .unwrap()
        .contains("javascript"));
    assert_eq!(text(res).await, "plain");
    let res = ask("/app-0123456789.js", "accept", "*/*").await.unwrap();
    assert!(res.headers()["cache-control"]
        .to_str()
        .unwrap()
        .contains("immutable"));
    let res = ask("/app_bg.wasm", "accept-encoding", "gzip")
        .await
        .unwrap();
    assert_eq!(res.headers()["content-encoding"], "gzip");
    assert_eq!(res.headers()["content-type"], "application/wasm");
    assert_eq!(text(res).await, "packed");

    let res = ask("/missing.js", "accept", "*/*").await.unwrap();
    assert_eq!((res.status().as_u16(), text(res).await.as_str()), (404, ""));
    // A page may have a dot in its path.
    let res = ask("/hello/v1.2", "accept", "text/html,*/*").await.unwrap();
    assert!(text(res).await.contains("<p>Hello </p>"));
    for uri in ["/../secret.txt", "/%2e%2e/secret.txt", "/..%2fsecret.txt"] {
        let res = ask(uri, "accept", "*/*").await.unwrap();
        assert!(!text(res).await.contains("secret"), "{uri}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unusable_templates_are_reported_at_start() {
    let err = LumivyApp::new(app).into_router().unwrap_err();
    assert!(err.to_string().contains("dist"), "{err}");
    let err = LumivyApp::new(app).dist("/nope").into_router().unwrap_err();
    assert!(err.to_string().contains("index.html"), "{err}");
    let main = LumivyApp::new(app).template("<main id=\"root\"></main>");
    assert!(main.mount_id("root").into_router().is_ok());
}

/// A form post as a browser sends it, with `site` as `Sec-Fetch-Site`.
fn post_form(uri: &str, site: &str, fields: &str) -> Request<Body> {
    let body = format!("_lumivy_fn={}&{fields}", order::PATH.replace(':', "%3A"));
    Request::post(uri)
        .header("content-type", "application/x-www-form-urlencoded")
        .header("sec-fetch-site", site)
        .body(Body::from(body))
        .unwrap()
}

#[tokio::test]
async fn plain_forms_call_server_functions_and_reload_the_page() {
    let order = |fields: &'static str| async move {
        let req = post_form("/order?from=a", "same-origin", fields);
        let res = router().oneshot(req).await.unwrap();
        assert_eq!(res.status(), 303);
        assert_eq!(res.headers()["location"], "/order?from=a");
        let cookie = res.headers()["set-cookie"].to_str().unwrap();
        let value = cookie.split(';').next().unwrap().to_string();
        assert_eq!(text(res).await, "");
        value
    };
    assert_eq!(
        order("item=Gr%C3%BCner+Tee&count=3&gift=on&tags=a&tags=b").await,
        "order=Gr%C3%BCner%20Tee|Some(3)|true|a+b"
    );
    // Empty number, unchecked box, nothing selected. Digits stay text.
    assert_eq!(order("item=5&count=").await, "order=5|None|false|");
    assert_eq!(order("item=5&tags=7").await, "order=5|None|false|7");
}

#[tokio::test]
async fn refused_forms_render_the_page_with_the_error() {
    let req = post_form("/order", "same-origin", "item=&count=3&secret=pw");
    let res = router().oneshot(req).await.unwrap();
    assert_eq!(res.status(), 422);
    let html = text(res).await;
    assert!(html.contains("<p>item &lt;missing&gt;</p>"), "{html}");
    assert!(html.contains(r#"name="count" value="3""#), "{html}");
    // The browser gets the error and the values the page used, no others.
    assert!(html.contains(r#"order#count":"3""#), "{html}");
    assert!(html.contains(r"item \u003cmissing"), "{html}");
    assert!(!html.contains("pw"), "{html}");

    let req = post_form("/order", "same-origin", "item=a&count=many");
    let res = router().oneshot(req).await.unwrap();
    assert_eq!(res.status(), 400);
    assert!(text(res).await.contains("invalid arguments"));

    let html = text(router().oneshot(get("/order")).await.unwrap()).await;
    assert!(html.contains("<form") && !html.contains("<p>"), "{html}");
}

#[tokio::test]
async fn forms_of_other_sites_are_refused() {
    let status =
        |req: Request<Body>| async { router().oneshot(req).await.unwrap().status().as_u16() };
    for site in ["cross-site", "same-site"] {
        assert_eq!(status(post_form("/order", site, "item=a")).await, 403);
    }
    // Without `Sec-Fetch-Site` the origin has to match the host.
    let old = |origin: Option<&str>| {
        let mut req = post_form("/order", "", "item=a");
        req.headers_mut().remove("sec-fetch-site");
        req.headers_mut()
            .insert("host", "shop.example".parse().unwrap());
        if let Some(origin) = origin {
            req.headers_mut().insert("origin", origin.parse().unwrap());
        }
        req
    };
    assert_eq!(status(old(Some("http://shop.example"))).await, 303);
    for origin in [None, Some("null"), Some("http://evil.example")] {
        assert_eq!(status(old(origin)).await, 403);
    }
    let mut json = post_form("/order", "same-origin", "item=a");
    let mime = "application/json".parse().unwrap();
    json.headers_mut().insert("content-type", mime);
    assert_eq!(status(json).await, 415);
    let req = Request::post("/order")
        .header("content-type", "application/x-www-form-urlencoded")
        .header("sec-fetch-site", "same-origin");
    assert_eq!(status(req.body(Body::from("item=a")).unwrap()).await, 404);
}

#[tokio::test]
async fn the_redirect_after_a_form_stays_on_the_site() {
    let req = post_form("//evil.example/order", "same-origin", "item=a");
    let res = router().oneshot(req).await.unwrap();
    assert_eq!(res.headers()["location"], "/evil.example/order");
}
