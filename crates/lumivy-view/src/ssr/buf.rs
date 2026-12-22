use super::escape::{escape_html_str, escaped_len, find_html_special, is_void_tag};
use crate::attr::{is_aria_bool_attr, AttrValue};
use crate::text::DynamicText;
use crate::view::View;
use std::fmt;

#[cfg(not(target_arch = "wasm32"))]
pub(super) const SSR_STACK_CAP: usize = 8192;
#[cfg(target_arch = "wasm32")]
pub(super) const SSR_STACK_CAP: usize = 4096;

/// Cheap capacity estimate for [`render_into_buf`](super::render_into_buf).
pub(super) fn estimate_capacity(view: &View) -> usize {
    match view {
        View::Empty => 0,
        View::Text(s) => escaped_len(s),
        View::StaticText(s) => escaped_len(s),
        View::Dynamic(sig) => sig.with_untracked(|s| escaped_len(s)),
        View::DynamicText(dt) => dt.est_len(),
        View::DynamicView(_) | View::Show(_) => 64,
        View::KeyedList(kl) => kl.len_untracked().saturating_mul(48),
        View::Portal { .. } => 0,
        View::Fragment(children) => children
            .iter()
            .fold(0usize, |n, c| n.saturating_add(estimate_capacity(c))),
        View::Template(t) => t.html.len(),
        View::AsyncSuspense(_) => 64,
        View::Element(e) => {
            let mut n = e.tag.len().saturating_add(2);
            for (name, value) in &e.attrs {
                n = n.saturating_add(match value {
                    AttrValue::Static(s) => 1usize
                        .saturating_add(name.len())
                        .saturating_add(3)
                        .saturating_add(escaped_len(s)),
                    AttrValue::StaticStr(s) => 1usize
                        .saturating_add(name.len())
                        .saturating_add(3)
                        .saturating_add(escaped_len(s)),
                    AttrValue::Bound(sig) => 1usize
                        .saturating_add(name.len())
                        .saturating_add(3)
                        .saturating_add(sig.with_untracked(|s| escaped_len(s))),
                    AttrValue::BoundBool(sig) => {
                        if is_aria_bool_attr(name) {
                            1usize.saturating_add(name.len()).saturating_add(8)
                        } else if sig.get_untracked() {
                            1usize.saturating_add(name.len())
                        } else {
                            0
                        }
                    }
                    AttrValue::Dynamic(dt) => 1usize
                        .saturating_add(name.len())
                        .saturating_add(3)
                        .saturating_add(dt.est_len()),
                    AttrValue::DynamicBool(_) => {
                        let extra = if is_aria_bool_attr(name) { 8 } else { 0 };
                        1usize.saturating_add(name.len()).saturating_add(extra)
                    }
                    AttrValue::StaticBool(on) => {
                        if is_aria_bool_attr(name) {
                            1usize.saturating_add(name.len()).saturating_add(8)
                        } else if *on {
                            1usize.saturating_add(name.len())
                        } else {
                            0
                        }
                    }
                    AttrValue::Omitted => 0,
                    AttrValue::DynamicOption(_) => {
                        1usize.saturating_add(name.len()).saturating_add(16)
                    }
                });
            }
            if !e.dyn_classes.is_empty() {
                n = n.saturating_add(e.dyn_classes.len().saturating_mul(12));
            }
            if !e.dyn_styles.is_empty() {
                n = n.saturating_add(e.dyn_styles.len().saturating_mul(20));
            }
            if !is_void_tag(&e.tag) {
                for c in &e.children {
                    n = n.saturating_add(estimate_capacity(c));
                }
                n = n.saturating_add(e.tag.len()).saturating_add(3);
            }
            n
        }
    }
}

/// Unified stack-or-heap byte buffer: single `(ptr, len, cap)` check on every push,
/// zero `Option<String>` branch on the hot path.
pub(super) struct SsrBuf {
    ptr: *mut u8,
    len: usize,
    cap: usize,
    on_heap: bool,
}

impl Drop for SsrBuf {
    #[inline]
    fn drop(&mut self) {
        if self.on_heap {
            // SAFETY: on the heap, `ptr`, `len` and `cap` are the parts of a leaked `Vec<u8>`.
            unsafe {
                drop(Vec::from_raw_parts(self.ptr, self.len, self.cap));
            }
        }
    }
}

