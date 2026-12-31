//! The request a server function or a server-rendered page answers.

use super::ServerFnError;
use std::any::{Any, TypeId};
use std::fmt::{self, Write as _};
#[cfg(not(target_arch = "wasm32"))]
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    static CURRENT: std::cell::RefCell<Option<ServerContext>> =
        const { std::cell::RefCell::new(None) };
}

/// The current request and the head of its response.
///
/// Server functions read it with [`context`], pages with
/// [`ServerContext::current`]. Clones share one request. A server creates one
/// context per request and runs the work inside [`run`](Self::run) or
/// [`scope`](Self::scope); [`ServerFns::respond`](super::ServerFns::respond)
/// does that for server functions.
///
/// ```rust
/// use lumivy::server::{context, Cookie, ServerContext, ServerFnError, ServerFns};
/// use lumivy::server_fn;
///
/// server_fn! {
///     pub async fn visit() -> Result<u32, ServerFnError> {
///         let ctx = context()?;
///         let count = ctx.cookie("visits").and_then(|v| v.parse().ok()).unwrap_or(0) + 1;
///         ctx.set_cookie(Cookie::new("visits", count.to_string()))?;
///         Ok(count)
///     }
/// }
///
/// fn main() {
///     let ctx = ServerContext::new(
///         "POST",
///         visit::PATH,
///         [("content-type", "application/json"), ("cookie", "visits=4")],
///     );
///     let fns = ServerFns::new().with(visit::route());
///     let res = lumivy::task::block_on(fns.respond(ctx, "{}".into()));
///     assert_eq!((res.status, res.body.as_str()), (200, r#"{"ok":5}"#));
///     assert!(res.headers.iter().any(|(k, v)| k == "set-cookie" && v.starts_with("visits=5;")));
/// }
/// ```
#[derive(Clone)]
pub struct ServerContext(Arc<Inner>);

struct Inner {
    method: String,
    uri: String,
    headers: Headers,
    values: Mutex<Vec<(TypeId, Box<dyn Any + Send + Sync>)>>,
    /// `None` once the server took the head.
    head: Mutex<Option<ResponseHead>>,
}

/// Request headers in one buffer, so a request needs few allocations.
#[derive(Default)]
struct Headers {
    buf: String,
    /// Start of the name, end of the name, end of the value.
    spans: Vec<(usize, usize, usize)>,
}

impl Headers {
    fn push(&mut self, name: &str, value: &str) {
        let start = self.buf.len();
        self.buf.push_str(name);
        let mid = self.buf.len();
        self.buf.push_str(value);
        self.spans.push((start, mid, self.buf.len()));
    }

    fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.spans
            .iter()
            .map(|&(start, mid, end)| (&self.buf[start..mid], &self.buf[mid..end]))
    }
}

/// Status and headers that the request's code set, for the server to send.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResponseHead {
    /// `None` when nothing set a status.
    pub status: Option<u16>,
    pub headers: Vec<(String, String)>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The context of the running server function.
///
/// Fails when the code runs outside a request, for example when a test calls
/// the function directly. Wrap such a call in [`ServerContext::scope`].
pub fn context() -> Result<ServerContext, ServerFnError> {
    ServerContext::current().ok_or_else(|| ServerFnError::new("no server context"))
}

impl ServerContext {
    /// Create the context of one request. `uri` is the path with its query.
    pub fn new<N: AsRef<str>, V: AsRef<str>>(
        method: impl Into<String>,
        uri: impl Into<String>,
        headers: impl IntoIterator<Item = (N, V)>,
    ) -> Self {
        let mut all = Headers::default();
        for (name, value) in headers {
            all.push(name.as_ref(), value.as_ref());
        }
        Self(Arc::new(Inner {
            method: method.into(),
            uri: uri.into(),
            headers: all,
            values: Mutex::new(Vec::new()),
            head: Mutex::new(Some(ResponseHead::default())),
        }))
    }

