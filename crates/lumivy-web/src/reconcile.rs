use crate::backend::{finish_region_update, DomBackend, KeyMap, NsGuard, RowEntry};
use lumivy_core::{Effect, Scope};
use lumivy_view::{DynamicView, Key, KeyedListView, ShowView};
use std::cell::RefCell;
use std::rc::Rc;

pub(crate) fn mount_show<B: DomBackend>(backend: &B, sv: &ShowView, scope: Scope) -> Vec<B::Node> {
    let sv = sv.clone();
    let backend = backend.clone();
    let svg = backend.svg_ns();
    let anchor = backend.create_text("");
    let anchor_ref = anchor.clone();

    struct ShowState<N> {
        last_branch: Option<bool>,
        branch_scope: Option<Scope>,
        nodes: Vec<N>,
    }

    let state = Rc::new(RefCell::new(ShowState {
        last_branch: None,
        branch_scope: None,
        nodes: Vec::new(),
    }));
    let state_eff = state.clone();

    let _ = Effect::new_in(scope, move || {
        let _ns = NsGuard::enter(&backend, svg);
        let next = sv.eval_cond_tracked();
        let (old_scope, old_nodes) = {
            let mut st = state_eff.borrow_mut();
            if st.last_branch == Some(next) {
                return;
            }
            st.last_branch = Some(next);
            (st.branch_scope.take(), std::mem::take(&mut st.nodes))
        };

        if let Some(sc) = old_scope {
            sc.dispose_all();
        }
        for n in old_nodes {
            backend.remove_node(&n);
        }

        let next_scope = scope.child();
        let sub_view = next_scope.run(|| sv.build_branch(next));
        let new_nodes = next_scope.run(|| backend.build_view(&sub_view, next_scope));

        let attached = backend.has_parent(&anchor_ref);
        if attached {
            for n in &new_nodes {
                backend.insert_before_anchor(&anchor_ref, n, &anchor_ref);
            }
            finish_region_update(&backend, &anchor_ref);
        }

        let mut st = state_eff.borrow_mut();
        st.branch_scope = Some(next_scope);
        st.nodes = new_nodes;
    });

    let mut out = state.borrow().nodes.clone();
    out.push(anchor);
    out
}

pub(crate) fn mount_dynamic_view<B: DomBackend>(
    backend: &B,
    dv: &DynamicView,
    scope: Scope,
) -> Vec<B::Node> {
    let dv = dv.clone();
    let backend = backend.clone();
    let svg = backend.svg_ns();
    let anchor = backend.create_text("");
    let anchor_ref = anchor.clone();

    struct DynViewState<N> {
        branch_scope: Option<Scope>,
        nodes: Vec<N>,
    }

    let state = Rc::new(RefCell::new(DynViewState {
        branch_scope: None,
        nodes: Vec::new(),
    }));
    let state_eff = state.clone();

    let _ = Effect::new_in(scope, move || {
        let _ns = NsGuard::enter(&backend, svg);
        let (old_scope, old_nodes) = {
            let mut st = state_eff.borrow_mut();
            (st.branch_scope.take(), std::mem::take(&mut st.nodes))
        };

        if let Some(sc) = old_scope {
            sc.dispose_all();
        }
        for n in old_nodes {
            backend.remove_node(&n);
        }

        let next_scope = scope.child();
        let sub_view = next_scope.run(|| dv.build());
        let new_nodes = next_scope.run(|| backend.build_view(&sub_view, next_scope));

        if backend.has_parent(&anchor_ref) {
            for n in &new_nodes {
                backend.insert_before_anchor(&anchor_ref, n, &anchor_ref);
            }
            finish_region_update(&backend, &anchor_ref);
        }

        let mut st = state_eff.borrow_mut();
        st.branch_scope = Some(next_scope);
        st.nodes = new_nodes;
    });

    let mut out = state.borrow().nodes.clone();
    out.push(anchor);
    out
}

pub(crate) struct ListState<N> {
    pub(crate) rows: Vec<RowEntry<N>>,
    pub(crate) keys_buf: Vec<Key>,
}

