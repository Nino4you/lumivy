use lumivy::server::{context, Cookie, SameSite, ServerContext, ServerFnError, ServerFns};
use lumivy::task::block_on;
use lumivy::{render_to_async_writer, server_fn, suspense_future, view};
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

const JSON: (&str, &str) = ("Content-Type", "application/json; charset=utf-8");

#[derive(Clone, Debug, PartialEq)]
struct User(String);

server_fn! {
    async fn login(name: String) -> Result<String, ServerFnError> {
        let ctx = context()?;
        if name.is_empty() {
            ctx.set_status(401)?;
            return Err("no name".into());
        }
        ctx.set_cookie(Cookie::new("session", &*name))?;
        ctx.set_header("Cache-Control", "no-store")?;
        Ok(ctx.get::<User>().map(|u| u.0).unwrap_or_default())
    }
}

fn fns() -> ServerFns {
    ServerFns::new().with(login::route())
}

fn get(headers: &[(&str, &str)]) -> ServerContext {
    ServerContext::new("GET", "/a/b?x=1&y=2", headers.iter().copied())
}

#[test]
fn reads_the_request() {
    let ctx = get(&[
        ("Accept", "text/html"),
        ("cookie", "a=1; name=J%C3%BCrgen%20M; q=\"z\""),
        ("Cookie", "last=x=y"),
    ]);
    assert_eq!(
        (ctx.method(), ctx.path(), ctx.query()),
        ("GET", "/a/b", "x=1&y=2")
    );
    assert_eq!(ctx.header("ACCEPT"), Some("text/html"));
    assert_eq!(ctx.header("host"), None);
    assert_eq!(ctx.cookie("name").as_deref(), Some("Jürgen M"));
    assert_eq!(ctx.cookie("q").as_deref(), Some("z"));
    assert_eq!(ctx.cookie("last").as_deref(), Some("x=y"));
    assert_eq!(ctx.cookie("ame"), None);
    assert!(!format!("{ctx:?}").contains("rgen"), "no cookies in logs");
}

