use lumivy_core::{computed, create_resource, signal, ResourceSetter, Scope};
use lumivy_view::{
    dyn_view, error_boundary, portal, render_into_buf, render_to_string, render_to_writer,
    suspense, suspense_resource, try_view, view, AttrValue, NodeRef, View,
};
use std::cell::Cell;
use std::rc::Rc;

fn my_badge(label: &str) -> View {
    view! { <span class="badge">{label}</span> }
}

fn my_card(children: View) -> View {
    view! { <div class="card">{children}</div> }
}

mod nested {
    use lumivy_view::{view, View};

    pub fn titled_box(title: &str, children: View) -> View {
        view! {
            <section class="box">
                <h3>{title}</h3>
                {children}
            </section>
        }
    }
}

#[allow(non_snake_case)]
fn Badge(label: &str) -> View {
    my_badge(label)
}

#[allow(non_snake_case)]
fn Card(children: View) -> View {
    my_card(children)
}

mod ui {
    use super::nested;
    use lumivy_view::View;

    #[allow(non_snake_case)]
    pub fn TitledBox(title: &str, children: View) -> View {
        nested::titled_box(title, children)
    }
}

#[test]
fn view_macro_emits_static_str_zero_alloc_variants() {
    let v = view! { <div class="a" class="b" disabled>"hello"</div> };
    let View::Element(e) = &v else {
        panic!("expected element");
    };
    assert!(matches!(e.attrs[0].1, AttrValue::StaticStr("a b")));
    assert!(matches!(e.attrs[1].1, AttrValue::StaticStr("")));
    assert!(matches!(e.children[0], View::StaticText("hello")));
    assert_eq!(
        render_to_string(&v),
        r#"<div class="a b" disabled="">hello</div>"#
    );
}

#[test]
fn reactive_class_toggle_and_inline_style_ssr_and_parity() {
    let active = signal(true);
    let count = signal(2i32);
    let big = computed(move || count.get() > 1);
    let opacity = signal("0.8".to_string());

    let v = view! {
        <div
            class="base"
            class:active={active}
            class:big={big}
            class:even={move || count.get() % 2 == 0}
            style="display:flex"
            style:opacity={opacity}
            style:color="red"
            style:font-weight={move || if active.get() { "700".into() } else { String::new() }}
        >
            "ok"
        </div>
    };

    let s1 = render_to_string(&v);
    assert_eq!(
        s1,
        r#"<div class="base active big even" style="display:flex;opacity:0.8;color:red;font-weight:700">ok</div>"#
    );

    let mut w = Vec::new();
    render_to_writer(&v, &mut w).unwrap();
    let mut b = String::new();
    render_into_buf(&v, &mut b);
    assert_eq!(s1.as_bytes(), w.as_slice());
    assert_eq!(s1, b);

    active.set(false);
    opacity.set(String::new());
    count.set(1);
    let s2 = render_to_string(&v);
    assert_eq!(
        s2,
        r#"<div class="base" style="display:flex;color:red">ok</div>"#
    );

    // Also test standalone dyn_classes/dyn_styles without static `class` / `style` attrs.
    let v_only = view! {
        <span class:on={active} style:width="10px">"x"</span>
    };
    assert_eq!(
        render_to_string(&v_only),
        r#"<span style="width:10px">x</span>"#
    );
    active.set(true);
    assert_eq!(
        render_to_string(&v_only),
        r#"<span class="on" style="width:10px">x</span>"#
    );
}

#[test]
fn node_ref_and_on_mount_wired_on_element() {
    let r1 = NodeRef::new();
    let r2 = NodeRef::new();
    let mounted = Rc::new(Cell::new(false));
    let m = mounted.clone();

    let v = view! {
        <div ref={r1.clone()} on:mount={move || m.set(true)}>
            <input node_ref={r2.clone()} />
        </div>
    };
    let View::Element(div) = v else {
        panic!("expected div");
    };
    assert!(div.node_ref.is_some());
    assert!(!r1.is_loaded());
    div.on_mount.as_ref().unwrap()();
    assert!(mounted.get());

    let View::Element(inp) = &div.children[0] else {
        panic!("expected input");
    };
    assert!(inp.node_ref.is_some());
}

