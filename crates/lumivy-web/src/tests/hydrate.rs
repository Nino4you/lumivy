use super::mock_dom::MockDom;
use crate::backend::DomBackend;
use crate::hydrate::hydrate_view;
use lumivy_core::{signal, Scope};
use lumivy_view::{dyn_view, el, portal, render_to_string, show, view, NodeRef, View};

#[test]
fn hydrate_reuses_existing_ssr_dom_without_recreating_elements() {
    let count = signal(5i32);
    let active = signal(false);
    let shown = signal(true);
    let clicks = signal(0u32);
    let nr = NodeRef::new();

    let (dom, root) = MockDom::new();
    // Pre-populate MockDom simulating parsed SSR HTML:
    // <div>prefix: 5<button>Go</button><p>visible</p></div>
    let ssr_div = dom.alloc_el("div".into());
    let ssr_merged_text = dom.alloc_text("prefix: 5".into());
    let ssr_btn = dom.alloc_el("button".into());
    let ssr_btn_text = dom.alloc_text("Go".into());
    let ssr_p = dom.alloc_el("p".into());
    let ssr_p_text = dom.alloc_text("visible".into());

    dom.append_to_root(&ssr_btn, vec![ssr_btn_text]);
    dom.append_to_root(&ssr_p, vec![ssr_p_text]);
    dom.append_to_root(
        &ssr_div,
        vec![ssr_merged_text, ssr_btn.clone(), ssr_p.clone()],
    );
    dom.append_to_root(&root, vec![ssr_div.clone()]);

    let elements_before = dom.state.borrow().ops.elements;

    let tree = view! {
        <div ref={nr.clone()} class:active={active} style:opacity="1">
            "prefix: " {count}
            <button on:click={move || clicks.update(|n| *n += 1)}>"Go"</button>
            {show(move || shown.get(), || view! { <p>"visible"</p> })}
        </div>
    };

    let scope = Scope::new();
    let mut cursor = dom.first_child(&root);
    scope.run(|| {
        let _ = hydrate_view(&dom, &tree, &root, &mut cursor, scope);
    });
    dom.flush_mounts();

    // Zero new element nodes created during hydration!
    assert_eq!(dom.state.borrow().ops.elements, elements_before);
    assert!(nr.is_loaded());
    assert_eq!(
        dom.render_native(&root),
        r#"<div style="opacity:1">prefix: 5<button>Go</button><p>visible</p></div>"#
    );

    // Existing nodes react to signals and clicks!
    count.set(99);
    active.set(true);
    dom.click(&ssr_btn);
    assert_eq!(clicks.get_untracked(), 1);
    assert_eq!(
        dom.render_native(&root),
        r#"<div class="active" style="opacity:1">prefix: 99<button>Go</button><p>visible</p></div>"#
    );

    // Existing <p> inside Show is removed when toggled false.
    shown.set(false);
    assert_eq!(
        dom.render_native(&root),
        r#"<div class="active" style="opacity:1">prefix: 99<button>Go</button></div>"#
    );

    scope.dispose();
    assert!(!nr.is_loaded());
}

