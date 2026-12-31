//! Every page of the site, rendered with Lumivy at build time.

use super::assets::Assets;
use super::markdown::{self, Doc, Heading};
use lumivy::{fragment, provide_context, render_to_string, view, Scope, View};
use lumivy_website::content::{
    base, doc_path, english_source, href, nav, Lang, Text, DOCS, EN, GITHUB, GITHUB_BLOB,
};
use lumivy_website::demos::SOURCES;
use lumivy_website::highlight::code_block;
use lumivy_website::islands::{self, chrome::logo, App, Props};
use std::fs;
use std::path::Path;

pub struct Ctx<'a> {
    pub assets: &'a Assets,
    pub rev: Option<String>,
    /// Absolute site URL without trailing slash, for canonical links.
    pub site_url: Option<String>,
    pub repo: &'a Path,
}

pub struct Page {
    pub path: String,
    pub lang: Lang,
    pub title: String,
    pub description: String,
    pub body: String,
    pub alternates: Vec<(Lang, String)>,
    pub index: bool,
}

pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            _ => o.push(c),
        }
    }
    o
}

/// Text with `code` spans written in backticks.
fn rich(text: &str) -> View {
    fragment(text.split('`').enumerate().map(|(i, part)| {
        if i % 2 == 1 {
            view! { <code>{part.to_string()}</code> }
        } else {
            View::Text(part.to_string())
        }
    }))
}

/// Runs `f` in a fresh scope with the page's shared island state.
fn in_page<R>(f: impl FnOnce() -> R) -> R {
    let scope = Scope::new();
    let out = scope.run(|| {
        provide_context(App::new());
        f()
    });
    scope.dispose();
    out
}

fn island(name: &str, props: &Props, class: &str) -> String {
    let view = islands::render(name, props).unwrap_or(View::Empty);
    format!(
        "<div class=\"{class}\" data-island=\"{name}\" data-path=\"{}\" data-lang=\"{}\">{}</div>",
        esc(&props.path),
        props.lang.code(),
        render_to_string(&view)
    )
}

const THEME_SCRIPT: &str = r#"(function(){var d=document.documentElement,m=matchMedia("(prefers-color-scheme: dark)");function s(){try{return localStorage.getItem("lumivy-theme")}catch(e){return null}}function a(){d.setAttribute("data-theme",s()||(m.matches?"dark":"light"))}a();m.addEventListener("change",a);if(/Mac|iPhone|iPad/.test(navigator.platform))d.setAttribute("data-mac","");d.classList.add("js")})();"#;

fn footer(t: &Text, ctx: &Ctx) -> String {
    let links = fragment(nav(t).into_iter().map(|(label, path)| {
        view! { <li><a href={href(path)}>{label}</a></li> }
    }));
    let rev = match &ctx.rev {
        Some(r) => view! {
            <p>{t.built_from} " " <a href={format!("{GITHUB}/commit/{r}")}><code>{r.clone()}</code></a></p>
        },
        None => View::Empty,
    };
    let kb = format!("{:.1} KB", ctx.assets.script_kb());
    render_to_string(&view! {
        <footer class="site-footer">
            <div class="footer-inner">
                <div class="footer-brand">
                    <a class="brand" href={href("/")}>{logo()}<span>"Lumivy"</span></a>
                    <p>{t.footer_note}</p>
                </div>
                <ul class="footer-nav">
                    {links}
                    <li><a href={href("/llms.txt")}>"llms.txt"</a></li>
                    <li><a href={GITHUB}>"GitHub"</a></li>
                </ul>
                <div class="footer-meta">
                    {rev}
                    <p>{t.spec_wasm} ": " <span class="live-value">{kb}</span> " gzip"</p>
                </div>
            </div>
        </footer>
    })
}

