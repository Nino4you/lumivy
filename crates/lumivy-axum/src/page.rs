//! Rendering one page on a blocking thread and streaming it to axum.
//!
//! Views and signals belong to one thread, so a page cannot move between the
//! runtime's workers. The blocking pool gives it a thread of its own.

use crate::template::Template;
use crate::App;
use axum::body::{Body, Bytes};
use axum::http::{header, HeaderName, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use http_body::Frame;
use lumivy::server::{ResponseHead, ServerContext};
use lumivy::{
    provide_ssr_data, render_to_async_writer_with, task, with_ssr_scope, AsyncWrite, SsrData,
    StreamOptions,
};
use std::future::Future;
use std::pin::{pin, Pin};
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::sync::{mpsc, oneshot};

enum Part {
    Html(Bytes),
    /// The page is complete. Without it the body ends with an error, so a
    /// client does not take a cut-off page for a full one.
    End,
}

/// Nothing more to write: a redirect, a `HEAD` request or a closed connection.
struct Stopped;

struct PageWriter {
    ctx: ServerContext,
    app: Arc<App>,
    /// Taken when the shell is complete.
    head: Option<oneshot::Sender<ResponseHead>>,
    /// Unbounded, so a slow client does not hold the thread. A page is
    /// rendered in memory anyway.
    body: mpsc::UnboundedSender<Part>,
    buf: Vec<u8>,
}

impl PageWriter {
    fn template(&self) -> &Template {
        &self.app.template
    }

    fn send(&mut self) -> Result<(), Stopped> {
        let html = Bytes::from(std::mem::take(&mut self.buf));
        self.body.send(Part::Html(html)).map_err(|_| Stopped)
    }

    fn start(&mut self, head: oneshot::Sender<ResponseHead>) -> Result<(), Stopped> {
        let response = self.ctx.take_response();
        let status = response.status.unwrap_or(200);
        let bodyless = (300..400).contains(&status)
            || matches!(status, 204 | 205)
            || self.ctx.method() == Method::HEAD.as_str();
        head.send(response).map_err(|_| Stopped)?;
        if bodyless {
            let _ = self.body.send(Part::End);
            return Err(Stopped);
        }
        let (tags, template) = (lumivy::head::to_html(), &self.app.template);
        let around = template.before.len() + tags.len() + template.close.len();
        let mut html = Vec::with_capacity(around + self.buf.len());
        template.open(&tags, &mut html);
        html.append(&mut self.buf);
        html.extend_from_slice(template.close.as_bytes());
        self.buf = html;
        self.send()
    }
}

impl AsyncWrite for PageWriter {
    type Error = Stopped;

    fn poll_write(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<Result<usize, Stopped>> {
        self.get_mut().buf.extend_from_slice(buf);
        Poll::Ready(Ok(buf.len()))
    }

    /// The renderer flushes after the shell and after every chunk.
    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Result<(), Stopped>> {
        let this = self.get_mut();
        Poll::Ready(match this.head.take() {
            Some(head) => this.start(head),
            None => this.send(),
        })
    }
}

/// Drops tasks the page left behind, or the next page on this thread would
/// run them.
struct AbortTasks;

impl Drop for AbortTasks {
    fn drop(&mut self) {
        task::__abort_all();
    }
}

async fn write_page(ctx: &ServerContext, writer: &mut PageWriter) -> Result<(), Stopped> {
    let data = SsrData::new();
    provide_ssr_data(data.clone());
    let view = (writer.app.view)(ctx);
    render_to_async_writer_with(&view, writer, StreamOptions::with_client_swap()).await?;
    let mut end = String::new();
    if !data.is_empty() {
        end.push_str(&data.to_script_tag());
    }
    end.push_str(&writer.template().after);
    writer.buf = end.into_bytes();
    writer.send()?;
    writer.body.send(Part::End).map_err(|_| Stopped)
}

fn render(mut writer: PageWriter) {
    let ctx = writer.ctx.clone();
    let body = writer.body.clone();
    with_ssr_scope(|| {
        let _tasks = AbortTasks;
        let mut page = pin!(ctx.scope(write_page(&ctx, &mut writer)));
        let mut gone = pin!(body.closed());
        task::block_on(std::future::poll_fn(|cx| {
            if gone.as_mut().poll(cx).is_ready() {
                return Poll::Ready(());
            }
            page.as_mut().poll(cx).map(drop)
        }));
    });
}

pub(crate) async fn respond(app: Arc<App>, ctx: ServerContext) -> Response {
    let (head_tx, head_rx) = oneshot::channel();
    let (body_tx, body_rx) = mpsc::unbounded_channel();
    let writer = PageWriter {
        ctx,
        app,
        head: Some(head_tx),
        body: body_tx,
        buf: Vec::new(),
    };
    tokio::task::spawn_blocking(move || render(writer));
    match head_rx.await {
        Ok(head) => {
            let body = Body::new(PageBody(Some(body_rx)));
            with_head(head.status, head.headers, "text/html; charset=utf-8", body)
        }
        // The view panicked. The panic hook has reported it.
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal server error").into_response(),
    }
}

pub(crate) fn with_head(
    status: Option<u16>,
    headers: Vec<(String, String)>,
    mime: &'static str,
    body: Body,
) -> Response {
    let mut res = Response::new(body);
    if let Some(status) = status.and_then(|s| StatusCode::from_u16(s).ok()) {
        *res.status_mut() = status;
    }
    for (name, value) in headers {
        if let (Ok(name), Ok(value)) = (
            HeaderName::try_from(name),
            HeaderValue::from_maybe_shared(Bytes::from(value)),
        ) {
            res.headers_mut().append(name, value);
        }
    }
    res.headers_mut()
        .entry(header::CONTENT_TYPE)
        .or_insert(HeaderValue::from_static(mime));
    res
}

struct PageBody(Option<mpsc::UnboundedReceiver<Part>>);

impl http_body::Body for PageBody {
    type Data = Bytes;
    type Error = &'static str;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let Some(parts) = &mut self.0 else {
            return Poll::Ready(None);
        };
        let Poll::Ready(part) = parts.poll_recv(cx) else {
            return Poll::Pending;
        };
        if let Some(Part::Html(html)) = part {
            return Poll::Ready(Some(Ok(Frame::data(html))));
        }
        self.0 = None;
        Poll::Ready(match part {
            Some(_) => None,
            None => Some(Err("the page stopped while it was rendered")),
        })
    }

    fn is_end_stream(&self) -> bool {
        self.0.is_none()
    }
}
