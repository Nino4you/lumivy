#[inline(always)]
fn swar_has_special(word: u64) -> u64 {
    #[inline(always)]
    fn has_byte(w: u64, b: u8) -> u64 {
        let x = w ^ (0x0101_0101_0101_0101u64 * (b as u64));
        x.wrapping_sub(0x0101_0101_0101_0101) & !x & 0x8080_8080_8080_8080
    }
    has_byte(word, b'&')
        | has_byte(word, b'<')
        | has_byte(word, b'>')
        | has_byte(word, b'"')
        | has_byte(word, b'\'')
}

static HTML_SPECIAL_LUT: [u8; 256] = {
    let mut t = [0u8; 256];
    t[b'&' as usize] = 1;
    t[b'<' as usize] = 1;
    t[b'>' as usize] = 1;
    t[b'"' as usize] = 1;
    t[b'\'' as usize] = 1;
    t
};

#[inline]
pub(super) fn find_html_special(bytes: &[u8]) -> Option<usize> {
    let len = bytes.len();

    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    if len >= 16 {
        // SAFETY: SSE2 is enabled at compile time and `len >= 16`.
        return unsafe { find_html_special_sse2(bytes) };
    }

    let mut i = 0usize;
    #[cfg(target_endian = "little")]
    if len >= 8 {
        let ptr = bytes.as_ptr();
        while i + 8 <= len {
            // SAFETY: `i + 8 <= len`, and `[u8; 8]` has no alignment.
            let word = u64::from_ne_bytes(unsafe { *(ptr.add(i) as *const [u8; 8]) });
            let hit = swar_has_special(word);
            if hit != 0 {
                return Some(i + (hit.trailing_zeros() as usize >> 3));
            }
            i += 8;
        }
        if i < len {
            let tail = len - 8;
            // SAFETY: `len >= 8`, so the last 8 bytes are in range.
            let word = u64::from_ne_bytes(unsafe { *(ptr.add(tail) as *const [u8; 8]) });
            let hit = swar_has_special(word);
            if hit != 0 {
                let pos = tail + (hit.trailing_zeros() as usize >> 3);
                if pos >= i {
                    return Some(pos);
                }
            }
        }
        return None;
    }

    while i < len {
        // SAFETY: `i < len`.
        if HTML_SPECIAL_LUT[unsafe { *bytes.get_unchecked(i) } as usize] != 0 {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
#[inline]
// SAFETY: callers need SSE2 and `bytes.len() >= 16`.
unsafe fn find_html_special_sse2(bytes: &[u8]) -> Option<usize> {
    use std::arch::x86_64::{
        __m128i, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_or_si128, _mm_set1_epi8,
    };
    let len = bytes.len();
    let ptr = bytes.as_ptr();
    let v_amp = _mm_set1_epi8(b'&' as i8);
    let v_lt = _mm_set1_epi8(b'<' as i8);
    let v_gt = _mm_set1_epi8(b'>' as i8);
    let v_quot = _mm_set1_epi8(b'"' as i8);
    let v_apos = _mm_set1_epi8(b'\'' as i8);

    let mut i = 0usize;
    while i + 16 <= len {
        let chunk = _mm_loadu_si128(ptr.add(i) as *const __m128i);
        let m = _mm_or_si128(
            _mm_or_si128(_mm_cmpeq_epi8(chunk, v_amp), _mm_cmpeq_epi8(chunk, v_lt)),
            _mm_or_si128(
                _mm_or_si128(_mm_cmpeq_epi8(chunk, v_gt), _mm_cmpeq_epi8(chunk, v_quot)),
                _mm_cmpeq_epi8(chunk, v_apos),
            ),
        );
        let mask = _mm_movemask_epi8(m) as u32;
        if mask != 0 {
            return Some(i + mask.trailing_zeros() as usize);
        }
        i += 16;
    }
    if i < len {
        let tail = len - 16;
        let chunk = _mm_loadu_si128(ptr.add(tail) as *const __m128i);
        let m = _mm_or_si128(
            _mm_or_si128(_mm_cmpeq_epi8(chunk, v_amp), _mm_cmpeq_epi8(chunk, v_lt)),
            _mm_or_si128(
                _mm_or_si128(_mm_cmpeq_epi8(chunk, v_gt), _mm_cmpeq_epi8(chunk, v_quot)),
                _mm_cmpeq_epi8(chunk, v_apos),
            ),
        );
        let mask = (_mm_movemask_epi8(m) as u32) >> (i - tail);
        if mask != 0 {
            return Some(i + mask.trailing_zeros() as usize);
        }
    }
    None
}

#[inline]
pub(super) fn escape_html_str(s: &str, out: &mut String) {
    let bytes = s.as_bytes();
    let Some(first) = find_html_special(bytes) else {
        out.push_str(s);
        return;
    };
    if first > 0 {
        out.push_str(&s[..first]);
    }
    let mut start = first;
    while let Some(rel) = find_html_special(&bytes[start..]) {
        let i = start + rel;
        if start < i {
            out.push_str(&s[start..i]);
        }
        let entity = match bytes[i] {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            _ => "&#39;",
        };
        out.push_str(entity);
        start = i + 1;
    }
    if start < s.len() {
        out.push_str(&s[start..]);
    }
}

/// Void elements render without a closing tag.
#[inline(always)]
pub(super) fn is_void_tag(tag: &str) -> bool {
    let b = tag.as_bytes();
    match b.len() {
        2 => b == b"br" || b == b"hr",
        3 => b == b"col" || b == b"img" || b == b"wbr",
        4 => b == b"area" || b == b"base" || b == b"link" || b == b"meta",
        5 => b == b"embed" || b == b"input" || b == b"track",
        6 => b == b"source",
        _ => false,
    }
}

#[inline]
pub(super) fn escaped_len(s: &str) -> usize {
    let bytes = s.as_bytes();
    let Some(first) = find_html_special(bytes) else {
        return s.len();
    };
    let mut len = s.len();
    let mut pos = first;
    while let Some(rel) = find_html_special(&bytes[pos..]) {
        let i = pos + rel;
        len += match bytes[i] {
            b'&' | b'\'' => 4,
            b'<' | b'>' => 3,
            b'"' => 5,
            _ => 0,
        };
        pos = i + 1;
    }
    len
}
