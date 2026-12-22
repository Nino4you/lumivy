//! Zero-dependency value transfer between server and browser.
//!
//! [`Transfer`] encodes values as compact JSON. Streamed suspense boundaries
//! and server functions use it to move data across the wire. Strings are
//! escaped so the output is safe inside `<script>` tags and HTML attributes.
//!
//! ```rust
//! use lumivy_core::{transfer, Transfer};
//!
//! #[derive(Debug, PartialEq)]
//! struct Post { id: u32, title: String, tags: Vec<String>, draft: Option<bool> }
//! transfer!(Post { id, title, tags, draft });
//!
//! let post = Post { id: 7, title: "Hi <b>".into(), tags: vec!["rust".into()], draft: None };
//! let json = post.to_transfer();
//! assert!(json.contains(r#""title":"Hi \u003cb\u003e""#));
//! assert!(json.ends_with(r#""tags":["rust"],"draft":null}"#));
//! assert_eq!(Post::from_transfer(&json), Some(post));
//! ```

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::hash::BuildHasher;
use std::rc::Rc;

/// A value that can be sent between server and browser as JSON.
///
/// Implement it with the [`transfer!`](crate::transfer!) macro for structs
/// with named fields and enums, or by hand with
/// [`write_json_str`] and [`JsonReader`].
pub trait Transfer: Sized {
    /// Append the JSON form of `self` to `out`.
    fn write_json(&self, out: &mut String);

    /// Read one JSON value. Returns `None` on a type mismatch.
    fn read_json(r: &mut JsonReader<'_>) -> Option<Self>;

    /// Value used for a missing object field. `Option<T>` returns `Some(None)`.
    fn missing() -> Option<Self> {
        None
    }

    /// Encode as a JSON string.
    fn to_transfer(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }

    /// Decode a complete JSON document. Trailing data is an error.
    fn from_transfer(input: &str) -> Option<Self> {
        let mut r = JsonReader::new(input);
        let v = Self::read_json(&mut r)?;
        r.finish()?;
        Some(v)
    }
}

/// Append `s` as a JSON string literal. `<`, `>`, `&`, U+2028 and U+2029 are
/// escaped as well, so the result can be embedded in HTML.
pub fn write_json_str(out: &mut String, s: &str) {
    out.reserve(s.len() + 2);
    out.push('"');
    let bytes = s.as_bytes();
    let mut start = 0;
    for (i, ch) in s.char_indices() {
        let esc: Option<&str> = match ch {
            '"' => Some("\\\""),
            '\\' => Some("\\\\"),
            '\n' => Some("\\n"),
            '\r' => Some("\\r"),
            '\t' => Some("\\t"),
            '<' => Some("\\u003c"),
            '>' => Some("\\u003e"),
            '&' => Some("\\u0026"),
            '\u{2028}' => Some("\\u2028"),
            '\u{2029}' => Some("\\u2029"),
            c if (c as u32) < 0x20 => None,
            _ => continue,
        };
        out.push_str(&s[start..i]);
        match esc {
            Some(e) => out.push_str(e),
            None => {
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
        }
        start = i + ch.len_utf8();
    }
    out.push_str(&s[start..bytes.len()]);
    out.push('"');
}

/// Arrays and objects may be nested this deep. Readers recurse per level, and
/// a stack overflow from hostile input would abort the whole process.
const MAX_DEPTH: u32 = 128;

/// Streaming reader over one JSON document. Input nested deeper than 128
/// arrays and objects is rejected.
pub struct JsonReader<'a> {
    src: &'a str,
    pos: usize,
    depth: u32,
}

impl<'a> JsonReader<'a> {
    pub fn new(src: &'a str) -> Self {
        Self {
            src,
            pos: 0,
            depth: 0,
        }
    }