fn document(page: &Page, ctx: &Ctx) -> String {
    let t = page.lang.text();
    let a = ctx.assets;
    let b = base();
    let canonical = ctx
        .site_url
        .as_ref()
        .map(|u| format!("{u}{}", page.path))
        .unwrap_or_default();
    let mut head_extra = String::new();
    if !canonical.is_empty() {
        head_extra.push_str(&format!(
            "<link rel=\"canonical\" href=\"{0}\">\n<meta property=\"og:url\" content=\"{0}\">\n",
            esc(&canonical)
        ));
    }
    for (lang, path) in &page.alternates {
        let url = match &ctx.site_url {
            Some(u) => format!("{u}{path}"),
            None => href(path),
        };
        head_extra.push_str(&format!(
            "<link rel=\"alternate\" hreflang=\"{}\" href=\"{}\">\n",
            lang.code(),
            esc(&url)
        ));
    }
    if !page.index {
        head_extra.push_str("<meta name=\"robots\" content=\"noindex\">\n");
    }
    let props = Props {
        path: page.path.clone(),
        lang: page.lang,
    };
    let chrome = in_page(|| island("chrome", &props, "chrome"));
    format!(
        r##"<!doctype html>
<html lang="{lang}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
<meta name="description" content="{desc}">
<meta property="og:type" content="website">
<meta property="og:site_name" content="Lumivy">
<meta property="og:title" content="{title}">
<meta property="og:description" content="{desc}">
<meta name="theme-color" content="#f4f5f7" media="(prefers-color-scheme: light)">
<meta name="theme-color" content="#0d1122" media="(prefers-color-scheme: dark)">
<meta name="lumivy-base" content="{b}">
{head_extra}<link rel="icon" href="{b}favicon.svg" type="image/svg+xml">
<link rel="stylesheet" href="{b}{css}">
<link rel="modulepreload" href="{b}{js}">
<link rel="preload" href="{b}{wasm}" as="fetch" type="application/wasm" crossorigin>
<script>{theme}</script>
</head>
<body>
<a class="skip" href="#main">{skip}</a>
{chrome}
{body}
{footer}
<script type="module">import init from "{b}{js}";init({{module_or_path:"{b}{wasm}"}});</script>
</body>
</html>
"##,
        lang = page.lang.code(),
        title = esc(&page.title),
        desc = esc(&page.description),
        css = a.css,
        js = a.js,
        wasm = a.wasm,
        theme = THEME_SCRIPT,
        skip = esc(t.skip),
        body = page.body,
        footer = footer(t, ctx),
    )
}

fn write_page(out: &Path, page: &Page, ctx: &Ctx) -> Result<(), String> {
    let rel = page.path.trim_matches('/');
    let file = if page.path.ends_with(".html") {
        out.join(rel)
    } else {
        out.join(rel).join("index.html")
    };
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    fs::write(&file, document(page, ctx)).map_err(|e| format!("write {}: {e}", file.display()))
}

// ---------------------------------------------------------------- home

