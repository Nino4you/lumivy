use lumivy_view::{
    render_to_async_writer, render_to_string, suspense_future, view, AsyncWrite, View,
};
use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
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
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return value,
            Poll::Pending => {}
        }
    }
}

#[derive(Clone)]
struct ProbeState {
    polls: usize,
    content: &'static str,
    check_shell_before_poll: Option<Rc<RefCell<String>>>,
}

struct ProbeFuture {
    state: Rc<RefCell<ProbeState>>,
}

impl Future for ProbeFuture {
    type Output = View;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<View> {
        let mut state = self.state.borrow_mut();
        if state.polls == 0 {
            if let Some(log) = &state.check_shell_before_poll {
                let out = log.borrow();
                assert!(
                    out.contains("Loading"),
                    "shell must be flushed before futures are polled: {out}"
                );
                assert!(
                    !out.contains("Loaded"),
                    "chunk must not be emitted yet: {out}"
                );
            }
        }
        state.polls += 1;
        if state.polls < 2 {
            cx.waker().wake_by_ref();
            Poll::Pending
        } else {
            let text = state.content;
            Poll::Ready(view! { <span class="ready">{text}</span> })
        }
    }
}

struct ChunkedWriter {
    out: String,
    log: Rc<RefCell<String>>,
    limit: usize,
    writes: usize,
    flushes: usize,
}

impl AsyncWrite for ChunkedWriter {
    type Error = ();

    fn poll_write(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<Result<usize, Self::Error>> {
        let n = buf.len().min(self.limit);
        let chunk = std::str::from_utf8(&buf[..n]).unwrap();
        self.out.push_str(chunk);
        self.log.borrow_mut().push_str(chunk);
        self.writes += 1;
        Poll::Ready(Ok(n))
    }

    fn poll_flush(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
    ) -> Poll<Result<(), Self::Error>> {
        self.flushes += 1;
        Poll::Ready(Ok(()))
    }
}

#[test]
fn suspense_future_streams_shell_then_chunk_over_partial_writes() {
    let log = Rc::new(RefCell::new(String::new()));
    let mut writer = ChunkedWriter {
        out: String::new(),
        log: Rc::clone(&log),
        limit: 5,
        writes: 0,
        flushes: 0,
    };
    let state = Rc::new(RefCell::new(ProbeState {
        polls: 0,
        content: "Loaded",
        check_shell_before_poll: Some(log),
    }));
    let future = ProbeFuture {
        state: Rc::clone(&state),
    };
    let page = view! {
        <main>
            <h1>"Dashboard"</h1>
            <p>{suspense_future(future, || view! { <span class="loading">"Loading"</span> })}</p>
            <footer>"End"</footer>
        </main>
    };

    // Sync rendering keeps the fallback and no streaming markers.
    assert_eq!(
        render_to_string(&page),
        r#"<main><h1>Dashboard</h1><p><span class="loading">Loading</span></p><footer>End</footer></main>"#
    );

    block_on(render_to_async_writer(&page, &mut writer)).unwrap();
    let out = &writer.out;
    let shell_end = out.find("End").expect("shell footer");
    let chunk_start = out.find("<template data-lumivy-chunk=\"").expect("chunk");
    assert!(shell_end < chunk_start, "shell must precede chunk: {out}");
    assert!(
        out.contains("<!--lumivy:b:"),
        "boundary marker missing: {out}"
    );
    assert!(
        out.contains("<!--/lumivy:b:"),
        "boundary close missing: {out}"
    );
    assert!(out.contains(r#"<span class="ready">Loaded</span>"#));
    let id_start = out.find("data-lumivy-chunk=\"").unwrap() + "data-lumivy-chunk=\"".len();
    let id_end = out[id_start..].find('"').unwrap() + id_start;
    let id = &out[id_start..id_end];
    assert!(out.contains(&format!("<!--lumivy:b:{id}-->")));
    assert!(out.contains(&format!("<!--/lumivy:b:{id}-->")));
    assert!(writer.writes > 10, "partial write path should be exercised");
    assert!(
        writer.flushes >= 2,
        "shell and chunk are flushed separately"
    );
    assert!(state.borrow().polls >= 2);
}

#[test]
fn vec_writer_and_out_of_order_chunks() {
    let first = Rc::new(RefCell::new(ProbeState {
        polls: 0,
        content: "First",
        check_shell_before_poll: None,
    }));
    let second = Rc::new(RefCell::new(ProbeState {
        polls: 0,
        content: "Second",
        check_shell_before_poll: None,
    }));
    // Make the first future take two extra polls so the second resolves first.
    struct Slow {
        state: Rc<RefCell<ProbeState>>,
        extra: usize,
    }
    impl Future for Slow {
        type Output = View;
        fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<View> {
            let this = self.get_mut();
            if this.extra > 0 {
                this.extra -= 1;
                cx.waker().wake_by_ref();
                return Poll::Pending;
            }
            let mut inner = ProbeFuture {
                state: Rc::clone(&this.state),
            };
            Pin::new(&mut inner).poll(cx)
        }
    }
    let page = view! {
        <div>
            {suspense_future(Slow { state: first, extra: 3 }, || view! { <em>"wait-a"</em> })}
            {suspense_future(Slow { state: second, extra: 0 }, || view! { <em>"wait-b"</em> })}
        </div>
    };
    let mut out = Vec::new();
    block_on(render_to_async_writer(&page, &mut out)).unwrap();
    let text = String::from_utf8(out).unwrap();
    let first_at = text.find(">First<").expect("first chunk");
    let second_at = text.find(">Second<").expect("second chunk");
    assert!(second_at < first_at, "ready chunk streams first: {text}");
    assert!(text.contains(r#"<template data-lumivy-chunk=""#));
    assert!(text.ends_with("</template>"));
}