#[test]
fn respond_sends_status_headers_and_cookies() {
    let call = |body: &str| {
        let ctx = ServerContext::new("POST", login::PATH, [JSON]);
        ctx.insert(User("old".into()));
        ctx.insert(User("Ada".into()));
        block_on(fns().respond(ctx, body.into()))
    };
    let res = call(r#"{"name":"a;b"}"#);
    assert_eq!((res.status, res.body.as_str()), (200, r#"{"ok":"Ada"}"#));
    let find = |name: &str| {
        let found = res
            .headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name));
        found.map(|(_, v)| v.as_str())
    };
    assert_eq!(
        find("set-cookie"),
        Some("session=a%3Bb; Path=/; HttpOnly; Secure; SameSite=Lax")
    );
    assert_eq!(find("cache-control"), Some("no-store"));
    assert_eq!(find("content-type"), Some("application/json"));

    let res = call(r#"{"name":""}"#);
    assert_eq!(
        (res.status, res.body.as_str()),
        (401, r#"{"err":"no name"}"#)
    );
    let res = call("{}");
    assert_eq!(res.status, 400);
    assert_eq!(res.body, r#"{"err":"invalid arguments"}"#);
}

#[test]
fn respond_rejects_requests_a_foreign_form_could_send() {
    let status = |method: &str, uri: &str, mime: &str| {
        let ctx = ServerContext::new(method, uri, [("content-type", mime)]);
        block_on(fns().respond(ctx, r#"{"name":"x"}"#.into())).status
    };
    assert_eq!(status("POST", login::PATH, "application/json"), 200);
    assert_eq!(status("POST", login::PATH, "text/plain"), 415);
    assert_eq!(status("GET", login::PATH, "application/json"), 405);
    assert_eq!(status("POST", "/_lumivy/fn/nope", "application/json"), 404);
}

#[test]
fn rejects_header_injection() {
    let ctx = get(&[]);
    assert!(ctx.set_header("x", "a\r\nset-cookie: b=1").is_err());
    assert!(ctx.set_header("x y", "a").is_err());
    assert!(ctx.set_cookie(Cookie::new("a=b", "")).is_err());
    assert!(ctx
        .set_cookie(Cookie::new("a", "").path("/; Domain=x"))
        .is_err());
    assert!(ctx.set_status(42).is_err());
    ctx.redirect("/ü b\r\nx: 1").unwrap();
    let head = ctx.take_response();
    assert_eq!(head.status, Some(303));
    assert_eq!(
        head.headers,
        [(
            "location".to_string(),
            "/%C3%BC%20b%0D%0Ax:%201".to_string()
        )]
    );
    assert!(ctx.set_status(200).is_err(), "the head was sent");
}

#[test]
fn cookie_attributes() {
    let c = Cookie::new("id", "a b")
        .path("/x")
        .domain("example.org")
        .max_age(Duration::from_secs(60))
        .http_only(false)
        .secure(false)
        .same_site(SameSite::Strict);
    assert_eq!(
        c.to_string(),
        "id=a%20b; Path=/x; Domain=example.org; Max-Age=60; SameSite=Strict"
    );
    assert!(Cookie::removal("id").to_string().contains("Max-Age=0"));
}

struct Noop;
impl Wake for Noop {
    fn wake(self: std::sync::Arc<Self>) {}
}

async fn pause() {
    let mut first = true;
    std::future::poll_fn(|cx| {
        if std::mem::take(&mut first) {
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        Poll::Ready(())
    })
    .await
}

type Boxed = Pin<Box<dyn Future<Output = Option<String>> + Send>>;

/// Two requests take turns and one moves to another thread between polls.
#[test]
fn interleaved_futures_keep_their_context() {
    let request = |id: &'static str| -> Boxed {
        let ctx = ServerContext::new("GET", id, [("x", "y")]);
        Box::pin(async move {
            let work = async {
                pause().await;
                Some(ServerContext::current()?.uri().to_string())
            };
            ctx.scope(work).await
        })
    };
    let waker = Waker::from(std::sync::Arc::new(Noop));
    let mut cx = Context::from_waker(&waker);
    let (mut a, mut b) = (request("/a"), request("/b"));
    assert!(a.as_mut().poll(&mut cx).is_pending());
    assert!(b.as_mut().poll(&mut cx).is_pending());
    assert!(ServerContext::current().is_none());
    assert_eq!(a.as_mut().poll(&mut cx), Poll::Ready(Some("/a".into())));
    let moved = std::thread::spawn(move || block_on(b)).join().unwrap();
    assert_eq!(moved.as_deref(), Some("/b"));
}

#[test]
fn pages_and_streamed_boundaries_see_the_request() {
    let ctx = get(&[("cookie", "user=Ada")]);
    let html = ctx.run(|| {
        let user = || {
            ServerContext::current()
                .and_then(|c| c.cookie("user"))
                .unwrap()
        };
        let page = view! {
            <p>{user()}</p>
            {suspense_future(
                async move { pause().await; let name = user(); view! { <b>{name}</b> } },
                || view! { <i>"..."</i> },
            )}
        };
        let mut out = Vec::new();
        block_on(render_to_async_writer(&page, &mut out)).unwrap();
        String::from_utf8(out).unwrap()
    });
    assert!(
        html.contains("<p>Ada</p>") && html.contains("<b>Ada</b>"),
        "{html}"
    );
}

#[test]
fn outside_a_request_there_is_no_context() {
    assert!(ServerContext::current().is_none());
    let err = block_on(login("x".into())).unwrap_err();
    assert_eq!(err.message, "no server context");
    let ctx = get(&[]);
    assert!(block_on(ctx.scope(login("x".into()))).is_ok());
}