fn home(lang: Lang, ctx: &Ctx) -> Page {
    let t = lang.text();
    let path = lang.home().to_string();
    let props = Props {
        path: path.clone(),
        lang,
    };
    let install = "cargo add lumivy@0.5.0";
    let de = lang == Lang::De;
    let vote = in_page(|| island("vote", &props, "vote-stage"));
    let intro = render_to_string(&view! {
        <div class="idea-text">
            <h3>{if de { "Optimistische Updates" } else { "Optimistic updates" }}</h3>
            <p>{if de {
                "Stimme ab und beobachte den Zähler. Er steigt sofort. Simuliere dann einen Fehler. Nur die letzte Stimme wird zurückgenommen."
            } else {
                "Vote and watch the count change immediately. Then simulate a failed save. Only the last vote rolls back."
            }}</p>
            <a class="text-link" href={href("/docs/mutations/")}>{if de { "So funktioniert mutation" } else { "How mutation works" }}</a>
        </div>
    });
    let links = render_to_string(&view! {
        <div class="actions">
            <a class="text-link" href={href("/docs/forms/#forms-without-wasm")}>{if de { "Formulare ohne WASM" } else { "Forms without WASM" }}</a>
            <a class="text-link" href={href("/docs/axum/")}>{if de { "Axum einrichten" } else { "Set up Axum" }}</a>
            <a class="text-link" href={href("/docs/syntax/#9-components")}>{if de { "Benannte Props" } else { "Named props" }}</a>
            <a class="text-link" href={format!("{GITHUB_BLOB}/docs/lens.md#lens-doctor")}>"Lens Doctor"</a>
            <a class="text-link" href={href("/docs/migration/")}>{if de { "Umstieg von 0.4" } else { "Upgrade from 0.4" }}</a>
        </div>
    });
    let heading = if de {
        "Neu in Lumivy 0.5.0"
    } else {
        "New in Lumivy 0.5.0"
    };
    let release = format!(
        r#"<section class="section ideas" id="v050" aria-labelledby="release-title"><h2 class="section-title" id="release-title">{heading}</h2><article class="idea">{intro}{vote}</article>{links}</section>"#
    );
    let hero_island = in_page(|| island("hero", &props, "hero-stage"));
    let tour_island = in_page(|| island("tour", &props, "tour-stage"));
    let kb = format!("{:.1} KB", ctx.assets.script_kb());

    let ideas = fragment(t.ideas.iter().map(|idea| {
        view! {
            <article class="idea">
                <div class="idea-text">
                    <h3>{idea.title}</h3>
                    <p>{rich(idea.body)}</p>
                </div>
                {code_block("rust", idea.code, t.copy)}
            </article>
        }
    }));
    let spec_rows = fragment(t.spec.iter().map(|r| {
        view! {
            <tr>
                <th scope="row">{rich(r.metric)}</th>
                <td class="num">{r.value}</td>
                <td>{r.note}</td>
            </tr>
        }
    }));
    let steps = fragment(t.steps.iter().map(|s| {
        view! {
            <li class="step">
                <div class="step-text">
                    <h3>{s.title}</h3>
                    <p>{rich(s.body)}</p>
                </div>
                {code_block(s.lang, s.code, t.copy)}
            </li>
        }
    }));

    let top = render_to_string(&view! {
        <div class="hero-copy">
            <a class="text-link" href="#v050">{heading}</a>
            <h1 class="hero-title">{t.hero_title}</h1>
            <p class="lead">{rich(t.hero_lead)}</p>
            <div class="actions">
                <a class="btn" href={href(match lang { Lang::En => "/docs/tutorial/", Lang::De => "/docs/tutorial/de/" })}>{t.cta_primary}</a>
                <a class="btn quiet" href={GITHUB}>{t.cta_secondary}</a>
            </div>
            <div class="install">
                <p class="install-label">{t.install_label}</p>
                {code_block("sh", install, t.copy)}
            </div>
        </div>
    });
    let rest = render_to_string(&view! {
        <section class="section ideas" aria-labelledby="ideas-title">
            <h2 id="ideas-title" class="section-title">{t.ideas_title}</h2>
            {ideas}
        </section>
        <section class="section spec" aria-labelledby="spec-title">
            <div class="section-head">
                <h2 id="spec-title" class="section-title">{t.spec_title}</h2>
                <p>{t.spec_lead}</p>
            </div>
            <div class="table-wrap" tabindex="0">
                <table class="spec-table">
                    <thead><tr><th scope="col">{t.spec_head[0]}</th><th scope="col" class="num">{t.spec_head[1]}</th><th scope="col">{t.spec_head[2]}</th></tr></thead>
                    <tbody>
                        {spec_rows}
                        <tr class="spec-live">
                            <th scope="row">{t.spec_wasm}</th>
                            <td class="num">{kb}</td>
                            <td>{t.spec_wasm_note}</td>
                        </tr>
                    </tbody>
                </table>
            </div>
            <p><a class="text-link" href={href("/performance/")}>{t.spec_cta}</a></p>
        </section>
        <section class="section tour-section" aria-labelledby="tour-title">
            <div class="section-head">
                <h2 id="tour-title" class="section-title">{t.tour_title}</h2>
                <p>{t.tour_lead}</p>
            </div>
        </section>
    });
    let start = render_to_string(&view! {
        <section class="section start" aria-labelledby="start-title">
            <h2 id="start-title" class="section-title">{t.start_title}</h2>
            <ol class="steps">{steps}</ol>
        </section>
    });
    // The tour island goes inside its section, after the heading.
    let rest = match rest.rfind("</section>") {
        Some(i) => format!("{}{}{}", &rest[..i], tour_island, &rest[i..]),
        None => rest,
    };

    Page {
        path,
        lang,
        title: t.title.to_string(),
        description: t.description.to_string(),
        body: format!(
            "<main id=\"main\" class=\"home\"><section class=\"hero\">{top}{hero_island}</section>{release}{rest}{start}</main>"
        ),
        alternates: vec![(Lang::En, "/".into()), (Lang::De, "/de/".into())],
        index: true,
    }
}

