//! Async SSR streaming over a minimal [`AsyncWrite`] sink.
//!
//! Suspense boundaries created with [`suspense_future`] render their fallback in
//! the initial shell and stream their resolved content later as a
//! `<template data-lumivy-chunk="ID">...</template>` chunk.

use crate::ssr::render_streaming_shell;
use crate::view::View;
use lumivy_core::Transfer;
use std::cell::RefCell;
use std::fmt::Write as _;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

static NEXT_BOUNDARY_ID: AtomicUsize = AtomicUsize::new(1);

/// Builds the resolved view inside the scope that will own it.
pub type ViewThunk = Box<dyn FnOnce() -> View>;
type BoxedThunkFuture = Pin<Box<dyn Future<Output = ViewThunk>>>;
type Decoder = Rc<dyn Fn(&str) -> Option<ViewThunk>>;

/// One streaming suspense boundary.
pub struct AsyncSuspenseView {
    id: usize,
    key: Option<Rc<str>>,
    future: RefCell<Option<BoxedThunkFuture>>,
    fallback: Rc<dyn Fn() -> View>,
    encoded: Rc<RefCell<Option<String>>>,
    decode: Option<Decoder>,
}

impl AsyncSuspenseView {
    pub(crate) fn new<F>(future: F, fallback: Rc<dyn Fn() -> View>) -> Self
    where
        F: Future<Output = View> + 'static,
    {
        Self {
            id: NEXT_BOUNDARY_ID.fetch_add(1, Ordering::Relaxed),
            key: None,
            future: RefCell::new(Some(Box::pin(async move {
                let view = future.await;
                Box::new(move || view) as ViewThunk
            }))),
            fallback,
            encoded: Rc::new(RefCell::new(None)),
            decode: None,
        }
    }

    pub fn id(&self) -> usize {
        self.id
    }

    /// The stable key of a [`suspense_stream`] boundary.
    pub fn key(&self) -> Option<&str> {
        self.key.as_deref()
    }

    /// The marker label: the key of a keyed boundary, else the numeric id.
    pub fn label(&self) -> String {
        match &self.key {
            Some(k) => k.to_string(),
            None => self.id.to_string(),
        }
    }

    pub fn fallback(&self) -> View {
        (self.fallback)()
    }

    /// Build the resolved view from a transferred value (keyed boundaries).
    pub fn decode(&self, raw: &str) -> Option<ViewThunk> {
        self.decode.as_ref().and_then(|d| d(raw))
    }

    #[doc(hidden)]
    pub fn __decoder(&self) -> Option<Decoder> {
        self.decode.clone()
    }

    /// Take the future that resolves the boundary. Renderers call this once.
    #[doc(hidden)]
    pub fn __take_future(&self) -> Option<Pin<Box<dyn Future<Output = ViewThunk>>>> {
        self.future.borrow_mut().take()
    }

    pub(crate) fn take_pending(&self) -> Option<Pending> {
        self.__take_future().map(|future| Pending {
            label: self.label(),
            future,
            encoded: self.key.as_ref().map(|_| self.encoded.clone()),
        })
    }
}

pub(crate) struct Pending {
    label: String,
    future: BoxedThunkFuture,
    encoded: Option<Rc<RefCell<Option<String>>>>,
}

