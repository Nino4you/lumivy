# Lumivy Documentation

Lumivy is a design-agnostic, performance-first Rust web frontend framework.
There is no virtual DOM: each reactive text node or attribute binds a dedicated
effect, and server-side rendering (SSR) and WebAssembly DOM mounting/hydration
walk the same `View` tree.

## Guides

- [Coding agents](agents.md) — local project setup, offline recipes, JSON results and migration

- [Tutorial](tutorial.md) — Counter, components, `for_each`, Context, `Resource`, Routing, Dev-Server
- [Syntax guide](syntax.md) — `view!` children, attributes, events, `bind:`, lists, conditionals, components, `class:`/`style:`, builder, pitfalls, recipes (samples compiled as doctests)
- [Reactivity, Scope, Context & Resource](reactivity.md) — `Signal`, `Computed`, `Effect`, `Scope`, `provide_context`/`use_context`, `create_resource`
- [Views, `view!` Macro & SSR](views.md) — `view!`, `class:`/`style:`, `NodeRef`, `show`, `for_each`, `suspense`, `error_boundary`, `portal`, SSR
- [Async SSR Streaming](streaming.md) — `suspense_future`, `suspense_stream`, `AsyncWrite`, `render_to_async_writer`, chunk protocol, hydrating streamed content
- [Routing & SPA UI](routing.md) — `Route`, `Router`, navigation guards, `link`, `nav_link`, `router_view`, nested `Routes` with layouts
- [Title and Meta Tags](head.md) — `head::title`, `head::meta`, `head::link`, `render_page`, head tags with streaming
- [Server Functions](server-functions.md) — `server_fn!`, `ServerFns`, `Transfer`, `transfer!`
- [Serving with axum](axum.md) — `lumivy-axum`: streamed pages, server functions, files, middleware
- [Saving Data](mutations.md) — `mutation`, `optimistic`, rollback, `Resource::revalidate`
- [Forms and Validation](forms.md) — `Form`, `Field`, rules, server errors, forms without WASM
- [WASM, Hydration & Dev-Server](wasm-and-hydration.md) — `mount`, cursor `hydrate`, `NodeRef`, `Portal`, `lumivy-cli`, `[profile.wasm-release]`, `spawn_local`, `fetch_text`, `hot_signal`, `examples/fullstack-app`
- [Internationalization (`lumivy-i18n`)](i18n.md) — `Locale`, `I18n`, fallback lookup, `{name}` interpolation
- [Accessibility Primitives (`lumivy-a11y`)](a11y.md) — optional dialog focus trap, tabs and menu state machines
- [Lumivy Lens](lens.md) — update contracts (`testing::mount`, `assert_updates!`) traces of reactive work and Lens Doctor, which finds reactivity mistakes (`lens` feature)
- [Code Splitting & Lazy Loading](code-splitting.md) — `#[lazy]` functions, chunks loaded on demand, bundle budgets
- [Performance Budget & Benchmarks](perf-budget.md) — Measured `--release` baselines, invariants, regression gates
- [Local CI Checks](ci-local.md) — `fmt`, `clippy`, `test`, `wasm32` build checks
- [API Stability](stability.md) — stable and provisional API, versioning rules, plan for 1.0
- [Migration Guide](migration.md) — upgrade notes per release
- [Roadmap](ROADMAP.md) — Completed milestones and plans
