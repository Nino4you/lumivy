//! Zero-dependency SSR data transfer store (`SsrData`).
//!
//! Server renders populate [`SsrData`] via [`provide_ssr_data`], embed
//! [`SsrData::to_script_tag`] into the HTML document, and browser hydration
//! reads it back via `lumivy_web::read_ssr_data` so hydrated resources skip
//! duplicate initial fetches.
//!
//! Every entry holds one JSON value in the [`Transfer`] encoding, so SSR data,
//! streamed suspense and server functions share one codec. Plain strings from
//! [`SsrData::insert`] are stored as JSON strings, which keeps the payload
//! format of earlier versions.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use crate::transfer::{JsonReader, Transfer};

/// DOM `id` used by [`SsrData::to_script_tag`] and client-side hydration lookup.
pub const SSR_DATA_SCRIPT_ID: &str = "__lumivy_ssr_data__";

const FX_K: u64 = 0x517c_c1b7_2722_0a95;
const SLOT_EMPTY: u32 = u32::MAX;
const SLOT_TOMBSTONE: u32 = u32::MAX - 1;
const ENTRY_DEAD: u32 = u32::MAX;

#[inline(always)]
fn fx_hash_bytes(mut bytes: &[u8]) -> u64 {
    let mut hash: u64 = bytes.len() as u64;
    while bytes.len() >= 8 {
        let word = u64::from_ne_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]);
        hash = (hash.rotate_left(5) ^ word).wrapping_mul(FX_K);
        bytes = &bytes[8..];
    }
    if bytes.len() >= 4 {
        let word = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as u64;
        hash = (hash.rotate_left(5) ^ word).wrapping_mul(FX_K);
        bytes = &bytes[4..];
    }
    if bytes.len() >= 2 {
        let word = u16::from_ne_bytes([bytes[0], bytes[1]]) as u64;
        hash = (hash.rotate_left(5) ^ word).wrapping_mul(FX_K);
        bytes = &bytes[2..];
    }
    if let Some(&b) = bytes.first() {
        hash = (hash.rotate_left(5) ^ (b as u64)).wrapping_mul(FX_K);
    }
    hash
}

#[derive(Clone, Copy)]
struct Entry {
    hash: u64,
    k_start: u32,
    k_len: u32,
    v_start: u32,
    v_len: u32,
}

/// Flat single-buffer slab + open-addressing hash index.
/// Avoids per-entry `String` heap allocations during `from_json` and keeps
/// `to_json` / `to_script_tag` sequential in cache.
///
/// Keys are stored decoded. Values are stored as raw JSON text that contains
/// no `<`, `>` or `&`, so serializing copies them verbatim.
struct SsrStore {
    buf: String,
    entries: Vec<Entry>,
    table: Vec<u32>,
    mask: usize,
    used: usize,
    live: usize,
}

impl SsrStore {
    fn new() -> Self {
        Self {
            buf: String::new(),
            entries: Vec::new(),
            table: Vec::new(),
            mask: 0,
            used: 0,
            live: 0,
        }
    }

    fn with_capacity(est_entries: usize, buf_bytes: usize) -> Self {
        let cap = (est_entries.saturating_mul(2)).max(8).next_power_of_two();
        Self {
            buf: String::with_capacity(buf_bytes),
            entries: Vec::with_capacity(est_entries),
            table: vec![SLOT_EMPTY; cap],
            mask: cap - 1,
            used: 0,
            live: 0,
        }
    }

    #[inline(always)]
    fn key_str(&self, e: &Entry) -> &str {
        let s = e.k_start as usize;
        &self.buf[s..s + e.k_len as usize]
    }

    #[inline(always)]
    fn val_raw(&self, e: &Entry) -> &str {
        let s = e.v_start as usize;
        &self.buf[s..s + e.v_len as usize]
    }

    fn grow_table(&mut self, min_cap: usize) {
        let cap = min_cap.max(8).next_power_of_two();
        let mask = cap - 1;
        let mut table = vec![SLOT_EMPTY; cap];
        let mut used = 0usize;
        for (idx, e) in self.entries.iter().enumerate() {
            if e.v_len == ENTRY_DEAD {
                continue;
            }
            let mut slot = (e.hash as usize) & mask;
            while table[slot] != SLOT_EMPTY {
                slot = (slot + 1) & mask;
            }
            table[slot] = idx as u32;
            used += 1;
        }
        self.table = table;
        self.mask = mask;
        self.used = used;
    }

