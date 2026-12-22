use crate::encoding::{percent_decode_cow, percent_decode_stack};
use crate::route::{Route, Segment};

pub(crate) const INVALID_IDX: u32 = u32::MAX;
pub(crate) const MAX_STREAM_PARAMS: usize = 8;

const FX_K: u64 = 0x517c_c1b7_2722_0a95;

#[inline(always)]
fn hash_seg(s: &str) -> u64 {
    let mut bytes = s.as_bytes();
    let mut h: u64 = bytes.len() as u64;
    while bytes.len() >= 8 {
        let word = u64::from_ne_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]);
        h = (h.rotate_left(5) ^ word).wrapping_mul(FX_K);
        bytes = &bytes[8..];
    }
    if bytes.len() >= 4 {
        let word = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as u64;
        h = (h.rotate_left(5) ^ word).wrapping_mul(FX_K);
        bytes = &bytes[4..];
    }
    if bytes.len() >= 2 {
        let word = u16::from_ne_bytes([bytes[0], bytes[1]]) as u64;
        h = (h.rotate_left(5) ^ word).wrapping_mul(FX_K);
        bytes = &bytes[2..];
    }
    if let Some(&b) = bytes.first() {
        h = (h.rotate_left(5) ^ (b as u64)).wrapping_mul(FX_K);
    }
    h ^ (h >> 32)
}

enum StaticChildren {
    Empty,
    One(Box<str>, u32),
    Small(Box<[(Box<str>, u32)]>),
    Map {
        entries: Box<[(u64, Box<str>, u32)]>,
        slots: Box<[u32]>,
    },
}

impl StaticChildren {
    #[inline(always)]
    fn is_empty(&self) -> bool {
        matches!(self, Self::Empty)
    }

    #[inline(always)]
    fn get(&self, seg: &str) -> Option<u32> {
        match self {
            Self::Empty => None,
            Self::One(k, child) => {
                if k.len() == seg.len() && k.as_ref() == seg {
                    Some(*child)
                } else {
                    None
                }
            }
            Self::Small(items) => {
                let len = seg.len();
                for (k, child) in items.iter() {
                    if k.len() == len && k.as_ref() == seg {
                        return Some(*child);
                    }
                }
                None
            }
            Self::Map { entries, slots } => {
                let h = hash_seg(seg);
                let mask = slots.len() - 1;
                let mut idx = (h as usize) & mask;
                loop {
                    // SAFETY: `mask` is `slots.len() - 1`.
                    let e_idx = unsafe { *slots.get_unchecked(idx) };
                    if e_idx == INVALID_IDX {
                        return None;
                    }
                    // SAFETY: slots hold `INVALID_IDX` or an index into `entries`.
                    let (eh, ref k, child) = unsafe { entries.get_unchecked(e_idx as usize) };
                    if *eh == h && k.as_ref() == seg {
                        return Some(*child);
                    }
                    idx = (idx + 1) & mask;
                }
            }
        }
    }

    fn from_pairs(mut pairs: Vec<(String, u32)>) -> Self {
        if pairs.is_empty() {
            return Self::Empty;
        }
        if pairs.len() == 1 {
            let (k, v) = pairs.pop().unwrap();
            return Self::One(k.into_boxed_str(), v);
        }
        if pairs.len() <= 4 {
            let items: Vec<(Box<str>, u32)> = pairs
                .into_iter()
                .map(|(k, v)| (k.into_boxed_str(), v))
                .collect();
            return Self::Small(items.into_boxed_slice());
        }
        let slot_count = (pairs.len() * 2).next_power_of_two().max(8);
        let mask = slot_count - 1;
        let mut slots = vec![INVALID_IDX; slot_count];
        let mut entries = Vec::with_capacity(pairs.len());
        for (i, (k, v)) in pairs.into_iter().enumerate() {
            let h = hash_seg(&k);
            let mut idx = (h as usize) & mask;
            while slots[idx] != INVALID_IDX {
                idx = (idx + 1) & mask;
            }
            slots[idx] = i as u32;
            entries.push((h, k.into_boxed_str(), v));
        }
        Self::Map {
            entries: entries.into_boxed_slice(),
            slots: slots.into_boxed_slice(),
        }
    }
}