impl SsrBuf {
    #[inline(always)]
    pub(super) fn new(stack_ptr: *mut u8) -> Self {
        Self {
            ptr: stack_ptr,
            len: 0,
            cap: SSR_STACK_CAP,
            on_heap: false,
        }
    }

    #[cold]
    #[inline(never)]
    fn grow(&mut self, add: usize) {
        let need = self.len.checked_add(add).expect("SSR output size overflow");
        let new_cap = need
            .checked_next_power_of_two()
            .unwrap_or(need)
            .max(SSR_STACK_CAP * 2);
        if self.on_heap {
            // SAFETY: on the heap, the fields are the parts of a leaked `Vec<u8>`,
            // which `self` gets back below.
            let mut vec = unsafe { Vec::from_raw_parts(self.ptr, self.len, self.cap) };
            vec.reserve(new_cap - self.len);
            let mut vec = std::mem::ManuallyDrop::new(vec);
            self.ptr = vec.as_mut_ptr();
            self.cap = vec.capacity();
        } else {
            let mut vec = Vec::<u8>::with_capacity(new_cap);
            // SAFETY: `new_cap` is above `len`, and the new buffer is a separate one.
            unsafe {
                std::ptr::copy_nonoverlapping(self.ptr, vec.as_mut_ptr(), self.len);
                vec.set_len(self.len);
            }
            let mut vec = std::mem::ManuallyDrop::new(vec);
            self.ptr = vec.as_mut_ptr();
            self.cap = vec.capacity();
            self.on_heap = true;
        }
    }

    #[inline(always)]
    fn push_str_fast(&mut self, s: &str) {
        let add = s.len();
        if self.cap - self.len < add {
            self.grow(add);
        }
        // SAFETY: the buffer has room for the bytes, `grow` made sure of it.
        unsafe {
            std::ptr::copy_nonoverlapping(s.as_ptr(), self.ptr.add(self.len), add);
        }
        self.len += add;
    }

    #[inline(always)]
    fn push_byte_fast(&mut self, b: u8) {
        if self.len == self.cap {
            self.grow(1);
        }
        // SAFETY: the buffer has room for the bytes, `grow` made sure of it.
        unsafe {
            *self.ptr.add(self.len) = b;
        }
        self.len += 1;
    }

    #[inline(always)]
    fn push_open_tag_simple_fast(&mut self, tag: &str) {
        let n = tag.len();
        let total = n + 2;
        if self.cap - self.len < total {
            self.grow(total);
        }
        // SAFETY: the buffer has room for the bytes, `grow` made sure of it.
        unsafe {
            let dst = self.ptr.add(self.len);
            *dst = b'<';
            std::ptr::copy_nonoverlapping(tag.as_ptr(), dst.add(1), n);
            *dst.add(1 + n) = b'>';
        }
        self.len += total;
    }

    #[inline(always)]
    fn push_open_tag_start_fast(&mut self, tag: &str) {
        let n = tag.len();
        let total = n + 1;
        if self.cap - self.len < total {
            self.grow(total);
        }
        // SAFETY: the buffer has room for the bytes, `grow` made sure of it.
        unsafe {
            let dst = self.ptr.add(self.len);
            *dst = b'<';
            std::ptr::copy_nonoverlapping(tag.as_ptr(), dst.add(1), n);
        }
        self.len += total;
    }

    #[inline(always)]
    fn push_close_tag_fast(&mut self, tag: &str) {
        let n = tag.len();
        let total = n + 3;
        if self.cap - self.len < total {
            self.grow(total);
        }
        // SAFETY: the buffer has room for the bytes, `grow` made sure of it.
        unsafe {
            let dst = self.ptr.add(self.len);
            *dst = b'<';
            *dst.add(1) = b'/';
            std::ptr::copy_nonoverlapping(tag.as_ptr(), dst.add(2), n);
            *dst.add(2 + n) = b'>';
        }
        self.len += total;
    }

