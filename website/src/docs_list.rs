//! The documentation pages, in sidebar order. Shared by `build.rs`.

pub struct DocEntry {
    /// URL segment under `/docs/`; empty for the docs start page.
    pub slug: &'static str,
    pub title: &'static str,
    /// File name in the repository's `docs/` folder.
    pub file: &'static str,
    pub group: &'static str,
}

pub const DOCS: &[DocEntry] = &[
    DocEntry {
        slug: "",
        title: "Overview",
        file: "README.md",
        group: "Start here",
    },
    DocEntry {
        slug: "agents",
        title: "Coding agents",
        file: "agents.md",
        group: "Start here",
    },
    DocEntry {
        slug: "tutorial",
        title: "Tutorial",
        file: "tutorial.md",
        group: "Start here",
    },
    DocEntry {
        slug: "syntax",
        title: "Syntax guide",
        file: "syntax.md",
        group: "Guides",
    },
    DocEntry {
        slug: "reactivity",
        title: "Reactivity",
        file: "reactivity.md",
        group: "Guides",
    },
    DocEntry {
        slug: "views",
        title: "Views and SSR",
        file: "views.md",
        group: "Guides",
    },
    DocEntry {
        slug: "streaming",
        title: "Async SSR streaming",
        file: "streaming.md",
        group: "Guides",
    },
    DocEntry {
        slug: "routing",
        title: "Routing",
        file: "routing.md",
        group: "Guides",
    },
    DocEntry {
        slug: "head",
        title: "Title and meta tags",
        file: "head.md",
        group: "Guides",
    },
    DocEntry {
        slug: "server-functions",
        title: "Server functions",
        file: "server-functions.md",
        group: "Guides",
    },
    DocEntry {
        slug: "mutations",
        title: "Saving data",
        file: "mutations.md",
        group: "Guides",
    },
    DocEntry {
        slug: "axum",
        title: "Serving with axum",
        file: "axum.md",
        group: "Guides",
    },
    DocEntry {
        slug: "forms",
        title: "Forms and validation",
        file: "forms.md",
        group: "Guides",
    },
    DocEntry {
        slug: "wasm-and-hydration",
        title: "WASM and hydration",
        file: "wasm-and-hydration.md",
        group: "Guides",
    },
    DocEntry {
        slug: "i18n",
        title: "Internationalization",
        file: "i18n.md",
        group: "Guides",
    },
    DocEntry {
        slug: "a11y",
        title: "Accessibility primitives",
        file: "a11y.md",
        group: "Guides",
    },
    DocEntry {
        slug: "ci-local",
        title: "Local CI checks",
        file: "ci-local.md",
        group: "Project",
    },
    DocEntry {
        slug: "stability",
        title: "API stability",
        file: "stability.md",
        group: "Project",
    },
    DocEntry {
        slug: "migration",
        title: "Migration guide",
        file: "migration.md",
        group: "Project",
    },
    DocEntry {
        slug: "roadmap",
        title: "Roadmap",
        file: "ROADMAP.md",
        group: "Project",
    },
];

/// Docs written in German, with the English translation the site shows
/// (path relative to the website crate). The original is published at
/// `<page>/de/`.
pub const TRANSLATED: &[(&str, &str)] = &[("tutorial", "content/tutorial.en.md")];

/// The English translation of a doc page, if it has one.
pub fn english_source(slug: &str) -> Option<&'static str> {
    TRANSLATED.iter().find(|(s, _)| *s == slug).map(|(_, f)| *f)
}

/// Site path of a doc page, e.g. `/docs/syntax/`.
pub fn doc_path(slug: &str) -> String {
    if slug.is_empty() {
        "/docs/".to_string()
    } else {
        format!("/docs/{slug}/")
    }
}