fn compute_lis_flags(existing: &[(usize, usize)], plan_len: usize) -> Vec<bool> {
    let mut flags = vec![false; plan_len];
    if existing.is_empty() {
        return flags;
    }
    let mut tails: Vec<usize> = Vec::with_capacity(existing.len());
    let mut tail_pos: Vec<usize> = Vec::with_capacity(existing.len());
    let mut prev = vec![usize::MAX; existing.len()];

    for (ei, &(_, old_idx)) in existing.iter().enumerate() {
        let pos = tails.partition_point(|&v| v < old_idx);
        if pos > 0 {
            prev[ei] = tail_pos[pos - 1];
        }
        if pos == tails.len() {
            tails.push(old_idx);
            tail_pos.push(ei);
        } else {
            tails[pos] = old_idx;
            tail_pos[pos] = ei;
        }
    }

    let mut cur = *tail_pos.last().expect("existing non-empty");
    while cur != usize::MAX {
        flags[existing[cur].0] = true;
        cur = prev[cur];
    }
    flags
}

pub(crate) fn reconcile_keyed_rows<B: DomBackend>(
    backend: &B,
    kl: &KeyedListView,
    scope: Scope,
    anchor_ref: &B::Node,
    state_eff: &Rc<RefCell<ListState<B::Node>>>,
) {
    let (mut old_rows, mut keys_buf) = {
        let mut st = state_eff.borrow_mut();
        (
            std::mem::take(&mut st.rows),
            std::mem::take(&mut st.keys_buf),
        )
    };
    kl.keys_tracked(&mut keys_buf);

    // Fast path 1: clear all rows.
    if keys_buf.is_empty() {
        if !old_rows.is_empty() {
            for r in &old_rows {
                r.scope.dispose_all();
            }
            if backend.has_parent(anchor_ref) {
                backend.clear_list_nodes(&old_rows, anchor_ref);
            }
            old_rows.clear();
        }
        let mut st = state_eff.borrow_mut();
        st.rows = old_rows;
        st.keys_buf = keys_buf;
        return;
    }

    let old_len = old_rows.len();
    let new_len = keys_buf.len();

    // Trim matching prefix.
    let mut prefix = 0usize;
    while prefix < old_len && prefix < new_len && old_rows[prefix].key == keys_buf[prefix] {
        prefix += 1;
    }
    if prefix == old_len && prefix == new_len {
        let mut st = state_eff.borrow_mut();
        st.rows = old_rows;
        st.keys_buf = keys_buf;
        return;
    }

    // Trim matching suffix.
    let mut old_end = old_len;
    let mut new_end = new_len;
    while old_end > prefix && new_end > prefix && old_rows[old_end - 1].key == keys_buf[new_end - 1]
    {
        old_end -= 1;
        new_end -= 1;
    }

    // Fast path 2: pure delete (nothing inserted or reordered).
    if prefix == new_end && old_end > prefix {
        let mounted = backend.has_parent(anchor_ref);
        for old in old_rows.drain(prefix..old_end) {
            old.scope.dispose_all();
            if mounted {
                for n in old.nodes {
                    backend.remove_node(&n);
                }
            }
        }
        let mut st = state_eff.borrow_mut();
        st.rows = old_rows;
        st.keys_buf = keys_buf;
        return;
    }

    // Fast path 3: pure insert / append.
    if prefix == old_end && new_end > prefix {
        let mounted = backend.has_parent(anchor_ref);
        // Zero-alloc uniqueness check when keys are strictly ascending `Key::U64`;
        // falls back lazily to `FxHashSet` on any non-monotonic or string key.
        let mut prev_u64: Option<u64> = None;
        let mut mono_ok = true;
        for r in &old_rows {
            match r.key {
                Key::U64(v) if prev_u64.map_or(true, |p| v > p) => prev_u64 = Some(v),
                _ => {
                    mono_ok = false;
                    break;
                }
            }
        }
        let mut seen: Option<KeyMap> = if mono_ok {
            None
        } else {
            let mut s = KeyMap::with_capacity(new_len);
            for r in &old_rows {
                s.insert_if_absent(r.key.clone(), 0);
            }
            Some(s)
        };
        let mut new_entries = Vec::with_capacity(new_end - prefix);
        let frag = backend.begin_batch_fragment(mounted);
        for (i, k) in keys_buf[..new_end].iter().enumerate().skip(prefix) {
            let is_unique = if let Some(ref mut s) = seen {
                s.insert_if_absent(k.clone(), 0)
            } else {
                match *k {
                    Key::U64(v) if prev_u64.map_or(true, |p| v > p) => {
                        prev_u64 = Some(v);
                        true
                    }
                    _ => {
                        let mut s = KeyMap::with_capacity(new_len);
                        for r in &old_rows {
                            s.insert_if_absent(r.key.clone(), 0);
                        }
                        for prev_k in &keys_buf[prefix..i] {
                            s.insert_if_absent(prev_k.clone(), 0);
                        }
                        let ok = s.insert_if_absent(k.clone(), 0);
                        seen = Some(s);
                        ok
                    }
                }
            };
            if !is_unique {
                debug_assert!(false, "keyed_list/for_each: duplicate key");
                continue;
            }
            let row_scope = scope.child();
            let mut nodes = row_scope.run(|| {
                let row_view = kl.build_row_at(i);
                backend.build_row_for_batch(&row_view, row_scope, frag.as_ref())
            });
            if nodes.is_empty() {
                let placeholder = backend.create_text("");
                if let Some(ref f) = frag {
                    backend.append_to_batch_fragment(f, &placeholder);
                }
                nodes.push(placeholder);
            }
            new_entries.push(RowEntry {
                key: k.clone(),
                scope: row_scope,
                nodes,
            });
        }
        if mounted && !new_entries.is_empty() {
            let ref_node = if old_end < old_rows.len() {
                &old_rows[old_end].nodes[0]
            } else {
                anchor_ref
            };
            backend.commit_batch_fragment(frag, anchor_ref, ref_node, &new_entries);
        }
        let any_new = !new_entries.is_empty();
        if prefix == old_rows.len() {
            old_rows.extend(new_entries);
        } else {
            old_rows.splice(prefix..prefix, new_entries);
        }
        let mut st = state_eff.borrow_mut();
        st.rows = old_rows;
        st.keys_buf = keys_buf;
        drop(st);
        if mounted && any_new {
            finish_region_update(backend, anchor_ref);
        }
        return;
    }

    // Fast path 4: pure two-element swap (`old_rows[prefix]` <-> `old_rows[old_end - 1]`).
    let old_mid_len = old_end - prefix;
    let new_mid_len = new_end - prefix;
    if old_mid_len == new_mid_len
        && old_mid_len >= 2
        && old_rows[prefix].key == keys_buf[new_end - 1]
        && old_rows[old_end - 1].key == keys_buf[prefix]
        && old_rows[prefix + 1..old_end - 1]
            .iter()
            .zip(&keys_buf[prefix + 1..new_end - 1])
            .all(|(r, k)| r.key == *k)
    {
        if backend.has_parent(anchor_ref) {
            if old_mid_len == 2 {
                let target = &old_rows[prefix].nodes[0];
                for n in &old_rows[old_end - 1].nodes {
                    backend.insert_before_anchor(anchor_ref, n, target);
                }
            } else {
                let after_b = if old_end < old_rows.len() {
                    &old_rows[old_end].nodes[0]
                } else {
                    anchor_ref
                };
                for n in &old_rows[prefix].nodes {
                    backend.insert_before_anchor(anchor_ref, n, after_b);
                }
                let before_mid = &old_rows[prefix + 1].nodes[0];
                for n in &old_rows[old_end - 1].nodes {
                    backend.insert_before_anchor(anchor_ref, n, before_mid);
                }
            }
        }
        old_rows.swap(prefix, old_end - 1);
        let mut st = state_eff.borrow_mut();
        st.rows = old_rows;
        st.keys_buf = keys_buf;
        return;
    }

    // General middle diff: map only the mismatched middle slice.
    let suffix_rows = old_rows.split_off(old_end);
    let old_mid = old_rows.split_off(prefix);

    let mut seen = KeyMap::with_capacity(new_len);
    for r in &old_rows {
        seen.insert_if_absent(r.key.clone(), 0);
    }
    for r in &suffix_rows {
        seen.insert_if_absent(r.key.clone(), 0);
    }

    let mut old_mid_map = KeyMap::with_capacity(old_mid.len());
    let mut old_mid_opt: Vec<Option<RowEntry<B::Node>>> = Vec::with_capacity(old_mid.len());
    for (idx, row) in old_mid.into_iter().enumerate() {
        old_mid_map.insert_if_absent(row.key.clone(), idx);
        old_mid_opt.push(Some(row));
    }

    enum PendingRow<N> {
        Existing(RowEntry<N>),
        New { key: Key, list_idx: usize },
    }

    let mid_cap = new_end - prefix;
    let mut plan = Vec::with_capacity(mid_cap);
    let mut existing_pairs: Vec<(usize, usize)> = Vec::with_capacity(mid_cap);
    for (i, k) in keys_buf[..new_end].iter().enumerate().skip(prefix) {
        if !seen.insert_if_absent(k.clone(), 0) {
            debug_assert!(false, "keyed_list/for_each: duplicate key");
            continue;
        }
        if let Some(old_idx) = old_mid_map.get(k) {
            if let Some(existing) = old_mid_opt[old_idx].take() {
                let plan_idx = plan.len();
                existing_pairs.push((plan_idx, old_idx));
                plan.push(PendingRow::Existing(existing));
                continue;
            }
        }
        plan.push(PendingRow::New {
            key: k.clone(),
            list_idx: i,
        });
    }

    // Dispose deleted rows BEFORE moving/inserting DOM nodes so active
    // effects cannot touch detached nodes under `batch()`.
    for old in old_mid_opt.into_iter().flatten() {
        old.scope.dispose_all();
        for n in old.nodes {
            backend.remove_node(&n);
        }
    }

    let mounted = backend.has_parent(anchor_ref);
    let in_lis = if mounted {
        compute_lis_flags(&existing_pairs, plan.len())
    } else {
        Vec::new()
    };

    let mut cursor = if let Some(first_suffix) = suffix_rows.first() {
        first_suffix.nodes[0].clone()
    } else {
        anchor_ref.clone()
    };

    let mut mid_out: Vec<Option<RowEntry<B::Node>>> = Vec::with_capacity(plan.len());
    mid_out.resize_with(plan.len(), || None);
    let mut any_new = false;

    for (i, item) in plan.into_iter().enumerate().rev() {
        let entry = match item {
            PendingRow::Existing(row) => {
                if mounted {
                    if !in_lis[i] {
                        let last_node = row.nodes.last().expect("row always has >= 1 node");
                        if !backend.next_sibling_is(last_node, &cursor) {
                            for n in &row.nodes {
                                backend.insert_before_anchor(anchor_ref, n, &cursor);
                            }
                        }
                    }
                    cursor = row.nodes[0].clone();
                }
                row
            }
            PendingRow::New { key, list_idx } => {
                any_new = true;
                let row_scope = scope.child();
                let row_view = row_scope.run(|| kl.build_row_at(list_idx));
                let mut nodes = row_scope.run(|| backend.build_view(&row_view, row_scope));
                if nodes.is_empty() {
                    nodes.push(backend.create_text(""));
                }
                if mounted {
                    for n in &nodes {
                        backend.insert_before_anchor(anchor_ref, n, &cursor);
                    }
                    cursor = nodes[0].clone();
                }
                RowEntry {
                    key,
                    scope: row_scope,
                    nodes,
                }
            }
        };
        mid_out[i] = Some(entry);
    }

    old_rows.reserve(mid_out.len() + suffix_rows.len());
    old_rows.extend(mid_out.into_iter().flatten());
    old_rows.extend(suffix_rows);

    let mut st = state_eff.borrow_mut();
    st.rows = old_rows;
    st.keys_buf = keys_buf;
    drop(st);

    if mounted && any_new {
        finish_region_update(backend, anchor_ref);
    }
}

pub(crate) fn mount_keyed_list<B: DomBackend>(
    backend: &B,
    kl: &KeyedListView,
    scope: Scope,
) -> Vec<B::Node> {
    let kl = kl.clone();
    let backend = backend.clone();
    let svg = backend.svg_ns();
    let anchor = backend.create_text("");
    let anchor_ref = anchor.clone();

    let state: Rc<RefCell<ListState<B::Node>>> = Rc::new(RefCell::new(ListState {
        rows: Vec::new(),
        keys_buf: Vec::new(),
    }));
    let state_eff = state.clone();

    let _ = Effect::new_in(scope, move || {
        let _ns = NsGuard::enter(&backend, svg);
        reconcile_keyed_rows(&backend, &kl, scope, &anchor_ref, &state_eff);
    });

    let st = state.borrow();
    let mut out = Vec::with_capacity(st.rows.len() + 1);
    for row in &st.rows {
        out.extend(row.nodes.iter().cloned());
    }
    out.push(anchor);
    out
}
