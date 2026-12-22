//! `each(items, key, render)`: a static list as a fragment.

use crate::View;
#[cfg(debug_assertions)]
use std::collections::HashSet;
use std::hash::Hash;

/// Build one [`View`] per item, in iteration order, as a fragment.
///
/// ```rust
/// use lumivy_view::each::each;
/// use lumivy_view::{el, render_to_string};
///
/// let labels = ["Alpha", "Beta"];
/// let v = el("ul")
///     .child(each(labels, |label| *label, |label| {
///         el("li").child(label).build()
///     }))
///     .build();
/// assert_eq!(
///     render_to_string(&v),
///     "<ul><li>Alpha</li><li>Beta</li></ul>"
/// );
/// ```
///
/// # Contract
///
/// - `items` is any owned or borrowed iterator (`IntoIterator`), matching
///   [`fragment`](crate::fragment). `T` is the item type; pass `&items` to
///   iterate a collection by reference instead of moving it.
/// - `render(item)` is called exactly once per item, in order, and may
///   move the item (no clone forced). It is `FnMut` so it may capture a
///   counter or other sequential state.
/// - `key(&item)` must be a pure derivation of the item's stable identity
///   (e.g. an id field). Keys must be unique within one call. Duplicate
///   keys are a caller bug: in debug builds this panics, in release builds
///   the behaviour is unspecified. It must not depend on position alone
///   unless position really is the identity (static list).
/// - `K: Eq + Hash` is required now, although keys are not stored by this
///   stub, so a future keyed renderer can match old/new items in a hash
///   map without breaking this signature.
///
/// # What the key does (and does not do) today
///
/// `View::Fragment(Vec<View>)` has nowhere to store keys, and keys must
/// never leak into HTML/DOM attributes. So this stub evaluates keys only
/// for the debug-build uniqueness check and then drops them; release
/// builds do not call `key` at all (zero-cost, per AGENTS.md priorities).
/// The current WASM renderer builds a fragment once, in order, with no
/// reconciliation. A future keyed implementation needs a tree change
/// (e.g. a keyed fragment variant) plus renderer support in `lumivy-web`;
/// that is the companion keyed-lists design, not this stub.
///
/// # Non-goals
///
/// - No reactivity: `items` is a snapshot taken at call time. Changing a
///   source collection (or a `Signal<Vec<T>>`) requires the caller to
///   rebuild the view; a live keyed list would need a signal-aware
///   variant owned by the renderer, which this stub deliberately does
///   not fake.
/// - No wrapper element: the result is a bare fragment, usable directly
///   as a child of e.g. `ul` (see example), `div`, or another fragment.
///
/// # Performance
///
/// One pass over `items`, one `Vec` allocation pre-sized from the
/// iterator's lower-bound `size_hint` (never its upper bound), no
/// intermediate HTML or DOM work. The uniqueness `HashSet` exists only
/// under `debug_assertions`.
pub fn each<T, K, I, KF, RF>(items: I, key: KF, mut render: RF) -> View
where
    I: IntoIterator<Item = T>,
    K: Eq + Hash,
    KF: Fn(&T) -> K,
    RF: FnMut(T) -> View,
{
    let iter = items.into_iter();
    let capacity = iter.size_hint().0;
    let mut children = Vec::with_capacity(capacity);

    #[cfg(debug_assertions)]
    let mut seen = HashSet::with_capacity(capacity);
    // Release builds intentionally never touch `key` (see module docs);
    // reference it so the parameter is not reported unused.
    #[cfg(not(debug_assertions))]
    let _ = &key;

    for item in iter {
        #[cfg(debug_assertions)]
        assert!(
            seen.insert(key(&item)),
            "each(): duplicate key; keys must be unique within one call"
        );
        children.push(render(item));
    }

    View::Fragment(children)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{el, render_to_string, text};

    #[derive(Clone, Copy)]
    struct Item {
        id: u32,
        label: &'static str,
    }

    fn items() -> Vec<Item> {
        vec![
            Item {
                id: 1,
                label: "Alpha",
            },
            Item {
                id: 2,
                label: "Beta",
            },
            Item {
                id: 3,
                label: "Gamma",
            },
        ]
    }

    fn li(item: Item) -> View {
        el("li").child(item.label).build()
    }

    #[test]
    fn renders_in_order_inside_ul() {
        let v = el("ul").child(each(items(), |i| i.id, li)).build();
        assert_eq!(
            render_to_string(&v),
            "<ul><li>Alpha</li><li>Beta</li><li>Gamma</li></ul>"
        );
    }

    #[test]
    fn returns_fragment_variant() {
        let v = each(items(), |i| i.id, li);
        assert!(matches!(v, View::Fragment(children) if children.len() == 3));
    }

    #[test]
    fn empty_items_render_nothing() {
        let v = each(Vec::<Item>::new(), |i| i.id, li);
        assert!(matches!(&v, View::Fragment(children) if children.is_empty()));
        assert_eq!(render_to_string(&v), "");
        let v = el("ul")
            .child(each(Vec::<Item>::new(), |i| i.id, li))
            .build();
        assert_eq!(render_to_string(&v), "<ul></ul>");
    }

    #[test]
    fn single_item_renders_once() {
        let v = each(
            [Item {
                id: 7,
                label: "Only",
            }],
            |i| i.id,
            li,
        );
        assert_eq!(render_to_string(&v), "<li>Only</li>");
    }

    #[test]
    fn duplicate_labels_with_distinct_keys_both_render() {
        let dupes = [
            Item {
                id: 1,
                label: "Same",
            },
            Item {
                id: 2,
                label: "Same",
            },
        ];
        let v = each(dupes, |i| i.id, li);
        assert_eq!(render_to_string(&v), "<li>Same</li><li>Same</li>");
    }

    #[test]
    fn keys_are_not_rendered() {
        // Keys are identity hints only: nothing (e.g. id=3) may leak
        // into the HTML output.
        let v = each(items(), |i| i.id, li);
        let html = render_to_string(&v);
        assert_eq!(html, "<li>Alpha</li><li>Beta</li><li>Gamma</li>");
        assert!(!html.contains("3"));
    }

    #[test]
    fn borrowed_items_are_not_moved() {
        let owned = items();
        let v = el("ul").child(each(&owned, |i| i.id, |i| li(*i))).build();
        assert_eq!(
            render_to_string(&v),
            "<ul><li>Alpha</li><li>Beta</li><li>Gamma</li></ul>"
        );
        // Still usable: `each` borrowed, it did not consume the Vec.
        assert_eq!(owned.len(), 3);
    }

    #[test]
    fn owned_items_can_be_moved_into_render() {
        // Key borrows the item first; render then owns/moves it.
        let v = each(
            vec!["Alpha".to_string(), "Beta".to_string()],
            |s| s.clone(),
            text,
        );
        assert_eq!(render_to_string(&v), "AlphaBeta");
    }

    #[test]
    fn render_runs_once_per_item_in_order() {
        use std::cell::RefCell;
        let seen = RefCell::new(Vec::new());
        let v = each(
            items(),
            |i| i.id,
            |i| {
                seen.borrow_mut().push(i.id);
                li(i)
            },
        );
        assert_eq!(
            render_to_string(&v),
            "<li>Alpha</li><li>Beta</li><li>Gamma</li>"
        );
        assert_eq!(*seen.borrow(), vec![1, 2, 3]);
    }

    #[test]
    fn nested_each_has_no_wrapper() {
        let groups = [(1_u32, vec!["A", "B"]), (2_u32, vec!["C"])];
        let v = each(
            groups,
            |(id, _)| *id,
            |(id, labels)| {
                el("li")
                    .attr("data-group", id.to_string())
                    .child(each(
                        labels,
                        |label| *label,
                        |label| el("span").child(label).build(),
                    ))
                    .build()
            },
        );
        assert_eq!(
            render_to_string(&v),
            r#"<li data-group="1"><span>A</span><span>B</span></li><li data-group="2"><span>C</span></li>"#
        );
    }

    // Duplicate-key rejection is debug-only by design (release builds do
    // not evaluate keys); gate the test so `--release` stays green.
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "duplicate key")]
    fn duplicate_keys_panic_in_debug() {
        let dupes = [
            Item {
                id: 1,
                label: "Alpha",
            },
            Item {
                id: 1,
                label: "Again",
            },
        ];
        let _ = each(dupes, |i| i.id, li);
    }
}