    #[inline]
    fn ensure_capacity(&mut self) {
        if self.table.is_empty() {
            self.grow_table(8);
        } else if (self.used + 1) * 4 > self.table.len() * 3 {
            let next_cap = if self.live * 2 < self.table.len() {
                self.table.len()
            } else {
                self.table.len() * 2
            };
            self.grow_table(next_cap);
        }
    }

    #[inline]
    fn insert_spans(&mut self, k_start: u32, k_len: u32, v_start: u32, v_len: u32) {
        self.ensure_capacity();
        let key_bytes = &self.buf.as_bytes()[k_start as usize..(k_start + k_len) as usize];
        let hash = fx_hash_bytes(key_bytes);
        let mask = self.mask;
        let mut slot = (hash as usize) & mask;
        let mut first_tomb: Option<usize> = None;
        loop {
            let idx = self.table[slot];
            if idx == SLOT_EMPTY {
                let target = first_tomb.unwrap_or(slot);
                let new_idx = self.entries.len() as u32;
                self.entries.push(Entry {
                    hash,
                    k_start,
                    k_len,
                    v_start,
                    v_len,
                });
                self.table[target] = new_idx;
                if first_tomb.is_none() {
                    self.used += 1;
                }
                self.live += 1;
                return;
            }
            if idx == SLOT_TOMBSTONE {
                if first_tomb.is_none() {
                    first_tomb = Some(slot);
                }
            } else {
                let e = &mut self.entries[idx as usize];
                if e.hash == hash
                    && e.k_len == k_len
                    && &self.buf.as_bytes()[e.k_start as usize..(e.k_start + e.k_len) as usize]
                        == key_bytes
                {
                    e.v_start = v_start;
                    e.v_len = v_len;
                    return;
                }
            }
            slot = (slot + 1) & mask;
        }
    }

    /// Append `key`, let `write` append the raw JSON value, then index both.
    fn insert_with(&mut self, key: &str, write: impl FnOnce(&mut String)) {
        let k_start = self.buf.len() as u32;
        self.buf.push_str(key);
        let v_start = self.buf.len();
        write(&mut self.buf);
        let v_len = (self.buf.len() - v_start) as u32;
        self.insert_spans(k_start, key.len() as u32, v_start as u32, v_len);
    }

    #[inline]
    fn get_ref(&self, key: &str) -> Option<&str> {
        if self.live == 0 {
            return None;
        }
        let hash = fx_hash_bytes(key.as_bytes());
        let mask = self.mask;
        let mut slot = (hash as usize) & mask;
        loop {
            let idx = self.table[slot];
            if idx == SLOT_EMPTY {
                return None;
            }
            if idx != SLOT_TOMBSTONE {
                let e = &self.entries[idx as usize];
                if e.hash == hash && self.key_str(e) == key {
                    return Some(self.val_raw(e));
                }
            }
            slot = (slot + 1) & mask;
        }
    }

    fn take_with<R>(&mut self, key: &str, f: impl FnOnce(&str) -> R) -> Option<R> {
        if self.live == 0 {
            return None;
        }
        let hash = fx_hash_bytes(key.as_bytes());
        let mask = self.mask;
        let mut slot = (hash as usize) & mask;
        loop {
            let idx = self.table[slot];
            if idx == SLOT_EMPTY {
                return None;
            }
            if idx != SLOT_TOMBSTONE {
                let e = &self.entries[idx as usize];
                if e.hash == hash && self.key_str(e) == key {
                    let val = f(self.val_raw(e));
                    self.entries[idx as usize].v_len = ENTRY_DEAD;
                    self.table[slot] = SLOT_TOMBSTONE;
                    self.live -= 1;
                    return Some(val);
                }
            }
            slot = (slot + 1) & mask;
        }
    }
}

