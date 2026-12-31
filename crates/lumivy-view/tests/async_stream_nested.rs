use lumivy_view::{
    render_to_async_writer, render_to_async_writer_with, render_to_string, suspense_future, view,
    StreamOptions, View, STREAM_SWAP_JS,
};
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, Wake, Waker};

struct NoopWake;
impl Wake for NoopWake {
    fn wake(self: std::sync::Arc<Self>) {}
}

fn block_on<F: Future>(future: F) -> F::Output {
    let waker = Waker::from(std::sync::Arc::new(NoopWake));
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
            return value;
        }
    }
}

/// Resolves after `delay` extra polls.
struct After<F> {
    delay: usize,
    make: Option<F>,
}

impl<F: FnOnce() -> View + Unpin> Future for After<F> {
    type Output = View;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<View> {
        let this = self.get_mut();
        if this.delay > 0 {
            this.delay -= 1;
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        Poll::Ready((this.make.take().expect("polled after ready"))())
    }
}

fn after<F: FnOnce() -> View + Unpin>(delay: usize, make: F) -> After<F> {
    After {
        delay,
        make: Some(make),
    }
}

fn chunk_id(text: &str, content: &str) -> String {
    let at = text.find(content).expect("content streamed");
    let open = text[..at]
        .rfind("<template data-lumivy-chunk=\"")
        .expect("chunk wraps content");
    let rest = &text[open + "<template data-lumivy-chunk=\"".len()..];
    rest[..rest.find('"').unwrap()].to_string()
}

fn nested_page() -> View {
    view! {
        <main>
            {suspense_future(
                after(1, || view! {
                    <section>
                        <h2>"Outer"</h2>
                        {suspense_future(
                            after(2, || view! { <p>"Inner"</p> }),
                            || view! { <p>"inner-wait"</p> },
                        )}
                    </section>
                }),
                || view! { <p>"outer-wait"</p> },
            )}
        </main>
    }
}

#[test]
fn nested_boundary_streams_its_own_chunk_after_the_parent() {
    let mut out = Vec::new();
    block_on(render_to_async_writer(&nested_page(), &mut out)).unwrap();
    let text = String::from_utf8(out).unwrap();

    let outer = chunk_id(&text, "<h2>Outer</h2>");
    let inner = chunk_id(&text, "<p>Inner</p>");
    assert_ne!(outer, inner);
    let outer_at = text.find("<h2>Outer</h2>").unwrap();
    let inner_at = text.find("<p>Inner</p>").unwrap();
    assert!(outer_at < inner_at, "parent chunk first: {text}");

    // The parent chunk carries the inner fallback inside its markers.
    let marker = format!("<!--lumivy:b:{inner}--><p>inner-wait</p><!--/lumivy:b:{inner}-->");
    let marker_at = text.find(&marker).expect("inner fallback in parent chunk");
    assert!(outer_at < marker_at && marker_at < inner_at, "{text}");
    assert!(text.starts_with(&format!(
        "<main><!--lumivy:b:{outer}--><p>outer-wait</p><!--/lumivy:b:{outer}--></main>"
    )));
    assert!(!text.contains("$lumivySwap"), "no client script by default");
}

#[test]
fn client_swap_adds_script_once_and_a_call_per_chunk() {
    let mut out = Vec::new();
    block_on(render_to_async_writer_with(
        &nested_page(),
        &mut out,
        StreamOptions::with_client_swap(),
    ))
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    let outer = chunk_id(&text, "<h2>Outer</h2>");
    let inner = chunk_id(&text, "<p>Inner</p>");

    assert_eq!(text.matches("function $lumivySwap").count(), 1);
    let script = text.find(STREAM_SWAP_JS).expect("swap helper");
    let first_chunk = text.find("<template data-lumivy-chunk=").unwrap();
    assert!(script < first_chunk, "helper precedes the first chunk");
    for id in [&outer, &inner] {
        let call = format!("</template><script>$lumivySwap(\"{id}\")</script>");
        assert_eq!(text.matches(&call).count(), 1, "{text}");
    }
}

#[test]
fn a_nonce_goes_on_every_inline_script() {
    let mut out = Vec::new();
    let options = StreamOptions::with_client_swap().nonce("r4nd0m+/_-==");
    block_on(render_to_async_writer_with(
        &nested_page(),
        &mut out,
        options,
    ))
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    let scripts = text.matches("<script").count();
    assert_eq!(scripts, 3, "helper and two chunks");
    assert_eq!(
        text.matches("<script nonce=\"r4nd0m+/_-==\">").count(),
        scripts
    );
}

#[test]
#[should_panic(expected = "CSP nonce")]
fn a_nonce_cannot_break_out_of_its_attribute() {
    let _ = StreamOptions::with_client_swap().nonce("a\" onload=\"x");
}

#[test]
fn shell_without_pending_boundaries_has_no_script() {
    let page = view! { <p>"static"</p> };
    let mut out = Vec::new();
    block_on(render_to_async_writer_with(
        &page,
        &mut out,
        StreamOptions::with_client_swap(),
    ))
    .unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "<p>static</p>");
}

#[test]
fn sync_rendering_still_shows_the_outer_fallback() {
    assert_eq!(
        render_to_string(&nested_page()),
        "<main><p>outer-wait</p></main>"
    );
}
