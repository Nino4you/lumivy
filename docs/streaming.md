# Async SSR Streaming (`lumivy-view`)

Lumivy can stream server-rendered HTML over a minimal, dependency-free async
writer. Suspense boundaries created with `suspense_future` render their fallback
in the first shell, and their resolved views arrive later as out-of-order
`<template>` chunks.

## API

- `suspense_future(future, fallback)` — creates a `View::AsyncSuspense` boundary
  driven by any `Future<Output = View>`. Synchronous SSR (`render_to_string`,
  `render_to_writer`) renders the fallback only; in the browser the future
  runs after mount and replaces the fallback.
- `suspense_stream(key, future, fallback, view)` — the same with data: the
  future returns a `Transfer` value that travels with the chunk, so the
  browser can hydrate the streamed markup (see below).
- `AsyncWrite` — minimal async byte sink with `poll_write` and `poll_flush`
  (mirrors the essential `tokio::io::AsyncWrite` methods). `Vec<u8>` implements
  it for buffered output and tests.
- `render_to_async_writer(&view, &mut writer).await` — writes and flushes the
  shell, then polls all pending boundary futures concurrently. Each resolved
  view is written and flushed as soon as its future completes.
- `render_to_async_writer_with(&view, &mut writer, options).await` — the same
  with `StreamOptions`. `StreamOptions::with_client_swap()` adds the inline
  swap helper, so the browser needs no other code.
  `StreamOptions::nonce(&nonce)` puts a CSP nonce on every inline script. Use
  a fresh random value per response.
- `render_page_to_async_writer(&view, &mut writer, options, open).await` —
  the same for a whole page: `open` receives the title and meta tags of the
  shell and returns the document up to the app container. See
  [head.md](head.md).

```rust
use lumivy::{render_to_async_writer, suspense_future, view};

let page = view! {
    <main>
        <h1>"Dashboard"</h1>
        {
            suspense_future(
                async { view! { <p class="ready">"Loaded"</p> } },
                || view! { <p class="loading">"Loading..."</p> },
            )
        }
    </main>
};

async fn respond(page: &lumivy::View) -> Vec<u8> {
    let mut out = Vec::new();
    render_to_async_writer(page, &mut out).await.unwrap();
    out
}
```

## Chunk protocol

The initial shell contains fallback markers:

```html
<!--lumivy:b:1--><p class="loading">Loading...</p><!--/lumivy:b:1-->
```

Each resolved boundary is streamed as a template chunk:

```html
<template data-lumivy-chunk="1"><p class="ready">Loaded</p></template>
```

A client runtime can replace the marked fallback range with the chunk's
template content. Chunks are emitted in completion order, not registration
order. The initial shell and every chunk are flushed separately, so a server
can start sending the fallback before slower futures resolve.

### Nested boundaries

A resolved chunk is rendered as a streaming shell again. A `suspense_future`
inside it keeps its own markers and fallback in the parent chunk and streams
its own chunk later. A nested chunk always follows its parent chunk.

### Client swap

`StreamOptions::with_client_swap()` writes `STREAM_SWAP_JS` once, before the
first chunk, and a call after every chunk:

```html
<template data-lumivy-chunk="1"><p class="ready">Loaded</p></template><script>$lumivySwap("1")</script>
```

`$lumivySwap(label)` replaces the nodes between the boundary markers with the
template content and removes the template. The markers stay, so hydration can
find the region later. To use your own client code instead, keep the default
options and include `STREAM_SWAP_JS` or an equivalent yourself.

```rust
use lumivy::{render_to_async_writer_with, StreamOptions, View};

async fn respond(page: &View) -> Vec<u8> {
    let mut out = Vec::new();
    render_to_async_writer_with(page, &mut out, StreamOptions::with_client_swap())
        .await
        .unwrap();
    out
}
```

## Hydrating streamed content

`suspense_stream(key, future, fallback, view)` is the hydratable boundary.
The future returns data (any `Transfer` type), and `view` turns the data into
markup on both sides:

```rust
use lumivy::{suspense_stream, view, View};

async fn load_names() -> Vec<String> {
    vec!["Ada".into(), "Grace".into()]
}

fn names() -> View {
    suspense_stream(
        "names",
        load_names(),
        || view! { <p class="loading">"Loading..."</p> },
        |names: Vec<String>| view! { <p>{names.join(", ")}</p> },
    )
}
```

The server streams the data with the chunk:

```html
<template data-lumivy-chunk="names" data-lumivy-value="[&quot;Ada&quot;,&quot;Grace&quot;]">...</template>
```

`$lumivySwap` stores the value. When the browser hydrates the page, each
boundary takes one of these paths:

| State in the page | Hydration |
| --- | --- |
| Chunk already swapped in | Decodes the value and hydrates the streamed markup in place. The future does not run. |
| Chunk still on its way | Hydrates the fallback and hydrates the content as soon as the chunk arrives. |
| No markers (plain SSR, client navigation) | Shows the fallback and runs the future in the browser. |

`suspense_future` boundaries have no key and no data. Since 0.3.0 the
browser runs their future after mount or hydration and replaces the fallback.
A region that a stream already swapped in is rebuilt on the client.

Keys must be unique on a page. Any string works: keys with characters outside
`[A-Za-z0-9_.:-]`, empty and all-digit keys are encoded, so two different keys
never share a label and none collides with the numeric labels of
`suspense_future`.

`render_to_string`, `render_to_writer` and synchronous SSR keep rendering the
fallback, so the same view tree works without async streaming.
