//! `#[component]`: named props, defaults and the positional fallback.

use lumivy::{component, render_to_string, signal, view, View};
use std::cell::RefCell;
use std::fmt::Display;
use std::rc::Rc;

mod ui {
    use lumivy::{component, view, View};

    #[derive(Clone, Copy)]
    pub enum Size {
        Small,
        Large,
    }

    impl Size {
        fn name(self) -> &'static str {
            match self {
                Size::Small => "small",
                Size::Large => "large",
            }
        }
    }

    const FALLBACK: &str = "none";

    /// Defaults name items that the caller has not imported.
    #[component]
    pub fn Tag(
        label: &str,
        #[prop(default = Size::Small)] size: Size,
        #[prop(default = FALLBACK)] note: &str,
    ) -> View {
        view! { <b class={size.name()} title={note.to_string()}>{label}</b> }
    }

    pub mod inner {
        use lumivy::{component, view, View};

        // Same name as `ui::Tag`: exported macros must not clash.
        #[component]
        pub fn Tag(label: &str) -> View {
            view! { <i>{label}</i> }
        }

        #[component]
        pub(in super::super) fn Scoped(#[prop(default = 7)] n: u8) -> View {
            view! { <u>{n}</u> }
        }
    }
}

#[component]
fn Card(
    title: &str,
    #[prop(default = 2)] level: u8,
    #[prop(optional)] note: Option<String>,
    #[prop(default)] open: bool,
    #[prop(default)] children: View,
) -> View {
    view! {
        <section class:open={open}>
            {format!("{level}:{title}")}
            {note.map(|n| view! { <small>{n}</small> })}
            {children}
        </section>
    }
}

#[test]
fn props_match_by_name_in_any_order() {
    let v = view! { <Card open level=3 title="Hi"><p>"Body"</p></Card> };
    assert_eq!(
        render_to_string(&v),
        r#"<section class="open">3:Hi<p>Body</p></section>"#
    );
}

#[test]
fn left_out_props_use_their_defaults() {
    let v = view! { <Card title="Hi" /> };
    assert_eq!(render_to_string(&v), "<section>2:Hi</section>");
    let v = view! { <Card title="Hi"></Card> };
    assert_eq!(render_to_string(&v), "<section>2:Hi</section>");
}

#[test]
fn optional_props_are_wrapped_in_some() {
    let v = view! { <Card note={"n".to_string()} title="Hi" /> };
    assert_eq!(
        render_to_string(&v),
        "<section>2:Hi<small>n</small></section>"
    );
}

#[test]
fn children_can_be_a_prop() {
    let v = view! { <Card children={view! { <p>"x"</p> }} title="Hi" /> };
    assert_eq!(render_to_string(&v), "<section>2:Hi<p>x</p></section>");
}

#[test]
fn defaults_resolve_where_the_component_is_defined() {
    let v = view! { <ui::Tag label="a" /> };
    assert_eq!(
        render_to_string(&v),
        r#"<b class="small" title="none">a</b>"#
    );
    let v = view! { <ui::Tag size={ui::Size::Large} note="n" label="a" /> };
    assert_eq!(render_to_string(&v), r#"<b class="large" title="n">a</b>"#);
    let v = view! { <crate::ui::inner::Tag label="b" /> };
    assert_eq!(render_to_string(&v), "<i>b</i>");
    let v = view! { <ui::inner::Scoped /> };
    assert_eq!(render_to_string(&v), "<u>7</u>");
}

#[test]
fn imports_and_renames_carry_the_props() {
    use ui::inner::*;
    use ui::Tag as Label;
    let v = view! { <><Label label="a" /><Tag label="b" /></> };
    assert_eq!(
        render_to_string(&v),
        r#"<b class="small" title="none">a</b><i>b</i>"#
    );
}

#[component]
fn Picker<T: Display + Clone + 'static>(
    on_pick: impl Fn(&T) -> String,
    #[prop(into)] label: String,
    items: Vec<T>,
    #[prop(default = |n: usize| n.to_string())] count: impl Fn(usize) -> String,
    #[prop(optional, into)] hint: Option<String>,
    #[prop(default)] extra: Vec<T>,
) -> View {
    let all: Vec<String> = items.iter().chain(&extra).map(&on_pick).collect();
    view! { <p title={hint}>{label}{count(all.len())}{all.join(",")}</p> }
}