    /// The request being answered. `None` outside a request and always in the
    /// browser, so shared view code can ask for it.
    pub fn current() -> Option<Self> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            CURRENT.try_with(|c| c.borrow().clone()).ok().flatten()
        }
        #[cfg(target_arch = "wasm32")]
        {
            None
        }
    }

    /// Make this the current context while `f` runs on this thread.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn run<R>(&self, f: impl FnOnce() -> R) -> R {
        struct Restore(Option<ServerContext>);
        impl Drop for Restore {
            fn drop(&mut self) {
                let prev = self.0.take();
                let _ = CURRENT.try_with(|c| c.replace(prev));
            }
        }
        let _restore = Restore(CURRENT.with(|c| c.replace(Some(self.clone()))));
        f()
    }

    /// Make this the current context whenever `future` is polled, on any thread.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn scope<F: Future>(&self, future: F) -> impl Future<Output = F::Output> {
        let ctx = self.clone();
        async move {
            let mut future = std::pin::pin!(future);
            std::future::poll_fn(|cx| ctx.run(|| future.as_mut().poll(cx))).await
        }
    }

    pub fn method(&self) -> &str {
        &self.0.method
    }

    /// Path and query as sent, for example `/notes?tag=a`.
    pub fn uri(&self) -> &str {
        &self.0.uri
    }

    /// The path without the query.
    pub fn path(&self) -> &str {
        self.uri().split('?').next().unwrap_or_default()
    }

    /// The raw query without `?`, empty when there is none. Read it with
    /// [`parse_query`](crate::router::parse_query).
    pub fn query(&self) -> &str {
        self.uri().split_once('?').map_or("", |(_, query)| query)
    }

    /// The first request header with this name, in any case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    }

    /// All request headers in order.
    pub fn headers(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.headers.iter()
    }

    /// The value of a request cookie, percent-decoded.
    pub fn cookie(&self, name: &str) -> Option<String> {
        self.headers()
            .filter(|(n, _)| n.eq_ignore_ascii_case("cookie"))
            .flat_map(|(_, value)| value.split(';'))
            .filter_map(|pair| pair.split_once('='))
            .find(|(n, _)| n.trim() == name)
            .map(|(_, value)| {
                let value = value.trim();
                let quoted = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'));
                lumivy_router::percent_decode(quoted.unwrap_or(value))
            })
    }

    /// Share a value with everything that answers this request, for example a
    /// database pool or the signed-in user. Replaces a value of the same type.
    pub fn insert<T: Clone + Send + Sync + 'static>(&self, value: T) {
        let id = TypeId::of::<T>();
        let mut values = lock(&self.0.values);
        values.retain(|(t, _)| *t != id);
        values.push((id, Box::new(value)));
    }

    /// A clone of the value of this type set with [`insert`](Self::insert).
    pub fn get<T: Clone + Send + Sync + 'static>(&self) -> Option<T> {
        let id = TypeId::of::<T>();
        lock(&self.0.values)
            .iter()
            .find(|(t, _)| *t == id)
            .and_then(|(_, value)| value.downcast_ref::<T>().cloned())
    }

    fn edit(&self, f: impl FnOnce(&mut ResponseHead)) -> Result<(), ServerFnError> {
        match lock(&self.0.head).as_mut() {
            Some(head) => {
                f(head);
                Ok(())
            }
            None => Err(ServerFnError::new("the response head was already sent")),
        }
    }

    /// Set the HTTP status, 200 to 599. A streamed page sends its head with
    /// the first HTML, so set it before any `.await` of a suspense boundary.
    /// Later calls of this and the methods below fail.
    pub fn set_status(&self, status: u16) -> Result<(), ServerFnError> {
        if !(200..600).contains(&status) {
            return Err(ServerFnError::new(format!("invalid status {status}")));
        }
        self.edit(|head| head.status = Some(status))
    }

    /// Set a response header, replacing earlier values of the same name.
    pub fn set_header(&self, name: &str, value: &str) -> Result<(), ServerFnError> {
        check_header(name, value)?;
        self.edit(|head| {
            head.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
            head.headers.push((name.into(), value.into()));
        })
    }

    /// Add a response header and keep earlier values of the same name.
    pub fn append_header(&self, name: &str, value: &str) -> Result<(), ServerFnError> {
        check_header(name, value)?;
        self.edit(|head| head.headers.push((name.into(), value.into())))
    }

    /// Send a cookie to the browser.
    pub fn set_cookie(&self, cookie: Cookie) -> Result<(), ServerFnError> {
        let attribute = |v: &Option<String>| v.as_deref().map_or(true, |v| !v.contains(';'));
        if !is_token(&cookie.name) || !attribute(&cookie.path) || !attribute(&cookie.domain) {
            return Err(ServerFnError::new("invalid cookie"));
        }
        self.append_header("set-cookie", &cookie.to_string())
    }

    /// Answer a page request with a redirect (303). Do not use it in a server
    /// function: the browser's `fetch` would follow it and read a page
    /// instead of the reply. Return a value there and navigate in the browser.
    pub fn redirect(&self, location: &str) -> Result<(), ServerFnError> {
        let mut encoded = String::with_capacity(location.len());
        for b in location.bytes() {
            push_encoded(&mut encoded, b, b.is_ascii_graphic());
        }
        self.set_header("location", &encoded)?;
        self.set_status(303)
    }

    /// The status set so far.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn status(&self) -> Option<u16> {
        lock(&self.0.head).as_ref().and_then(|head| head.status)
    }

    /// Take the response head. For servers, right before they send it.
    pub fn take_response(&self) -> ResponseHead {
        lock(&self.0.head).take().unwrap_or_default()
    }
}