    fn ws(&mut self) {
        let b = self.src.as_bytes();
        while self.pos < b.len() && matches!(b[self.pos], b' ' | b'\t' | b'\n' | b'\r') {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.ws();
        self.src.as_bytes().get(self.pos).copied()
    }

    fn eat(&mut self, byte: u8) -> bool {
        if self.peek() == Some(byte) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn word(&mut self, w: &str) -> bool {
        self.ws();
        if self.src[self.pos..].starts_with(w) {
            self.pos += w.len();
            true
        } else {
            false
        }
    }

    /// Byte offset of the next unread input.
    pub(crate) fn position(&self) -> usize {
        self.pos
    }

    /// Only whitespace remains.
    pub fn finish(&mut self) -> Option<()> {
        self.ws();
        (self.pos == self.src.len()).then_some(())
    }

    /// Consume `null` if it is next.
    pub fn null(&mut self) -> bool {
        self.word("null")
    }

    pub fn bool(&mut self) -> Option<bool> {
        if self.word("true") {
            Some(true)
        } else if self.word("false") {
            Some(false)
        } else {
            None
        }
    }

    /// The raw text of the next number.
    pub fn number(&mut self) -> Option<&'a str> {
        self.ws();
        let b = self.src.as_bytes();
        let start = self.pos;
        while self.pos < b.len()
            && matches!(b[self.pos], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
        {
            self.pos += 1;
        }
        (self.pos > start).then(|| &self.src[start..self.pos])
    }

    pub fn string(&mut self) -> Option<String> {
        if !self.eat(b'"') {
            return None;
        }
        let b = self.src.as_bytes();
        let mut out = String::new();
        let mut run = self.pos;
        while self.pos < b.len() {
            match b[self.pos] {
                b'"' => {
                    out.push_str(&self.src[run..self.pos]);
                    self.pos += 1;
                    return Some(out);
                }
                b'\\' => {
                    out.push_str(&self.src[run..self.pos]);
                    self.pos += 1;
                    let e = *b.get(self.pos)?;
                    self.pos += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let hi = self.hex4()?;
                            let cp = if (0xD800..0xDC00).contains(&hi) {
                                if !self.src[self.pos..].starts_with("\\u") {
                                    return None;
                                }
                                self.pos += 2;
                                let lo = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&lo) {
                                    return None;
                                }
                                0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                            } else {
                                hi
                            };
                            out.push(char::from_u32(cp)?);
                        }
                        _ => return None,
                    }
                    run = self.pos;
                }
                c if c < 0x20 => return None,
                _ => self.pos += 1,
            }
        }
        None
    }

    fn hex4(&mut self) -> Option<u32> {
        let s = self.src.get(self.pos..self.pos + 4)?;
        let v = u32::from_str_radix(s, 16).ok()?;
        self.pos += 4;
        Some(v)
    }

    /// Consume `open` and enter one nesting level.
    fn open(&mut self, open: u8) -> Option<()> {
        if self.depth == MAX_DEPTH || !self.eat(open) {
            return None;
        }
        self.depth += 1;
        Some(())
    }

    /// Consume `close` and leave the current nesting level.
    fn close(&mut self, close: u8) -> bool {
        let closed = self.eat(close);
        self.depth -= u32::from(closed);
        closed
    }

    /// Read an array, calling `item` once per element.
    pub fn array(&mut self, mut item: impl FnMut(&mut Self) -> Option<()>) -> Option<()> {
        self.open(b'[')?;
        if self.close(b']') {
            return Some(());
        }
        loop {
            item(self)?;
            if self.eat(b',') {
                continue;
            }
            return self.close(b']').then_some(());
        }
    }

    /// Read an object, calling `field` once per key. The callback must read
    /// or [`skip_value`](Self::skip_value) the value.
    pub fn object(&mut self, mut field: impl FnMut(&str, &mut Self) -> Option<()>) -> Option<()> {
        self.open(b'{')?;
        if self.close(b'}') {
            return Some(());
        }
        loop {
            let key = self.string()?;
            if !self.eat(b':') {
                return None;
            }
            field(&key, self)?;
            if self.eat(b',') {
                continue;
            }
            return self.close(b'}').then_some(());
        }
    }

    /// Skip any one value.
    pub fn skip_value(&mut self) -> Option<()> {
        match self.peek()? {
            b'"' => self.string().map(drop),
            b'[' => self.array(|r| r.skip_value()),
            b'{' => self.object(|_, r| r.skip_value()),
            b't' | b'f' => self.bool().map(drop),
            b'n' => self.null().then_some(()),
            _ => self.number().map(drop),
        }
    }
}

