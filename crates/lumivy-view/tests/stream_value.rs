use lumivy_core::task::block_on;
use lumivy_view::{
    render_to_async_writer_with, render_to_string, suspense_stream, view, StreamOptions, View,
};

fn page() -> View {
    view! {
        <main>
            {suspense_stream(
                "user/42",
                async { "Ada \"<Lovelace>\"".to_string() },
                || view! { <p>"Laden"</p> },
                |name: String| view! { <h1>{name}</h1> },
            )}
        </main>
    }
}

#[test]
fn keyed_chunk_uses_key_and_carries_value() {
    let mut out = Vec::new();
    block_on(render_to_async_writer_with(
        &page(),
        &mut out,
        StreamOptions::with_client_swap(),
    ))
    .unwrap();
    let html = String::from_utf8(out).unwrap();
    assert!(
        html.starts_with(
            "<main><!--lumivy:b:~user_2f_42--><p>Laden</p><!--/lumivy:b:~user_2f_42--></main>"
        ),
        "{html}"
    );
    let chunk = concat!(
        r#"<template data-lumivy-chunk="~user_2f_42" data-lumivy-value=""#,
        r#"&quot;Ada \&quot;\u003cLovelace\u003e\&quot;&quot;""#,
        r#"><h1>Ada &quot;&lt;Lovelace&gt;&quot;</h1></template>"#
    );
    assert!(html.contains(chunk), "{html}");
    assert!(
        html.ends_with("<script>$lumivySwap(\"~user_2f_42\")</script>"),
        "{html}"
    );
    assert!(!html.contains("<Lovelace>"), "value and HTML are escaped");
}

#[test]
fn decoded_value_rebuilds_the_streamed_view() {
    let v = page();
    let View::Element(main) = &v else {
        panic!("main element")
    };
    let View::AsyncSuspense(s) = &main.children[0] else {
        panic!("boundary")
    };
    assert_eq!(s.key(), Some("~user_2f_42"));
    let thunk = s.decode("\"Grace\"").expect("decodes");
    assert_eq!(render_to_string(&thunk()), "<h1>Grace</h1>");
    assert!(s.decode("42").is_none(), "type mismatch");
}

#[test]
fn numeric_keys_do_not_collide_with_unkeyed_ids() {
    assert_eq!(label("7"), "~7");
}

fn label(key: &str) -> String {
    let v = suspense_stream(key, async { 1u8 }, || View::Empty, |_: u8| View::Empty);
    let View::AsyncSuspense(s) = &v else {
        panic!("boundary")
    };
    s.label()
}

#[test]
fn different_keys_never_share_a_label() {
    assert_eq!(label("user_4.a:b-c"), "user_4.a:b-c", "plain keys stay");
    assert_eq!(label("a b"), "~a_20_b");
    let keys = [
        "a b", "a_b", "a/b", "a\u{e4}b", "a_20_b", "~a b", "", "k", "7", "k7", "~7", "a  b", "_",
        " ",
    ];
    let labels: std::collections::HashSet<_> = keys.iter().map(|k| label(k)).collect();
    assert_eq!(labels.len(), keys.len(), "{labels:?}");
    for l in &labels {
        assert!(!l.contains(['"', '<', '>', ' ', '\\']), "{l}");
    }
}
