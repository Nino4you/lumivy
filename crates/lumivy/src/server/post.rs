//! Plain HTML forms that call a server function without WASM.
//!
//! The browser posts the form to the page it is on. A hidden input names the
//! function. After a success the page is loaded again with `GET`, after an
//! error it is rendered again with the error in its context.

#[cfg(not(target_arch = "wasm32"))]
use super::{ServerContext, ServerFnResponse, ServerFns};
#[cfg(not(target_arch = "wasm32"))]
use crate::router::query_all;
use crate::{use_ssr_data, SsrData, Transfer};
#[cfg(not(target_arch = "wasm32"))]
use lumivy_core::transfer::{write_json_str, JsonReader};
#[cfg(not(target_arch = "wasm32"))]
use std::future::Future;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;

/// Name of the hidden input with the path of the function.
#[doc(hidden)]
pub const __FN_FIELD: &str = "_lumivy_fn";

/// Marks a form body for the generated handler. JSON never starts like this.
#[cfg(not(target_arch = "wasm32"))]
const FORM: &str = "form:";

/// A form post that a server function refused, for rendering the page again.
#[cfg(not(target_arch = "wasm32"))]
struct Post {
    path: &'static str,
    /// The form body with [`FORM`] in front.
    body: String,
    /// `{"err":..}`
    reply: String,
}

/// The error of a plain HTML form and what the visitor had entered. Get it
/// with `my_fn::rejected()`, once per page.
///
/// It is `None` when the page was opened normally. During hydration the
/// browser sees the same value as the server.
///
/// ```rust
/// use lumivy::server::{ServerContext, ServerFnError, ServerFns};
/// use lumivy::{render_app, server_fn, view, View};
///
/// server_fn! {
///     pub async fn subscribe(email: String) -> Result<(), ServerFnError> {
///         if email.contains('@') { Ok(()) } else { Err("Not an e-mail".into()) }
///     }
/// }
///
/// fn page() -> View {
///     let rejected = subscribe::rejected();
///     let email = rejected.as_ref().map(|r| r.value("email")).unwrap_or_default();
///     view! {
///         <form method="post">
///             {subscribe::form_input()}
///             <input name="email" value={email} />
///             {rejected.map(|r| view! { <p role="alert">{r.error.message}</p> })}
///         </form>
///     }
/// }
///
/// fn main() {
///     let fns = ServerFns::new().with(subscribe::route());
///     let ctx = ServerContext::new(
///         "POST",
///         "/news",
///         [
///             ("content-type", "application/x-www-form-urlencoded"),
///             ("sec-fetch-site", "same-origin"),
///         ],
///     );
///     let body = format!("_lumivy_fn={}&email=ada", subscribe::PATH);
///     // `None`: the function returned an error, so render the page again.
///     assert!(lumivy::task::block_on(fns.respond_form(&ctx, body)).is_none());
///     let html = ctx.run(|| render_app(page));
///     assert!(html.contains("Not an e-mail") && html.contains(r#"value="ada""#));
/// }
/// ```
#[non_exhaustive]
pub struct Rejected<E> {
    pub error: E,
    key: String,
    #[cfg(not(target_arch = "wasm32"))]
    post: Option<Arc<Post>>,
    ssr: Option<SsrData>,
}