#[test]
fn hydrate_textarea_value_text_node_not_duplicated() {
    // SSR for a bound textarea value is "<textarea>\nAda</textarea>";
    // a browser parser strips the leading newline, leaving a single
    // text node "Ada". The view has no children, so hydration must
    // leave that node in place and keep the cursor aligned for the
    // following sibling.
    let draft = signal("Ada".to_string());
    let (dom, root) = MockDom::new();
    let ssr_area = dom.alloc_el("textarea".into());
    let ssr_text = dom.alloc_text("Ada".into());
    let ssr_p = dom.alloc_el("p".into());
    let ssr_p_text = dom.alloc_text("after".into());
    dom.append_to_root(&ssr_area, vec![ssr_text]);
    dom.append_to_root(&ssr_p, vec![ssr_p_text]);
    dom.append_to_root(&root, vec![ssr_area.clone(), ssr_p.clone()]);

    let nodes_before = dom.state.borrow().nodes.len();
    let elements_before = dom.state.borrow().ops.elements;

    let tree = View::Fragment(vec![
        el("textarea").bind_value(draft).build(),
        el("p").child("after").build(),
    ]);
    let scope = Scope::new();
    let mut cursor = dom.first_child(&root);
    scope.run(|| {
        let _ = hydrate_view(&dom, &tree, &root, &mut cursor, scope);
    });
    dom.flush_mounts();

    assert_eq!(dom.state.borrow().nodes.len(), nodes_before);
    assert_eq!(dom.state.borrow().ops.elements, elements_before);
    assert_eq!(
        dom.render_native(&root),
        "<textarea>Ada</textarea><p>after</p>"
    );
    scope.dispose();

    // Value attribute plus one static child: SSR "<textarea>\nab</textarea>"
    // parses to a single "ab" text node, adopted whole by the child.
    let (dom, root) = MockDom::new();
    let ssr_area = dom.alloc_el("textarea".into());
    let ssr_text = dom.alloc_text("ab".into());
    dom.append_to_root(&ssr_area, vec![ssr_text]);
    dom.append_to_root(&root, vec![ssr_area.clone()]);
    let nodes_before = dom.state.borrow().nodes.len();

    let tree = el("textarea").attr("value", "a").child("b").build();
    let scope = Scope::new();
    let mut cursor = dom.first_child(&root);
    scope.run(|| {
        let _ = hydrate_view(&dom, &tree, &root, &mut cursor, scope);
    });
    dom.flush_mounts();

    // One extra node: the split-off remainder adopted by the child.
    assert_eq!(dom.state.borrow().nodes.len(), nodes_before + 1);
    assert_eq!(dom.render_native(&root), "<textarea>ab</textarea>");
    scope.dispose();

    // Value plus two static children: SSR "<textarea>\nabc</textarea>"
    // parses to one "abc" node; hydration splits off the value prefix
    // and each child adopts only its own text (no duplication).
    let (dom, root) = MockDom::new();
    let ssr_area = dom.alloc_el("textarea".into());
    let ssr_text = dom.alloc_text("abc".into());
    dom.append_to_root(&ssr_area, vec![ssr_text]);
    dom.append_to_root(&root, vec![ssr_area.clone()]);
    let nodes_before = dom.state.borrow().nodes.len();

    let tree = el("textarea")
        .attr("value", "a")
        .child("b")
        .child("c")
        .build();
    let scope = Scope::new();
    let mut cursor = dom.first_child(&root);
    scope.run(|| {
        let _ = hydrate_view(&dom, &tree, &root, &mut cursor, scope);
    });
    dom.flush_mounts();

    // Two extra nodes: value-prefix split + child text split.
    assert_eq!(dom.state.borrow().nodes.len(), nodes_before + 2);
    assert_eq!(dom.render_native(&root), "<textarea>abc</textarea>");
    scope.dispose();

    // Value followed by a non-text child: SSR
    // "<textarea>\na<em>x</em></textarea>" parses to text "a" + <em>.
    // The value prefix consumes the whole text node, so hydration
    // must advance past it (untouched) and adopt the <em> in place.
    let (dom, root) = MockDom::new();
    let ssr_area = dom.alloc_el("textarea".into());
    let ssr_text = dom.alloc_text("a".into());
    let ssr_em = dom.alloc_el("em".into());
    let ssr_em_text = dom.alloc_text("x".into());
    dom.append_to_root(&ssr_em, vec![ssr_em_text]);
    dom.append_to_root(&ssr_area, vec![ssr_text, ssr_em.clone()]);
    dom.append_to_root(&root, vec![ssr_area.clone()]);
    let nodes_before = dom.state.borrow().nodes.len();
    let elements_before = dom.state.borrow().ops.elements;

    let tree = el("textarea")
        .attr("value", "a")
        .child(el("em").child("x"))
        .build();
    let scope = Scope::new();
    let mut cursor = dom.first_child(&root);
    scope.run(|| {
        let _ = hydrate_view(&dom, &tree, &root, &mut cursor, scope);
    });
    dom.flush_mounts();

    assert_eq!(dom.state.borrow().nodes.len(), nodes_before);
    assert_eq!(dom.state.borrow().ops.elements, elements_before);
    assert_eq!(dom.render_native(&root), "<textarea>a<em>x</em></textarea>");
    scope.dispose();
}

#[test]
fn hydrated_svg_regions_rebuild_in_svg_namespace() {
    let flag = signal(false);
    let (dom, root) = MockDom::new();
    let ssr_svg = dom.alloc_el("svg".into());
    let ssr_circle = dom.alloc_el("circle".into());
    dom.append_to_root(&ssr_svg, vec![ssr_circle]);
    dom.append_to_root(&root, vec![ssr_svg]);

    let tree = view! {
        <svg>
            {dyn_view(move || if flag.get() {
                view! { <rect></rect> }
            } else {
                view! { <circle></circle> }
            })}
        </svg>
    };
    let scope = Scope::new();
    let mut cursor = dom.first_child(&root);
    scope.run(|| {
        let _ = hydrate_view(&dom, &tree, &root, &mut cursor, scope);
    });
    assert!(
        dom.svg_tags().is_empty(),
        "hydration adopts, creates nothing"
    );
    flag.set(true);
    assert_eq!(dom.svg_tags(), ["rect"]);
    assert!(!dom.svg_ns());
    scope.dispose();
}

#[cfg(feature = "lens")]
#[test]
fn lens_hydration_report_counts_reuse_and_no_replacements() {
    lumivy_core::lens::reset_hydration_report();
    let state = lumivy_core::__ResumeState::from_json("[]").expect("state");
    let count = state.run(|| lumivy_core::resumable_signal(5i32));
    let (dom, root) = MockDom::new();
    let ssr_div = dom.alloc_el("div".into());
    let ssr_text = dom.alloc_text("count: 5".into());
    dom.append_to_root(&ssr_div, vec![ssr_text]);
    dom.append_to_root(&root, vec![ssr_div]);
    let tree = view! { <div>"count: " {count}</div> };
    let scope = Scope::new();
    let mut cursor = dom.first_child(&root);
    scope.run(|| {
        let _ = hydrate_view(&dom, &tree, &root, &mut cursor, scope);
    });
    dom.flush_mounts();
    let report = lumivy_core::lens::hydration_report();
    assert!(report.reused > 0, "{report:?}");
    assert_eq!(report.replaced, 0, "{report:?}");
    assert_eq!(report.unexpected, 0, "{report:?}");
    assert_eq!(report.mismatched_signals(), 1, "{report:?}");
    assert!(
        report.signal_mismatches[0].contains("hydrate.rs"),
        "{report:?}"
    );
    scope.dispose();
}

