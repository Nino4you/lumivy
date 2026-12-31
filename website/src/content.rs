//! Site map, URLs and the words on the pages.

use std::cell::RefCell;

pub use crate::docs_list::{doc_path, english_source, DocEntry, DOCS, TRANSLATED};

pub const GITHUB: &str = "https://github.com/Nino4you/lumivy";
pub const GITHUB_BLOB: &str = "https://github.com/Nino4you/lumivy/blob/main";

thread_local! {
    static BASE: RefCell<String> = RefCell::new("/".to_string());
}

/// Sets the path the site is served under, e.g. `/` or `/lumivy/`.
pub fn set_base(base: &str) {
    let mut b = String::from("/");
    b.push_str(base.trim_matches('/'));
    if b.len() > 1 {
        b.push('/');
    }
    BASE.with(|c| *c.borrow_mut() = b);
}

pub fn base() -> String {
    BASE.with(|c| c.borrow().clone())
}

/// URL for a site path (`/docs/` -> `/lumivy/docs/` under base `/lumivy/`).
pub fn href(path: &str) -> String {
    BASE.with(|c| {
        let b = c.borrow();
        format!("{}{}", b, path.trim_start_matches('/'))
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    De,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::De => "de",
        }
    }

    pub fn parse(s: &str) -> Lang {
        if s == "de" {
            Lang::De
        } else {
            Lang::En
        }
    }

    /// Start page for this language.
    pub fn home(self) -> &'static str {
        match self {
            Lang::En => "/",
            Lang::De => "/de/",
        }
    }

    pub fn text(self) -> &'static Text {
        match self {
            Lang::En => &EN,
            Lang::De => &DE,
        }
    }
}

/// Main navigation: label key and path.
pub fn nav(t: &Text) -> [(&'static str, &'static str); 4] {
    [
        (t.nav_docs, "/docs/"),
        (t.nav_playground, "/playground/"),
        (t.nav_performance, "/performance/"),
        (t.nav_changelog, "/changelog/"),
    ]
}

pub struct Idea {
    pub title: &'static str,
    pub body: &'static str,
    pub code: &'static str,
}

pub struct SpecRow {
    pub metric: &'static str,
    pub value: &'static str,
    pub note: &'static str,
}

pub struct Step {
    pub title: &'static str,
    pub body: &'static str,
    pub lang: &'static str,
    pub code: &'static str,
}

pub struct Text {
    pub nav_docs: &'static str,
    pub nav_playground: &'static str,
    pub nav_performance: &'static str,
    pub nav_changelog: &'static str,
    pub skip: &'static str,
    pub search: &'static str,
    pub search_placeholder: &'static str,
    pub search_empty: &'static str,
    pub search_hint: &'static str,
    pub theme: &'static str,
    pub menu: &'static str,
    pub github: &'static str,
    pub other_lang: &'static str,
    pub copy: &'static str,
    pub copied: &'static str,
    pub copy_failed: &'static str,

    pub title: &'static str,
    pub description: &'static str,
    pub hero_title: &'static str,
    pub hero_lead: &'static str,
    pub cta_primary: &'static str,
    pub cta_secondary: &'static str,
    pub install_label: &'static str,

    pub demo_caption: &'static str,
    pub cart_title: &'static str,
    pub cart_items: &'static str,
    pub cart_total: &'static str,
    pub add: &'static str,
    pub remove: &'static str,
    pub writes: &'static str,
    pub runs: &'static str,
    pub tree_label: &'static str,
    pub money_prefix: &'static str,
    pub money_suffix: &'static str,
    pub decimal: char,

    pub ideas_title: &'static str,
    pub ideas: [Idea; 3],

    pub spec_title: &'static str,
    pub spec_lead: &'static str,
    pub spec_head: [&'static str; 3],
    pub spec: [SpecRow; 7],
    pub spec_wasm: &'static str,
    pub spec_wasm_note: &'static str,
    pub spec_cta: &'static str,

    pub tour_title: &'static str,
    pub tour_lead: &'static str,
    pub tour_tabs: [(&'static str, &'static str); 4],

    pub start_title: &'static str,
    pub steps: [Step; 3],

    pub footer_note: &'static str,
    pub built_from: &'static str,

    pub nf_title: &'static str,
    pub nf_body: &'static str,
    pub nf_home: &'static str,
}

const STEP_NEW: &str = r#"cargo install lumivy-cli --version 0.5.0 --locked
lumivy new my-app
cd my-app"#;

const STEP_VIEW: &str = include_str!("../../crates/lumivy-cli/templates/counter.rs");

const STEP_RUN: &str = r#"lumivy check
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130
lumivy dev --port 8080"#;

const IDEA_SIGNALS: &str = r#"let count = signal(0);

view! {
    <p>"Count: " {count}</p>
    <button on:click={move || count.update(|n| *n += 1)}>"+1"</button>
}"#;

const IDEA_SSR: &str = r#"// Server: HTML for the first response
let html = lumivy::render_app(app);

// Browser: attach the same view to that HTML
let mount = lumivy::hydrate_app("app", app).unwrap();"#;

const IDEA_DESIGN: &str = r#"view! {
    <button class="tab"
        class:active={move || tab.get() == "home"}
        style:opacity={move || if busy.get() { "0.5" } else { "1" }}>
        "Home"
    </button>
}"#;

