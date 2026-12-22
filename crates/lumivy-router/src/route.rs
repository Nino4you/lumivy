use crate::encoding::{percent_decode, percent_decode_cow};
use crate::Params;
use std::borrow::Cow;
use std::cmp::Ordering;
use std::mem::MaybeUninit;

#[derive(Clone, Debug)]
pub(crate) enum Segment {
    Static {
        raw: String,
        decoded: Option<String>,
    },
    Param(String),
    Wildcard,
}

impl Segment {
    fn from_raw(seg: &str) -> Self {
        if seg == "*" {
            Self::Wildcard
        } else if let Some(name) = seg.strip_prefix(':') {
            Self::Param(name.to_string())
        } else {
            let decoded = if seg.as_bytes().contains(&b'%') {
                let d = percent_decode(seg);
                (d != seg).then_some(d)
            } else {
                None
            };
            Self::Static {
                raw: seg.to_string(),
                decoded,
            }
        }
    }

    #[inline]
    fn rank(&self) -> u8 {
        match self {
            Self::Wildcard => 0,
            Self::Param(_) => 1,
            Self::Static { .. } => 2,
        }
    }
}

#[allow(clippy::large_enum_variant)]
pub(crate) enum StackSegs<'a> {
    Inline {
        buf: [MaybeUninit<&'a str>; 16],
        len: usize,
    },
    Heap(Vec<&'a str>),
}

impl<'a> StackSegs<'a> {
    #[inline]
    pub(crate) fn parse_with_prefix(first: Option<&'a str>, rest: &'a str) -> Self {
        let mut buf: [MaybeUninit<&'a str>; 16] = [const { MaybeUninit::uninit() }; 16];
        let mut len = 0usize;
        if let Some(f) = first {
            buf[0].write(f);
            len = 1;
        }
        let mut heap: Option<Vec<&'a str>> = None;
        let bytes = rest.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            while i < bytes.len() && bytes[i] == b'/' {
                i += 1;
            }
            if i >= bytes.len() {
                break;
            }
            let start = i;
            while i < bytes.len() && bytes[i] != b'/' {
                i += 1;
            }
            // SAFETY: `start` and `i` are at `/` or the ends, so on char boundaries.
            let seg = unsafe { rest.get_unchecked(start..i) };
            if let Some(ref mut v) = heap {
                v.push(seg);
            } else if len < 16 {
                buf[len].write(seg);
                len += 1;
            } else {
                let mut v = Vec::with_capacity(24);
                let init =
                    // SAFETY: all 16 slots are written once `len` is 16.
                    unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const &'a str, 16) };
                v.extend_from_slice(init);
                v.push(seg);
                heap = Some(v);
            }
        }

        match heap {
            Some(v) => Self::Heap(v),
            None => Self::Inline { buf, len },
        }
    }

    #[inline]
    pub(crate) fn parse(path: &'a str) -> Self {
        let clean = match path.as_bytes().iter().position(|&b| b == b'?' || b == b'#') {
            // SAFETY: `q` is the position of an ASCII byte.
            Some(q) => unsafe { path.get_unchecked(..q) },
            None => path,
        };
        Self::parse_with_prefix(None, clean)
    }

    #[inline]
    pub(crate) fn as_slice(&self) -> &[&'a str] {
        match self {
            // SAFETY: the first `len` slots are written.
            Self::Inline { buf, len } => unsafe {
                std::slice::from_raw_parts(buf.as_ptr() as *const &'a str, *len)
            },
            Self::Heap(v) => v.as_slice(),
        }
    }
}

/// `"/users/:id"` matches `"/users/42"` with `id=42`.
/// A trailing `"*"` segment captures the rest as `"*rest"`.
#[derive(Clone, Debug)]
pub struct Route {
    pub pattern: String,
    pub(crate) segments: Vec<Segment>,
    pub(crate) param_names: Box<[Box<str>]>,
    wildcard_pos: Option<usize>,
}

impl Route {
    pub fn new(pattern: &str) -> Self {
        let segments: Vec<Segment> = pattern
            .trim_matches('/')
            .split('/')
            .filter(|s| !s.is_empty())
            .map(Segment::from_raw)
            .collect();
        let wildcard_pos = segments.iter().position(|s| matches!(s, Segment::Wildcard));
        let param_names: Vec<Box<str>> = segments
            .iter()
            .take(wildcard_pos.unwrap_or(segments.len()))
            .filter_map(|s| match s {
                Segment::Param(name) => Some(name.as_str().into()),
                _ => None,
            })
            .collect();
        Self {
            pattern: pattern.to_string(),
            segments,
            param_names: param_names.into_boxed_slice(),
            wildcard_pos,
        }
    }

    #[inline]
    fn matches_segs(&self, have: &[&str]) -> bool {
        let limit = match self.wildcard_pos {
            Some(w) => {
                if have.len() < w {
                    return false;
                }
                w
            }
            None => {
                if self.segments.len() != have.len() {
                    return false;
                }
                self.segments.len()
            }
        };

        for (seg, &h) in self.segments.iter().zip(have).take(limit) {
            if let Segment::Static { raw, decoded } = seg {
                if raw == h {
                    continue;
                }
                if decoded.is_none() && !h.as_bytes().contains(&b'%') {
                    return false;
                }
                let pat = decoded.as_deref().unwrap_or(raw.as_str());
                if pat != percent_decode_cow(h) {
                    return false;
                }
            }
        }
        true
    }

    #[inline]
    pub(crate) fn extract_params_captured(&self, captured: &[(&str, bool)]) -> Params {
        let mut params = Params::new();
        for (name, &(raw, has_pct)) in self.param_names.iter().zip(captured.iter()) {
            let val = if has_pct {
                percent_decode_cow(raw).into_owned()
            } else {
                raw.to_owned()
            };
            params.insert(name.as_ref().to_owned(), val);
        }
        params
    }

    pub(crate) fn extract_params(&self, have: &[&str]) -> Params {
        if self.param_names.is_empty() && self.wildcard_pos.is_none() {
            return Params::new();
        }
        let mut params = Params::new();
        for (i, seg) in self.segments.iter().enumerate() {
            match seg {
                Segment::Wildcard => {
                    let rest = &have[i.min(have.len())..];
                    let joined = if rest.iter().any(|s| s.as_bytes().contains(&b'%')) {
                        let cap = rest.iter().map(|s| s.len() + 1).sum();
                        let mut joined = String::with_capacity(cap);
                        for (n, raw) in rest.iter().enumerate() {
                            if n > 0 {
                                joined.push('/');
                            }
                            joined.push_str(&percent_decode_cow(raw));
                        }
                        joined
                    } else {
                        rest.join("/")
                    };
                    params.insert("*rest".into(), joined);
                    return params;
                }
                Segment::Param(name) => {
                    params.insert(name.clone(), percent_decode_cow(have[i]).into_owned());
                }
                Segment::Static { .. } => {}
            }
        }
        params
    }

    pub(crate) fn with_params<'a, R>(
        &'a self,
        have: &[&'a str],
        f: impl FnOnce(&'a str, &[(&'a str, Cow<'a, str>)]) -> R,
    ) -> R {
        if self.param_names.is_empty() && self.wildcard_pos.is_none() {
            return f(&self.pattern, &[]);
        }
        let mut out: Vec<(&'a str, Cow<'a, str>)> =
            Vec::with_capacity(self.param_names.len() + usize::from(self.wildcard_pos.is_some()));
        for (i, seg) in self.segments.iter().enumerate() {
            match seg {
                Segment::Wildcard => {
                    let rest = &have[i.min(have.len())..];
                    let joined = if rest.iter().any(|s| s.as_bytes().contains(&b'%')) {
                        let cap = rest.iter().map(|s| s.len() + 1).sum();
                        let mut joined = String::with_capacity(cap);
                        for (n, raw) in rest.iter().enumerate() {
                            if n > 0 {
                                joined.push('/');
                            }
                            joined.push_str(&percent_decode_cow(raw));
                        }
                        Cow::Owned(joined)
                    } else if rest.len() == 1 {
                        Cow::Borrowed(rest[0])
                    } else {
                        Cow::Owned(rest.join("/"))
                    };
                    out.push(("*rest", joined));
                    break;
                }
                Segment::Param(name) => {
                    out.push((name.as_str(), percent_decode_cow(have[i])));
                }
                Segment::Static { .. } => {}
            }
        }
        f(&self.pattern, &out)
    }

    pub fn match_path(&self, path: &str) -> Option<Params> {
        let segs = StackSegs::parse(path);
        let have = segs.as_slice();
        if self.matches_segs(have) {
            Some(self.extract_params(have))
        } else {
            None
        }
    }
}

/// Specificity ordering (greater = more specific): segment ranks
/// compared lexicographically left to right: static (2), then param
/// (1), then wildcard (0). An exhausted pattern beats a wildcard
/// continuation (`/` over `/*`, `/files` over `/files/*`) but not a
/// static/param continuation.
pub(crate) fn specificity_cmp(a: &Route, b: &Route) -> Ordering {
    let n = a.segments.len().max(b.segments.len());
    for i in 0..n {
        match (a.segments.get(i), b.segments.get(i)) {
            (Some(x), Some(y)) => {
                let ord = x.rank().cmp(&y.rank());
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (None, Some(y)) => {
                return if y.rank() == 0 {
                    Ordering::Greater
                } else {
                    Ordering::Less
                };
            }
            (Some(x), None) => {
                return if x.rank() == 0 {
                    Ordering::Less
                } else {
                    Ordering::Greater
                };
            }
            (None, None) => return Ordering::Equal,
        }
    }
    Ordering::Equal
}