impl PartialEq for SsrStore {
    fn eq(&self, other: &Self) -> bool {
        if self.live != other.live {
            return false;
        }
        for e in &self.entries {
            if e.v_len == ENTRY_DEAD {
                continue;
            }
            if other.get_ref(self.key_str(e)) != Some(self.val_raw(e)) {
                return false;
            }
        }
        true
    }
}

impl fmt::Debug for SsrStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut m = f.debug_map();
        for e in &self.entries {
            if e.v_len != ENTRY_DEAD {
                m.entry(&self.key_str(e), &self.val_raw(e));
            }
        }
        m.finish()
    }
}

/// Key-value payload transferred from SSR to client hydration as JSON.
#[derive(Clone, Debug)]
pub struct SsrData {
    inner: Rc<RefCell<SsrStore>>,
    consume_on_read: bool,
}

impl Default for SsrData {
    fn default() -> Self {
        Self::new()
    }
}

impl PartialEq for SsrData {
    fn eq(&self, other: &Self) -> bool {
        *self.inner.borrow() == *other.inner.borrow()
    }
}

impl Eq for SsrData {}

impl SsrData {
    /// Create an empty server-side store (`consume_on_read = false`) so entries
    /// remain intact for [`SsrData::to_script_tag`] after rendering.
    pub fn new() -> Self {
        Self {
            inner: Rc::new(RefCell::new(SsrStore::new())),
            consume_on_read: false,
        }
    }

    /// Insert or overwrite a string entry. It is stored as a JSON string,
    /// the same as `insert_value(key, &value)` with a `String`.
    pub fn insert(&self, key: impl Into<String>, value: impl Into<String>) {
        let k = key.into();
        let v = value.into();
        self.inner.borrow_mut().insert_with(&k, |buf| {
            // SAFETY: `push_json_str` appends valid UTF-8 (input slices and ASCII escapes).
            push_json_str(unsafe { buf.as_mut_vec() }, v.as_bytes());
        });
    }

    /// Insert or overwrite an entry with any [`Transfer`] value.
    ///
    /// ```rust
    /// use lumivy_core::SsrData;
    ///
    /// let data = SsrData::new();
    /// data.insert_value("ids", &vec![1u32, 2, 3]);
    /// assert_eq!(data.to_json(), r#"{"ids":[1,2,3]}"#);
    /// assert_eq!(data.get_value::<Vec<u32>>("ids"), Some(vec![1, 2, 3]));
    /// ```
    pub fn insert_value<T: Transfer>(&self, key: impl AsRef<str>, value: &T) {
        self.inner.borrow_mut().insert_with(key.as_ref(), |buf| {
            let start = buf.len();
            value.write_json(buf);
            escape_html_tail(buf, start);
        });
    }

    /// Non-destructive lookup. Returns the decoded text of a string entry,
    /// or the raw JSON text of any other entry.
    pub fn get(&self, key: &str) -> Option<String> {
        self.inner.borrow().get_ref(key).map(decode_str_entry)
    }

    /// Read and remove an entry. Decodes like [`SsrData::get`].
    pub fn take(&self, key: &str) -> Option<String> {
        self.inner.borrow_mut().take_with(key, decode_str_entry)
    }

    /// Non-destructive typed lookup. `None` when the key is missing or the
    /// entry does not decode as `T`.
    pub fn get_value<T: Transfer>(&self, key: &str) -> Option<T> {
        self.inner.borrow().get_ref(key).and_then(T::from_transfer)
    }

    /// Typed read that removes the entry. The entry is removed even when it
    /// does not decode as `T`.
    pub fn take_value<T: Transfer>(&self, key: &str) -> Option<T> {
        self.inner
            .borrow_mut()
            .take_with(key, T::from_transfer)
            .flatten()
    }

    pub(crate) fn read_for_hydration(&self, key: &str) -> Option<String> {
        if self.consume_on_read {
            self.take(key)
        } else {
            self.get(key)
        }
    }

    pub(crate) fn read_value_for_hydration<T: Transfer>(&self, key: &str) -> Option<T> {
        if self.consume_on_read {
            self.take_value(key)
        } else {
            self.get_value(key)
        }
    }

    /// Number of stored entries.
    pub fn len(&self) -> usize {
        self.inner.borrow().live
    }