#[test]
fn closures_and_generics_infer_from_the_signature() {
    // `n` and `v` have no type of their own here.
    let v = view! {
        <Picker label="x" items={vec![1, 2]} hint="h"
            count={|n| format!("[{}]", n.pow(2))} on_pick={|v| v.to_string()} />
    };
    assert_eq!(render_to_string(&v), r#"<p title="h">x[4]1,2</p>"#);
    let v = view! { <Picker label="x" items={vec!["a"]} on_pick={|v| v.to_uppercase()} /> };
    assert_eq!(render_to_string(&v), "<p>x1A</p>");
}

/// Types with references, a raw name and a dashed attribute.
#[component]
#[allow(clippy::type_complexity)]
fn Odd<'a>(
    r#type: &'a str,
    #[prop(default = &["a", "b"])] list: &[&'a str],
    #[prop(default = Rc::new(|s| s))] map: Rc<dyn Fn(&str) -> &str>,
    #[prop(default = Box::new(|_, b| b))] pick: Box<dyn Fn(u8, u8) -> u8 + 'a>,
    #[prop(default = "none")] aria_label: &str,
    #[prop(default = Vec::<(u8, u8)>::new())] mut pairs: Vec<(u8, u8)>,
) -> View {
    pairs.push((1, pick(2, 3)));
    let text = format!("{type} {} {aria_label} {pairs:?}", map(&list.concat()));
    view! { <p>{text}</p> }
}

#[test]
fn unusual_names_and_types_work() {
    let v = view! { <Odd aria-label="x" type="t" /> };
    assert_eq!(render_to_string(&v), "<p>t ab x [(1, 3)]</p>");
}

#[test]
fn a_component_stays_a_normal_function() {
    let v = Card("Hi", 1, None, false, View::Empty);
    assert_eq!(render_to_string(&v), "<section>1:Hi</section>");
}

#[test]
fn components_nest_and_stay_reactive() {
    let n = signal(1);
    let log = Rc::new(RefCell::new(Vec::new()));
    let l = log.clone();
    let v = view! {
        <Card title="outer">
            <Card title="inner" level=1>
                <button id="b" on:click={move || { n.update(|n| *n += 1); l.borrow_mut().push(n.get()); }}>{n}</button>
            </Card>
            {(0..2).map(|i| view! { <ui::Tag label={&i.to_string()} /> }).collect::<Vec<_>>()}
        </Card>
    };
    lumivy::testing::click(&v, "b").unwrap();
    assert_eq!(*log.borrow(), [2]);
    assert!(render_to_string(&v).contains(">2</button>"));
}

#[test]
fn components_inside_functions_work() {
    #[component]
    fn Local(#[prop(default = 4)] n: u8) -> View {
        view! { <b>{n}</b> }
    }
    assert_eq!(render_to_string(&view! { <Local /> }), "<b>4</b>");
}

#[cfg(test)]
#[component]
#[cfg(test)]
fn Gated(#[prop(default = 1)] n: u8) -> View {
    view! { <b>{n}</b> }
}

#[component]
#[cfg(not(test))]
fn Gated(#[prop(default = 2)] n: u8) -> View {
    view! { <b>{n}</b> }
}

#[test]
fn cfg_on_the_function_covers_its_macro() {
    assert_eq!(render_to_string(&view! { <Gated /> }), "<b>1</b>");
}

macro_rules! wrapped {
    ($name:ident, $def:expr) => {
        #[component]
        fn $name(a: u8, #[prop(default = $def)] b: u8) -> View {
            view! { <b>{a}{b}</b> }
        }
    };
}
wrapped!(FromMacro, 9);

#[test]
fn components_from_macros_work() {
    assert_eq!(render_to_string(&view! { <FromMacro a=1 /> }), "<b>19</b>");
}

#[allow(non_snake_case)]
fn Plain(a: &str, b: &str, body: View) -> View {
    view! { <p>{a}{b}{body}</p> }
}

struct Panel;

#[allow(non_snake_case)]
impl Panel {
    fn Header(title: &str, level: u8) -> View {
        view! { <h1>{title}{level}</h1> }
    }

    fn page() -> View {
        view! { <Self::Header x="t" y=1 /> }
    }
}

struct Label(u8);

impl From<Label> for View {
    fn from(l: Label) -> View {
        lumivy::text(l.0.to_string())
    }
}

#[test]
#[allow(deprecated)]
fn plain_functions_stay_positional() {
    let v = view! { <Plain b="1" a="2">"x"</Plain> };
    assert_eq!(render_to_string(&v), "<p>12x</p>");
    let v = view! { <Plain a="1" b="2"></Plain> };
    assert_eq!(render_to_string(&v), "<p>12</p>");
    let v = view! { <><Panel::Header title="t" level=2 />{Panel::page()}<Label n=3 /></> };
    assert_eq!(render_to_string(&v), "<h1>t2</h1><h1>t1</h1>3");
}
