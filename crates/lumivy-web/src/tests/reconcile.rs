use super::mock_dom::MockDom;
use crate::backend::{svg_ns_for, DomBackend};
use crate::{hydrate, mount};
use lumivy_core::{signal, Scope};
use lumivy_view::{dyn_view, el, for_each, keyed_list, portal, show, show_or, view, NodeRef};
use std::cell::Cell;
use std::rc::Rc;

#[test]
fn native_mount_and_hydrate_are_harmless() {
    let v = el("p").child("hi").build();
    let _m = mount(&v, "#app");
    let _h = hydrate(&v, "#app");
}

#[test]
fn show_reconciler_disposes_old_branch_and_memoizes() {
    let flag = signal(false);
    let a_sig = signal("A0".to_string());
    let b_sig = signal("B0".to_string());
    let a_builds = Rc::new(Cell::new(0usize));
    let b_builds = Rc::new(Cell::new(0usize));

    let view = show_or(
        move || flag.get(),
        {
            let ab = a_builds.clone();
            move || {
                ab.set(ab.get() + 1);
                view! { <span>{a_sig}</span> }
            }
        },
        {
            let bb = b_builds.clone();
            move || {
                bb.set(bb.get() + 1);
                view! { <p>{b_sig}</p> }
            }
        },
    );

    let (dom, root) = MockDom::new();
    let scope = Scope::new();
    let mounted = scope.run(|| dom.build_view(&view, scope));
    dom.append_to_root(&root, mounted);

    assert_eq!(dom.render_native(&root), "<p>B0</p>");
    assert_eq!(b_builds.get(), 1);
    b_sig.set("B1".into());
    assert_eq!(dom.render_native(&root), "<p>B1</p>");
    assert_eq!(b_builds.get(), 1);

    flag.set(true);
    assert_eq!(dom.render_native(&root), "<span>A0</span>");
    assert_eq!(a_builds.get(), 1);
    b_sig.set("B2".into());
    assert_eq!(dom.render_native(&root), "<span>A0</span>");
    assert_eq!(b_builds.get(), 1);

    let vis = signal(true);
    let v2 = show(move || vis.get(), || view! { <b>"hi"</b> });
    let (dom2, root2) = MockDom::new();
    let m2 = scope.run(|| dom2.build_view(&v2, scope));
    dom2.append_to_root(&root2, m2);
    assert_eq!(dom2.render_native(&root2), "<b>hi</b>");
    vis.set(false);
    assert_eq!(dom2.render_native(&root2), "");

    scope.dispose();
}

#[test]
fn keyed_list_preserves_node_identity_on_insert_remove_reorder_and_rename() {
    struct Row {
        id: u64,
        title: lumivy_core::Signal<String>,
    }
    let r1 = signal(Row {
        id: 1,
        title: signal("Alpha".into()),
    });
    let r2 = signal(Row {
        id: 2,
        title: signal("Beta".into()),
    });
    let r3 = signal(Row {
        id: 3,
        title: signal("Gamma".into()),
    });
    let rows = signal(vec![r1, r2, r3]);

    let list_builds = Rc::new(Cell::new(0usize));
    let lb = list_builds.clone();
    let v = keyed_list(
        rows,
        |r| r.id,
        move |row_sig| {
            lb.set(lb.get() + 1);
            let title = row_sig.with_untracked(|r| r.title);
            view! { <li>{title}</li> }
        },
    );

    let (dom, root) = MockDom::new();
    let scope = Scope::new();
    let mounted = scope.run(|| dom.build_view(&v, scope));
    dom.append_to_root(&root, mounted);

    assert_eq!(
        dom.render_native(&root),
        "<li>Alpha</li><li>Beta</li><li>Gamma</li>"
    );
    assert_eq!(list_builds.get(), 3);
    let ids_initial = dom.child_ids(&root);
    assert_eq!(ids_initial.len(), 3);

    let moves_before = dom.state.borrow().ops.inserts;
    r2.with_untracked(|r| r.title.set("Beta v2".into()));
    assert_eq!(list_builds.get(), 3);
    assert_eq!(dom.state.borrow().ops.inserts, moves_before);
    assert_eq!(dom.child_ids(&root), ids_initial);
    assert_eq!(
        dom.render_native(&root),
        "<li>Alpha</li><li>Beta v2</li><li>Gamma</li>"
    );

    rows.update(|vec| vec.reverse());
    assert_eq!(list_builds.get(), 3);
    assert_eq!(dom.state.borrow().ops.removes, 0);
    assert_eq!(
        dom.child_ids(&root),
        vec![ids_initial[2], ids_initial[1], ids_initial[0]]
    );
    assert_eq!(
        dom.render_native(&root),
        "<li>Gamma</li><li>Beta v2</li><li>Alpha</li>"
    );

    let r4 = signal(Row {
        id: 4,
        title: signal("Zero".into()),
    });
    rows.update(|vec| vec.insert(0, r4));
    assert_eq!(list_builds.get(), 4);
    assert_eq!(
        dom.render_native(&root),
        "<li>Zero</li><li>Gamma</li><li>Beta v2</li><li>Alpha</li>"
    );

    rows.update(|vec| {
        vec.remove(2);
    });
    assert_eq!(
        dom.render_native(&root),
        "<li>Zero</li><li>Gamma</li><li>Alpha</li>"
    );
    let r2_node_id = ids_initial[1];
    r2.with_untracked(|r| r.title.set("SHOULD NOT UPDATE".into()));
    let child_text = dom.state.borrow().nodes[r2_node_id].children[0];
    assert_eq!(dom.state.borrow().nodes[child_text].tag_or_text, "Beta v2");

    scope.dispose();
}