    /// Returns `true` when no entries are stored.
    pub fn is_empty(&self) -> bool {
        self.inner.borrow().live == 0
    }

    /// Serialize as an XSS-safe RFC 8259 JSON object (`<`, `>`, `&` escaped).
    pub fn to_json(&self) -> String {
        let store = self.inner.borrow();
        let est = store.buf.len() + store.live * 6 + 8;
        let mut out = Vec::with_capacity(est + est / 8);
        write_json_to(&store, &mut out);
        // SAFETY: `write_json_to` emits only valid UTF-8 slices and ASCII JSON syntax/escapes.
        unsafe { String::from_utf8_unchecked(out) }
    }

    /// Parse a JSON object (`{"key":<value>,...}`) into a client-side store
    /// (`consume_on_read = true`). Values may be any JSON value.
    pub fn from_json(input: &str) -> Result<Self, String> {
        let mut parser = JsonParser {
            input,
            bytes: input.as_bytes(),
            pos: 0,
        };
        let store = parser.parse_object()?;
        Ok(Self {
            inner: Rc::new(RefCell::new(store)),
            consume_on_read: true,
        })
    }

    /// Render an embeddable `<script id="__lumivy_ssr_data__" type="application/json">` tag,
    /// or an empty string if the store is empty.
    pub fn to_script_tag(&self) -> String {
        let store = self.inner.borrow();
        if store.live == 0 {
            return String::new();
        }
        let est = store.buf.len() + store.live * 6 + 64 + SSR_DATA_SCRIPT_ID.len();
        let mut out = Vec::with_capacity(est + est / 8);
        out.extend_from_slice(b"<script id=\"");
        out.extend_from_slice(SSR_DATA_SCRIPT_ID.as_bytes());
        out.extend_from_slice(b"\" type=\"application/json\">");
        write_json_to(&store, &mut out);
        out.extend_from_slice(b"</script>");
        // SAFETY: all written bytes are valid UTF-8.
        unsafe { String::from_utf8_unchecked(out) }
    }
}

/// Provide `data` via context in the active scope.
pub fn provide_ssr_data(data: SsrData) {
    crate::provide_context(data);
}

/// Read the active [`SsrData`] from context, if provided.
pub fn use_ssr_data() -> Option<SsrData> {
    crate::use_context::<SsrData>()
}

const HEX_LOWER: &[u8; 16] = b"0123456789abcdef";

/// 1 = needs JSON/HTML escape (`0x00..=0x1F`, `"`, `\`, `<`, `>`, `&`).
static JSON_ESC_LUT: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0usize;
    while i < 0x20 {
        t[i] = 1;
        i += 1;
    }
    t[b'"' as usize] = 1;
    t[b'\\' as usize] = 1;
    t[b'<' as usize] = 1;
    t[b'>' as usize] = 1;
    t[b'&' as usize] = 1;
    t
};

/// 1 = stops raw JSON string scan (`0x00..=0x1F`, `"`, `\`).
static JSON_STR_DELIM_LUT: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0usize;
    while i < 0x20 {
        t[i] = 1;
        i += 1;
    }
    t[b'"' as usize] = 1;
    t[b'\\' as usize] = 1;
    t
};

static HEX_DECODE_LUT: [u8; 256] = {
    let mut t = [0xFFu8; 256];
    let mut i = b'0';
    while i <= b'9' {
        t[i as usize] = i - b'0';
        i += 1;
    }
    let mut i = b'a';
    while i <= b'f' {
        t[i as usize] = i - b'a' + 10;
        i += 1;
    }
    let mut i = b'A';
    while i <= b'F' {
        t[i as usize] = i - b'A' + 10;
        i += 1;
    }
    t
};

#[inline(always)]
fn find_json_escape(bytes: &[u8]) -> usize {
    #[cfg(target_arch = "x86_64")]
    {
        if bytes.len() >= 16 {
            // SAFETY: x86_64 always has SSE2.
            return unsafe { find_json_escape_sse2(bytes) };
        }
    }
    let mut i = 0;
    let len = bytes.len();
    while i < len {
        // SAFETY: `i` is below the length.
        if JSON_ESC_LUT[unsafe { *bytes.get_unchecked(i) } as usize] != 0 {
            return i;
        }
        i += 1;
    }
    len
}