// ---------------------------------------------------------------- docs

fn docs_nav(current: &str) -> String {
    let mut groups: Vec<&str> = Vec::new();
    for d in DOCS {
        if !groups.contains(&d.group) {
            groups.push(d.group);
        }
    }
    let link = |title: &'static str, path: String| {
        let cur = (path == current).then_some("page");
        view! { <li><a href={href(&path)} aria-current={cur}>{title}</a></li> }
    };
    let sections = fragment(groups.into_iter().map(|g| {
        let items = fragment(
            DOCS.iter()
                .filter(|d| d.group == g)
                .map(|d| link(d.title, doc_path(d.slug))),
        );
        view! {
            <div class="nav-section">
                <p class="nav-group">{g}</p>
                <ul>{items}</ul>
            </div>
        }
    }));
    let more = fragment([
        link("Performance", "/performance/".to_string()),
        link("Changelog", "/changelog/".to_string()),
    ]);
    render_to_string(&view! {
        <nav class="docs-nav" aria-label="Documentation">
            {sections}
            <div class="nav-section">
                <p class="nav-group">"More"</p>
                <ul>{more}</ul>
            </div>
        </nav>
    })
}

fn toc(headings: &[Heading]) -> String {
    if headings.len() < 2 {
        return String::new();
    }
    let items = fragment(headings.iter().map(|h| {
        let class = if h.level == 2 { "d1" } else { "d2" };
        view! { <li class={class}><a href={format!("#{}", h.id)}>{h.text.clone()}</a></li> }
    }));
    render_to_string(&view! {
        <nav class="toc" aria-labelledby="toc-title">
            <p id="toc-title" class="toc-title">"On this page"</p>
            <ul>{items}</ul>
        </nav>
    })
}

fn pager(i: usize) -> String {
    let prev = i.checked_sub(1).and_then(|p| DOCS.get(p));
    let next = DOCS.get(i + 1);
    let side = |d: Option<&lumivy_website::content::DocEntry>,
                rel: &'static str,
                label: &'static str| match d {
        Some(d) => view! {
            <a class={format!("pager-link {rel}")} href={href(&doc_path(d.slug))} rel={rel}>
                <span class="pager-label">{label}</span>
                <span class="pager-title">{d.title}</span>
            </a>
        },
        None => view! { <span></span> },
    };
    render_to_string(&view! {
        <nav class="pager" aria-label="Previous and next page">
            {side(prev, "prev", "Previous")}
            {side(next, "next", "Next")}
        </nav>
    })
}

fn article_page(doc: &Doc, sidebar_current: &str, below: String, source: &str) -> String {
    format!(
        "<div class=\"docs\">{nav}<main id=\"main\" class=\"docs-main\"><article class=\"prose\">{html}</article>{below}<p class=\"edit\"><a href=\"{GITHUB_BLOB}/{source}\">Edit this page on GitHub</a></p></main>{toc}</div>",
        nav = docs_nav(sidebar_current),
        html = doc.html,
        toc = toc(&doc.headings),
    )
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))
}

fn doc_page(
    path: String,
    lang: Lang,
    md: &str,
    i: usize,
    source: &str,
    alternates: Vec<(Lang, String)>,
) -> Page {
    let d = &DOCS[i];
    let doc = markdown::render(md, "docs", false);
    let body = article_page(&doc, &doc_path(d.slug), pager(i), source);
    let title = if doc.title.is_empty() {
        d.title.to_string()
    } else {
        doc.title.clone()
    };
    let description = match lang {
        Lang::En => format!("{title}: part of the Lumivy documentation, a Rust framework for web interfaces with fine-grained signals, server rendering and hydration."),
        Lang::De => format!("{title}: Teil der Lumivy-Dokumentation, einem Rust-Framework für Weboberflächen mit feingranularen Signalen, Server-Rendering und Hydration."),
    };
    Page {
        path,
        lang,
        title: format!("{title} | Lumivy docs"),
        description,
        body,
        alternates,
        index: true,
    }
}