/// Create a streaming suspense boundary driven by any `Future<Output = View>`.
///
/// Synchronous rendering (`render_to_string`, `render_to_writer`) renders
/// `fallback`. [`render_to_async_writer`] writes the fallback in the initial
/// shell, then awaits the future and streams the resolved view as a template
/// chunk. In the browser the future runs on the client and replaces the
/// fallback when it resolves. Use [`suspense_stream`] when the browser should
/// hydrate the streamed content instead of loading it again.
pub fn suspense_future<F>(future: F, fallback: impl Fn() -> View + 'static) -> View
where
    F: Future<Output = View> + 'static,
{
    View::AsyncSuspense(AsyncSuspenseView::new(future, Rc::new(fallback)))
}

/// Render a future that becomes ready before it suspends, without a
/// suspense boundary or fallback cost. Used by lazy routes: loaded chunks
/// and non-split builds resolve on the first poll.
pub fn lazy_view<F>(future: F, fallback: impl Fn() -> View + 'static) -> View
where
    F: Future<Output = View> + 'static,
{
    fn raw() -> RawWaker {
        RawWaker::new(std::ptr::null(), &VTABLE)
    }
    static VTABLE: RawWakerVTable = RawWakerVTable::new(|_| raw(), |_| {}, |_| {}, |_| {});
    // SAFETY: the vtable functions do nothing and never read the data pointer.
    let waker = unsafe { Waker::from_raw(raw()) };
    let mut future = Box::pin(future);
    match future.as_mut().poll(&mut Context::from_waker(&waker)) {
        Poll::Ready(view) => view,
        Poll::Pending => suspense_future(future, fallback),
    }
}

/// Make a key safe for markers and selectors without letting two keys meet.
/// Plain keys stay as they are. All others start with `~`, and characters
/// outside `[A-Za-z0-9.:-]` become `_` + hex code + `_`.
fn clean_key(key: &str) -> Rc<str> {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':');
    // Numbers alone are the labels of boundaries without a key.
    if key.chars().any(|c| !c.is_ascii_digit()) && key.chars().all(|c| plain(c) || c == '_') {
        return Rc::from(key);
    }
    let mut out = String::with_capacity(key.len() + 8);
    out.push('~');
    for c in key.chars() {
        if plain(c) {
            out.push(c);
        } else {
            let _ = write!(out, "_{:x}_", c as u32);
        }
    }
    Rc::from(out)
}

/// A hydratable streaming boundary with a stable `key`.
///
/// The server awaits `load`, renders `view(value)` into the streamed chunk and
/// sends `value` along as [`Transfer`] JSON. The browser rebuilds the same
/// view from that value and hydrates the streamed DOM, so `load` does not run
/// twice. When no streamed value exists (client navigation, plain SSR) the
/// browser runs `load` itself and swaps out the fallback.
///
/// Keys must be unique on the page. Keys with characters outside
/// `[A-Za-z0-9_.:-]` get an encoded label.
///
/// ```rust
/// use lumivy_view::{render_to_string, suspense_stream, view};
///
/// let v = suspense_stream(
///     "greeting",
///     async { "Hallo".to_string() },
///     || view! { <p>"Laden..."</p> },
///     |text: String| view! { <p>{text}</p> },
/// );
/// assert_eq!(render_to_string(&v), "<p>Laden...</p>");
/// ```
pub fn suspense_stream<T, F>(
    key: impl AsRef<str>,
    load: F,
    fallback: impl Fn() -> View + 'static,
    view: impl Fn(T) -> View + 'static,
) -> View
where
    T: Transfer + 'static,
    F: Future<Output = T> + 'static,
{
    let view: Rc<dyn Fn(T) -> View> = Rc::new(view);
    let encoded: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let enc = encoded.clone();
    let render = view.clone();
    let future = async move {
        let value = load.await;
        *enc.borrow_mut() = Some(value.to_transfer());
        Box::new(move || render(value)) as ViewThunk
    };
    let decode: Decoder = Rc::new(move |raw: &str| {
        let value = T::from_transfer(raw)?;
        let view = view.clone();
        Some(Box::new(move || view(value)) as ViewThunk)
    });
    View::AsyncSuspense(AsyncSuspenseView {
        id: NEXT_BOUNDARY_ID.fetch_add(1, Ordering::Relaxed),
        key: Some(clean_key(key.as_ref())),
        future: RefCell::new(Some(Box::pin(future))),
        fallback: Rc::new(fallback),
        encoded,
        decode: Some(decode),
    })
}

/// Minimal async byte sink used by [`render_to_async_writer`].
///
/// The trait mirrors the essential part of `tokio::io::AsyncWrite` so Lumivy
/// stays dependency-free. `Vec<u8>` implements it for buffered output and tests.
pub trait AsyncWrite {
    type Error;

    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<Result<usize, Self::Error>>;

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for Vec<u8> {
    type Error = std::convert::Infallible;

    fn poll_write(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<Result<usize, Self::Error>> {
        self.get_mut().extend_from_slice(buf);
        Poll::Ready(Ok(buf.len()))
    }
}

impl<W: AsyncWrite + Unpin + ?Sized> AsyncWrite for &mut W {
    type Error = W::Error;

    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<Result<usize, Self::Error>> {
        Pin::new(&mut **self.get_mut()).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Pin::new(&mut **self.get_mut()).poll_flush(cx)
    }
}

async fn yield_now() {
    let mut yielded = false;
    std::future::poll_fn(|cx: &mut Context<'_>| {
        if yielded {
            Poll::Ready(())
        } else {
            yielded = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    })
    .await
}

async fn write_chunk<W: AsyncWrite + Unpin + ?Sized>(
    writer: &mut W,
    mut bytes: &[u8],
) -> Result<(), W::Error> {
    while !bytes.is_empty() {
        let n = std::future::poll_fn(|cx| Pin::new(&mut *writer).poll_write(cx, bytes)).await?;
        if n == 0 {
            yield_now().await;
            continue;
        }
        bytes = &bytes[n..];
    }
    std::future::poll_fn(|cx| Pin::new(&mut *writer).poll_flush(cx)).await
}

/// Inline client helper that moves a streamed chunk into its boundary.
///
/// Defines `$lumivySwap(id)`: it replaces the nodes between
/// `<!--lumivy:b:ID-->` and `<!--/lumivy:b:ID-->` with the content of
/// `<template data-lumivy-chunk="ID">` and removes the template. The markers
/// stay, so a hydrating client finds the region, and boundaries inside the
/// chunk wait for their own chunk. A transferred value is kept in
/// `window.$lumivyData[ID]`; `window.$lumivyOn(ID)` runs when set.
pub const STREAM_SWAP_JS: &str = "function $lumivySwap(i){\
var d=document,t=d.querySelector('template[data-lumivy-chunk=\"'+i+'\"]');if(!t)return;\
var v=t.getAttribute('data-lumivy-value');if(v!==null)(window.$lumivyData||(window.$lumivyData={}))[i]=v;\
var s='lumivy:b:'+i,e='/lumivy:b:'+i,w=d.createTreeWalker(d,128),a,n;\
while(n=w.nextNode())if(n.data===s){a=n;break}\
if(a){var p=a.parentNode,c=a.nextSibling;\
while(c&&!(c.nodeType===8&&c.data===e)){n=c.nextSibling;p.removeChild(c);c=n}\
p.insertBefore(t.content,c)}\
t.remove();if(window.$lumivyOn)$lumivyOn(i)}";

fn push_attr_escaped(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '"' => out.push_str("&quot;"),
            '&' => out.push_str("&amp;"),
            _ => out.push(c),
        }
    }
}

/// Options for [`render_to_async_writer_with`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct StreamOptions {
    /// Emit [`STREAM_SWAP_JS`] once before the first chunk and a
    /// `<script>$lumivySwap(ID)</script>` after each chunk, so the browser
    /// swaps resolved content in without any other client code.
    pub client_swap: bool,
    nonce: Nonce,
}