#[test]
fn component_syntax_works_in_view_macro() {
    let v = view! {
        <Card>
            <Badge label="Neu" />
            <ui::TitledBox title="Info">
                <p>"Body"</p>
            </ui::TitledBox>
        </Card>
    };
    assert_eq!(
        render_to_string(&v),
        r#"<div class="card"><span class="badge">Neu</span><section class="box"><h3>Info</h3><p>Body</p></section></div>"#
    );
}

#[test]
fn suspense_resource_error_boundary_and_portal_ssr() {
    let loading = signal(true);
    let s = suspense(
        move || loading.get(),
        || view! { <span>"Laden..."</span> },
        || view! { <span>"Fertig"</span> },
    );
    assert_eq!(render_to_string(&s), "<span>Laden...</span>");
    loading.set(false);
    assert_eq!(render_to_string(&s), "<span>Fertig</span>");

    let scope = Scope::new();
    let setter_cell: Rc<Cell<Option<ResourceSetter<i32, &'static str>>>> = Rc::new(Cell::new(None));
    let sc = setter_cell.clone();
    let res = scope.run(|| create_resource(|| (), move |_, setter| sc.set(Some(setter))));
    let sr = suspense_resource(
        res,
        || view! { <p>"Loading"</p> },
        |e| view! { <p>"Err: "{e}</p> },
        |val| view! { <p>"Ok: "{val.to_string()}</p> },
    );
    assert_eq!(render_to_string(&sr), "<p>Loading</p>");
    setter_cell.get().unwrap().resolve(42);
    assert_eq!(render_to_string(&sr), "<p>Ok: 42</p>");
    setter_cell.get().unwrap().reject("boom");
    assert_eq!(render_to_string(&sr), "<p>Err: boom</p>");

    let eb = error_boundary(
        || -> View { panic!("kaputt") },
        |msg| view! { <div class="err">{msg}</div> },
    );
    assert_eq!(render_to_string(&eb), r#"<div class="err">kaputt</div>"#);

    let tv = try_view(Err::<View, _>("bad input"), |msg| {
        view! { <b>{msg}</b> }
    });
    assert_eq!(render_to_string(&tv), "<b>bad input</b>");

    let ok_flag = signal(false);
    let ebr = error_boundary(
        move || {
            if ok_flag.get() {
                Ok(view! { <p>"good"</p> })
            } else {
                Err("oops")
            }
        },
        |e| view! { <p>{e}</p> },
    );
    assert_eq!(render_to_string(&ebr), "<p>oops</p>");
    ok_flag.set(true);
    assert_eq!(render_to_string(&ebr), "<p>good</p>");

    let p = portal("#modal-root", view! { <dialog>"Hi"</dialog> });
    assert_eq!(render_to_string(&p), "", "the browser mounts it elsewhere");
    let _ = dyn_view(|| View::Empty);

    scope.dispose();
}

#[test]
fn lazy_views_preserve_scope_context_for_post_scope_ssr() {
    use lumivy_core::{provide_context, use_context};

    #[derive(Clone)]
    struct Tag(&'static str);

    let scope = Scope::new();
    let items = signal(vec![1u64]);
    let v = scope.run(|| {
        provide_context(Tag("ctx"));
        view! {
            <div>
                {dyn_view(|| {
                    let t = use_context::<Tag>().unwrap().0;
                    view! { <span>{t}</span> }
                })}
                {lumivy_view::show(|| true, || {
                    let t = use_context::<Tag>().unwrap().0;
                    view! { <b>{t}</b> }
                })}
                {lumivy_view::for_each(items, |&x| x, |_| {
                    let t = use_context::<Tag>().unwrap().0;
                    view! { <i>{t}</i> }
                })}
            </div>
        }
    });

    // `render_to_string` runs AFTER `scope.run(...)` returned: context still resolves!
    assert_eq!(
        render_to_string(&v),
        "<div><span>ctx</span><b>ctx</b><i>ctx</i></div>"
    );
    scope.dispose();
}
