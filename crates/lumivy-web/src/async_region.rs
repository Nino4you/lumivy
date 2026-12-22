//! Client side of async suspense boundaries.
//!
//! Fresh mounts show the fallback and run the boundary future on the client.
//! Hydration reuses streamed DOM: a keyed boundary whose chunk arrived is
//! rebuilt from its transferred value; one still waiting hydrates the
//! fallback and switches when the chunk is swapped in.

use crate::backend::{finish_region_update, DomBackend, NsGuard};
use crate::hydrate::hydrate_view;
use lumivy_core::{__hold_effects, Scope};
use lumivy_view::{AsyncSuspenseView, ViewThunk};
use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll};

struct Region<N> {
    scope: Option<Scope>,
    nodes: Vec<N>,
}

type Shared<N> = Rc<RefCell<Region<N>>>;

fn new_region<N>(scope: Option<Scope>, nodes: Vec<N>) -> Shared<N> {
    Rc::new(RefCell::new(Region { scope, nodes }))
}

fn take_region<B: DomBackend>(backend: &B, region: &Shared<B::Node>) {
    let (old_scope, old_nodes) = {
        let mut r = region.borrow_mut();
        (r.scope.take(), std::mem::take(&mut r.nodes))
    };
    if let Some(sc) = old_scope {
        sc.dispose_all();
    }
    for n in old_nodes {
        backend.remove_node(&n);
    }
}

/// Remove the region's current nodes when its owner goes away.
fn clean_on_dispose<B: DomBackend>(backend: &B, region: &Shared<B::Node>, owner: Scope) {
    let backend = backend.clone();
    let region = region.clone();
    owner.on_cleanup(move || take_region(&backend, &region));
}

struct ScopedFuture {
    scope: Scope,
    fut: Pin<Box<dyn Future<Output = ViewThunk>>>,
}

impl Future for ScopedFuture {
    type Output = ViewThunk;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.as_mut().get_mut();
        let fut = &mut this.fut;
        this.scope.run(|| fut.as_mut().poll(cx))
    }
}

fn replace<B: DomBackend>(
    backend: &B,
    region: &Shared<B::Node>,
    anchor: &B::Node,
    owner: Scope,
    sc: Scope,
    svg: bool,
    build: ViewThunk,
) {
    if owner.is_disposed() || !backend.has_parent(anchor) {
        sc.dispose_all();
        return;
    }
    let _ns = NsGuard::enter(backend, svg);
    take_region(backend, region);
    let view = sc.run(build);
    let nodes = __hold_effects(|| {
        let nodes = sc.run(|| backend.build_view(&view, sc));
        for n in &nodes {
            backend.insert_before_anchor(anchor, n, anchor);
        }
        nodes
    });
    finish_region_update(backend, anchor);
    let mut r = region.borrow_mut();
    r.scope = Some(sc);
    r.nodes = nodes;
}

fn spawn_resolve<B: DomBackend>(
    backend: &B,
    fut: Pin<Box<dyn Future<Output = ViewThunk>>>,
    region: Shared<B::Node>,
    anchor: B::Node,
    owner: Scope,
    svg: bool,
) {
    let sc = owner.child();
    let fut = ScopedFuture { scope: sc, fut };
    let b = backend.clone();
    let task = backend.spawn(Box::pin(async move {
        let thunk = fut.await;
        replace(&b, &region, &anchor, owner, sc, svg, thunk);
    }));
    owner.on_cleanup(move || task.abort());
}

/// Fresh mount: fallback now, resolved view when the future completes.
pub(crate) fn mount_async<B: DomBackend>(
    backend: &B,
    s: &AsyncSuspenseView,
    scope: Scope,
) -> Vec<B::Node> {
    let fb = scope.child();
    let fallback = fb.run(|| s.fallback());
    let mut nodes = fb.run(|| backend.build_view(&fallback, fb));
    let anchor = backend.create_text("");
    let region = new_region(Some(fb), nodes.clone());
    clean_on_dispose(backend, &region, scope);
    if let Some(fut) = s.__take_future() {
        spawn_resolve(
            backend,
            fut,
            region,
            anchor.clone(),
            scope,
            backend.svg_ns(),
        );
    }
    nodes.push(anchor);
    nodes
}

fn is_marker<B: DomBackend>(backend: &B, node: Option<&B::Node>, data: &str) -> bool {
    node.and_then(|n| backend.comment_data(n))
        .is_some_and(|d| d == data)
}

/// Remove the siblings after `cursor` up to (not including) `end`.
fn clear_until<B: DomBackend>(backend: &B, cursor: &mut Option<B::Node>, end: &B::Node) {
    while let Some(n) = cursor.clone() {
        if backend.same_node(&n, end) {
            break;
        }
        *cursor = backend.next_sibling(&n);
        backend.remove_node(&n);
    }
}

fn find_end<B: DomBackend>(backend: &B, from: Option<B::Node>, data: &str) -> Option<B::Node> {
    let mut cur = from;
    while let Some(n) = cur {
        if backend.comment_data(&n).is_some_and(|d| d == data) {
            return Some(n);
        }
        cur = backend.next_sibling(&n);
    }
    None
}

/// Hydrate `view` between `start` and `end` markers inside `parent`.
fn hydrate_between<B: DomBackend>(
    backend: &B,
    thunk: ViewThunk,
    parent: &B::Node,
    start: &B::Node,
    end: &B::Node,
    owner: Scope,
) -> (Scope, Vec<B::Node>) {
    let sc = owner.child();
    let view = sc.run(thunk);
    let mut cur = backend
        .next_sibling(start)
        .filter(|n| !backend.same_node(n, end));
    let nodes = __hold_effects(|| {
        sc.run(|| {
            if cur.is_none() {
                let nodes = backend.build_view(&view, sc);
                for n in &nodes {
                    backend.insert_before_in_parent(parent, n, Some(end));
                }
                nodes
            } else {
                hydrate_view(backend, &view, parent, &mut cur, sc)
            }
        })
    });
    clear_until(backend, &mut cur, end);
    backend.flush_mounts();
    (sc, nodes)
}