impl Transfer for String {
    fn write_json(&self, out: &mut String) {
        write_json_str(out, self);
    }
    fn read_json(r: &mut JsonReader<'_>) -> Option<Self> {
        r.string()
    }
}

impl Transfer for Rc<str> {
    fn write_json(&self, out: &mut String) {
        write_json_str(out, self);
    }
    fn read_json(r: &mut JsonReader<'_>) -> Option<Self> {
        r.string().map(Rc::from)
    }
}

impl Transfer for char {
    fn write_json(&self, out: &mut String) {
        let mut buf = [0u8; 4];
        write_json_str(out, self.encode_utf8(&mut buf));
    }
    fn read_json(r: &mut JsonReader<'_>) -> Option<Self> {
        let s = r.string()?;
        let mut it = s.chars();
        let c = it.next()?;
        it.next().is_none().then_some(c)
    }
}

impl Transfer for bool {
    fn write_json(&self, out: &mut String) {
        out.push_str(if *self { "true" } else { "false" });
    }
    fn read_json(r: &mut JsonReader<'_>) -> Option<Self> {
        r.bool()
    }
}

impl Transfer for () {
    fn write_json(&self, out: &mut String) {
        out.push_str("null");
    }
    fn read_json(r: &mut JsonReader<'_>) -> Option<Self> {
        r.null().then_some(())
    }
}

macro_rules! int_transfer {
    ($($t:ty),*) => {$(
        impl Transfer for $t {
            fn write_json(&self, out: &mut String) {
                let _ = write!(out, "{}", self);
            }
            fn read_json(r: &mut JsonReader<'_>) -> Option<Self> {
                r.number()?.parse().ok()
            }
        }
    )*};
}

int_transfer!(i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize);

macro_rules! float_transfer {
    ($($t:ty),*) => {$(
        impl Transfer for $t {
            fn write_json(&self, out: &mut String) {
                if self.is_finite() {
                    let _ = write!(out, "{}", self);
                } else {
                    out.push_str("null");
                }
            }
            fn read_json(r: &mut JsonReader<'_>) -> Option<Self> {
                if r.null() {
                    return Some(<$t>::NAN);
                }
                r.number()?.parse().ok()
            }
        }
    )*};
}

float_transfer!(f32, f64);

impl<T: Transfer> Transfer for Option<T> {
    fn write_json(&self, out: &mut String) {
        match self {
            Some(v) => v.write_json(out),
            None => out.push_str("null"),
        }
    }
    fn read_json(r: &mut JsonReader<'_>) -> Option<Self> {
        if r.null() {
            Some(None)
        } else {
            T::read_json(r).map(Some)
        }
    }
    fn missing() -> Option<Self> {
        Some(None)
    }
}

impl<T: Transfer> Transfer for Box<T> {
    fn write_json(&self, out: &mut String) {
        (**self).write_json(out);
    }
    fn read_json(r: &mut JsonReader<'_>) -> Option<Self> {
        T::read_json(r).map(Box::new)
    }
}

impl<T: Transfer> Transfer for Vec<T> {
    fn write_json(&self, out: &mut String) {
        out.push('[');
        for (i, v) in self.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            v.write_json(out);
        }
        out.push(']');
    }
    fn read_json(r: &mut JsonReader<'_>) -> Option<Self> {
        let mut items = Vec::new();
        r.array(|r| {
            items.push(T::read_json(r)?);
            Some(())
        })?;
        Some(items)
    }
}

fn write_map<'a, T: Transfer + 'a>(
    entries: impl Iterator<Item = (&'a String, &'a T)>,
    out: &mut String,
) {
    out.push('{');
    for (i, (k, v)) in entries.enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_json_str(out, k);
        out.push(':');
        v.write_json(out);
    }
    out.push('}');
}