pub static EN: Text = Text {
    nav_docs: "Docs",
    nav_playground: "Playground",
    nav_performance: "Performance",
    nav_changelog: "Changelog",
    skip: "Skip to content",
    search: "Search",
    search_placeholder: "Search pages and sections",
    search_empty: "Nothing matches. Try a shorter word.",
    search_hint: "Enter opens, arrows move, Esc closes",
    theme: "Switch light or dark theme",
    menu: "Menu",
    github: "Lumivy on GitHub",
    other_lang: "Deutsch",
    copy: "Copy",
    copied: "Copied to the clipboard",
    copy_failed: "Copy failed. Select the text and copy it by hand.",

    title: "Lumivy: Rust UI that updates only what changed",
    description: "Lumivy is a Rust framework for web interfaces. Each text node and attribute is bound to the signals it reads, so a change updates exactly that node. Server rendering and hydration use the same views.",
    hero_title: "Change one value, update one node.",
    hero_lead: "Lumivy is a Rust framework for web interfaces. Every text node and attribute is bound to the signals it reads, so a change runs one small update instead of re-rendering a component. The same views render on the server and hydrate in the browser.",
    cta_primary: "Start the tutorial",
    cta_secondary: "View on GitHub",
    install_label: "Add Lumivy from crates.io.",

    demo_caption: "This cart is a Lumivy component. The tree below it is its DOM. Add an item and watch which nodes get written.",
    cart_title: "Cart",
    cart_items: "Items",
    cart_total: "Total",
    add: "Add item",
    remove: "Remove item",
    writes: "DOM writes",
    runs: "Component runs",
    tree_label: "DOM tree of the cart, with the nodes each signal writes to",
    money_prefix: "€",
    money_suffix: "",
    decimal: '.',

    ideas_title: "How Lumivy works",
    ideas: [
        Idea {
            title: "Signals instead of diffing",
            body: "Write `{count}` in a view and Lumivy creates one effect for that text node. When `count` changes, that effect runs and writes the new text. There is no virtual DOM and nothing to compare.",
            code: IDEA_SIGNALS,
        },
        Idea {
            title: "One view tree for server and browser",
            body: "`render_to_string` turns a view into HTML on the server. `hydrate` attaches the same view to that HTML in the browser and reuses the nodes instead of building them again. This site works that way.",
            code: IDEA_SSR,
        },
        Idea {
            title: "Your design, your CSS",
            body: "Lumivy ships no styles and no component library. Use plain classes, Tailwind or CSS variables, and bind them with `class:` and `style:` where they change.",
            code: IDEA_DESIGN,
        },
    ],

    spec_title: "Measured in the repository",
    spec_lead: "The first three rows show median timings from five runs of Lumivy 0.5.0 on Windows x86_64. The remaining rows show reference measurements and the size of this build.",
    spec_head: ["Operation", "Measured", "Guaranteed by tests"],
    spec: [
        SpecRow { metric: "Signal write that reaches one effect", value: "~9.3 ns", note: "Exactly one effect run per write" },
        SpecRow { metric: "Write inside batch(), per set", value: "~1.7 ns", note: "One run per batch" },
        SpecRow { metric: "Diamond dependency, per set", value: "~47.7 ns", note: "One effect run with both values" },
        SpecRow { metric: "Server render of 100 dynamic nodes", value: "~2.3 µs", note: "1 heap allocation" },
        SpecRow { metric: "Router lookup that misses", value: "~10–36 ns", note: "0 heap allocations" },
        SpecRow { metric: "Create 1,000 keyed rows in Chromium", value: "5.0 ms", note: "Median of 3 runs" },
        SpecRow { metric: "Swap two of 1,000 rows", value: "0.2 ms", note: "2 DOM moves" },
    ],
    spec_wasm: "WebAssembly for this site",
    spec_wasm_note: "Measured when this site was built",
    spec_cta: "Run the list benchmark in your browser",

    tour_title: "Four snippets",
    tour_lead: "Each snippet is compiled and tested with the site, so it matches the current API.",
    tour_tabs: [
        ("Counter", "A signal, a closure in the view and a click handler. Only the closure runs again."),
        ("Lists", "for_each keys every row. New keys render, removed rows dispose their effects, and a reorder moves DOM nodes."),
        ("Forms", "bind:value and bind:checked keep inputs and signals in sync, select included."),
        ("Routing", "Routes with parameters and a view per route. A miss allocates nothing."),
    ],

    start_title: "Start in three steps",
    steps: [
        Step { title: "Create a project", body: "Install the CLI from crates.io. The new app includes a counter, an interaction test and `AGENTS.md`.", lang: "sh", code: STEP_NEW },
        Step { title: "Open src/lib.rs", body: "Edit `app()` to change both the HTML preview and the browser UI. The generated counter uses one signal.", lang: "rust", code: STEP_VIEW },
        Step { title: "Test and run", body: "Run native tests first. Install the browser tools once, then use `lumivy dev` for live reload.", lang: "sh", code: STEP_RUN },
    ],

    footer_note: "MIT licensed. Every page on this site is rendered by Lumivy at build time, and its interactive parts are hydrated in the browser.",
    built_from: "Built from",

    nf_title: "This page doesn't exist",
    nf_body: "The address may be mistyped, or the page has moved. Search the docs, or go to the start page.",
    nf_home: "Go to the start page",
};

