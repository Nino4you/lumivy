# Page Title, Meta and Link Tags (`lumivy::head`)

Set what belongs in `<head>` from the view it describes. The same code runs on
the server, during hydration and on client navigation.

```rust
use lumivy::{head, render_page, view, View};

fn product_page(name: &str) -> View {
    head::title(format!("{name} | Shop"));
    head::meta("description", format!("Buy {name} online"));
    head::property("og:title", name);
    head::link("canonical", "https://shop.example/green-tea");
    view! { <h1>{name}</h1> }
}

let page = render_page(|| product_page("Green tea"));
assert!(page.head.contains("Green tea | Shop</title>"));
assert_eq!(page.body, "<h1>Green tea</h1>");
```

| Function | Tag |
| --- | --- |
| `head::title(text)` | `<title>` |
| `head::meta(name, content)` | `<meta name content>`: `description`, `robots`, `twitter:card` |
| `head::property(property, content)` | `<meta property content>`: `og:title`, `og:image` |
| `head::link(rel, href)` | `<link rel href>`: `canonical`, `next` |
| `head::link_with(rel, href, attrs)` | the same with more attributes, for example `hreflang` |

Values work like attributes: text, a `Signal`, a `Computed` or a closure. A
closure or signal updates only its own tag. `None` counts as not set; for a
closure that returns an `Option` use `AttrValue::dynamic_option`.

## Defaults and overrides

- A tag lasts as long as the view that set it: a component, a route page, a
  `show` or `dyn_view` branch.
- When several views set the same tag, the latest wins. When it goes away, the
  value before it returns.
- So set defaults at the start of the root component. Layouts and pages
  override them, because they are built later.
- Links are the same tag when `rel` and all extra attributes match. One
  `alternate` link per `hreflang` works.

Call the functions while the view is built, not in event handlers. To change a
tag later, pass a signal.

## On the server

`render_page(app)` returns `head` and `body`. Put `head` into your document and
do not write a second `<title>` there. `render_app` ignores the tags.

[`lumivy-axum`](axum.md) puts the tags into the page for you.

For streaming, `render_page_to_async_writer` passes the tags to a closure that
returns everything in front of the app:

```rust
use lumivy::{head, render_page_to_async_writer, view, with_ssr_scope, StreamOptions};
use lumivy::task::block_on;

let mut out = Vec::new();
with_ssr_scope(|| {
    head::title("Dashboard");
    let page = view! { <h1>"Dashboard"</h1> };
    let open = |head: &str| {
        format!("<!DOCTYPE html><html><head>{head}</head><body><div id=\"app\">")
    };
    let options = StreamOptions::with_client_swap();
    block_on(render_page_to_async_writer(&page, &mut out, options, open)).unwrap();
});
out.extend_from_slice(b"</div></body></html>");
```

The head is sent with the shell. Tags that a `suspense_future` or
`suspense_stream` view sets come too late for it and apply only in the browser.
Load data for the title and description before you render, otherwise link
previews and crawlers without JavaScript miss them.

Rendering by hand works too: call `head::to_html()` after the view is
rendered, inside the same `with_ssr_scope`.

## In the browser

Lumivy takes over matching tags that are already in `<head>` instead of adding
a second one. Tags from the server carry `data-lumivy-head` and are removed when
no view sets them any more. A tag you wrote into `index.html` gets its original
value back.

`<script>` tags are not covered. Put JSON-LD into the view with
`<script type="application/ld+json">`; search engines read it in the body too.

## In tests

`head::to_html()` returns the current tags in native tests as well. Use
`testing::mount` when a test opens and closes branches.