pub(crate) struct TrieNode {
    static_children: StaticChildren,
    pub(crate) param_child: u32,
    pub(crate) terminal: u32,
    pub(crate) wildcard: u32,
}

struct BuildNode {
    static_edges: Vec<(String, u32)>,
    param_child: u32,
    terminal: u32,
    wildcard: u32,
}

impl BuildNode {
    fn new() -> Self {
        Self {
            static_edges: Vec::new(),
            param_child: INVALID_IDX,
            terminal: INVALID_IDX,
            wildcard: INVALID_IDX,
        }
    }
}

pub(crate) enum StreamOutcome {
    Hit { route_idx: u32, param_count: usize },
    Miss,
    Fallback,
}

#[inline(always)]
fn next_seg<'a>(path: &'a str, bytes: &'a [u8], pos: &mut usize) -> Option<(&'a str, bool)> {
    let len = bytes.len();
    let mut i = *pos;
    while i < len {
        // SAFETY: `i < len`.
        let b = unsafe { *bytes.get_unchecked(i) };
        if b == b'/' {
            i += 1;
        } else if b == b'?' || b == b'#' {
            *pos = len;
            return None;
        } else {
            break;
        }
    }
    if i >= len {
        *pos = len;
        return None;
    }
    let start = i;
    let mut has_pct = false;
    while i < len {
        // SAFETY: `i < len`.
        let b = unsafe { *bytes.get_unchecked(i) };
        // Letters are above `?` and take only the first comparison.
        if b <= b'?' && (b == b'/' || b == b'?' || b == b'#') {
            break;
        }
        has_pct |= b == b'%';
        i += 1;
    }
    // SAFETY: `start` and `i` are next to an ASCII byte or at the end.
    let seg = unsafe { path.get_unchecked(start..i) };
    // SAFETY: `i < len` is checked first.
    *pos = if i < len && unsafe { *bytes.get_unchecked(i) } != b'/' {
        len
    } else {
        i
    };
    Some((seg, has_pct))
}

pub(crate) struct RouteTrie {
    pub(crate) nodes: Vec<TrieNode>,
}

impl RouteTrie {
    pub(crate) fn build(routes: &[Route]) -> Self {
        let mut build_nodes = vec![BuildNode::new()];
        for (route_idx, route) in routes.iter().enumerate() {
            let r_idx = route_idx as u32;
            let mut cur = 0usize;
            let mut terminated_by_wildcard = false;
            for seg in &route.segments {
                match seg {
                    Segment::Static { raw, decoded } => {
                        let key = decoded.as_deref().unwrap_or(raw.as_str());
                        if let Some(&next) = build_nodes[cur]
                            .static_edges
                            .iter()
                            .find(|(k, _)| k == key)
                            .map(|(_, c)| c)
                        {
                            cur = next as usize;
                        } else {
                            let next = build_nodes.len() as u32;
                            build_nodes.push(BuildNode::new());
                            build_nodes[cur].static_edges.push((key.to_owned(), next));
                            cur = next as usize;
                        }
                    }
                    Segment::Param(_) => {
                        if build_nodes[cur].param_child == INVALID_IDX {
                            let next = build_nodes.len() as u32;
                            build_nodes.push(BuildNode::new());
                            build_nodes[cur].param_child = next;
                            cur = next as usize;
                        } else {
                            cur = build_nodes[cur].param_child as usize;
                        }
                    }
                    Segment::Wildcard => {
                        if build_nodes[cur].wildcard == INVALID_IDX {
                            build_nodes[cur].wildcard = r_idx;
                        }
                        terminated_by_wildcard = true;
                        break;
                    }
                }
            }
            if !terminated_by_wildcard && build_nodes[cur].terminal == INVALID_IDX {
                build_nodes[cur].terminal = r_idx;
            }
        }
        let nodes = build_nodes
            .into_iter()
            .map(|b| TrieNode {
                static_children: StaticChildren::from_pairs(b.static_edges),
                param_child: b.param_child,
                terminal: b.terminal,
                wildcard: b.wildcard,
            })
            .collect();
        Self { nodes }
    }