#[cfg(target_arch = "x86_64")]
#[inline]
unsafe fn find_json_escape_sse2(bytes: &[u8]) -> usize {
    use std::arch::x86_64::*;
    let ptr = bytes.as_ptr();
    let len = bytes.len();
    let v_ctrl = _mm_set1_epi8(0x1f);
    let v_zero = _mm_setzero_si128();
    let v_quot = _mm_set1_epi8(b'"' as i8);
    let v_bs = _mm_set1_epi8(b'\\' as i8);
    let v_lt = _mm_set1_epi8(b'<' as i8);
    let v_gt = _mm_set1_epi8(b'>' as i8);
    let v_amp = _mm_set1_epi8(b'&' as i8);

    let mut i = 0usize;
    while i + 16 <= len {
        let chunk = _mm_loadu_si128(ptr.add(i) as *const __m128i);
        let m_ctrl = _mm_cmpeq_epi8(_mm_subs_epu8(chunk, v_ctrl), v_zero);
        let m_qb = _mm_or_si128(_mm_cmpeq_epi8(chunk, v_quot), _mm_cmpeq_epi8(chunk, v_bs));
        let m_lg = _mm_or_si128(_mm_cmpeq_epi8(chunk, v_lt), _mm_cmpeq_epi8(chunk, v_gt));
        let m_all = _mm_or_si128(
            _mm_or_si128(m_ctrl, m_qb),
            _mm_or_si128(m_lg, _mm_cmpeq_epi8(chunk, v_amp)),
        );
        let mask = _mm_movemask_epi8(m_all) as u32;
        if mask != 0 {
            return i + mask.trailing_zeros() as usize;
        }
        i += 16;
    }
    if i < len {
        let tail = len - 16;
        let chunk = _mm_loadu_si128(ptr.add(tail) as *const __m128i);
        let m_ctrl = _mm_cmpeq_epi8(_mm_subs_epu8(chunk, v_ctrl), v_zero);
        let m_qb = _mm_or_si128(_mm_cmpeq_epi8(chunk, v_quot), _mm_cmpeq_epi8(chunk, v_bs));
        let m_lg = _mm_or_si128(_mm_cmpeq_epi8(chunk, v_lt), _mm_cmpeq_epi8(chunk, v_gt));
        let m_all = _mm_or_si128(
            _mm_or_si128(m_ctrl, m_qb),
            _mm_or_si128(m_lg, _mm_cmpeq_epi8(chunk, v_amp)),
        );
        let mask = (_mm_movemask_epi8(m_all) as u32) >> (i - tail);
        if mask != 0 {
            return i + mask.trailing_zeros() as usize;
        }
    }
    len
}

#[inline(always)]
fn find_json_str_delim(bytes: &[u8]) -> usize {
    #[cfg(target_arch = "x86_64")]
    {
        if bytes.len() >= 16 {
            // SAFETY: x86_64 always has SSE2.
            return unsafe { find_json_str_delim_sse2(bytes) };
        }
    }
    let mut i = 0;
    let len = bytes.len();
    while i < len {
        // SAFETY: `i` is below the length.
        if JSON_STR_DELIM_LUT[unsafe { *bytes.get_unchecked(i) } as usize] != 0 {
            return i;
        }
        i += 1;
    }
    len
}