    #[inline]
    fn escape_str_fast(&mut self, s: &str) {
        let bytes = s.as_bytes();
        let Some(first) = find_html_special(bytes) else {
            self.push_str_fast(s);
            return;
        };
        if first > 0 {
            self.push_str_fast(&s[..first]);
        }
        let mut start = first;
        while let Some(rel) = find_html_special(&bytes[start..]) {
            let i = start + rel;
            if start < i {
                self.push_str_fast(&s[start..i]);
            }
            let entity = match bytes[i] {
                b'&' => "&amp;",
                b'<' => "&lt;",
                b'>' => "&gt;",
                b'"' => "&quot;",
                _ => "&#39;",
            };
            self.push_str_fast(entity);
            start = i + 1;
        }
        if start < s.len() {
            self.push_str_fast(&s[start..]);
        }
    }

    #[inline]
    pub(super) fn into_string(self) -> String {
        if self.on_heap {
            let me = std::mem::ManuallyDrop::new(self);
            // SAFETY: the parts of a leaked `Vec<u8>`; `me` is not dropped. Only whole
            // `str`s and ASCII bytes are pushed.
            return unsafe {
                let vec = Vec::from_raw_parts(me.ptr, me.len, me.cap);
                String::from_utf8_unchecked(vec)
            };
        }
        if self.len == 0 {
            return String::new();
        }
        let mut vec = Vec::with_capacity(self.len);
        // SAFETY: the capacity is `len`. Only whole `str`s and ASCII bytes are pushed.
        unsafe {
            std::ptr::copy_nonoverlapping(self.ptr, vec.as_mut_ptr(), self.len);
            vec.set_len(self.len);
            String::from_utf8_unchecked(vec)
        }
    }
}

impl fmt::Write for SsrBuf {
    #[inline]
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.escape_str_fast(s);
        Ok(())
    }
}

pub(super) trait HtmlSink {
    fn push_str(&mut self, s: &str);
    fn push_byte(&mut self, b: u8);
    fn escape_str(&mut self, s: &str);
    fn write_dt(&mut self, dt: &DynamicText);

    #[inline(always)]
    fn push_open_tag_simple(&mut self, tag: &str) {
        self.push_byte(b'<');
        self.push_str(tag);
        self.push_byte(b'>');
    }

    #[inline(always)]
    fn push_open_tag_start(&mut self, tag: &str) {
        self.push_byte(b'<');
        self.push_str(tag);
    }

    #[inline(always)]
    fn push_close_tag(&mut self, tag: &str) {
        self.push_str("</");
        self.push_str(tag);
        self.push_byte(b'>');
    }

    #[inline(always)]
    fn has_error(&self) -> bool {
        false
    }
}

impl HtmlSink for String {
    #[inline(always)]
    fn push_str(&mut self, s: &str) {
        String::push_str(self, s);
    }

    #[inline(always)]
    fn push_byte(&mut self, b: u8) {
        String::push(self, b as char);
    }

    #[inline]
    fn escape_str(&mut self, s: &str) {
        escape_html_str(s, self);
    }

    #[inline]
    fn write_dt(&mut self, dt: &DynamicText) {
        let _ = dt.fmt_untracked(&mut EscapingStrWriter(self));
    }
}

impl HtmlSink for SsrBuf {
    #[inline(always)]
    fn push_str(&mut self, s: &str) {
        self.push_str_fast(s);
    }

    #[inline(always)]
    fn push_byte(&mut self, b: u8) {
        self.push_byte_fast(b);
    }

    #[inline(always)]
    fn push_open_tag_simple(&mut self, tag: &str) {
        self.push_open_tag_simple_fast(tag);
    }

    #[inline(always)]
    fn push_open_tag_start(&mut self, tag: &str) {
        self.push_open_tag_start_fast(tag);
    }

    #[inline(always)]
    fn push_close_tag(&mut self, tag: &str) {
        self.push_close_tag_fast(tag);
    }

    #[inline]
    fn escape_str(&mut self, s: &str) {
        self.escape_str_fast(s);
    }

    #[inline]
    fn write_dt(&mut self, dt: &DynamicText) {
        let _ = dt.fmt_untracked(self);
    }
}

struct EscapingStrWriter<'a>(&'a mut String);

impl fmt::Write for EscapingStrWriter<'_> {
    #[inline]
    fn write_str(&mut self, s: &str) -> fmt::Result {
        escape_html_str(s, self.0);
        Ok(())
    }
}
