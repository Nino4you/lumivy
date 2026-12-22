//! Compile-error diagnostics for `view!`: void elements and duplicates.
#![cfg(not(miri))] // starts cargo, which Miri cannot

use lumivy_view::{el, render_to_string, view};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

const CASES: &[(&str, &str, &str)] = &[
    (
        "void_children",
        r##"view! { <br>"x"</br> }"##,
        "void element `<br>` cannot have children: write `<br />` and move the content outside",
    ),
    (
        "void_unclosed",
        r##"view! { <div><input type="text"><p>"a"</p></div> }"##,
        "void element `<input>` must be self-closed: end the tag with `/>`",
    ),
    (
        "void_unclosed_eof",
        r##"view! { <img src="a.png"> }"##,
        "void element `<img>` must be self-closed: end the tag with `/>`",
    ),
    (
        "dup_attr",
        r##"view! { <div id="a" id="b"></div> }"##,
        "duplicate attribute `id` on `<div>`",
    ),
    (
        "dup_attr_expr",
        r##"view! { <a href="/x" href={String::from("/y")}></a> }"##,
        "duplicate attribute `href` on `<a>`",
    ),
    (
        "dup_bare_attr",
        r##"view! { <input disabled disabled /> }"##,
        "duplicate attribute `disabled` on `<input>`",
    ),
    (
        "dup_class_toggle",
        r##"view! { <span class:on={true} class:on={false}></span> }"##,
        "duplicate `class:on` on `<span>`",
    ),
    (
        "dup_style_prop",
        r##"view! { <p style:color="red" style:color="blue"></p> }"##,
        "duplicate `style:color` on `<p>`",
    ),
    (
        "mismatch_plain",
        r##"view! { <div><p></div> }"##,
        "mismatched closing tag `</div>`, expected `</p>`",
    ),
    (
        "dup_class_expr",
        r##"view! { <p class={String::new()} class={String::new()}></p> }"##,
        "duplicate `class={..}` on `<p>`: use one expression, or `class:name={cond}` per toggled class",
    ),
    (
        "dup_class_expr_after_literal",
        r##"view! { <p class="pre" class={String::new()} class={String::new()}></p> }"##,
        "duplicate `class={..}` on `<p>`: use one expression, or `class:name={cond}` per toggled class",
    ),
    (
        "dup_bare_class",
        r##"view! { <p class class></p> }"##,
        "duplicate `class={..}` on `<p>`: use one expression, or `class:name={cond}` per toggled class",
    ),
    (
        "numeric_hex_attr",
        r##"view! { <div tabindex=0x10></div> }"##,
        "numeric attribute literals must be plain decimal (e.g. `0`, `1.5`); use \"...\" or {expr} for other forms",
    ),
    (
        "numeric_suffixed_attr",
        r##"view! { <div tabindex=1u8></div> }"##,
        "numeric attribute literals must be plain decimal (e.g. `0`, `1.5`); use \"...\" or {expr} for other forms",
    ),
    (
        "attr_unsupported_type",
        r##"view! { <p title={vec![1u8]}></p> }"##,
        "__lumivy_into_attr",
    ),
    (
        "bind_value_tag",
        r##"{ let s = lumivy_core::signal(String::new()); view! { <section bind:value={s}></section> } }"##,
        "`bind:value` is only supported on `<input>`, `<textarea>` and `<select>`, not `<section>`",
    ),
    (
        "bind_checked_tag",
        r##"{ let s = lumivy_core::signal(false); view! { <div bind:checked={s}></div> } }"##,
        "`bind:checked` is only supported on `<input type=\"checkbox\">`, not `<div>`",
    ),
    (
        "bind_checked_radio",
        r##"{ let s = lumivy_core::signal(false); view! { <input type="radio" bind:checked={s} /> } }"##,
        "`bind:checked` is only supported on `<input type=\"checkbox\">`",
    ),
    (
        "bind_unknown",
        r##"{ let s = lumivy_core::signal(false); view! { <input bind:open={s} /> } }"##,
        "unknown binding `bind:open`; supported bindings are `bind:value` and `bind:checked`",
    ),
    (
        "bind_textarea_children",
        r##"{ let s = lumivy_core::signal(String::new()); view! { <textarea bind:value={s}>"x"</textarea> } }"##,
        "`<textarea bind:value>` takes its content from the signal: remove the children",
    ),
    (
        "bind_value_dup",
        r##"{ let s = lumivy_core::signal(String::new()); view! { <input value="x" bind:value={s} /> } }"##,
        "duplicate attribute `value` on `<input>`",
    ),
    (
        "bind_missing_value",
        r##"view! { <input bind:value /> }"##,
        "expected `={signal}` after `bind:` name",
    ),
    (
        "bind_literal_value",
        r##"view! { <input bind:value="x" /> }"##,
        "expected `{signal}` after `=`",
    ),
    (
        "event_unknown",
        r##"view! { <button on:clik={|_| ()}></button> }"##,
        "unknown event `clik`: use a DOM event name such as `on:dragstart`, `on:contextmenu` or `on:keyup`, or a custom event name containing `-`; did you mean `on:click`?",
    ),
    (
        "event_transposed",
        r##"view! { <button on:clcik={|| ()}></button> }"##,
        "did you mean `on:click`?",
    ),
    (
        "event_click_arg",
        r##"view! { <button on:click={move |_| ()}></button> }"##,
        "Use `on:click={move || { ... }}`",
    ),
    (
        "event_input_no_arg",
        r##"view! { <input on:input={move || ()} /> }"##,
        "Use `on:input={move |value| { ... }}`",
    ),
    (
        "event_dup_generic",
        r##"view! { <div on:keyup={|_| ()} on:keyup={|_| ()}></div> }"##,
        "duplicate event handler on element",
    ),
    (
        "event_handler_wrong_arity",
        r##"view! { <div on:dragstart={|| ()}></div> }"##,
        "closure is expected to take 1 argument",
    ),
    (
        "bind_value_wrong_type",
        r##"{ let s = lumivy_core::signal(0i32); view! { <input bind:value={s} /> } }"##,
        "mismatched types",
    ),
    (
        "prop_unknown",
        r##"{ #[component] fn Tag(label: &str) -> View { view! { <b>{label}</b> } } view! { <Tag lable="x" label="y" /> } }"##,
        "`<Tag>` has no prop `lable`; did you mean `label`?",
    ),
    (
        "prop_unknown_list",
        r##"{ #[component] fn Tag(label: &str, size: u8) -> View { view! { <b>{label}{size}</b> } } view! { <Tag label="y" size=1 color="red" /> } }"##,
        "`<Tag>` has no prop `color`; its props are `label`, `size`",
    ),
    (
        "prop_missing",
        r##"{ #[component] fn Tag(label: &str, size: u8, #[prop(default)] on: bool) -> View { view! { <b class:on={on}>{label}{size}</b> } } view! { <Tag /> } }"##,
        "missing props `label`, `size` on `<Tag>`",
    ),
    (
        "prop_duplicate",
        r##"{ #[component] fn Tag(label: &str) -> View { view! { <b>{label}</b> } } view! { <Tag label="a" label="b" /> } }"##,
        "duplicate prop `label` on `<Tag>`",
    ),
    (
        "prop_type",
        r##"{ #[component] fn Tag(label: &str, size: u8) -> View { view! { <b>{label}{size}</b> } } view! { <Tag size="big" label="a" /> } }"##,
        "mismatched types",
    ),
    (
        "prop_no_children",
        r##"{ #[component] fn Tag(label: &str) -> View { view! { <b>{label}</b> } } view! { <Tag label="a">"x"</Tag> } }"##,
        "`<Tag>` takes no children; add a `children: View` parameter to the component",
    ),
    (
        "prop_children_missing",
        r##"{ #[component] fn Tag(children: View) -> View { view! { <b>{children}</b> } } view! { <Tag /> } }"##,
        "`<Tag>` needs children: write `<Tag>..</Tag>`",
    ),
    (
        "prop_children_twice",
        r##"{ #[component] fn Tag(children: View) -> View { view! { <b>{children}</b> } } view! { <Tag children={View::Empty}>"x"</Tag> } }"##,
        "`<Tag>` gets `children` twice",
    ),
    (
        "prop_optional_type",
        r##"{ #[component] fn Tag(#[prop(optional)] n: u8) -> View { view! { <b>{n}</b> } } }"##,
        "`#[prop(optional)]` needs the type `Option<..>`",
    ),
    (
        "prop_default_generic",
        r##"{ #[component] fn Tag<T: std::fmt::Display + 'static>(#[prop(default = 1)] n: T) -> View { view! { <b>{n}</b> } } }"##,
        "`#[prop(default = ..)]` cannot be used with a generic type",
    ),
    (
        "prop_attr_unknown",
        r##"{ #[component] fn Tag(#[prop(defualt)] n: u8) -> View { view! { <b>{n}</b> } } }"##,
        "expected `#[prop(default)]`, `#[prop(default = value)]`",
    ),
    (
        "component_lowercase",
        r##"{ #[component] fn tag() -> View { View::Empty } }"##,
        "component names start with an uppercase letter",
    ),
    (
        "positional_props_warn",
        r##"{ #[deny(deprecated)] { #[allow(non_snake_case)] fn Tag(a: &str, b: &str) -> View { view! { <b>{a}{b}</b> } } view! { <Tag a="x" b="y" /> } } }"##,
        "Put `#[component]` on the function",
    ),
];

