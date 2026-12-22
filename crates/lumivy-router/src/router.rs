#[cfg(target_arch = "wasm32")]
use crate::browser;
use crate::encoding::{parse_query, percent_decode_cow};
use crate::guard::{
    GuardDecision, GuardFn, Guards, NavOutcome, NavRequest, NavReset, NavState, Start,
    MAX_REDIRECTS,
};
use crate::nested::join;
use crate::route::{specificity_cmp, Route, StackSegs};
use crate::trie::{RouteTrie, StreamOutcome, MAX_STREAM_PARAMS};
use crate::Params;
use lumivy_core::{__building, computed, signal, untrack, Scope, Signal};
use lumivy_view::{dyn_view, el, View};
use std::borrow::Cow;
use std::cell::RefCell;
use std::mem::MaybeUninit;
use std::rc::Rc;

/// A route table. `resolve` returns the most specific matching pattern
/// (see `specificity_cmp`) + params.
///
/// Guards live behind `Rc<RefCell<_>>` so registration takes `&self` and
/// cloned `Router` handles (e.g. inside `link`/`nav_link`) share them.
#[derive(Clone)]
pub struct Router {
    routes: Rc<Vec<Route>>,
    trie: Rc<RouteTrie>,
    path_sig: Signal<String>,
    /// Same signal as [`Router::current`]. Writing it bypasses guards.
    #[deprecated(
        since = "0.4.0",
        note = "use `Router::current()` for reads and `navigate` for writes"
    )]
    pub current: Signal<String>,
    guards: Rc<RefCell<Guards>>,
    nav: Rc<NavState>,
    lazy_chunks: Rc<Vec<(String, String)>>,
}

impl Router {
    pub fn new(patterns: &[&str]) -> Self {
        Self::with_path(patterns, &current_browser_path())
    }

    /// Router starting at `initial` instead of the browser path (tests/SSR).
    pub fn with_path(patterns: &[&str], initial: &str) -> Self {
        let mut routes: Vec<Route> = patterns.iter().map(|p| Route::new(p)).collect();
        // Most specific first; stable sort keeps registration order on ties.
        routes.sort_by(|a, b| specificity_cmp(b, a));
        let trie = Rc::new(RouteTrie::build(&routes));
        let path_sig = signal(initial.to_string());
        #[allow(deprecated)]
        Self {
            routes: Rc::new(routes),
            trie,
            path_sig,
            current: path_sig,
            guards: Rc::new(RefCell::new(Guards::default())),
            nav: Rc::new(NavState::default()),
            lazy_chunks: Rc::new(Vec::new()),
        }
    }

    pub(crate) fn set_lazy_chunks(&mut self, chunks: Vec<(String, String)>) {
        self.lazy_chunks = Rc::new(chunks);
    }

    /// Chunk name of the lazy route matching `path`, if any.
    pub fn lazy_chunk(&self, path: &str) -> Option<&str> {
        if self.lazy_chunks.is_empty() {
            return None;
        }
        let pattern = self.match_pattern(path)?;
        self.lazy_chunks
            .iter()
            .find(|(p, _)| p == pattern)
            .map(|(_, chunk)| chunk.as_str())
    }

    fn preload_for(&self, path: &str) -> Option<String> {
        self.lazy_chunk(path).map(str::to_owned)
    }

    pub fn resolve(&self, path: &str) -> Option<(String, Params)> {
        let mut captured = [("", false); MAX_STREAM_PARAMS];
        match self.trie.resolve_stream(path, &mut captured) {
            StreamOutcome::Miss => None,
            StreamOutcome::Hit {
                route_idx,
                param_count,
            } => {
                let r = &self.routes[route_idx as usize];
                let params = if param_count == 0 {
                    Params::new()
                } else {
                    r.extract_params_captured(&captured[..param_count])
                };
                Some((r.pattern.clone(), params))
            }
            StreamOutcome::Fallback => {
                let segs = StackSegs::parse(path);
                let have = segs.as_slice();
                let route_idx = self.trie.resolve_segs(0, have, 0)?;
                let r = &self.routes[route_idx as usize];
                Some((r.pattern.clone(), r.extract_params(have)))
            }
        }
    }

