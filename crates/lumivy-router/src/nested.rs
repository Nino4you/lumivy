//! Nested routes with shared layouts.
//!
//! A layout renders once for every path below it and shows the matched child
//! through its [`Outlet`]. Navigating between children keeps the layout (and
//! its state) mounted and re-renders only the level that changed.
//!
//! ```rust
//! use lumivy_router::{routes_view, Outlet, Routes};
//! use lumivy_view::{render_to_string, view};
//!
//! let routes = Routes::new()
//!     .route("/", |_| view! { <h1>"Start"</h1> })
//!     .layout(
//!         "/settings",
//!         |outlet: Outlet| view! { <section><nav>"Menu"</nav>{outlet}</section> },
//!         Routes::new()
//!             .route("", |_| view! { <p>"Overview"</p> })
//!             .route("users/:id", |p| view! { <p>"User " {p["id"].clone()}</p> }),
//!     )
//!     .fallback(|| view! { <h1>"404"</h1> });
//!
//! let router = routes.router_at("/settings/users/7");
//! let page = routes_view(&router, &routes);
//! assert_eq!(
//!     render_to_string(&page),
//!     "<section><nav>Menu</nav><p>User 7</p></section>"
//! );
//! ```

use crate::router::Router;
use crate::Params;
use lumivy_core::{__building, untrack, Computed};
use lumivy_view::{dyn_view, View};
use std::collections::BTreeSet;
use std::future::Future;
use std::rc::Rc;

type LeafFn = Rc<dyn Fn(Params) -> View>;
type LayoutFn = Rc<dyn Fn(Outlet) -> View>;

enum Entry {
    Leaf(LeafFn),
    Lazy { chunk: String, render: LeafFn },
    Layout(LayoutFn, Routes),
}

/// A route tree: pages, layouts with child routes, and an optional fallback.
#[derive(Clone, Default)]
pub struct Routes {
    entries: Vec<(String, Rc<Entry>)>,
    fallback: Option<Rc<dyn Fn() -> View>>,
}

impl Routes {
    pub fn new() -> Self {
        Self::default()
    }

    /// A page at `path`, relative to the enclosing layout. `""` is the
    /// layout's own path. The page receives the matched params.
    pub fn route(mut self, path: &str, page: impl Fn(Params) -> View + 'static) -> Self {
        self.entries
            .push((path.to_string(), Rc::new(Entry::Leaf(Rc::new(page)))));
        self
    }

    /// A page loaded from the `chunk` named in `lumivy build --split`.
    /// Renders directly when the future is ready on its first poll, otherwise
    /// shows `fallback` until it resolves. Links to the route carry
    /// `data-lumivy-preload="<chunk>"` and load the chunk on hover or when
    /// visible.
    pub fn lazy_route<F>(
        mut self,
        path: &str,
        chunk: &str,
        page: impl Fn(Params) -> F + 'static,
        fallback: impl Fn() -> View + 'static,
    ) -> Self
    where
        F: Future<Output = View> + 'static,
    {
        let fallback = Rc::new(fallback);
        let render: LeafFn = Rc::new(move |params| {
            let fallback = fallback.clone();
            lumivy_view::lazy_view(page(params), move || fallback())
        });
        self.entries.push((
            path.to_string(),
            Rc::new(Entry::Lazy {
                chunk: chunk.to_string(),
                render,
            }),
        ));
        self
    }

    /// A layout at `path` wrapping `children`. Render the child with the
    /// [`Outlet`] (`{outlet}` in `view!`).
    pub fn layout(
        mut self,
        path: &str,
        layout: impl Fn(Outlet) -> View + 'static,
        children: Routes,
    ) -> Self {
        self.entries.push((
            path.to_string(),
            Rc::new(Entry::Layout(Rc::new(layout), children)),
        ));
        self
    }

    /// View for paths that match no route (top level only).
    pub fn fallback(mut self, page: impl Fn() -> View + 'static) -> Self {
        self.fallback = Some(Rc::new(page));
        self
    }

    /// Full patterns of all pages, in definition order.
    pub fn patterns(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.flatten("", &mut Vec::new(), &mut |pattern, _| out.push(pattern));
        out
    }

    /// A [`Router`] over [`patterns`](Self::patterns) at the browser path
    /// (`/` on native targets).
    pub fn router(&self) -> Router {
        let p = self.patterns();
        let refs: Vec<&str> = p.iter().map(String::as_str).collect();
        let mut router = Router::new(&refs);
        router.set_lazy_chunks(self.lazy_chunks());
        router
    }

    /// A [`Router`] over [`patterns`](Self::patterns) starting at `path`
    /// (SSR and tests).
    pub fn router_at(&self, path: &str) -> Router {
        let p = self.patterns();
        let refs: Vec<&str> = p.iter().map(String::as_str).collect();
        let mut router = Router::with_path(&refs, path);
        router.set_lazy_chunks(self.lazy_chunks());
        router
    }