/// Written in key order, so equal maps give equal JSON.
impl<T: Transfer, S: BuildHasher + Default> Transfer for HashMap<String, T, S> {
    fn write_json(&self, out: &mut String) {
        let mut entries: Vec<_> = self.iter().collect();
        entries.sort_unstable_by_key(|(k, _)| *k);
        write_map(entries.into_iter(), out);
    }
    fn read_json(r: &mut JsonReader<'_>) -> Option<Self> {
        let mut map = HashMap::default();
        r.object(|k, r| {
            map.insert(k.to_owned(), T::read_json(r)?);
            Some(())
        })?;
        Some(map)
    }
}

impl<T: Transfer> Transfer for BTreeMap<String, T> {
    fn write_json(&self, out: &mut String) {
        write_map(self.iter(), out);
    }
    fn read_json(r: &mut JsonReader<'_>) -> Option<Self> {
        let mut map = BTreeMap::new();
        r.object(|k, r| {
            map.insert(k.to_owned(), T::read_json(r)?);
            Some(())
        })?;
        Some(map)
    }
}

impl<T: Transfer, E: Transfer> Transfer for Result<T, E> {
    fn write_json(&self, out: &mut String) {
        match self {
            Ok(v) => {
                out.push_str("{\"ok\":");
                v.write_json(out);
            }
            Err(e) => {
                out.push_str("{\"err\":");
                e.write_json(out);
            }
        }
        out.push('}');
    }
    fn read_json(r: &mut JsonReader<'_>) -> Option<Self> {
        let mut res = None;
        r.object(|k, r| {
            match k {
                "ok" => res = Some(Ok(T::read_json(r)?)),
                "err" => res = Some(Err(E::read_json(r)?)),
                _ => r.skip_value()?,
            }
            Some(())
        })?;
        res
    }
}

macro_rules! tuple_transfer {
    ($($name:ident),+) => {
        impl<$($name: Transfer),+> Transfer for ($($name,)+) {
            #[allow(non_snake_case, unused_assignments)]
            fn write_json(&self, out: &mut String) {
                let ($($name,)+) = self;
                out.push('[');
                let mut first = true;
                $(
                    if !first {
                        out.push(',');
                    }
                    first = false;
                    $name.write_json(out);
                )+
                out.push(']');
            }
            #[allow(non_snake_case)]
            fn read_json(r: &mut JsonReader<'_>) -> Option<Self> {
                r.open(b'[')?;
                let mut first = true;
                $(
                    if !first && !r.eat(b',') {
                        return None;
                    }
                    first = false;
                    let $name = $name::read_json(r)?;
                )+
                let _ = first;
                r.close(b']').then_some(($($name,)+))
            }
        }
    };
}

tuple_transfer!(A);
tuple_transfer!(A, B);
tuple_transfer!(A, B, C);
tuple_transfer!(A, B, C, D);
tuple_transfer!(A, B, C, D, E);
tuple_transfer!(A, B, C, D, E, F);
tuple_transfer!(A, B, C, D, E, F, G);
tuple_transfer!(A, B, C, D, E, F, G, H);

