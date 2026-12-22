use super::buf::HtmlSink;
use super::escape::find_html_special;
use super::render_into_sink;
use crate::text::DynamicText;
use crate::view::View;
use std::fmt;
use std::io;
use std::mem::MaybeUninit;

const WRITER_BUF_CAP: usize = 4096;

struct WriterSink<'a, W: io::Write> {
    w: &'a mut W,
    buf: *mut u8,
    len: usize,
    err: Option<io::Error>,
}

impl<'a, W: io::Write> WriterSink<'a, W> {
    #[inline(always)]
    fn new(w: &'a mut W, buf: *mut u8) -> Self {
        Self {
            w,
            buf,
            len: 0,
            err: None,
        }
    }

    #[cold]
    fn flush_buf(&mut self) {
        if self.err.is_some() || self.len == 0 {
            return;
        }
        // SAFETY: `buf` holds `WRITER_BUF_CAP` bytes and the first `len` are written.
        let slice = unsafe { std::slice::from_raw_parts(self.buf, self.len) };
        self.len = 0;
        if let Err(e) = self.w.write_all(slice) {
            self.err = Some(e);
        }
    }

    #[inline(always)]
    fn push_bytes(&mut self, bytes: &[u8]) {
        if self.err.is_some() {
            return;
        }
        let n = bytes.len();
        if WRITER_BUF_CAP - self.len >= n {
            // SAFETY: `n` more bytes fit into the buffer.
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.buf.add(self.len), n);
            }
            self.len += n;
            return;
        }
        self.flush_buf();
        if self.err.is_some() {
            return;
        }
        if n <= WRITER_BUF_CAP {
            // SAFETY: `n` is at most the capacity.
            unsafe {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.buf, n);
            }
            self.len = n;
        } else if let Err(e) = self.w.write_all(bytes) {
            self.err = Some(e);
        }
    }

    fn finish(mut self) -> io::Result<()> {
        self.flush_buf();
        if let Some(e) = self.err {
            return Err(e);
        }
        self.w.flush()
    }
}

impl<W: io::Write> fmt::Write for WriterSink<'_, W> {
    #[inline]
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if self.err.is_some() {
            return Err(fmt::Error);
        }
        self.escape_str(s);
        if self.err.is_some() {
            Err(fmt::Error)
        } else {
            Ok(())
        }
    }
}

impl<W: io::Write> HtmlSink for WriterSink<'_, W> {
    #[inline(always)]
    fn push_str(&mut self, s: &str) {
        self.push_bytes(s.as_bytes());
    }

    #[inline(always)]
    fn push_byte(&mut self, b: u8) {
        if self.err.is_some() {
            return;
        }
        if self.len == WRITER_BUF_CAP {
            self.flush_buf();
            if self.err.is_some() {
                return;
            }
        }
        // SAFETY: `len` is below the capacity here.
        unsafe {
            *self.buf.add(self.len) = b;
        }
        self.len += 1;
    }

    #[inline]
    fn escape_str(&mut self, s: &str) {
        if self.err.is_some() {
            return;
        }
        let bytes = s.as_bytes();
        let Some(first) = find_html_special(bytes) else {
            self.push_bytes(bytes);
            return;
        };
        if first > 0 {
            self.push_bytes(&bytes[..first]);
        }
        let mut start = first;
        while let Some(rel) = find_html_special(&bytes[start..]) {
            let i = start + rel;
            if start < i {
                self.push_bytes(&bytes[start..i]);
            }
            let entity: &[u8] = match bytes[i] {
                b'&' => b"&amp;",
                b'<' => b"&lt;",
                b'>' => b"&gt;",
                b'"' => b"&quot;",
                _ => b"&#39;",
            };
            self.push_bytes(entity);
            if self.err.is_some() {
                return;
            }
            start = i + 1;
        }
        if start < bytes.len() {
            self.push_bytes(&bytes[start..]);
        }
    }

    #[inline]
    fn write_dt(&mut self, dt: &DynamicText) {
        if self.err.is_none() {
            let _ = dt.fmt_untracked(self);
        }
    }

    #[inline(always)]
    fn has_error(&self) -> bool {
        self.err.is_some()
    }
}

/// Streaming SSR: walk once, writing buffered chunks straight to `w`
/// in document order with the same escaping and current-value reads as
/// [`render_to_string`](super::render_to_string) — concatenated output is byte-identical.
pub fn render_to_writer<W: io::Write>(view: &View, w: &mut W) -> io::Result<()> {
    let mut stack: [MaybeUninit<u8>; WRITER_BUF_CAP] =
        [const { MaybeUninit::uninit() }; WRITER_BUF_CAP];
    let mut sink = WriterSink::new(w, stack.as_mut_ptr() as *mut u8);
    render_into_sink(view, &mut sink);
    sink.finish()
}