#[cfg(feature = "lens")]
#[test]
fn lens_hydration_report_accumulates_across_islands() {
    lumivy_core::lens::reset_hydration_report();
    let state = lumivy_core::__ResumeState::from_json("[]").expect("state");
    let count = state.run(|| lumivy_core::resumable_signal(5i32));
    let (dom, root) = MockDom::new();
    let first = dom.alloc_el("div".into());
    let first_text = dom.alloc_text("count: 5".into());
    let second = dom.alloc_el("p".into());
    let second_text = dom.alloc_text("clean".into());
    dom.append_to_root(&first, vec![first_text]);
    dom.append_to_root(&second, vec![second_text]);
    dom.append_to_root(&root, vec![first, second]);
    let scope = Scope::new();
    let mut cursor = dom.first_child(&root);
    scope.run(|| {
        let _ = hydrate_view(
            &dom,
            &view! { <div>"count: " {count}</div> },
            &root,
            &mut cursor,
            scope,
        );
    });
    scope.run(|| {
        let _ = hydrate_view(&dom, &view! { <p>"clean"</p> }, &root, &mut cursor, scope);
    });
    dom.flush_mounts();
    let report = lumivy_core::lens::hydration_report();
    assert!(report.reused > 0, "{report:?}");
    assert_eq!(report.replaced, 0, "{report:?}");
    assert_eq!(report.unexpected, 0, "{report:?}");
    assert_eq!(report.mismatched_signals(), 1, "{report:?}");
    scope.dispose();
}

#[cfg(feature = "lens")]
#[test]
fn lens_doctor_names_the_element_hydration_could_not_adopt() {
    use lumivy_core::lens::{doctor, with_binding_origin, Origin};
    let (dom, root) = MockDom::new();
    let ssr = dom.alloc_el("div".into());
    dom.append_to_root(&root, vec![ssr]);
    let mut p = lumivy_view::el("p").build();
    if let View::Element(e) = &mut p {
        e.origin = Some(Origin::new("src/app.rs", 7, 5));
    }
    // An empty text leaves nothing in the HTML and is no mistake.
    let empty = signal(String::new());
    // Neighboring texts arrive as one node: only the first one is missing.
    let missing = View::Fragment(vec![
        p,
        View::Dynamic(empty),
        View::StaticText("end"),
        View::StaticText("."),
    ]);
    let scope = Scope::new();
    let mut cursor = dom.first_child(&root);
    let ((), report) = doctor::check(|| {
        with_binding_origin(Some(Origin::new("src/app.rs", 3, 1)), || {
            scope.run(|| {
                let _ = hydrate_view(&dom, &missing, &root, &mut cursor, scope);
            });
        });
    });
    let found: Vec<_> = report
        .findings()
        .iter()
        .map(|f| (f.code(), f.origin().line(), f.message()))
        .collect();
    assert_eq!(
        found,
        [
            (
                doctor::Code::HydrationMismatch,
                7,
                "hydration found something else instead of p"
            ),
            (
                doctor::Code::HydrationMismatch,
                3,
                "hydration found nothing where text belongs"
            ),
        ],
        "{report}"
    );
    scope.dispose();
}

#[test]
fn a_portal_leaves_the_nodes_around_it_reusable() {
    let clicks = signal(0u32);
    let tree = view! {
        <main>
            {portal("#modal", view! { <dialog>"Hi"</dialog> })}
            <button on:click={move || clicks.update(|n| *n += 1)}>"Go"</button>
        </main>
    };
    assert_eq!(render_to_string(&tree), "<main><button>Go</button></main>");

    let (dom, root) = MockDom::new();
    let main = dom.alloc_el("main".into());
    let button = dom.alloc_el("button".into());
    let label = dom.alloc_text("Go".into());
    dom.append_to_root(&button, vec![label]);
    dom.append_to_root(&main, vec![button]);
    dom.append_to_root(&root, vec![main]);
    let modal = dom.add_portal_target("#modal");
    let before = dom.state.borrow().ops.elements;

    let scope = Scope::new();
    let mut cursor = dom.first_child(&root);
    scope.run(|| {
        let _ = hydrate_view(&dom, &tree, &root, &mut cursor, scope);
    });
    assert_eq!(
        dom.state.borrow().ops.elements,
        before + 1,
        "only the dialog"
    );
    assert_eq!(dom.render_native(&root), "<main><button>Go</button></main>");
    assert_eq!(dom.render_native(&modal), "<div><dialog>Hi</dialog></div>");
}