/// Implement [`Transfer`] for a struct with named fields or an enum.
///
/// Structs become JSON objects; unknown keys are skipped and missing
/// `Option` fields read as `None`. Enum variants without data become their
/// name. Variants with one value or named fields become an object with the
/// name as its only key.
///
/// ```rust
/// use lumivy_core::{transfer, Transfer};
///
/// #[derive(Debug, PartialEq)]
/// enum Status { Draft, Live }
/// transfer!(enum Status { Draft, Live });
///
/// assert_eq!(Status::Live.to_transfer(), "\"Live\"");
/// assert_eq!(Status::from_transfer("\"Draft\""), Some(Status::Draft));
///
/// #[derive(Debug, PartialEq)]
/// enum Shape { Empty, Circle(f64), Rect { w: f64, h: f64 } }
/// transfer!(enum Shape { Empty, Circle(radius), Rect { w, h } });
///
/// assert_eq!(Shape::Empty.to_transfer(), r#""Empty""#);
/// assert_eq!(Shape::Circle(1.5).to_transfer(), r#"{"Circle":1.5}"#);
/// assert_eq!(
///     Shape::from_transfer(r#"{"Rect":{"w":2,"h":3}}"#),
///     Some(Shape::Rect { w: 2.0, h: 3.0 })
/// );
/// ```
#[macro_export]
macro_rules! transfer {
    (@write $out:ident $var:ident) => {
        $crate::transfer::write_json_str($out, stringify!($var))
    };
    (@write $out:ident $var:ident ($value:ident)) => {{
        $out.push_str(concat!("{\"", stringify!($var), "\":"));
        $crate::Transfer::write_json($value, $out);
        $out.push('}');
    }};
    (@write $out:ident $var:ident { $($field:ident),* }) => {{
        $out.push_str(concat!("{\"", stringify!($var), "\":"));
        $crate::transfer!(@write_fields $out $($field = $field),*);
        $out.push('}');
    }};
    (@write_fields $out:ident $($field:ident = $value:expr),*) => {
        $out.push('{');
        let mut first = true;
        $(
            if !first {
                $out.push(',');
            }
            first = false;
            $crate::transfer::write_json_str($out, stringify!($field));
            $out.push(':');
            $crate::Transfer::write_json($value, $out);
        )*
        let _ = first;
        $out.push('}');
    };
    (@read_fields $r:ident ($($ctor:tt)+) { $($field:ident),* }) => {{
        $(let mut $field = None;)*
        $r.object(|key, r| {
            match key {
                $(stringify!($field) => $field = Some($crate::Transfer::read_json(r)?),)*
                _ => r.skip_value()?,
            }
            Some(())
        })?;
        Some($($ctor)+ {
            $($field: match $field {
                Some(v) => v,
                None => $crate::Transfer::missing()?,
            },)*
        })
    }};
    (@unit $ty:ident $var:ident) => { Some($ty::$var) };
    (@unit $ty:ident $var:ident $data:tt) => { None };
    (@read $r:ident $ty:ident $var:ident) => { None::<$ty> };
    (@read $r:ident $ty:ident $var:ident ($value:ident)) => {
        $crate::Transfer::read_json($r).map($ty::$var)
    };
    (@read $r:ident $ty:ident $var:ident { $($field:ident),* }) => {
        $crate::transfer!(@read_fields $r ($ty::$var) { $($field),* })
    };
    (enum $ty:ident { $($var:ident),* $(,)? }) => {
        impl $crate::Transfer for $ty {
            fn write_json(&self, out: &mut String) {
                $crate::transfer::write_json_str(out, match self { $($ty::$var => stringify!($var),)* });
            }
            fn read_json(r: &mut $crate::transfer::JsonReader<'_>) -> Option<Self> {
                match r.string()?.as_str() {
                    $(stringify!($var) => Some($ty::$var),)*
                    _ => None,
                }
            }
        }
    };
    (enum $ty:ident {
        $($var:ident $(($value:ident))? $({ $($field:ident),* $(,)? })?),* $(,)?
    }) => {
        impl $crate::Transfer for $ty {
            fn write_json(&self, out: &mut String) {
                #[allow(unused_assignments)]
                match self {
                    $($ty::$var $(($value))? $({ $($field),* })? => {
                        $crate::transfer!(@write out $var $(($value))? $({ $($field),* })?);
                    })*
                }
            }
            fn read_json(r: &mut $crate::transfer::JsonReader<'_>) -> Option<Self> {
                if let Some(name) = r.string() {
                    return match name.as_str() {
                        $(stringify!($var) => {
                            $crate::transfer!(@unit $ty $var $(($value))? $({ $($field),* })?)
                        })*
                        _ => None,
                    };
                }
                let mut value = None;
                r.object(|key, r| {
                    match key {
                        $(stringify!($var) => value = Some(
                            $crate::transfer!(@read r $ty $var $(($value))? $({ $($field),* })?)?
                        ),)*
                        _ => r.skip_value()?,
                    }
                    Some(())
                })?;
                value
            }
        }
    };
    ($ty:ident { $($field:ident),* $(,)? }) => {
        impl $crate::Transfer for $ty {
            #[allow(unused_assignments)]
            fn write_json(&self, out: &mut String) {
                $crate::transfer!(@write_fields out $($field = &self.$field),*);
            }
            fn read_json(r: &mut $crate::transfer::JsonReader<'_>) -> Option<Self> {
                $crate::transfer!(@read_fields r (Self) { $($field),* })
            }
        }
    };
}