    #[inline(always)]
    fn lookup_static_node(&self, node: &TrieNode, raw_seg: &str, has_pct: bool) -> Option<u32> {
        if node.static_children.is_empty() {
            return None;
        }
        if !has_pct {
            return node.static_children.get(raw_seg);
        }
        self.lookup_static_pct(node, raw_seg)
    }

    #[inline(always)]
    pub(crate) fn lookup_static(&self, node_idx: usize, raw_seg: &str) -> Option<u32> {
        // SAFETY: node indices come from `build` and stay in range.
        let node = unsafe { self.nodes.get_unchecked(node_idx) };
        if node.static_children.is_empty() {
            return None;
        }
        if !raw_seg.as_bytes().contains(&b'%') {
            return node.static_children.get(raw_seg);
        }
        self.lookup_static_pct(node, raw_seg)
    }

    #[cold]
    fn lookup_static_pct(&self, node: &TrieNode, raw_seg: &str) -> Option<u32> {
        let mut stack_buf = [0u8; 256];
        if let Some(decoded) = percent_decode_stack(raw_seg, &mut stack_buf) {
            node.static_children.get(decoded)
        } else {
            let cow = percent_decode_cow(raw_seg);
            node.static_children.get(&cow)
        }
    }

    /// Single-pass zero-copy streaming trie walk directly over `path` bytes.
    /// Handles all deterministic (non-wildcard, non-backtracking) routes with
    /// zero segment buffer writes and zero `?`/`%` pre-scans.
    #[inline]
    pub(crate) fn resolve_stream<'a>(
        &self,
        path: &'a str,
        captured: &mut [(&'a str, bool); MAX_STREAM_PARAMS],
    ) -> StreamOutcome {
        let bytes = path.as_bytes();
        let mut pos = 0usize;
        let mut node_idx = 0usize;
        let mut param_count = 0usize;

        loop {
            // SAFETY: node indices come from `build` and stay in range.
            let node = unsafe { self.nodes.get_unchecked(node_idx) };
            if node.wildcard != INVALID_IDX {
                return StreamOutcome::Fallback;
            }
            let Some((seg, has_pct)) = next_seg(path, bytes, &mut pos) else {
                return if node.terminal != INVALID_IDX {
                    StreamOutcome::Hit {
                        route_idx: node.terminal,
                        param_count,
                    }
                } else {
                    StreamOutcome::Miss
                };
            };

            if let Some(child) = self.lookup_static_node(node, seg, has_pct) {
                if node.param_child != INVALID_IDX {
                    return StreamOutcome::Fallback;
                }
                node_idx = child as usize;
                continue;
            }

            if node.param_child != INVALID_IDX {
                if param_count < MAX_STREAM_PARAMS {
                    captured[param_count] = (seg, has_pct);
                    param_count += 1;
                    node_idx = node.param_child as usize;
                    continue;
                }
                return StreamOutcome::Fallback;
            }

            return StreamOutcome::Miss;
        }
    }

    pub(crate) fn resolve_segs(
        &self,
        mut node_idx: usize,
        have: &[&str],
        mut depth: usize,
    ) -> Option<u32> {
        loop {
            // SAFETY: node indices come from `build` and stay in range.
            let node = unsafe { self.nodes.get_unchecked(node_idx) };
            if depth == have.len() {
                if node.terminal != INVALID_IDX {
                    return Some(node.terminal);
                }
                if node.wildcard != INVALID_IDX {
                    return Some(node.wildcard);
                }
                return None;
            }

            if let Some(child) = self.lookup_static(node_idx, have[depth]) {
                if node.param_child == INVALID_IDX && node.wildcard == INVALID_IDX {
                    node_idx = child as usize;
                    depth += 1;
                    continue;
                }
                if let Some(found) = self.resolve_segs(child as usize, have, depth + 1) {
                    return Some(found);
                }
            }

            if node.param_child != INVALID_IDX {
                if node.wildcard == INVALID_IDX {
                    node_idx = node.param_child as usize;
                    depth += 1;
                    continue;
                }
                if let Some(found) = self.resolve_segs(node.param_child as usize, have, depth + 1) {
                    return Some(found);
                }
            }

            if node.wildcard != INVALID_IDX {
                return Some(node.wildcard);
            }

            return None;
        }
    }
}