fn docs_pages(ctx: &Ctx) -> Result<Vec<Page>, String> {
    let mut pages = Vec::new();
    for (i, d) in DOCS.iter().enumerate() {
        let original = read(&ctx.repo.join("docs").join(d.file))?;
        let path = doc_path(d.slug);
        let source = format!("docs/{}", d.file);
        match english_source(d.slug) {
            Some(en) => {
                let english = read(&ctx.repo.join("website").join(en))?;
                let de = format!("{path}de/");
                let alts = vec![(Lang::En, path.clone()), (Lang::De, de.clone())];
                pages.push(doc_page(
                    path,
                    Lang::En,
                    &english,
                    i,
                    &format!("website/{en}"),
                    alts.clone(),
                ));
                pages.push(doc_page(de, Lang::De, &original, i, &source, alts));
            }
            None => pages.push(doc_page(path, Lang::En, &original, i, &source, Vec::new())),
        }
    }
    Ok(pages)
}

// ---------------------------------------------------------------- other pages

fn page_head(title: &str, lead: &str) -> String {
    render_to_string(&view! {
        <header class="page-head">
            <h1>{title.to_string()}</h1>
            <p class="lead">{rich(lead)}</p>
        </header>
    })
}

struct DemoInfo {
    island: &'static str,
    title: &'static str,
    body: &'static str,
}

const DEMOS: [DemoInfo; 3] = [
    DemoInfo {
        island: "sortable",
        title: "Reorder a list",
        body: "Drag a row, or focus it and press Alt with an arrow key. Rows are keyed, so a move is a DOM move and focus stays on the row. Uses `on:dragstart`, `on:drop` and `current_event()`.",
    },
    DemoInfo {
        island: "settings",
        title: "A form that validates as you type",
        body: "`bind:value` on a text field, a select and a range input, `bind:checked` on a checkbox, and a computed error message. The panel shows the signals as they change.",
    },
    DemoInfo {
        island: "wave",
        title: "An SVG chart driven by signals",
        body: "Two inputs and a phase feed one computed path. Each change writes a single `d` attribute, and Play runs it once per frame.",
    },
];

fn playground(_ctx: &Ctx) -> Page {
    let props = Props {
        path: "/playground/".into(),
        lang: Lang::En,
    };
    let demos: String = DEMOS
        .iter()
        .map(|d| {
            let source = SOURCES
                .iter()
                .find(|(n, _)| *n == d.island)
                .map(|(_, s)| s.replace("\r\n", "\n"))
                .unwrap_or_default();
            let stage = in_page(|| island(d.island, &props, "demo-stage"));
            let head = render_to_string(&view! {
                <div class="demo-head">
                    <h2 id={format!("demo-{}", d.island)}>{d.title}</h2>
                    <p>{rich(d.body)}</p>
                </div>
            });
            let src = render_to_string(&view! {
                <details class="demo-source">
                    <summary>{format!("Source: src/demos/{}.rs", d.island)}</summary>
                    {code_block("rust", source.trim_end(), EN.copy)}
                </details>
            });
            format!(
                "<section class=\"demo\" aria-labelledby=\"demo-{}\">{head}{stage}{src}</section>",
                d.island
            )
        })
        .collect();
    Page {
        path: "/playground/".into(),
        lang: Lang::En,
        title: "Playground | Lumivy".into(),
        description: "Small apps built with Lumivy that run on the page: a reorderable list with drag and drop, a validating form and an SVG chart driven by signals.".into(),
        body: format!(
            "<main id=\"main\" class=\"page\">{}{demos}</main>",
            page_head("Playground", "Three small apps built with Lumivy. Each one runs on this page, and its full source is right below it.")
        ),
        alternates: Vec::new(),
        index: true,
    }
}

