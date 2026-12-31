//! Regions: nodes in front of an anchor that are replaced as one, together
//! with the scope that owns them. Shared by fresh mounts, hydration and
//! async boundaries, so all of them swap content the same way.

use crate::backend::{finish_region_update, DomBackend, NsGuard};
use lumivy_core::{Effect, Scope};
use lumivy_view::{DynamicView, ShowView, View};
use std::cell::RefCell;
use std::rc::Rc;

pub(crate) struct Region<N> {
    pub(crate) scope: Option<Scope>,
    pub(crate) nodes: Vec<N>,
}

pub(crate) type Shared<N> = Rc<RefCell<Region<N>>>;

pub(crate) fn new_region<N>(scope: Option<Scope>, nodes: Vec<N>) -> Shared<N> {
    Rc::new(RefCell::new(Region { scope, nodes }))
}

/// Dispose the current content and remove its nodes.
pub(crate) fn take_region<B: DomBackend>(backend: &B, region: &Shared<B::Node>) {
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

/// Replace the content with `build()` in a new child of `owner`. Before the
/// anchor is attached the nodes only go into `region`, for the caller to place.
fn rebuild<B: DomBackend>(
    backend: &B,
    region: &Shared<B::Node>,
    anchor: &B::Node,
    owner: Scope,
    build: &dyn Fn() -> View,
) {
    take_region(backend, region);
    let sc = owner.child();
    let view = sc.run(build);
    let nodes = sc.run(|| backend.build_view(&view, sc));
    if backend.has_parent(anchor) {
        for n in &nodes {
            backend.insert_before_anchor(anchor, n, anchor);
        }
        finish_region_update(backend, anchor);
    }
    let mut r = region.borrow_mut();
    r.scope = Some(sc);
    r.nodes = nodes;
}

/// Keep a `show` region on the branch of its condition. `last` is the branch
/// `region` already holds.
pub(crate) fn watch_show<B: DomBackend>(
    backend: &B,
    sv: &ShowView,
    region: &Shared<B::Node>,
    anchor: &B::Node,
    owner: Scope,
    mut last: Option<bool>,
) {
    let (backend, sv) = (backend.clone(), sv.clone());
    let (region, anchor) = (region.clone(), anchor.clone());
    let cleanup_backend = backend.clone();
    let cleanup_region = region.clone();
    owner.on_cleanup(move || take_region(&cleanup_backend, &cleanup_region));
    let svg = backend.svg_ns();
    let _ = Effect::new_in(owner, move || {
        let next = sv.eval_cond_tracked();
        if last == Some(next) {
            return;
        }
        last = Some(next);
        let _ns = NsGuard::enter(&backend, svg);
        rebuild(&backend, &region, &anchor, owner, &|| sv.build_branch(next));
    });
}

/// Rebuild a `dyn_view` region whenever its closure re-runs. `first` can take
/// over the initial run and fill `region` itself.
pub(crate) fn watch_dynamic<B: DomBackend>(
    backend: &B,
    dv: &DynamicView,
    region: &Shared<B::Node>,
    anchor: &B::Node,
    owner: Scope,
    mut first: Option<Box<dyn FnOnce()>>,
) {
    let (backend, dv) = (backend.clone(), dv.clone());
    let (region, anchor) = (region.clone(), anchor.clone());
    let cleanup_backend = backend.clone();
    let cleanup_region = region.clone();
    owner.on_cleanup(move || take_region(&cleanup_backend, &cleanup_region));
    let svg = backend.svg_ns();
    let _ = Effect::new_in(owner, move || {
        let _ns = NsGuard::enter(&backend, svg);
        match first.take() {
            Some(fill) => fill(),
            None => rebuild(&backend, &region, &anchor, owner, &|| dv.build()),
        }
    });
}

/// The region's nodes followed by its anchor.
pub(crate) fn region_nodes<N: Clone>(region: &Shared<N>, anchor: N) -> Vec<N> {
    let mut out = region.borrow().nodes.clone();
    out.push(anchor);
    out
}
