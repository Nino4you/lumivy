# lumivy-core

Fine-grained reactivity — the zero-dependency performance core of Lumivy. Without a virtual DOM, an effect that reads a `Signal` subscribes to it directly, so only affected effects re-run (O(affected), not O(page)).

- **`Copy` handles**: `Signal<T>` and `Computed<T>` are `Copy` arena handles — no `.clone()` boilerplate in closures.
- **Glitch-free updates**: computeds recompute at most once per change and never see half-updated inputs, `batch()`, `untrack()`, zero-clone borrowed reads (`with` / `with_untracked`), and equality-guarded `set`.
- **Lifecycle & DI**: hierarchical `Scope` ownership (`on_cleanup`, `dispose`, `dispose_all`, `with_ssr_scope`) and `provide_context` / `use_context`.
- **Async data**: `create_resource` / `Resource<T, E>` with automatic stale-write protection (`ResourceSetter::is_stale`).

```rust
use lumivy_core::{signal, Effect};

let count = signal(0);
let seen = signal(String::new());
let _e = Effect::new(move || seen.set(count.get().to_string()));

count.set(41);
assert_eq!(seen.get(), "41");
```

See [`docs/reactivity.md`](../../docs/reactivity.md).

Licensed under the MIT License.