fn performance(ctx: &Ctx) -> Result<Page, String> {
    let props = Props {
        path: "/performance/".into(),
        lang: Lang::En,
    };
    let file = ctx.repo.join("docs/perf-budget.md");
    let md = fs::read_to_string(&file).map_err(|e| format!("read {}: {e}", file.display()))?;
    let doc = markdown::render(&md, "docs", true);
    let stage = in_page(|| island("bench", &props, "bench-stage"));
    let a = ctx.assets;
    let sizes = render_to_string(&view! {
        <section class="section sizes" aria-labelledby="sizes-title">
            <h2 id="sizes-title" class="section-title">"What this page loads"</h2>
            <div class="table-wrap" tabindex="0">
                <table class="spec-table">
                    <thead><tr><th scope="col">"Asset"</th><th scope="col" class="num">"gzip"</th></tr></thead>
                    <tbody>
                        <tr><th scope="row">"WebAssembly"</th><td class="num">{format!("{:.1} KB", a.wasm_gzip as f64 / 1024.0)}</td></tr>
                        <tr><th scope="row">"JavaScript glue"</th><td class="num">{format!("{:.1} KB", a.js_gzip as f64 / 1024.0)}</td></tr>
                        <tr><th scope="row">"CSS"</th><td class="num">{format!("{:.1} KB", a.css_gzip as f64 / 1024.0)}</td></tr>
                    </tbody>
                </table>
            </div>
        </section>
    });
    let body = format!(
        "<main id=\"main\" class=\"page\">{head}<section class=\"section bench-section\" aria-label=\"Benchmark\">{stage}</section>{sizes}<section class=\"section\"><h2 class=\"section-title\">Numbers from the repository</h2><article class=\"prose\">{html}</article></section></main>",
        head = page_head("Performance", "Run Lumivy's keyed-list benchmark in this browser, then compare it with the numbers measured in the repository. The rows below are real DOM nodes, created and updated by Lumivy."),
        html = doc.html,
    );
    Ok(Page {
        path: "/performance/".into(),
        lang: Lang::En,
        title: "Performance | Lumivy".into(),
        description: "Run Lumivy's keyed-list benchmark in your browser and see the measured signal, server rendering and router numbers from the repository.".into(),
        body,
        alternates: Vec::new(),
        index: true,
    })
}

fn changelog(ctx: &Ctx) -> Result<Page, String> {
    let file = ctx.repo.join("CHANGELOG.md");
    let md = fs::read_to_string(&file).map_err(|e| format!("read {}: {e}", file.display()))?;
    let doc = markdown::render(&md, "", true);
    let body = format!(
        "<div class=\"docs\">{nav}<main id=\"main\" class=\"docs-main\">{head}<article class=\"prose\">{html}</article><p class=\"edit\"><a href=\"{GITHUB_BLOB}/CHANGELOG.md\">Edit this page on GitHub</a></p></main>{toc}</div>",
        nav = docs_nav("/changelog/"),
        head = page_head("Changelog", "Notable changes to Lumivy, newest first."),
        html = doc.html,
        toc = toc(&doc.headings),
    );
    Ok(Page {
        path: "/changelog/".into(),
        lang: Lang::En,
        title: "Changelog | Lumivy".into(),
        description: "Notable changes to Lumivy, the Rust framework for web interfaces.".into(),
        body,
        alternates: Vec::new(),
        index: true,
    })
}

fn not_found() -> Page {
    let t = &EN;
    let body = render_to_string(&view! {
        <main id="main" class="page not-found">
            <p class="nf-code" aria-hidden="true">"404"</p>
            <h1>{t.nf_title}</h1>
            <p class="lead">{t.nf_body}</p>
            <div class="actions">
                <button type="button" class="btn" data-open-search="">{t.search}</button>
                <a class="btn quiet" href={href("/")}>{t.nf_home}</a>
            </div>
        </main>
    });
    Page {
        path: "/404.html".into(),
        lang: Lang::En,
        title: "Page not found | Lumivy".into(),
        description: "This page doesn't exist.".into(),
        body,
        alternates: Vec::new(),
        index: false,
    }
}

/// Renders every page into `out`; returns the paths written.
pub fn write_all(out: &Path, ctx: &Ctx) -> Result<Vec<String>, String> {
    let mut pages = vec![home(Lang::En, ctx), home(Lang::De, ctx)];
    pages.extend(docs_pages(ctx)?);
    pages.push(playground(ctx));
    pages.push(performance(ctx)?);
    pages.push(changelog(ctx)?);
    pages.push(not_found());
    let mut written = Vec::new();
    for p in &pages {
        write_page(out, p, ctx)?;
        if p.index {
            written.push(p.path.clone());
        }
    }
    Ok(written)
}