/// Hydrate an async boundary at `cursor`.
pub(crate) fn hydrate_async<B: DomBackend>(
    backend: &B,
    s: &AsyncSuspenseView,
    parent: &B::Node,
    cursor: &mut Option<B::Node>,
    scope: Scope,
) -> Vec<B::Node> {
    let label = s.label();
    let start_data = format!("lumivy:b:{label}");
    let end_data = format!("/lumivy:b:{label}");

    let start = cursor
        .clone()
        .filter(|_| is_marker(backend, cursor.as_ref(), &start_data));
    let end = start
        .as_ref()
        .and_then(|st| find_end(backend, backend.next_sibling(st), &end_data));
    let (Some(start), Some(end)) = (start, end) else {
        // No markers: plain SSR or a mismatch. Hydrate the fallback and load
        // on the client.
        let fb = scope.child();
        let fallback = fb.run(|| s.fallback());
        let mut nodes = fb.run(|| hydrate_view(backend, &fallback, parent, cursor, fb));
        let anchor = backend.create_text("");
        backend.insert_before_in_parent(parent, &anchor, cursor.as_ref());
        let region = new_region(Some(fb), nodes.clone());
        clean_on_dispose(backend, &region, scope);
        if let Some(fut) = s.__take_future() {
            spawn_resolve(
                backend,
                fut,
                region,
                anchor.clone(),
                scope,
                backend.svg_ns(),
            );
        }
        nodes.push(anchor);
        return nodes;
    };
    *cursor = backend.next_sibling(&end);

    if s.key().is_none() {
        // Without a transferred value the streamed HTML cannot be adopted:
        // drop the region and its markers so a late chunk cannot land here.
        let mut cur = backend.next_sibling(&start);
        clear_until(backend, &mut cur, &end);
        backend.remove_node(&start);
        let fb = scope.child();
        let fallback = fb.run(|| s.fallback());
        let nodes = fb.run(|| backend.build_view(&fallback, fb));
        for n in &nodes {
            backend.insert_before_in_parent(parent, n, Some(&end));
        }
        let anchor = backend.create_text("");
        backend.insert_before_in_parent(parent, &anchor, Some(&end));
        backend.remove_node(&end);
        let region = new_region(Some(fb), nodes.clone());
        clean_on_dispose(backend, &region, scope);
        if let Some(fut) = s.__take_future() {
            spawn_resolve(
                backend,
                fut,
                region,
                anchor.clone(),
                scope,
                backend.svg_ns(),
            );
        }
        let mut out = nodes;
        out.push(anchor);
        return out;
    }

    if let Some(thunk) = backend.chunk_value(&label).and_then(|raw| s.decode(&raw)) {
        let (sc, nodes) = hydrate_between(backend, thunk, parent, &start, &end, scope);
        let region = new_region(Some(sc), nodes.clone());
        clean_on_dispose(backend, &region, scope);
        let mut out = vec![start];
        out.extend(nodes);
        out.push(end);
        return out;
    }

    // The chunk has not arrived: hydrate the fallback, then adopt the chunk.
    let fb = scope.child();
    let fallback = fb.run(|| s.fallback());
    let mut cur = backend
        .next_sibling(&start)
        .filter(|n| !backend.same_node(n, &end));
    let nodes = fb.run(|| {
        if cur.is_none() {
            let nodes = backend.build_view(&fallback, fb);
            for n in &nodes {
                backend.insert_before_in_parent(parent, n, Some(&end));
            }
            nodes
        } else {
            hydrate_view(backend, &fallback, parent, &mut cur, fb)
        }
    });
    clear_until(backend, &mut cur, &end);
    let region = new_region(Some(fb), nodes.clone());
    clean_on_dispose(backend, &region, scope);

    let decode = s.__decoder();
    let future = s.__take_future();
    let b = backend.clone();
    let p = parent.clone();
    let (st, en) = (start.clone(), end.clone());
    let reg = region.clone();
    let svg = backend.svg_ns();
    let key = label.clone();
    backend.on_chunk(
        &key,
        Box::new(move || {
            if scope.is_disposed() {
                return;
            }
            let _ns = NsGuard::enter(&b, svg);
            // The swap already removed the fallback nodes.
            let old = reg.borrow_mut().scope.take();
            if let Some(sc) = old {
                sc.dispose_all();
            }
            reg.borrow_mut().nodes.clear();
            let thunk = b
                .chunk_value(&label)
                .and_then(|raw| decode.as_ref().and_then(|d| d(&raw)));
            match thunk {
                Some(thunk) => {
                    let (sc, nodes) = hydrate_between(&b, thunk, &p, &st, &en, scope);
                    let mut r = reg.borrow_mut();
                    r.scope = Some(sc);
                    r.nodes = nodes;
                }
                None => {
                    // Undecodable value: render on the client instead.
                    let mut cur = b.next_sibling(&st);
                    clear_until(&b, &mut cur, &en);
                    if let Some(fut) = future {
                        spawn_resolve(&b, fut, reg.clone(), en.clone(), scope, svg);
                    }
                }
            }
        }),
    );

    let mut out = vec![start];
    out.extend(nodes);
    out.push(end);
    out
}