    /// Zero-allocation pattern match: returns the winning route pattern without
    /// cloning the pattern string or allocating a `Params` map.
    #[inline]
    pub fn match_pattern(&self, path: &str) -> Option<&str> {
        let mut captured = [("", false); MAX_STREAM_PARAMS];
        match self.trie.resolve_stream(path, &mut captured) {
            StreamOutcome::Miss => None,
            StreamOutcome::Hit { route_idx, .. } => {
                Some(self.routes[route_idx as usize].pattern.as_str())
            }
            StreamOutcome::Fallback => {
                let segs = StackSegs::parse(path);
                let have = segs.as_slice();
                let route_idx = self.trie.resolve_segs(0, have, 0)?;
                Some(self.routes[route_idx as usize].pattern.as_str())
            }
        }
    }

    /// Zero-allocation parameterized route dispatch: invokes `f(pattern, params)`
    /// with borrowed parameter slices (percent-decoding only when `%` appears).
    #[inline]
    pub fn resolve_with<'a, R>(
        &'a self,
        path: &'a str,
        f: impl FnOnce(&'a str, &[(&'a str, Cow<'a, str>)]) -> R,
    ) -> Option<R> {
        let mut captured = [("", false); MAX_STREAM_PARAMS];
        match self.trie.resolve_stream(path, &mut captured) {
            StreamOutcome::Miss => None,
            StreamOutcome::Hit {
                route_idx,
                param_count,
            } => {
                let r = &self.routes[route_idx as usize];
                if param_count == 0 {
                    return Some(f(r.pattern.as_str(), &[]));
                }
                let mut stack_params: [MaybeUninit<(&'a str, Cow<'a, str>)>; MAX_STREAM_PARAMS] =
                    [const { MaybeUninit::uninit() }; MAX_STREAM_PARAMS];
                for i in 0..param_count {
                    let (raw, has_pct) = captured[i];
                    let val = if has_pct {
                        percent_decode_cow(raw)
                    } else {
                        Cow::Borrowed(raw)
                    };
                    stack_params[i].write((r.param_names[i].as_ref(), val));
                }
                struct DropParams<'a> {
                    buf: [MaybeUninit<(&'a str, Cow<'a, str>)>; MAX_STREAM_PARAMS],
                    len: usize,
                }
                impl Drop for DropParams<'_> {
                    fn drop(&mut self) {
                        for item in &mut self.buf[..self.len] {
                            // SAFETY: the first `len` slots are written and dropped only here.
                            unsafe { item.assume_init_drop() };
                        }
                    }
                }
                let guard = DropParams {
                    buf: stack_params,
                    len: param_count,
                };
                // SAFETY: the loop above wrote the first `param_count` slots.
                let slice = unsafe {
                    std::slice::from_raw_parts(
                        guard.buf.as_ptr() as *const (&'a str, Cow<'a, str>),
                        param_count,
                    )
                };
                Some(f(r.pattern.as_str(), slice))
            }
            StreamOutcome::Fallback => {
                let segs = StackSegs::parse(path);
                let have = segs.as_slice();
                let route_idx = self.trie.resolve_segs(0, have, 0)?;
                let r = &self.routes[route_idx as usize];
                Some(r.with_params(have, f))
            }
        }
    }

    /// Read-only handle to the current path. Reads through it subscribe
    /// like [`Signal::get`]; navigation is the only way to change it.
    #[inline]
    pub fn current(&self) -> CurrentPath {
        CurrentPath(self.path_sig)
    }

    /// Commit a planned navigation.
    pub(crate) fn set_path(&self, path: String) {
        if self.nav.start.replace(Start::Checked) == Start::Blocked {
            // The path can be the same one, allowed by now.
            self.path_sig.update(|p| *p = path);
        } else {
            self.path_sig.set(path);
        }
    }

    /// Resolve the current path without cloning the path string first.
    /// Subscribes if called inside an `Effect` or `Computed`. `None` while a
    /// guard blocks the start path.
    pub fn resolve_current(&self) -> Option<(String, Params)> {
        self.path_sig.with(|p| match self.nav.start.get() {
            Start::Blocked => None,
            _ => self.resolve(p),
        })
    }

    /// Run the guards for the start path, once. [`router_view`] and
    /// `routes_view` do this when they are created, so register guards before.
    /// Call it yourself only if you render without them.
    ///
    /// A redirect replaces the start path. If a guard blocks it, nothing
    /// matches until the next navigation and the 404 view shows. In SSR the
    /// guards run on the server: compare [`Router::path`] with the requested
    /// path to answer with an HTTP redirect.
    pub fn check_start(&self) -> NavOutcome {
        match self.nav.start.get() {
            Start::Pending => {}
            Start::Blocked => return NavOutcome::Blocked,
            _ => return NavOutcome::Allowed(self.path_sig.get_untracked()),
        }
        let path = self.path_sig.get_untracked();
        let out = untrack(|| self.plan("", &path));
        self.nav.start.set(match &out {
            NavOutcome::Allowed(end) if *end == path => Start::Checked,
            NavOutcome::Allowed(end) => {
                self.path_sig.set(end.clone());
                Start::Redirected
            }
            _ => Start::Blocked,
        });
        out
    }

    /// Register a global guard: runs for every hop of every attempt, in
    /// registration order, before any per-pattern guards. Takes `&self`.
    pub fn add_guard(&self, guard: impl Fn(&NavRequest<'_>) -> GuardDecision + 'static) {
        self.guards.borrow_mut().global.push(Rc::new(guard));
    }

    /// Register a guard for one route pattern; extra slashes do not matter.
    /// It runs when the target resolves to that pattern, after all global
    /// guards, in registration order. A pattern that is not in the route
    /// table never runs and is reported on the console.
    ///
    /// Guards decide what the browser shows. They do not protect data: check
    /// permissions on the server too.
    pub fn add_route_guard(
        &self,
        pattern: &str,
        guard: impl Fn(&NavRequest<'_>) -> GuardDecision + 'static,
    ) {
        let guard: GuardFn = Rc::new(guard);
        let wanted = join("", pattern);
        // Of equal patterns the first one wins, as in `resolve`.
        let route = self.routes.iter().find(|r| join("", &r.pattern) == wanted);
        let Some(route) = route else {
            return warn(&["Lumivy: no route `", pattern, "`, its guard never runs"].concat());
        };
        let mut guards = self.guards.borrow_mut();
        let list = guards.by_pattern.entry(route.pattern.clone());
        list.or_default().push(guard);
    }

    pub(crate) fn plan_navigate(&self, to: &str) -> NavOutcome {
        let from = self.path_sig.get_untracked();
        // Moving within the page shows nothing new.
        if without_hash(to).len() < to.len()
            && matches!(self.nav.start.get(), Start::Checked | Start::Redirected)
            && without_hash(to) == without_hash(&from)
        {
            return NavOutcome::Allowed(to.to_string());
        }
        self.plan(&from, to)
    }

    fn plan(&self, from: &str, to: &str) -> NavOutcome {
        if self.nav.navigating.get() {
            return NavOutcome::Blocked;
        }
        self.nav.navigating.set(true);
        let _reset = NavReset(&self.nav.navigating);
        let mut chain: Vec<String> = vec![to.to_string()];
        let mut target = to.to_string();
        loop {
            let (pattern, params) = match self.resolve(&target) {
                Some((p, params)) => (Some(p), params),
                None => (None, Params::new()),
            };
            let (global, routed) = {
                let guards = self.guards.borrow();
                let routed = pattern
                    .as_deref()
                    .and_then(|p| guards.by_pattern.get(p))
                    .cloned()
                    .unwrap_or_default();
                (guards.global.clone(), routed)
            };
            let query = parse_query(query_of(&target));
            let req = NavRequest {
                from,
                to: &target,
                pattern,
                params,
                query,
            };
            let mut redirect: Option<String> = None;
            for guard in global.iter().chain(routed.iter()) {
                match guard(&req) {
                    GuardDecision::Allow => {}
                    GuardDecision::Block => return NavOutcome::Blocked,
                    GuardDecision::Redirect(next) => {
                        redirect = Some(next);
                        break;
                    }
                }
            }
            match redirect {
                None => return NavOutcome::Allowed(target),
                Some(next) => {
                    if chain.contains(&next) || chain.len() > MAX_REDIRECTS {
                        return NavOutcome::RedirectLoop;
                    }
                    chain.push(next.clone());
                    target = next;
                }
            }
        }
    }

    /// Guarded navigation (memory mode): plan, then exactly one
    /// `current.set(final)` on `Allowed`.
    pub fn try_navigate(&self, to: &str) -> NavOutcome {
        match self.plan_navigate(to) {
            NavOutcome::Allowed(final_path) => {
                self.set_path(final_path.clone());
                NavOutcome::Allowed(final_path)
            }
            other => other,
        }
    }

    /// Navigate (memory mode), guarded: delegates to [`Router::try_navigate`].
    pub fn navigate(&self, path: &str) {
        let _ = self.try_navigate(path);
    }

    /// Navigate and add a browser history entry on `wasm32`; the current URL
    /// is replaced instead of added again. Scrolls to the top or to the `#hash`
    /// target, see [`Router::scroll_on_navigate`]. On native behaves
    /// identically to [`Router::navigate`].
    pub fn navigate_browser(&self, path: &str) {
        #[cfg(target_arch = "wasm32")]
        browser::navigate_browser(self, path);
        #[cfg(not(target_arch = "wasm32"))]
        self.navigate(path);
    }

    /// Follow the browser's back and forward buttons until `scope` is
    /// disposed. A blocked step returns to the entry it came from. No-op on
    /// non-`wasm32` targets.
    pub fn attach_popstate(&self, scope: Scope) {
        #[cfg(target_arch = "wasm32")]
        {
            self.check_start();
            if self.nav.start.get() == Start::Redirected {
                browser::replace_url(&self.path_sig.get_untracked());
            }
            let cb = browser::on_popstate(self.clone());
            scope.on_cleanup(move || {
                browser::listen(false, cb.as_ref());
                drop(cb);
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = scope;
    }

    /// Whether the browser starts new pages at the top and restores the old
    /// position on back and forward. On by default; affects the whole page.
    /// No-op on non-`wasm32` targets.
    pub fn scroll_on_navigate(&self, on: bool) {
        #[cfg(target_arch = "wasm32")]
        browser::set_scroll(on);
        #[cfg(not(target_arch = "wasm32"))]
        let _ = on;
    }

    /// Focus the first element matching `selector`, for example `"main"` or
    /// `"h1"`, after every page change, so screen readers announce the new
    /// page. Off by default. No-op on non-`wasm32` targets.
    pub fn focus_on_navigate(&self, selector: &str) {
        #[cfg(target_arch = "wasm32")]
        browser::set_focus(selector);
        #[cfg(not(target_arch = "wasm32"))]
        let _ = selector;
    }

    /// The current path with query and hash, tracked.
    pub fn path(&self) -> String {
        self.path_sig.get()
    }
}

fn warn(msg: &str) {
    #[cfg(target_arch = "wasm32")]
    browser::warn(msg);
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{msg}");
}

/// Split off everything from the first `#`, or from the first `?` or `#`.
fn cut(path: &str, query: bool) -> (&str, &str) {
    let end = path
        .bytes()
        .position(|b| b == b'#' || (query && b == b'?'))
        .unwrap_or(path.len());
    path.split_at_checked(end).unwrap_or((path, ""))
}

fn without_hash(path: &str) -> &str {
    cut(path, false).0
}

/// The query with its `?`.
fn query_of(path: &str) -> &str {
    cut(without_hash(path), true).1
}

/// The bare path without slashes at the end.
fn bare(path: &str) -> &str {
    let mut path = cut(path, true).0;
    while let Some(short) = path.strip_suffix('/') {
        path = short;
    }
    path
}

/// Whether `cur` shows the page `to` links to. Trailing slashes and the hash
/// do not matter, the query only if `to` has one.
fn is_page(cur: &str, to: &str) -> bool {
    let query = query_of(to);
    bare(cur) == bare(to) && (query.is_empty() || query_of(cur) == query)
}

/// Whether `cur` is `to` or lies below it.
fn is_below(cur: &str, to: &str) -> bool {
    bare(cur)
        .strip_prefix(bare(to))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// SPA anchor link: renders `<a href="{to}" data-lumivy-link="">{label}</a>` and
/// navigates via `router.navigate_browser(to)` on click (preventing full page reload in `lumivy-web`).
pub fn link(router: &Router, to: &str, label: impl Into<View>) -> View {
    let r = router.clone();
    let dest = to.to_string();
    let mut a = el("a").attr("href", to).attr("data-lumivy-link", "");
    if let Some(chunk) = router.preload_for(to) {
        a = a.attr("data-lumivy-preload", chunk);
    }
    a.on_click(move || r.navigate_browser(&dest))
        .child(label.into())
        .build()
}

/// Like [`link`], toggling `active_class` (and `aria-current="page"`) reactively
/// while the current page is `to`. Trailing slashes and the hash do not
/// matter, the query only if `to` has one.
pub fn nav_link(router: &Router, to: &str, active_class: &str, label: impl Into<View>) -> View {
    build_nav_link(router, to, active_class, label.into(), false)
}

/// Like [`nav_link`], also active on every page below `to`: a link to `/docs`
/// stays marked on `/docs/7`, there with `aria-current="true"`.
pub fn nav_link_prefix(
    router: &Router,
    to: &str,
    active_class: &str,
    label: impl Into<View>,
) -> View {
    build_nav_link(router, to, active_class, label.into(), true)
}

fn build_nav_link(
    router: &Router,
    to: &str,
    active_class: &str,
    label: View,
    prefix: bool,
) -> View {
    let r = router.clone();
    let dest = to.to_string();
    let target = dest.clone();
    let cur = router.path_sig;
    let current = computed(move || {
        cur.with(|p| {
            if is_page(p, &target) {
                "page"
            } else if prefix && is_below(p, &target) {
                "true"
            } else {
                ""
            }
        })
        .to_string()
    });
    let mut a = el("a").attr("href", to).attr("data-lumivy-link", "");
    if let Some(chunk) = router.preload_for(to) {
        a = a.attr("data-lumivy-preload", chunk);
    }
    a.attr("aria-current", current)
        .class_toggle(active_class, move || current.with(|c| !c.is_empty()))
        .on_click(move || r.navigate_browser(&dest))
        .child(label)
        .build()
}

/// Reactive route outlet: re-evaluates `render(router.resolve_current())` and
/// disposes the previous route's child [`Scope`] whenever the path or query
/// changes. A new `#hash` alone keeps the page. Runs the guards for the start
/// path first, see [`Router::check_start`].
pub fn router_view(
    router: &Router,
    render: impl Fn(Option<(String, Params)>) -> View + 'static,
) -> View {
    router.check_start();
    let r = router.clone();
    let key = r.clone();
    let page = computed(move || {
        key.path_sig.with(|p| {
            let blocked = key.nav.start.get() == Start::Blocked;
            (blocked, without_hash(p).to_string())
        })
    });
    dyn_view(move || {
        page.with(|_| ());
        let matched = untrack(|| __building(|| r.resolve_current()));
        render(matched)
    })
}

/// Read-only view of [`Router`]'s current path. `Copy`, same cost as a
/// [`Signal`] handle; it exposes reads only.
#[derive(Clone, Copy)]
pub struct CurrentPath(Signal<String>);

impl CurrentPath {
    /// Tracked clone of the path.
    #[inline]
    pub fn get(&self) -> String {
        self.0.get()
    }

    /// Untracked clone of the path (event handlers).
    #[inline]
    pub fn get_untracked(&self) -> String {
        self.0.get_untracked()
    }

    /// Tracked borrowed read, no clone.
    #[inline]
    pub fn with<R>(&self, f: impl FnOnce(&str) -> R) -> R {
        self.0.with(|p| f(p))
    }

    /// Untracked borrowed read, no clone.
    #[inline]
    pub fn with_untracked<R>(&self, f: impl FnOnce(&str) -> R) -> R {
        self.0.with_untracked(|p| f(p))
    }
}

/// In-memory history: perfect for tests, SSR, and embeddable apps.
/// `push` records the previous entry, `back` restores it.
#[derive(Clone, Copy)]
pub struct MemoryHistory {
    pub current: Signal<String>,
    stack: Signal<Vec<String>>,
}

impl MemoryHistory {
    pub fn new(initial: &str) -> Self {
        Self {
            current: signal(initial.to_string()),
            stack: signal(Vec::new()),
        }
    }

    /// Make `path` current and keep the previous entry for [`MemoryHistory::back`].
    pub fn push(&self, path: &str) {
        let prev = self.current.get_untracked();
        self.stack.update(|s| s.push(prev));
        self.current.set(path.to_string());
    }

    /// Return to the previous entry. No-op at the first entry.
    pub fn back(&self) {
        if self.stack.with_untracked(|s| s.is_empty()) {
            return;
        }
        let mut prev = None;
        self.stack.update(|s| prev = s.pop());
        if let Some(p) = prev {
            self.current.set(p);
        }
    }

    /// Whether [`MemoryHistory::back`] would change the current entry.
    pub fn can_go_back(&self) -> bool {
        self.stack.with(|s| !s.is_empty())
    }
}

#[cfg(target_arch = "wasm32")]
fn current_browser_path() -> String {
    browser::current_path()
}

#[cfg(not(target_arch = "wasm32"))]
fn current_browser_path() -> String {
    "/".to_string()
}