    /// Whether any route loads a lazy chunk.
    pub fn has_lazy(&self) -> bool {
        self.entries.iter().any(|(_, entry)| match &**entry {
            Entry::Lazy { .. } => true,
            Entry::Layout(_, children) => children.has_lazy(),
            Entry::Leaf(_) => false,
        })
    }

    fn lazy_chunks(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        self.flatten("", &mut Vec::new(), &mut |pattern, chain| {
            if seen.contains(&pattern) {
                return;
            }
            if let Some(Entry::Lazy { chunk, .. }) = chain.last().map(|e| &**e) {
                out.push((pattern.clone(), chunk.clone()));
            }
            seen.insert(pattern);
        });
        out
    }

    fn flatten(
        &self,
        base: &str,
        chain: &mut Vec<Rc<Entry>>,
        out: &mut dyn FnMut(String, Vec<Rc<Entry>>),
    ) {
        for (path, entry) in &self.entries {
            let full = join(base, path);
            chain.push(entry.clone());
            match &**entry {
                Entry::Leaf(_) | Entry::Lazy { .. } => out(full, chain.clone()),
                Entry::Layout(_, children) => children.flatten(&full, chain, out),
            }
            chain.pop();
        }
    }
}

pub(crate) fn join(base: &str, path: &str) -> String {
    let mut out = String::from("/");
    for seg in base.split('/').chain(path.split('/')) {
        if seg.is_empty() {
            continue;
        }
        if out.len() > 1 {
            out.push('/');
        }
        out.push_str(seg);
    }
    out
}

struct Table {
    // Pattern and entry chain per page.
    pages: Vec<(String, Vec<Rc<Entry>>)>,
    fallback: Option<Rc<dyn Fn() -> View>>,
}

/// The matched page index and its params.
type Active = Computed<Option<(usize, Params)>>;

/// Placeholder for the child route inside a layout.
#[derive(Clone)]
pub struct Outlet {
    table: Rc<Table>,
    active: Active,
    depth: usize,
}

impl Outlet {
    /// The view of the matched child route.
    pub fn view(&self) -> View {
        level(self.table.clone(), self.active, self.depth)
    }

    /// Params of the matched route, tracked when read in a reactive context.
    pub fn params(&self) -> Params {
        self.active
            .get()
            .map(|(_, params)| params)
            .unwrap_or_default()
    }
}

impl From<Outlet> for View {
    fn from(o: Outlet) -> View {
        o.view()
    }
}

/// Key of the node shown at one depth: the page index plus params for a
/// page, the layout identity for a layout.
#[derive(Clone, PartialEq)]
enum LevelKey {
    None,
    Page(usize, Params),
    Layout(usize),
}

fn level(table: Rc<Table>, active: Active, depth: usize) -> View {
    let t = table.clone();
    let key = Computed::new(move || match active.get() {
        None => LevelKey::None,
        Some((page, params)) => {
            let chain = &t.pages[page].1;
            match chain.get(depth).map(|e| &**e) {
                None => LevelKey::None,
                Some(Entry::Leaf(_) | Entry::Lazy { .. }) => LevelKey::Page(page, params),
                Some(Entry::Layout(..)) => {
                    LevelKey::Layout(Rc::as_ptr(&chain[depth]) as *const () as usize)
                }
            }
        }
    });
    dyn_view(move || {
        let k = key.get();
        let page = || match k {
            LevelKey::None if depth == 0 => table.fallback.as_ref().map_or(View::Empty, |f| f()),
            LevelKey::None => View::Empty,
            LevelKey::Page(page, params) => match table.pages[page].1.get(depth).map(|e| &**e) {
                Some(Entry::Leaf(render)) => render(params),
                Some(Entry::Lazy { chunk, render }) => {
                    let page = render(params);
                    lumivy_view::el("lumivy-route")
                        .attr("data-lumivy-preload", chunk.as_str())
                        .attr("style", "display:contents")
                        .child(page)
                        .build()
                }
                _ => View::Empty,
            },
            LevelKey::Layout(_) => {
                let Some((page, _)) = active.get_untracked() else {
                    return View::Empty;
                };
                match table.pages[page].1.get(depth).map(|e| &**e) {
                    Some(Entry::Layout(render, _)) => render(Outlet {
                        table: table.clone(),
                        active,
                        depth: depth + 1,
                    }),
                    _ => View::Empty,
                }
            }
        };
        untrack(|| __building(page))
    })
}

/// Render `routes` for the current path of `router`. Layouts stay mounted
/// while the path stays below them. Runs the guards for the start path first,
/// see [`Router::check_start`].
pub fn routes_view(router: &Router, routes: &Routes) -> View {
    let mut pages = Vec::new();
    routes.flatten("", &mut Vec::new(), &mut |pattern, chain| {
        pages.push((pattern, chain))
    });
    let table = Rc::new(Table {
        pages,
        fallback: routes.fallback.clone(),
    });
    router.check_start();
    let r = router.clone();
    let t = table.clone();
    let active: Active = Computed::new(move || {
        let (pattern, params) = r.resolve_current()?;
        let idx = t.pages.iter().position(|(p, _)| *p == pattern)?;
        Some((idx, params))
    });
    level(table, active, 0)
}