#[test]
fn for_each_supports_multi_root_and_empty() {
    let items = signal(vec![1u64, 2]);
    let v = for_each(
        items,
        |&x| x,
        |x| view! { <span>{x.to_string()}</span><b>"!"</b> },
    );

    let (dom, root) = MockDom::new();
    let scope = Scope::new();
    let mounted = scope.run(|| dom.build_view(&v, scope));
    dom.append_to_root(&root, mounted);
    assert_eq!(
        dom.render_native(&root),
        "<span>1</span><b>!</b><span>2</span><b>!</b>"
    );

    items.update(|vec| vec.clear());
    assert_eq!(dom.render_native(&root), "");

    items.update(|vec| vec.push(9));
    assert_eq!(dom.render_native(&root), "<span>9</span><b>!</b>");

    scope.dispose();
}

#[test]
fn dynamic_view_portal_node_ref_and_on_mount_work() {
    let page = signal(1u32);
    let nr = NodeRef::new();
    let (dom, root) = MockDom::new();
    let modal_target = dom.add_portal_target("#modal-root");
    let events = dom.state.borrow().mount_events.clone();

    let scope = Scope::new();
    let nr_c = nr.clone();
    let ev_c = events.clone();
    let tree = dyn_view(move || {
        let p = page.get();
        if p == 1 {
            let ev = ev_c.clone();
            view! {
                <div ref={nr_c.clone()} on:mount={move || ev.borrow_mut().push("mounted-1")}>
                    "Page 1"
                    {portal("#modal-root", view! { <span>"Dialog"</span> })}
                </div>
            }
        } else {
            view! { <p>"Page 2"</p> }
        }
    });

    let nodes = scope.run(|| dom.build_view(&tree, scope));
    dom.append_to_root(&root, nodes);

    assert_eq!(dom.render_native(&root), "<div>Page 1</div>");
    assert_eq!(
        dom.render_native(&modal_target),
        "<div><span>Dialog</span></div>"
    );
    assert!(nr.is_loaded());
    assert_eq!(*events.borrow(), vec!["mounted-1"]);

    // Switching DynamicView disposes old child scope: portal removed, NodeRef cleared!
    page.set(2);
    assert_eq!(dom.render_native(&root), "<p>Page 2</p>");
    assert_eq!(dom.render_native(&modal_target), "<div></div>");
    assert!(!nr.is_loaded());

    scope.dispose();
}

#[test]
fn keyed_list_swap_uses_minimal_dom_moves() {
    let n = if cfg!(miri) { 100 } else { 1000 };
    let items = signal((0..n as u64).collect::<Vec<_>>());
    let v = for_each(items, |&id| id, |id| view! { <li>{id.to_string()}</li> });

    let (dom, root) = MockDom::new();
    let scope = Scope::new();
    let mounted = scope.run(|| dom.build_view(&v, scope));
    dom.append_to_root(&root, mounted);

    let before_ids = dom.child_ids(&root);
    assert_eq!(before_ids.len(), n);

    dom.state.borrow_mut().ops.inserts = 0;
    items.update(|vec| vec.swap(1, n - 2));

    assert_eq!(dom.state.borrow().ops.inserts, 2);
    let mut expected_ids = before_ids;
    expected_ids.swap(1, n - 2);
    assert_eq!(dom.child_ids(&root), expected_ids);

    // Adjacent 2-element swap uses 1 move.
    dom.state.borrow_mut().ops.inserts = 0;
    items.update(|vec| vec.swap(10, 11));
    assert_eq!(dom.state.borrow().ops.inserts, 1);
    expected_ids.swap(10, 11);
    assert_eq!(dom.child_ids(&root), expected_ids);

    scope.dispose();
}