impl<E> Rejected<E> {
    /// What the visitor had entered in the input with this name, or an empty
    /// string. A checked checkbox without a `value` gives `on`.
    ///
    /// The text is sent with the page. Do not ask for passwords.
    pub fn value(&self, name: &str) -> String {
        let key = format!("{}#{name}", self.key);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(post) = &self.post {
            let value = query_all(fields(&post.body), name).pop();
            let value = value.unwrap_or_default();
            if let Some(ssr) = &self.ssr {
                ssr.insert(key, value.as_str());
            }
            return value;
        }
        let ssr = self.ssr.as_ref();
        ssr.and_then(|ssr| ssr.get(&key)).unwrap_or_default()
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn fields(body: &str) -> &str {
    body.strip_prefix(FORM).unwrap_or_default()
}

#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub fn __is_form(body: &str) -> bool {
    body.starts_with(FORM)
}

/// Read a function argument from a form. Inputs only send text, so try the
/// ways `T` could be written: as text, as a list, as a number or `true`.
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub fn __form_arg<T: Transfer>(body: &str, name: &str) -> Option<T> {
    let values = query_all(fields(body), name);
    let quoted = |value: &str| {
        let mut json = String::new();
        write_json_str(&mut json, value);
        json
    };
    let list = |write: &dyn Fn(&str) -> String| {
        let items: Vec<String> = values.iter().map(|v| write(v)).collect();
        T::from_transfer(&format!("[{}]", items.join(",")))
    };
    let Some(last) = values.last() else {
        // Browsers leave out unchecked boxes and empty selections.
        return T::missing()
            .or_else(|| T::from_transfer("false"))
            .or_else(|| T::from_transfer("[]"));
    };
    T::from_transfer(&quoted(last))
        .or_else(|| list(&quoted))
        .or_else(|| list(&|v| v.to_string()))
        .or_else(|| T::from_transfer(last))
        .or_else(|| (last == "on").then(|| T::from_transfer("true")).flatten())
        .or_else(|| last.is_empty().then(T::missing).flatten())
}

#[doc(hidden)]
pub fn __rejected<E: Transfer>(path: &str) -> Option<Rejected<E>> {
    let key = format!("form:{path}");
    let ssr = use_ssr_data();
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(ctx) = ServerContext::current() {
        let post = ctx.get::<Arc<Post>>().filter(|p| p.path == path)?;
        let mut error = None;
        JsonReader::new(&post.reply).object(|_, r| {
            error = Some(E::read_json(r)?);
            Some(())
        })?;
        let error = error?;
        if let Some(ssr) = &ssr {
            ssr.insert_value(&key, &error);
        }
        return Some(Rejected {
            error,
            key,
            post: Some(post),
            ssr,
        });
    }
    Some(Rejected {
        error: ssr.as_ref()?.take_value(&key)?,
        key,
        #[cfg(not(target_arch = "wasm32"))]
        post: None,
        ssr,
    })
}

/// Forms of other sites would act with the visitor's cookies. Browsers say
/// where a request comes from in headers that pages cannot change.
#[cfg(not(target_arch = "wasm32"))]
fn same_origin(ctx: &ServerContext) -> bool {
    if let Some(site) = ctx.header("sec-fetch-site") {
        return site == "same-origin" || site == "none";
    }
    // Browsers send the header above only over HTTPS and on localhost.
    match (ctx.header("origin"), ctx.header("host")) {
        (Some(origin), Some(host)) => origin
            .split_once("://")
            .is_some_and(|(_, origin)| origin.eq_ignore_ascii_case(host)),
        _ => false,
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl ServerFns {
    /// Answer the `POST` of a plain HTML form to a page. The form names its
    /// function with the hidden input of `my_fn::form_input()`.
    ///
    /// `Some` is the complete response: a redirect to the same page after a
    /// success, or a refusal. `None` means that the function returned an
    /// error. Then render the page inside `ctx`, where `my_fn::rejected()`
    /// has the error. Its status is 422 unless the function set another one.
    ///
    /// Only forms of the same origin are accepted, see `Sec-Fetch-Site` and
    /// `Origin`. File uploads (`multipart/form-data`) are not supported.
    pub fn respond_form(
        &self,
        ctx: &ServerContext,
        body: String,
    ) -> impl Future<Output = Option<ServerFnResponse>> + Send + 'static {
        let form = ctx.header("content-type").is_some_and(|v| {
            let mime = v.split(';').next().unwrap_or_default();
            mime.trim()
                .eq_ignore_ascii_case("application/x-www-form-urlencoded")
        });
        let name = query_all(&body, __FN_FIELD).pop();
        let route = name.and_then(|name| self.routes.iter().find(|r| r.path == name));
        let body = format!("{FORM}{body}");
        let work = match route {
            _ if !form => Err((415, "forms need application/x-www-form-urlencoded")),
            _ if !same_origin(ctx) => Err((403, "this form belongs to another site")),
            None => Err((404, "unknown server function")),
            Some(route) => Ok((route.path, ctx.scope((route.handler)(body.clone())))),
        };
        let ctx = ctx.clone();
        async move {
            let (path, call) = match work {
                Ok(work) => work,
                Err((status, text)) => {
                    return Some(ServerFnResponse {
                        status,
                        headers: vec![("content-type".into(), "text/plain; charset=utf-8".into())],
                        body: text.into(),
                    })
                }
            };
            let reply = call.await;
            if reply.starts_with("{\"err\"") {
                if ctx.status().is_none() {
                    let _ = ctx.set_status(422);
                }
                ctx.insert(Arc::new(Post { path, body, reply }));
                return None;
            }
            // Load the page again, so a reload does not send the form twice.
            if !ctx.status().is_some_and(|s| (300..400).contains(&s)) {
                // `//host/` would leave the site.
                let page = ctx.uri().trim_start_matches(['/', '\\']);
                let _ = ctx.redirect(&format!("/{page}"));
            }
            let head = ctx.take_response();
            Some(ServerFnResponse {
                status: head.status.unwrap_or(303),
                headers: head.headers,
                body: String::new(),
            })
        }
    }
}
