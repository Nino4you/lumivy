//! Title, meta and link tags set from views.

use lumivy::router::{routes_view, Routes};
use lumivy::task::block_on;
use lumivy::{
    head, render_page, render_page_to_async_writer, render_to_string, show, signal,
    suspense_future, testing, view, with_ssr_scope, AttrValue, Scope, StreamOptions, View,
};

fn title_tag(text: &str) -> String {
    format!("<title data-lumivy-head>{text}</title>")
}

fn routes() -> Routes {
    Routes::new()
        .route("/", |_| view! { <h1>"Home"</h1> })
        .route("/tea/:id", |params| {
            let id = params["id"].clone();
            head::title(format!("Tea {id}"));
            head::link("canonical", format!("https://shop.example/tea/{id}"));
            view! { <h1>"Tea"</h1> }
        })
}

fn app(path: &str) -> View {
    head::title("Shop");
    head::meta("description", "Loose leaf");
    let routes = routes();
    let router = routes.router_at(path);
    view! { <main>{routes_view(&router, &routes)}</main> }
}

#[test]
fn a_page_overrides_the_defaults_of_the_root() {
    let description = "<meta name=\"description\" content=\"Loose leaf\" data-lumivy-head>";
    let home = render_page(|| app("/"));
    assert_eq!(home.head, title_tag("Shop") + description);
    assert_eq!(home.body, "<main><h1>Home</h1></main>");

    let tea = render_page(|| app("/tea/7"));
    let canonical = "<link rel=\"canonical\" href=\"https://shop.example/tea/7\" data-lumivy-head>";
    assert_eq!(tea.head, title_tag("Tea 7") + description + canonical);
}

#[test]
fn requests_do_not_share_tags() {
    head::title("Outside");
    let first = render_page(|| {
        head::title("First");
        head::meta("robots", "noindex");
        View::Empty
    });
    assert!(first.head.contains("First") && first.head.contains("noindex"));
    assert_eq!(render_page(|| View::Empty).head, "");
    let nested = render_page(|| {
        head::title("Outer");
        assert_eq!(render_page(|| View::Empty).head, "");
        View::Empty
    });
    assert_eq!(nested.head, title_tag("Outer"));
    assert_eq!(head::to_html(), title_tag("Outside"));
}

#[test]
fn text_is_escaped() {
    let page = render_page(|| {
        head::title("</title><script>x</script> & co");
        head::meta("description", "\"><script>");
        head::property("og:title", "a & b");
        head::link_with("alternate", "/?a=1&b=2", &[("hreflang", "de\"x")]);
        View::Empty
    });
    assert_eq!(
        page.head,
        title_tag("&lt;/title&gt;&lt;script&gt;x&lt;/script&gt; &amp; co")
            + "<meta name=\"description\" content=\"&quot;&gt;&lt;script&gt;\" data-lumivy-head>\
               <meta property=\"og:title\" content=\"a &amp; b\" data-lumivy-head>\
               <link rel=\"alternate\" hreflang=\"de&quot;x\" href=\"/?a=1&amp;b=2\" data-lumivy-head>"
    );
}

#[test]
fn signals_and_missing_values() {
    with_ssr_scope(|| {
        let name = signal("Ada".to_string());
        let note = signal(None::<String>);
        head::meta("description", "Fallback");
        head::meta("description", note);
        head::meta("author", AttrValue::dynamic_option(move || note.get()));
        head::title(move || format!("Profile of {}", name.get()));
        assert!(head::to_html().starts_with(&title_tag("Profile of Ada")));
        assert!(head::to_html().contains("content=\"Fallback\""));
        assert!(!head::to_html().contains("author"));
        name.set("Lin".into());
        note.set(Some("Set".into()));
        assert!(head::to_html().starts_with(&title_tag("Profile of Lin")));
        assert!(!head::to_html().contains("Fallback"));
        assert_eq!(head::to_html().matches("content=\"Set\"").count(), 2);
    });
}

#[test]
fn a_closed_branch_gives_the_tag_back() {
    let open = signal(false);
    let scope = Scope::new();
    let ui = scope.run(|| {
        head::title("List");
        testing::mount(&show(
            move || open.get(),
            || {
                let count = signal(3);
                head::title(move || format!("{} open", count.get()));
                head::meta("robots", "noindex");
                view! { <p>"Dialog"</p> }
            },
        ))
    });
    assert_eq!(head::to_html(), title_tag("List"));
    open.set(true);
    assert!(head::to_html().starts_with(&title_tag("3 open")));
    open.set(false);
    assert_eq!(head::to_html(), title_tag("List"));
    // Nothing stays behind when the whole view goes, branch still open.
    open.set(true);
    drop(ui);
    scope.dispose();
    assert_eq!(head::to_html(), "");
}

#[test]
fn streaming_sends_the_head_before_the_shell() {
    let mut out = Vec::new();
    with_ssr_scope(|| {
        let page = view! {
            <main>
                {show(|| true, || {
                    head::title("From a branch");
                    view! { <h1>"Shell"</h1> }
                })}
                {suspense_future(
                    async {
                        head::title("Too late");
                        view! { <p>"Late"</p> }
                    },
                    || view! { <p>"Wait"</p> },
                )}
            </main>
        };
        let options = StreamOptions::with_client_swap();
        let open = |head: &str| format!("<head>{head}</head><body>");
        block_on(render_page_to_async_writer(&page, &mut out, options, open)).unwrap();
    });
    let html = String::from_utf8(out).unwrap();
    let start = format!(
        "<head>{}</head><body><main><h1>",
        title_tag("From a branch")
    );
    assert!(html.starts_with(&start), "{html}");
    assert!(html.contains("<p>Late</p></template>"));
    assert!(!html.contains("Too late"));
}

#[test]
fn a_page_without_tags_renders_as_before() {
    let page = render_page(|| view! { <p>"Hi"</p> });
    assert_eq!(page.head, "");
    assert_eq!(page.body, render_to_string(&view! { <p>"Hi"</p> }));
}
