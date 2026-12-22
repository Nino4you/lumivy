# lumivy-macros

Zero-dependency declarative `view!` proc-macro for [Lumivy](../../README.md), compiling HTML-like syntax directly to `lumivy_view::View` trees without `syn` or `quote`.

Supports nested/void elements, fragments (`<>...</>`), single-eval `{expr}` via 4-tier autoref specialization, reactive `class:name={cond}` and `style:prop={val}` bindings, `ref={node_ref}` / `node_ref={node_ref}`, events (`on:mount`, `on:click`, `on:input`, `on:submit`, `on:change`, `on:keydown`, `on:blur`, `on:focus`), PascalCase `<Component>` syntax with named props (`#[component]`), and zero-alloc `StaticText`/`StaticStr` emission.

See [`docs/views.md`](../../docs/views.md).

Licensed under the MIT License.
