//! `<script>`, `<style>`, `<pre>` and `<textarea>` content in SSR.

use lumivy_core::signal;
use lumivy_view::{el, render_to_string, render_to_writer, show, text, view, View};

fn ssr(v: &View) -> String {
    let html = render_to_string(v);
    let mut out = Vec::new();
    render_to_writer(v, &mut out).unwrap();
    assert_eq!(html.as_bytes(), out);
    html
}

#[test]
fn style_and_script_text_is_not_escaped() {
    let css = view! { <style>".a > .b::after { content: \"&\" }"</style> };
    assert_eq!(
        ssr(&css),
        "<style>.a > .b::after { content: \"&\" }</style>"
    );
    let n = signal("1 < 2 && 'x'".to_string());
    let js = el("script")
        .attr("type", "module")
        .child(text("if ("))
        .child(n)
        .child(show(|| true, || text(") f()")))
        .build();
    assert_eq!(
        ssr(&js),
        "<script type=\"module\">if (1 < 2 && 'x') f()</script>"
    );
}

#[test]
fn text_cannot_close_its_raw_element() {
    // Split over two children, so neither one looks dangerous alone.
    let js = el("script")
        .child(text("let a = '</SCR"))
        .child(text("ipt><b>'; let b = '<!--'; let c = '</b>'"))
        .build();
    assert_eq!(
        ssr(&js),
        r"<script>let a = '\u003c/SCRipt><b>'; let b = '\u003c!--'; let c = '</b>'</script>"
    );
    let css = el("style").child(text("a{content:'</style>'}")).build();
    assert_eq!(ssr(&css), r"<style>a{content:'<\/style>'}</style>");
    assert_eq!(
        ssr(&el("script").child(text("a </")).build()),
        "<script>a </</script>"
    );
}

#[test]
fn a_leading_newline_survives_the_parser() {
    let pre = |s: &'static str| ssr(&el("pre").child(text(s)).build());
    assert_eq!(pre("\na"), "<pre>\n\na</pre>");
    assert_eq!(pre("a\n"), "<pre>a\n</pre>");
    let nested = el("pre")
        .attr("id", "x")
        .child(View::Empty)
        .child(View::Fragment(vec![text(""), text("\n<")]))
        .build();
    assert_eq!(ssr(&nested), "<pre id=\"x\">\n\n&lt;</pre>");
    let code = view! { <pre><code>"\na"</code></pre> };
    assert_eq!(ssr(&code), "<pre><code>\na</code></pre>");
    let area = el("textarea").child(text("\na")).build();
    assert_eq!(ssr(&area), "<textarea>\n\na</textarea>");
}

#[test]
fn integer_keys_need_no_suffix() {
    let v = lumivy_view::each([1, 2], |n| *n, |n| lumivy_view::text(n.to_string()));
    assert_eq!(lumivy_view::render_to_string(&v), "12");
    let rows = lumivy_core::signal(vec![-1i32, 5]);
    let v = lumivy_view::for_each(rows, |n| *n, |n| lumivy_view::text(n.to_string()));
    assert_eq!(lumivy_view::render_to_string(&v), "-15");
}