/// (case, token whose last occurrence in the generated line 2 must carry the
/// diagnostic column). Short-format rustc output is `path:line:col: error: …`.
const SPAN_CASES: &[(&str, &str, usize)] = &[
    ("event_transposed", "clcik", 0),
    ("event_click_arg", "|_|", 0),
    ("dup_attr", "id=\"b\"", 0),
    ("void_children", "<br>", 1), // span is the tag name, after `<`
    ("dup_class_expr", "class={String::new()}", 0),
    ("dup_bare_class", "class", 0),
    ("attr_unsupported_type", "vec!", 0),
    ("numeric_hex_attr", "0x10", 0),
    ("numeric_suffixed_attr", "1u8", 0),
    ("prop_unknown", "lable", 0),
    ("prop_missing", "Tag", 0),
    ("prop_duplicate", "label=\"b\"", 0),
    ("prop_type", "\"big\"", 0),
    ("prop_optional_type", "u8", 0),
    ("positional_props_warn", "Tag", 0),
];

/// Builds a single scratch crate containing one binary per case and runs
/// `cargo check` on it, returning rustc's stderr. Calls are serialized and
/// share one crate/target directory so path dependencies compile once.
fn nested_cargo_check(cases: &[(&str, &str, &str)]) -> String {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());

    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("macro_diagnostics");
    let src = root.join("src");
    if src.exists() {
        fs::remove_dir_all(&src).expect("remove scratch src");
    }
    let bin_dir = src.join("bin");
    fs::create_dir_all(&bin_dir).expect("create src/bin");

    // Forward slashes: a Windows `\` would be a TOML escape.
    let manifest_dir = env!("CARGO_MANIFEST_DIR").replace('\\', "/");
    let cargo_toml = format!(
        "[package]\nname = \"diag\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n\n[dependencies]\nlumivy-view = {{ path = \"{manifest_dir}\" }}\nlumivy-core = {{ path = \"{manifest_dir}/../lumivy-core\" }}\n"
    );
    fs::write(root.join("Cargo.toml"), cargo_toml).expect("write Cargo.toml");

    for (name, body, _expected) in cases {
        let source = format!("#[allow(unused_imports)] use lumivy_view::{{component, view, View}};\nfn main() {{ let _ = {body}; }}\n");
        fs::write(bin_dir.join(format!("{name}.rs")), source).expect("write case");
    }

    let output = Command::new(env!("CARGO"))
        .args([
            "check",
            "--offline",
            "--bins",
            "--keep-going",
            "--message-format=short",
        ])
        .current_dir(&root)
        .env("CARGO_TARGET_DIR", root.join("target"))
        .env_remove("RUSTFLAGS")
        .output()
        .expect("run nested cargo check");

    // rustc prints `src\bin\..` on Windows; the cases match `src/bin/..`.
    let stderr = String::from_utf8_lossy(&output.stderr).replace("src\\bin\\", "src/bin/");
    assert!(
        !output.status.success(),
        "nested cargo check should fail\nstderr:\n{stderr}"
    );
    stderr
}