/// A CSP nonce stored inline, so [`StreamOptions`] stays `Copy`.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Nonce {
    bytes: [u8; Nonce::MAX],
    len: u8,
}

impl Nonce {
    const MAX: usize = 128;

    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or_default()
    }
}

impl Default for Nonce {
    fn default() -> Self {
        Self {
            bytes: [0; Self::MAX],
            len: 0,
        }
    }
}

impl std::fmt::Debug for Nonce {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.as_str(), f)
    }
}

impl StreamOptions {
    /// Options with the inline client swap enabled.
    pub fn with_client_swap() -> Self {
        Self {
            client_swap: true,
            nonce: Nonce::default(),
        }
    }

    /// Put `nonce` on every inline script, for a Content-Security-Policy with
    /// `script-src 'nonce-...'`. Use a fresh random value per response.
    ///
    /// # Panics
    ///
    /// If `nonce` is empty, longer than 128 bytes or not base64 / base64url.
    pub fn nonce(mut self, nonce: &str) -> Self {
        let valid = !nonce.is_empty()
            && nonce.len() <= Nonce::MAX
            && nonce.bytes().all(|b| {
                b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_' | b'=')
            });
        assert!(valid, "a CSP nonce must be 1 to 128 base64 characters");
        self.nonce.bytes[..nonce.len()].copy_from_slice(nonce.as_bytes());
        self.nonce.len = nonce.len() as u8;
        self
    }
}

/// Render a view to an async writer, streaming suspense fallbacks first and
/// resolved [`suspense_future`] chunks as their futures complete.
///
/// Same as [`render_to_async_writer_with`] with default [`StreamOptions`].
pub async fn render_to_async_writer<W: AsyncWrite + Unpin + ?Sized>(
    view: &View,
    writer: &mut W,
) -> Result<(), W::Error> {
    render_to_async_writer_with(view, writer, StreamOptions::default()).await
}