#[cfg(target_arch = "x86_64")]
#[inline]
unsafe fn find_json_str_delim_sse2(bytes: &[u8]) -> usize {
    use std::arch::x86_64::*;
    let ptr = bytes.as_ptr();
    let len = bytes.len();
    let v_ctrl = _mm_set1_epi8(0x1f);
    let v_zero = _mm_setzero_si128();
    let v_quot = _mm_set1_epi8(b'"' as i8);
    let v_bs = _mm_set1_epi8(b'\\' as i8);

    let mut i = 0usize;
    while i + 16 <= len {
        let chunk = _mm_loadu_si128(ptr.add(i) as *const __m128i);
        let m_ctrl = _mm_cmpeq_epi8(_mm_subs_epu8(chunk, v_ctrl), v_zero);
        let m_qb = _mm_or_si128(_mm_cmpeq_epi8(chunk, v_quot), _mm_cmpeq_epi8(chunk, v_bs));
        let mask = _mm_movemask_epi8(_mm_or_si128(m_ctrl, m_qb)) as u32;
        if mask != 0 {
            return i + mask.trailing_zeros() as usize;
        }
        i += 16;
    }
    if i < len {
        let tail = len - 16;
        let chunk = _mm_loadu_si128(ptr.add(tail) as *const __m128i);
        let m_ctrl = _mm_cmpeq_epi8(_mm_subs_epu8(chunk, v_ctrl), v_zero);
        let m_qb = _mm_or_si128(_mm_cmpeq_epi8(chunk, v_quot), _mm_cmpeq_epi8(chunk, v_bs));
        let mask = (_mm_movemask_epi8(_mm_or_si128(m_ctrl, m_qb)) as u32) >> (i - tail);
        if mask != 0 {
            return i + mask.trailing_zeros() as usize;
        }
    }
    len
}

fn write_json_to(store: &SsrStore, out: &mut Vec<u8>) {
    out.push(b'{');
    let mut first = true;
    for e in &store.entries {
        if e.v_len == ENTRY_DEAD {
            continue;
        }
        if !first {
            out.push(b',');
        }
        first = false;
        push_json_str(out, store.key_str(e).as_bytes());
        out.push(b':');
        out.extend_from_slice(store.val_raw(e).as_bytes());
    }
    out.push(b'}');
}

#[inline]
fn push_json_str(out: &mut Vec<u8>, bytes: &[u8]) {
    out.push(b'"');
    let first = find_json_escape(bytes);
    if first == bytes.len() {
        out.extend_from_slice(bytes);
        out.push(b'"');
        return;
    }
    out.extend_from_slice(&bytes[..first]);
    let mut i = first;
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            0x08 => out.extend_from_slice(b"\\b"),
            0x0C => out.extend_from_slice(b"\\f"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            b'<' => out.extend_from_slice(b"\\u003c"),
            b'>' => out.extend_from_slice(b"\\u003e"),
            b'&' => out.extend_from_slice(b"\\u0026"),
            0x00..=0x1F => {
                let esc = [
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX_LOWER[(b >> 4) as usize],
                    HEX_LOWER[(b & 0x0f) as usize],
                ];
                out.extend_from_slice(&esc);
            }
            _ => unreachable!(),
        }
        i += 1;
        if i >= bytes.len() {
            break;
        }
        let next = find_json_escape(&bytes[i..]);
        if next > 0 {
            out.extend_from_slice(&bytes[i..i + next]);
            i += next;
        }
    }
    out.push(b'"');
}

/// Decode a stored entry for the string API: a JSON string yields its text,
/// anything else its raw JSON.
#[inline]
fn decode_str_entry(raw: &str) -> String {
    if raw.len() >= 2 && raw.as_bytes()[0] == b'"' {
        let inner = &raw[1..raw.len() - 1];
        if find_json_str_delim(inner.as_bytes()) == inner.len() {
            return inner.to_owned();
        }
        if let Some(s) = String::from_transfer(raw) {
            return s;
        }
    }
    raw.to_owned()
}

/// Escape `<`, `>` and `&` in `buf[start..]`. In valid JSON they occur only
/// inside strings, where `\u00XX` is equivalent.
fn escape_html_tail(buf: &mut String, start: usize) {
    let bytes = &buf.as_bytes()[start..];
    let mut i = 0;
    let first = loop {
        i += find_json_escape(&bytes[i..]);
        match bytes.get(i) {
            None => return,
            Some(b'<' | b'>' | b'&') => break i,
            Some(_) => i += 1,
        }
    };
    let tail = buf.split_off(start + first);
    for ch in tail.chars() {
        match ch {
            '<' => buf.push_str("\\u003c"),
            '>' => buf.push_str("\\u003e"),
            '&' => buf.push_str("\\u0026"),
            c => buf.push(c),
        }
    }
}

