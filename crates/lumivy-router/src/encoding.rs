use crate::Params;
use std::borrow::Cow;

const HEX_LUT: [u8; 256] = {
    let mut lut = [0xFFu8; 256];
    let mut i = b'0';
    while i <= b'9' {
        lut[i as usize] = i - b'0';
        i += 1;
    }
    let mut i = b'a';
    while i <= b'f' {
        lut[i as usize] = i - b'a' + 10;
        i += 1;
    }
    let mut i = b'A';
    while i <= b'F' {
        lut[i as usize] = i - b'A' + 10;
        i += 1;
    }
    lut
};

#[inline(always)]
fn hex_val(b: u8) -> Option<u8> {
    let v = HEX_LUT[b as usize];
    if v != 0xFF {
        Some(v)
    } else {
        None
    }
}

/// Decode `component` into stack buffer `buf` when `component.len() <= buf.len()`,
/// avoiding heap allocation. Returns `None` if `component` is longer than `buf`
/// (caller falls back to `percent_decode_cow`).
#[inline]
pub(crate) fn percent_decode_stack<'a>(
    component: &'a str,
    buf: &'a mut [u8; 256],
) -> Option<&'a str> {
    let bytes = component.as_bytes();
    if bytes.len() > buf.len() {
        return None;
    }
    let mut out_len = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 < bytes.len() {
                let h = HEX_LUT[bytes[i + 1] as usize];
                let l = HEX_LUT[bytes[i + 2] as usize];
                if h != 0xFF && l != 0xFF {
                    buf[out_len] = (h << 4) | l;
                    out_len += 1;
                    i += 3;
                    continue;
                }
            }
            buf[out_len] = b'%';
            out_len += 1;
            i += 1;
            continue;
        }
        buf[out_len] = bytes[i];
        out_len += 1;
        i += 1;
    }
    match std::str::from_utf8(&buf[..out_len]) {
        Ok(s) => Some(s),
        Err(_) => Some(component),
    }
}

/// Core decoder. Zero-allocation when there is no `%` (and when no valid
/// escape exists): the scan discovers this before allocating. The buffer
/// is allocated lazily at the first valid escape, seeded with the prefix.
pub(crate) fn percent_decode_cow(component: &str) -> Cow<'_, str> {
    let bytes = component.as_bytes();
    if !bytes.contains(&b'%') {
        return Cow::Borrowed(component);
    }
    let mut out: Option<Vec<u8>> = None;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let decoded = if i + 2 < bytes.len() {
                match (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    (Some(h), Some(l)) => Some((h << 4) | l),
                    _ => None,
                }
            } else {
                None
            };
            match decoded {
                Some(byte) => {
                    let buf = out.get_or_insert_with(|| {
                        let mut v = Vec::with_capacity(bytes.len());
                        v.extend_from_slice(&bytes[..i]);
                        v
                    });
                    buf.push(byte);
                    i += 3;
                }
                // Malformed escape: literal '%', resume right after it.
                None => {
                    if let Some(buf) = out.as_mut() {
                        buf.push(b'%');
                    }
                    i += 1;
                }
            }
            continue;
        }
        if let Some(buf) = out.as_mut() {
            buf.push(bytes[i]);
        }
        i += 1;
    }
    match out {
        None => Cow::Borrowed(component),
        // Valid hex but invalid UTF-8: whole component falls back to raw.
        Some(buf) => match String::from_utf8(buf) {
            Ok(s) => Cow::Owned(s),
            Err(_) => Cow::Borrowed(component),
        },
    }
}

/// Percent-decode one component exactly once: `%XX` (case-insensitive hex)
/// becomes that byte; `+` stays literal. A malformed `%` passes through
/// literally and scanning resumes after it. If the decoded bytes are not
/// valid UTF-8, the original component is returned unchanged.
pub fn percent_decode(component: &str) -> String {
    percent_decode_cow(component).into_owned()
}

fn query_pairs(qs: &str) -> impl Iterator<Item = (String, String)> + '_ {
    let qs = qs.split_once('#').map_or(qs, |(qs, _)| qs);
    qs.trim_start_matches('?')
        .split('&')
        .filter(|s| !s.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (query_decode(k), query_decode(v))
        })
}

fn query_decode(part: &str) -> String {
    if part.contains('+') {
        percent_decode(&part.replace('+', " "))
    } else {
        percent_decode(part)
    }
}

/// Parse `a=1&b=two`, decoding keys and values like form data: `%XX` and `+`
/// for a space. A key without `=` gets an empty value. Duplicate keys: last
/// value wins, see [`query_all`] for all of them. Stops at `#`.
pub fn parse_query(qs: &str) -> Params {
    query_pairs(qs).collect()
}

/// All values of `key` in a query string, in order: `query_all("t=a&t=b", "t")`.
pub fn query_all(qs: &str, key: &str) -> Vec<String> {
    query_pairs(qs)
        .filter(|(k, _)| k == key)
        .map(|(_, v)| v)
        .collect()
}