#[test]
fn view_macro_reports_exact_diagnostics() {
    let stderr = nested_cargo_check(CASES);

    for (name, _body, expected) in CASES {
        let prefix = format!("src/bin/{name}.rs:");
        let matching: Vec<&str> = stderr
            .lines()
            .filter(|line| line.starts_with(&prefix) && line.contains(expected))
            .collect();
        assert!(
            !matching.is_empty(),
            "case `{name}`: expected `{expected}`\nmatching lines:\n{}\nfull stderr:\n{stderr}",
            stderr
                .lines()
                .filter(|line| line.starts_with(&prefix))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }

    for (name, needle, offset) in SPAN_CASES {
        let body = CASES.iter().find(|(case, _, _)| case == name).map_or_else(
            || panic!("span case `{name}` not in CASES"),
            |(_, body, _)| body,
        );
        let generated_line = format!("fn main() {{ let _ = {body}; }}");
        let expected_col = generated_line
            .rfind(needle)
            .unwrap_or_else(|| panic!("needle `{needle}` not in generated line for `{name}`"))
            + 1
            + offset;
        let prefix = format!("src/bin/{name}.rs:");
        let cols: Vec<usize> = stderr
            .lines()
            .filter(|line| line.starts_with(&prefix))
            .filter_map(|line| line.strip_prefix(&prefix))
            .filter_map(|rest| rest.split(':').nth(1))
            .filter_map(|col| col.parse().ok())
            .collect();
        assert!(
            cols.contains(&expected_col),
            "case `{name}`: expected diagnostic at column {expected_col} (token `{needle}`)\n\
             got columns {cols:?}\nfull stderr:\n{stderr}"
        );
    }
}

#[test]
fn empty_explicit_close_on_void_is_still_accepted() {
    let v = view! { <div><br></br><input type="text"></input></div> };
    assert_eq!(
        render_to_string(&v),
        r#"<div><br><input type="text"></div>"#
    );
}

#[test]
fn self_closed_void_elements_compile() {
    let v = view! { <p><br/><hr/><img src="a.png"/><input type="text"/></p> };
    assert_eq!(
        render_to_string(&v),
        r#"<p><br><hr><img src="a.png"><input type="text"></p>"#
    );
}

#[test]
fn class_literals_still_merge() {
    let v = view! { <p class="a" class="b"></p> };
    assert_eq!(render_to_string(&v), r#"<p class="a b"></p>"#);
}

#[test]
fn same_attribute_on_nested_elements_is_fine() {
    let v = view! { <div id="a"><span id="b"></span></div> };
    assert_eq!(
        render_to_string(&v),
        r#"<div id="a"><span id="b"></span></div>"#
    );
}

#[test]
fn numeric_attribute_literals_become_static_text() {
    let v = view! { <input tabindex=0 cols=3 maxlength=-1 /> };
    assert_eq!(
        render_to_string(&v),
        r#"<input tabindex="0" cols="3" maxlength="-1">"#
    );
    let v = view! { <div data-x=1.5 style:opacity=0.5></div> };
    assert_eq!(
        render_to_string(&v),
        r#"<div data-x="1.5" style="opacity:0.5"></div>"#
    );
}

#[test]
fn class_literal_expr_and_toggle_merge_into_one_attribute() {
    let v = view! { <p class="a" class={String::from("b")} class:on={true}>"x"</p> };
    assert_eq!(render_to_string(&v), r#"<p class="a b on">x</p>"#);
}

#[test]
fn single_bare_class_still_compiles() {
    let v = view! { <p class>"x"</p> };
    assert_eq!(render_to_string(&v), r#"<p class="">x</p>"#);
}

#[test]
fn bool_class_expressions_and_raw_radio_type_are_rejected() {
    // (case, body, expected substring anywhere in the nested cargo stderr)
    const CASES2: &[(&str, &str, &str)] = &[
        (
            "class_bool_closure_with_lit",
            r##"{ let s = lumivy_core::signal(true); view! { <div class="base" class={move || s.get()}></div> } }"##,
            "ClassExprMustProduceText",
        ),
        (
            "class_bool_signal",
            r##"{ let s = lumivy_core::signal(true); view! { <div class={s}></div> } }"##,
            "ClassExprMustProduceText",
        ),
        (
            "class_bool_computed",
            r##"{ let s = lumivy_core::signal(true); let c = lumivy_core::computed(move || s.get()); view! { <div class={c}></div> } }"##,
            "ClassExprMustProduceText",
        ),
        (
            "class_bool_static",
            r##"view! { <div class={true}></div> }"##,
            "ClassExprMustProduceText",
        ),
        (
            "class_bool_closure_no_lit",
            r##"view! { <div class={|| false}></div> }"##,
            "ClassExprMustProduceText",
        ),
        (
            "bind_checked_raw_radio",
            r##"{ let s = lumivy_core::signal(false); view! { <input type=r#"radio"# bind:checked={s} /> } }"##,
            "`bind:checked` is only supported on `<input type=\"checkbox\">`",
        ),
    ];
    let stderr = nested_cargo_check(CASES2);
    for (name, _body, expected) in CASES2 {
        let prefix = format!("src/bin/{name}.rs:");
        let matching: Vec<&str> = stderr
            .lines()
            .filter(|line| line.starts_with(&prefix) && line.contains(expected))
            .collect();
        assert!(
            !matching.is_empty(),
            "case `{name}`: expected `{expected}` on a `{prefix}` line\nfull stderr:\n{stderr}"
        );
    }
}

#[test]
fn macro_void_list_matches_ssr() {
    for tag in [
        "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source",
        "track", "wbr",
    ] {
        assert_eq!(
            render_to_string(&el(tag).child("x").build()),
            format!("<{tag}>"),
            "tag {tag}"
        );
    }
}

#[test]
fn snapshot_get_in_view_emits_deprecation_warning() {
    const SNAP_CASES: &[(&str, &str, &str)] = &[
        (
            "snap_text",
            r##"{ #[deny(deprecated)] { let n = lumivy_core::signal(1); view! { <p>{n.get()}</p> } } }"##,
            "one-time snapshot",
        ),
        (
            "snap_attr",
            r##"{ #[deny(deprecated)] { let flag = lumivy_core::signal(true); view! { <button disabled={flag.get()}></button> } } }"##,
            "one-time snapshot",
        ),
        (
            "snap_class_toggle",
            r##"{ #[deny(deprecated)] { let flag = lumivy_core::signal(true); view! { <div class:on={flag.get()}></div> } } }"##,
            "one-time snapshot",
        ),
        (
            "snap_or_expr",
            r##"{ #[deny(deprecated)] { let a = lumivy_core::signal(true); let b = lumivy_core::signal(false); view! { <button disabled={a.get() || b.get()}></button> } } }"##,
            "one-time snapshot",
        ),
    ];
    let stderr = nested_cargo_check(SNAP_CASES);
    for (name, _body, expected) in SNAP_CASES {
        let prefix = format!("src/bin/{name}.rs:");
        let matching: Vec<&str> = stderr
            .lines()
            .filter(|line| line.starts_with(&prefix) && line.contains(expected))
            .collect();
        assert!(
            !matching.is_empty(),
            "case `{name}`: expected `{expected}` on a `{prefix}` line\nfull stderr:\n{stderr}"
        );
    }
}