pub static DE: Text = Text {
    nav_docs: "Doku",
    nav_playground: "Playground",
    nav_performance: "Performance",
    nav_changelog: "Changelog",
    skip: "Zum Inhalt springen",
    search: "Suchen",
    search_placeholder: "Seiten und Abschnitte durchsuchen",
    search_empty: "Kein Treffer. Versuch ein kürzeres Wort.",
    search_hint: "Enter öffnet, Pfeiltasten wählen, Esc schließt",
    theme: "Helles oder dunkles Design",
    menu: "Menü",
    github: "Lumivy auf GitHub",
    other_lang: "English",
    copy: "Kopieren",
    copied: "In die Zwischenablage kopiert",
    copy_failed: "Kopieren fehlgeschlagen. Markier den Text und kopier ihn von Hand.",

    title: "Lumivy: Rust-UI, die nur aktualisiert, was sich ändert",
    description: "Lumivy ist ein Rust-Framework für Weboberflächen. Jeder Textknoten und jedes Attribut ist an die Signale gebunden, die es liest. Eine Änderung aktualisiert genau diesen Knoten. Server-Rendering und Hydration nutzen dieselben Views.",
    hero_title: "Ein Wert ändert sich, ein Knoten folgt.",
    hero_lead: "Lumivy ist ein Rust-Framework für Weboberflächen. Jeder Textknoten und jedes Attribut ist an die Signale gebunden, die es liest. Eine Änderung löst deshalb ein kleines Update aus, statt eine Komponente neu zu rendern. Dieselben Views rendern auf dem Server und werden im Browser hydriert.",
    cta_primary: "Tutorial starten",
    cta_secondary: "Auf GitHub ansehen",
    install_label: "Lumivy von crates.io einbinden.",

    demo_caption: "Dieser Warenkorb ist eine Lumivy-Komponente. Darunter steht sein DOM-Baum. Leg einen Artikel hinein und sieh, welche Knoten geschrieben werden.",
    cart_title: "Warenkorb",
    cart_items: "Artikel",
    cart_total: "Summe",
    add: "Artikel hinzufügen",
    remove: "Artikel entfernen",
    writes: "DOM-Schreibvorgänge",
    runs: "Komponenten-Läufe",
    tree_label: "DOM-Baum des Warenkorbs mit den Knoten, die jedes Signal schreibt",
    money_prefix: "",
    money_suffix: " €",
    decimal: ',',

    ideas_title: "So funktioniert Lumivy",
    ideas: [
        Idea {
            title: "Signale statt Vergleichen",
            body: "Steht `{count}` in einem View, legt Lumivy für diesen Textknoten genau einen Effekt an. Ändert sich `count`, läuft dieser Effekt und schreibt den neuen Text. Es gibt kein virtuelles DOM und nichts zu vergleichen.",
            code: IDEA_SIGNALS,
        },
        Idea {
            title: "Ein View-Baum für Server und Browser",
            body: "`render_to_string` macht auf dem Server HTML aus einem View. `hydrate` hängt im Browser denselben View an dieses HTML und übernimmt die Knoten, statt sie neu zu bauen. Diese Website funktioniert genau so.",
            code: IDEA_SSR,
        },
        Idea {
            title: "Dein Design, dein CSS",
            body: "Lumivy bringt weder Styles noch eine Komponentenbibliothek mit. Nimm normale Klassen, Tailwind oder CSS-Variablen und binde sie mit `class:` und `style:` dort, wo sie sich ändern.",
            code: IDEA_DESIGN,
        },
    ],

    spec_title: "Gemessen im Repository",
    spec_lead: "Die ersten drei Zeilen zeigen den Median aus fünf Messläufen mit Lumivy 0.5.0 unter Windows x86_64. Darunter stehen Referenzwerte und die Größe dieses Builds.",
    spec_head: ["Vorgang", "Gemessen", "Durch Tests garantiert"],
    spec: [
        SpecRow { metric: "Signal-Schreiben, das einen Effekt erreicht", value: "~9,3 ns", note: "Genau ein Effektlauf pro Schreiben" },
        SpecRow { metric: "Schreiben in batch(), pro Set", value: "~1,7 ns", note: "Ein Lauf pro Batch" },
        SpecRow { metric: "Rauten-Abhängigkeit, pro Set", value: "~47,7 ns", note: "Ein Effektlauf mit beiden Werten" },
        SpecRow { metric: "Server-Rendering von 100 dynamischen Knoten", value: "~2,3 µs", note: "1 Heap-Allokation" },
        SpecRow { metric: "Router-Suche ohne Treffer", value: "~10–36 ns", note: "0 Heap-Allokationen" },
        SpecRow { metric: "1.000 Zeilen mit Schlüssel anlegen (Chromium)", value: "5,0 ms", note: "Median aus 3 Läufen" },
        SpecRow { metric: "Zwei von 1.000 Zeilen tauschen", value: "0,2 ms", note: "2 DOM-Verschiebungen" },
    ],
    spec_wasm: "WebAssembly dieser Website",
    spec_wasm_note: "Beim Build dieser Seite gemessen",
    spec_cta: "Listen-Benchmark im Browser ausführen",

    tour_title: "Vier Beispiele",
    tour_lead: "Jedes Beispiel wird mit der Website kompiliert und getestet und passt deshalb zur aktuellen API.",
    tour_tabs: [
        ("Zähler", "Ein Signal, eine Closure im View und ein Klick-Handler. Nur die Closure läuft erneut."),
        ("Listen", "for_each gibt jeder Zeile einen Schlüssel. Neue Schlüssel werden gerendert, entfernte Zeilen räumen ihre Effekte auf, und beim Umsortieren werden DOM-Knoten verschoben."),
        ("Formulare", "bind:value und bind:checked halten Eingaben und Signale synchron, auch bei select."),
        ("Routing", "Routen mit Parametern und ein View pro Route. Ein Fehltreffer allokiert nichts."),
    ],

    start_title: "In drei Schritten starten",
    steps: [
        Step { title: "Projekt anlegen", body: "Installiere die CLI von crates.io. Das Projekt enthält einen Zähler, einen Klicktest und eine `AGENTS.md`.", lang: "sh", code: STEP_NEW },
        Step { title: "src/lib.rs öffnen", body: "Ändere `app()` für die HTML-Vorschau und die Browser-Oberfläche. Der Zähler verwendet ein Signal.", lang: "rust", code: STEP_VIEW },
        Step { title: "Testen und starten", body: "Starte zuerst die nativen Tests. Installiere einmalig die Browser-Werkzeuge und nutze danach `lumivy dev` mit Live-Reload.", lang: "sh", code: STEP_RUN },
    ],

    footer_note: "MIT-Lizenz. Jede Seite dieser Website wird beim Build von Lumivy gerendert, ihre interaktiven Teile werden im Browser hydriert.",
    built_from: "Gebaut aus",

    nf_title: "Diese Seite gibt es nicht",
    nf_body: "Vielleicht ist die Adresse vertippt, oder die Seite ist umgezogen. Durchsuch die Doku oder geh zur Startseite.",
    nf_home: "Zur Startseite",
};

/// The same page in the other language, if the site has it.
pub fn alternate(path: &str, lang: Lang) -> Option<(Lang, String)> {
    let other = match lang {
        Lang::En => Lang::De,
        Lang::De => Lang::En,
    };
    if path == lang.home() {
        return Some((other, other.home().to_string()));
    }
    TRANSLATED.iter().find_map(|(slug, _)| {
        let en = doc_path(slug);
        let de = format!("{en}de/");
        match lang {
            Lang::En if path == en => Some((other, de)),
            Lang::De if path == de => Some((other, en)),
            _ => None,
        }
    })
}