/// Leaves out header values and cookies, so logs do not leak sessions.
impl fmt::Debug for ServerContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerContext")
            .field("method", &self.method())
            .field("uri", &self.uri())
            .finish_non_exhaustive()
    }
}

fn is_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

fn check_header(name: &str, value: &str) -> Result<(), ServerFnError> {
    if is_token(name) && value.bytes().all(|b| b == b'\t' || (b >= 32 && b != 127)) {
        Ok(())
    } else {
        Err(ServerFnError::new("invalid response header"))
    }
}

fn push_encoded(out: &mut String, b: u8, plain: bool) {
    if plain {
        out.push(b as char);
    } else {
        let _ = write!(out, "%{b:02X}");
    }
}

/// When the browser sends a cookie along with requests from other sites.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SameSite {
    /// Never.
    Strict,
    /// Only when the visitor follows a link.
    Lax,
    /// Always. Browsers require `Secure` for it.
    None,
}

/// A cookie for [`ServerContext::set_cookie`].
///
/// The defaults suit a session: the whole site (`Path=/`), hidden from
/// scripts (`HttpOnly`), only over HTTPS or on localhost (`Secure`) and not
/// sent by forms of other sites (`SameSite=Lax`). Without
/// [`max_age`](Self::max_age) it ends with the browser session. Characters
/// that a cookie cannot hold are percent-encoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cookie {
    name: String,
    value: String,
    path: Option<String>,
    domain: Option<String>,
    max_age: Option<Duration>,
    http_only: bool,
    secure: bool,
    same_site: SameSite,
}

impl Cookie {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            path: Some("/".into()),
            domain: None,
            max_age: None,
            http_only: true,
            secure: true,
            same_site: SameSite::Lax,
        }
    }

    /// A cookie that deletes `name`. Path and domain must match the original.
    pub fn removal(name: impl Into<String>) -> Self {
        Self::new(name, "").max_age(Duration::ZERO)
    }

    pub fn path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }

    pub fn domain(mut self, domain: impl Into<String>) -> Self {
        self.domain = Some(domain.into());
        self
    }

    /// Keep the cookie this long, in whole seconds.
    pub fn max_age(mut self, age: Duration) -> Self {
        self.max_age = Some(age);
        self
    }

    pub fn http_only(mut self, on: bool) -> Self {
        self.http_only = on;
        self
    }

    /// Safari ignores `Secure` cookies on `http://localhost`; turn it off
    /// there during development.
    pub fn secure(mut self, on: bool) -> Self {
        self.secure = on;
        self
    }

    pub fn same_site(mut self, same_site: SameSite) -> Self {
        self.same_site = same_site;
        self
    }
}

/// The value of the `Set-Cookie` header.
impl fmt::Display for Cookie {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut value = String::with_capacity(self.value.len());
        for b in self.value.bytes() {
            let plain = b.is_ascii_graphic() && !b"\",;\\%".contains(&b);
            push_encoded(&mut value, b, plain);
        }
        write!(f, "{}={value}", self.name)?;
        if let Some(path) = &self.path {
            write!(f, "; Path={path}")?;
        }
        if let Some(domain) = &self.domain {
            write!(f, "; Domain={domain}")?;
        }
        if let Some(age) = self.max_age {
            write!(f, "; Max-Age={}", age.as_secs())?;
        }
        if self.http_only {
            f.write_str("; HttpOnly")?;
        }
        if self.secure {
            f.write_str("; Secure")?;
        }
        write!(f, "; SameSite={:?}", self.same_site)
    }
}