#[test]
fn keyed_list_lis_handles_reverse_interleaved_insert_delete() {
    let items = signal(vec![1u64, 2, 3, 4, 5, 6]);
    let v = for_each(
        items,
        |&id| id,
        |id| view! { <span>{id.to_string()}</span> },
    );

    let (dom, root) = MockDom::new();
    let scope = Scope::new();
    let mounted = scope.run(|| dom.build_view(&v, scope));
    dom.append_to_root(&root, mounted);

    // Interleave reorder + insert + delete
    items.set(vec![6, 10, 2, 4, 1, 20, 5]);
    assert_eq!(
        dom.render_native(&root),
        "<span>6</span><span>10</span><span>2</span><span>4</span><span>1</span><span>20</span><span>5</span>"
    );

    // Full reverse
    items.set(vec![5, 20, 1, 4, 2, 10, 6]);
    assert_eq!(
        dom.render_native(&root),
        "<span>5</span><span>20</span><span>1</span><span>4</span><span>2</span><span>10</span><span>6</span>"
    );

    scope.dispose();
}

#[test]
fn keyed_list_prefix_suffix_append_delete_clear_noop_and_dupes() {
    let items = signal(vec![1u64, 2, 3]);
    let builds = Rc::new(Cell::new(0usize));
    let b = builds.clone();
    let v = for_each(
        items,
        |&id| id,
        move |id| {
            b.set(b.get() + 1);
            view! { <li>{id.to_string()}</li> }
        },
    );

    let (dom, root) = MockDom::new();
    let scope = Scope::new();
    let mounted = scope.run(|| dom.build_view(&v, scope));
    dom.append_to_root(&root, mounted);
    assert_eq!(dom.render_native(&root), "<li>1</li><li>2</li><li>3</li>");
    assert_eq!(builds.get(), 3);

    // Identical list: zero rebuilds, zero moves.
    let moves0 = dom.state.borrow().ops.inserts;
    items.set_always(vec![1, 2, 3]);
    assert_eq!(builds.get(), 3);
    assert_eq!(dom.state.borrow().ops.inserts, moves0);

    // Pure append: only new items built.
    items.set(vec![1, 2, 3, 4, 5]);
    assert_eq!(builds.get(), 5);
    assert_eq!(
        dom.render_native(&root),
        "<li>1</li><li>2</li><li>3</li><li>4</li><li>5</li>"
    );

    // Pure middle insert between matching prefix & suffix.
    items.set(vec![1, 2, 99, 3, 4, 5]);
    assert_eq!(builds.get(), 6);
    assert_eq!(
        dom.render_native(&root),
        "<li>1</li><li>2</li><li>99</li><li>3</li><li>4</li><li>5</li>"
    );

    // Pure middle delete: prefix/suffix preserved, zero rebuilds.
    items.set(vec![1, 2, 4, 5]);
    assert_eq!(builds.get(), 6);
    assert_eq!(
        dom.render_native(&root),
        "<li>1</li><li>2</li><li>4</li><li>5</li>"
    );

    // Clear all.
    items.set(Vec::new());
    assert_eq!(dom.render_native(&root), "");

    scope.dispose();
}

#[test]
fn svg_namespace_rule() {
    assert_eq!(svg_ns_for("svg", false), (true, true));
    assert_eq!(svg_ns_for("circle", true), (true, true));
    assert_eq!(svg_ns_for("foreignObject", true), (true, false));
    assert_eq!(svg_ns_for("div", false), (false, false));
    // `<circle>` outside `<svg>` stays HTML, as in a browser.
    assert_eq!(svg_ns_for("circle", false), (false, false));
}