struct JsonParser<'a> {
    input: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    #[inline(always)]
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() {
            // SAFETY: `pos` is below the length.
            let b = unsafe { *self.bytes.get_unchecked(self.pos) };
            if b == b' ' || b == b'\t' || b == b'\r' || b == b'\n' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    #[inline(always)]
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    #[inline(always)]
    fn expect_byte(&mut self, expected: u8) -> Result<(), String> {
        // SAFETY: the index is checked first.
        if self.pos < self.bytes.len() && unsafe { *self.bytes.get_unchecked(self.pos) } == expected
        {
            self.pos += 1;
            return Ok(());
        }
        self.expect_byte_slow(expected)
    }

    #[cold]
    fn expect_byte_slow(&mut self, expected: u8) -> Result<(), String> {
        self.skip_ws();
        match self.peek() {
            Some(b) if b == expected => {
                self.pos += 1;
                Ok(())
            }
            Some(b) => Err(format!(
                "expected '{}' at byte {}, found '{}'",
                expected as char, self.pos, b as char
            )),
            None => Err(format!(
                "expected '{}' at byte {}, found EOF",
                expected as char, self.pos
            )),
        }
    }

    fn parse_object(&mut self) -> Result<SsrStore, String> {
        self.expect_byte(b'{')?;
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            self.skip_ws();
            if self.pos != self.bytes.len() {
                return Err(format!("trailing bytes after JSON object at {}", self.pos));
            }
            return Ok(SsrStore::new());
        }
        let est = (self.bytes.len() / 24).clamp(4, 1024);
        let mut store = SsrStore::with_capacity(est, self.bytes.len());
        loop {
            let (ks, kl) = self.parse_string_into(&mut store.buf)?;
            self.expect_byte(b':')?;
            let (vs, vl) = self.parse_raw_value_into(&mut store.buf)?;
            store.insert_spans(ks, kl, vs, vl);
            if self.pos < self.bytes.len() {
                // SAFETY: `pos` is below the length.
                let b = unsafe { *self.bytes.get_unchecked(self.pos) };
                if b == b',' {
                    self.pos += 1;
                    continue;
                }
                if b == b'}' {
                    self.pos += 1;
                    break;
                }
            }
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                Some(b) => {
                    return Err(format!(
                        "expected ',' or '}}' at byte {}, found '{}'",
                        self.pos, b as char
                    ));
                }
                None => return Err("unexpected EOF inside JSON object".to_string()),
            }
        }
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(format!("trailing bytes after JSON object at {}", self.pos));
        }
        Ok(store)
    }

    /// Copy one JSON value verbatim into `out` and return its span. String
    /// values are validated in one pass; other values go through [`JsonReader`].
    fn parse_raw_value_into(&mut self, out: &mut String) -> Result<(u32, u32), String> {
        self.skip_ws();
        let start = self.pos;
        let needs_escape = if self.peek() == Some(b'"') {
            self.scan_raw_string()?
        } else {
            let mut r = JsonReader::new(&self.input[start..]);
            if r.skip_value().is_none() {
                return Err(format!("invalid JSON value at byte {start}"));
            }
            self.pos = start + r.position();
            true
        };
        let out_start = out.len();
        out.push_str(&self.input[start..self.pos]);
        if needs_escape {
            escape_html_tail(out, out_start);
        }
        Ok((out_start as u32, (out.len() - out_start) as u32))
    }

    /// Skip a JSON string starting at `"`, validating escapes. Returns `true`
    /// when it contains a raw `<`, `>` or `&`.
    #[inline]
    fn scan_raw_string(&mut self) -> Result<bool, String> {
        self.pos += 1;
        let mut html = false;
        loop {
            self.pos += find_json_escape(&self.bytes[self.pos..]);
            let Some(&b) = self.bytes.get(self.pos) else {
                return Err("unterminated JSON string".to_string());
            };
            self.pos += 1;
            match b {
                b'"' => return Ok(html),
                b'<' | b'>' | b'&' => html = true,
                b'\\' => self.skip_escape()?,
                _ => return Err(format!("unescaped control byte 0x{b:02x} in JSON string")),
            }
        }
    }

    #[cold]
    fn skip_escape(&mut self) -> Result<(), String> {
        let Some(&esc) = self.bytes.get(self.pos) else {
            return Err("unterminated escape sequence".to_string());
        };
        self.pos += 1;
        match esc {
            b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => Ok(()),
            b'u' => {
                let code = self.parse_hex4()?;
                if (0xD800..=0xDBFF).contains(&code) {
                    if !self.bytes[self.pos..].starts_with(b"\\u") {
                        return Err("unpaired high surrogate".to_string());
                    }
                    self.pos += 2;
                    let low = self.parse_hex4()?;
                    if !(0xDC00..=0xDFFF).contains(&low) {
                        return Err("invalid low surrogate".to_string());
                    }
                } else if (0xDC00..=0xDFFF).contains(&code) {
                    return Err("unexpected low surrogate".to_string());
                }
                Ok(())
            }
            other => Err(format!("invalid JSON escape '\\{}'", other as char)),
        }
    }

    #[inline(always)]
    fn parse_hex4(&mut self) -> Result<u16, String> {
        if self.pos + 4 > self.bytes.len() {
            return Err("truncated \\uXXXX escape".to_string());
        }
        let b0 = HEX_DECODE_LUT[self.bytes[self.pos] as usize];
        let b1 = HEX_DECODE_LUT[self.bytes[self.pos + 1] as usize];
        let b2 = HEX_DECODE_LUT[self.bytes[self.pos + 2] as usize];
        let b3 = HEX_DECODE_LUT[self.bytes[self.pos + 3] as usize];
        if (b0 | b1 | b2 | b3) == 0xFF {
            let hex = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4]).unwrap_or("????");
            return Err(format!("invalid hex in \\uXXXX escape: {hex}"));
        }
        self.pos += 4;
        Ok(((b0 as u16) << 12) | ((b1 as u16) << 8) | ((b2 as u16) << 4) | (b3 as u16))
    }

    #[inline]
    fn parse_string_into(&mut self, out: &mut String) -> Result<(u32, u32), String> {
        self.expect_byte(b'"')?;
        let out_start = out.len();
        let start = self.pos;
        let run = find_json_str_delim(&self.bytes[start..]);
        let end = start + run;
        // SAFETY: the index is checked first.
        if end < self.bytes.len() && unsafe { *self.bytes.get_unchecked(end) } == b'"' {
            self.pos = end + 1;
            out.push_str(&self.input[start..end]);
            return Ok((out_start as u32, (end - start) as u32));
        }
        self.parse_string_escaped_into(out, out_start, start, end)
    }

    #[cold]
    fn parse_string_escaped_into(
        &mut self,
        out: &mut String,
        out_start: usize,
        start: usize,
        first_stop: usize,
    ) -> Result<(u32, u32), String> {
        if first_stop > start {
            out.push_str(&self.input[start..first_stop]);
        }
        self.pos = first_stop;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Ok((out_start as u32, (out.len() - out_start) as u32));
            }
            if b == b'\\' {
                self.pos += 1;
                if self.pos >= self.bytes.len() {
                    return Err("unterminated escape sequence".to_string());
                }
                let esc = self.bytes[self.pos];
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if self.pos + 2 > self.bytes.len()
                                || self.bytes[self.pos] != b'\\'
                                || self.bytes[self.pos + 1] != b'u'
                            {
                                return Err("unpaired high surrogate".to_string());
                            }
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err("invalid low surrogate".to_string());
                            }
                            let cp =
                                0x10000 + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                            let ch = char::from_u32(cp)
                                .ok_or_else(|| "invalid unicode scalar".to_string())?;
                            out.push(ch);
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            return Err("unexpected low surrogate".to_string());
                        } else {
                            let ch = char::from_u32(code as u32)
                                .ok_or_else(|| "invalid unicode scalar".to_string())?;
                            out.push(ch);
                        }
                    }
                    other => {
                        return Err(format!("invalid JSON escape '\\{}'", other as char));
                    }
                }
                let next_start = self.pos;
                let run = find_json_str_delim(&self.bytes[next_start..]);
                if run > 0 {
                    out.push_str(&self.input[next_start..next_start + run]);
                    self.pos = next_start + run;
                }
                continue;
            }
            return Err(format!("unescaped control byte 0x{b:02x} in JSON string"));
        }
        Err("unterminated JSON string".to_string())
    }
}