/// Render a view to an async writer with [`StreamOptions`].
///
/// The shell is written and flushed first. Each resolved boundary is rendered
/// again as a streaming shell, so `suspense_future` boundaries inside it get
/// their own chunks instead of rendering their fallback for good.
pub async fn render_to_async_writer_with<W: AsyncWrite + Unpin + ?Sized>(
    view: &View,
    writer: &mut W,
    options: StreamOptions,
) -> Result<(), W::Error> {
    let (shell, pending) = render_streaming_shell(view);
    write_chunk(writer, shell.as_bytes()).await?;
    stream_pending(pending, writer, options).await
}

/// Stream a whole page: like [`render_to_async_writer_with`], but `open`
/// first receives the [`head`](crate::head) tags the shell set and returns
/// everything in front of the shell, from the doctype to the app container.
/// Write what follows the app container yourself afterwards.
///
/// Boundaries that resolve later cannot change the head that was already
/// sent. Their tags apply when the browser builds or hydrates them.
///
/// ```rust
/// use lumivy_core::{task::block_on, with_ssr_scope};
/// use lumivy_view::{head, render_page_to_async_writer, view, StreamOptions};
///
/// let mut out = Vec::new();
/// with_ssr_scope(|| {
///     head::title("Shop");
///     let page = view! { <h1>"Shop"</h1> };
///     let open = |head: &str| format!("<!DOCTYPE html><html><head>{head}</head><body>");
///     let options = StreamOptions::with_client_swap();
///     block_on(render_page_to_async_writer(&page, &mut out, options, open)).unwrap();
/// });
/// out.extend_from_slice(b"</body></html>");
/// assert!(String::from_utf8(out).unwrap().contains(">Shop</title></head><body><h1>"));
/// ```
pub async fn render_page_to_async_writer<W: AsyncWrite + Unpin + ?Sized>(
    view: &View,
    writer: &mut W,
    options: StreamOptions,
    open: impl FnOnce(&str) -> String,
) -> Result<(), W::Error> {
    // Branches set their tags while they render, so the shell comes first.
    let (shell, pending) = render_streaming_shell(view);
    let mut page = open(&crate::head::to_html());
    page.push_str(&shell);
    write_chunk(writer, page.as_bytes()).await?;
    stream_pending(pending, writer, options).await
}

/// Write each boundary as a chunk when its future is ready.
async fn stream_pending<W: AsyncWrite + Unpin + ?Sized>(
    mut pending: Vec<Pending>,
    writer: &mut W,
    options: StreamOptions,
) -> Result<(), W::Error> {
    let mut swap_written = false;
    let script = match options.nonce.as_str() {
        "" => "<script>".to_string(),
        nonce => format!("<script nonce=\"{nonce}\">"),
    };

    while !pending.is_empty() {
        let ready = std::future::poll_fn(|cx: &mut Context<'_>| {
            for (index, p) in pending.iter_mut().enumerate() {
                if let Poll::Ready(thunk) = p.future.as_mut().poll(cx) {
                    return Poll::Ready(Some((index, thunk)));
                }
            }
            Poll::Pending
        })
        .await;
        // The future list is non-empty, so a ready result is always produced
        // once a waker wakes this task.
        if let Some((index, thunk)) = ready {
            let done = pending.remove(index);
            let resolved = thunk();
            let (html, nested) = render_streaming_shell(&resolved);
            pending.extend(nested);
            let value = done.encoded.and_then(|e| e.borrow_mut().take());
            let extra = value.as_ref().map_or(0, String::len);
            let mut chunk = String::with_capacity(html.len() + extra + 128);
            if options.client_swap && !swap_written {
                swap_written = true;
                chunk.push_str(&script);
                chunk.push_str(STREAM_SWAP_JS);
                chunk.push_str("</script>");
            }
            chunk.push_str("<template data-lumivy-chunk=\"");
            chunk.push_str(&done.label);
            chunk.push('"');
            if let Some(v) = &value {
                chunk.push_str(" data-lumivy-value=\"");
                push_attr_escaped(&mut chunk, v);
                chunk.push('"');
            }
            chunk.push('>');
            chunk.push_str(&html);
            chunk.push_str("</template>");
            if options.client_swap {
                chunk.push_str(&script);
                chunk.push_str("$lumivySwap(\"");
                chunk.push_str(&done.label);
                chunk.push_str("\")</script>");
            }
            write_chunk(writer, chunk.as_bytes()).await?;
        }
    }
    Ok(())
}