#[test]
fn mount_creates_svg_subtree_in_svg_namespace() {
    let view = view! {
        <div>
            <svg viewBox="0 0 10 10">
                <g><circle r="1"></circle></g>
                <foreignObject><p>"html"</p></foreignObject>
            </svg>
            <span>"after"</span>
        </div>
    };
    let (dom, root) = MockDom::new();
    let scope = Scope::new();
    let mounted = scope.run(|| dom.build_view(&view, scope));
    dom.append_to_root(&root, mounted);
    assert_eq!(dom.svg_tags(), ["svg", "g", "circle", "foreignObject"]);
    assert!(!dom.svg_ns(), "context restored after the build");
    scope.dispose();
}

#[test]
fn regions_inside_svg_rebuild_in_svg_namespace() {
    let flag = signal(false);
    let items = signal(vec![1u32]);
    let outside = signal(0u32);
    let view = view! {
        <div>
            <svg>
                {dyn_view(move || if flag.get() {
                    view! { <rect></rect> }
                } else {
                    view! { <circle></circle> }
                })}
                {show(move || flag.get(), || view! { <line></line> })}
                {for_each(items, |n| *n, |_| view! { <path></path> })}
            </svg>
            {dyn_view(move || { let _ = outside.get(); view! { <p></p> } })}
        </div>
    };
    let (dom, root) = MockDom::new();
    let scope = Scope::new();
    let mounted = scope.run(|| dom.build_view(&view, scope));
    dom.append_to_root(&root, mounted);
    assert_eq!(dom.svg_tags(), ["svg", "circle", "path"]);

    // Later rebuilds run outside the parent's build: they must
    // re-enter the SVG context they were created in ...
    flag.set(true);
    items.set(vec![1, 2]);
    assert_eq!(
        dom.svg_tags(),
        ["svg", "circle", "path", "rect", "line", "path"]
    );

    // ... while a region created in HTML stays HTML.
    outside.set(1);
    assert_eq!(dom.svg_tags().len(), 6);
    assert!(!dom.svg_ns());
    scope.dispose();
}

#[test]
fn mock_dom_updates_aria_booleans_and_reactive_option_attrs() {
    let expanded = signal(false);
    let disabled = signal(false);
    let title = signal(None::<String>);
    let view = view! {
        <button
            aria-expanded={expanded}
            aria-hidden={true}
            aria-label={None::<&str>}
            disabled={disabled}
            title={move || title.get()}>
            "Menu"
        </button>
    };
    let (dom, root) = MockDom::new();
    let scope = Scope::new();
    let mounted = scope.run(|| dom.build_view(&view, scope));
    let btn = mounted[0].clone();
    dom.append_to_root(&root, mounted);

    assert_eq!(dom.attr(&btn, "aria-expanded").as_deref(), Some("false"));
    assert_eq!(dom.attr(&btn, "aria-hidden").as_deref(), Some("true"));
    assert_eq!(dom.attr(&btn, "aria-label"), None);
    assert_eq!(dom.attr(&btn, "disabled"), None);
    assert_eq!(dom.attr(&btn, "title"), None);

    expanded.set(true);
    disabled.set(true);
    title.set(Some("Open menu".into()));
    assert_eq!(dom.attr(&btn, "aria-expanded").as_deref(), Some("true"));
    assert_eq!(dom.attr(&btn, "disabled").as_deref(), Some(""));
    assert_eq!(dom.attr(&btn, "title").as_deref(), Some("Open menu"));

    expanded.set(false);
    disabled.set(false);
    title.set(None);
    assert_eq!(dom.attr(&btn, "aria-expanded").as_deref(), Some("false"));
    assert_eq!(dom.attr(&btn, "disabled"), None);
    assert_eq!(dom.attr(&btn, "title"), None);

    scope.dispose();
}

#[test]
fn nested_dyn_view_replaces_inner_nodes_when_outer_switches() {
    let out = signal(false);
    let k = signal(0i32);
    let v = dyn_view(move || {
        if out.get() {
            view! { <i>"out"</i> }
        } else {
            dyn_view(move || {
                let n = k.get();
                view! { <b>{format!("a{n}")}</b> }
            })
        }
    });
    let (dom, root) = MockDom::new();
    let scope = Scope::new();
    let mounted = scope.run(|| dom.build_view(&v, scope));
    dom.append_to_root(&root, mounted);
    assert_eq!(dom.render_native(&root), "<b>a0</b>");
    k.set(1);
    assert_eq!(dom.render_native(&root), "<b>a1</b>");
    out.set(true);
    assert_eq!(dom.render_native(&root), "<i>out</i>");
    scope.dispose();
}
