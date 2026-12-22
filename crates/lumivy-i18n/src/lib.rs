#![cfg_attr(doctest, doc = include_str!("../README.md"))]

//! Minimal i18n for Lumivy: a locale signal plus string lookup.
//!
//! Simplified implementation of `docs/i18n.md`: one `Signal<Locale>`
//! source of truth, `t()` for an untracked snapshot, `t_tracked()`
//! for use inside an effect/computed, fallback chain
//! active locale -> fallback locale -> key verbatim, and plain
//! `{name}` interpolation via [`interpolate_tpl`] and plurals via
//! [`I18n::t_plural`]. No dictionary `Computed`, live-signal cache or
//! locale formatting.

use lumivy_core::{signal, Signal};
use std::collections::HashMap;
use std::fmt;

/// A language: one of the built-in ones, or any other as
/// [`Locale::Other`]. Create it with [`Locale::new`], then `en` and `de`
/// always become their own variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum Locale {
    #[default]
    En,
    De,
    /// Any other language by its BCP 47 tag, for example `"fr"` or `"pt-BR"`.
    Other(&'static str),
}

impl Locale {
    /// The built-in locales, for parity checks over dictionary tables.
    pub const ALL: [Locale; 2] = [Locale::En, Locale::De];

    /// The locale for `tag`, written the way your dictionary uses it.
    ///
    /// ```rust
    /// use lumivy_i18n::Locale;
    ///
    /// assert_eq!(Locale::new("fr"), Locale::Other("fr"));
    /// assert_eq!(Locale::new("de"), Locale::De);
    /// ```
    pub fn new(tag: &'static str) -> Locale {
        match tag {
            "en" => Locale::En,
            "de" => Locale::De,
            _ => Locale::Other(tag),
        }
    }

    /// Parse a BCP 47 tag by its primary subtag: `"de-DE"` and
    /// `"de-AT"` are `De`, `"en-US"` is `En`. Case-insensitive;
    /// `_` is accepted as a separator too. Unknown or empty
    /// input is `None` — the caller picks the fallback. Knows only the
    /// built-in locales, see [`I18n::find_locale`] for your own.
    pub fn parse(tag: &str) -> Option<Locale> {
        let primary = tag.trim().split(['-', '_']).next().unwrap_or("");
        if primary.eq_ignore_ascii_case("en") {
            Some(Locale::En)
        } else if primary.eq_ignore_ascii_case("de") {
            Some(Locale::De)
        } else {
            None
        }
    }

    /// The BCP 47 tag: `"en"`, `"de"` or the one of [`Locale::Other`].
    pub fn as_str(&self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::De => "de",
            Locale::Other(tag) => tag,
        }
    }
}

/// The CLDR plural categories, the last part of a plural key such as
/// `"items.one"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Plural {
    Zero,
    One,
    Two,
    Few,
    Many,
    Other,
}

impl Plural {
    /// The category of the whole number `n` in `locale`. Languages without
    /// their own rule here use the English one: `One` for 1, else `Other`.
    pub fn of(locale: Locale, n: u64) -> Plural {
        use Plural::*;
        let tag = locale.as_str();
        let lang = tag.split(['-', '_']).next().unwrap_or(tag);
        let (d, h) = (n % 10, n % 100);
        let teen = (11..=19).contains(&h);
        let few = (2..=4).contains(&d) && !(12..=14).contains(&h);
        match lang {
            "ja" | "zh" | "ko" | "vi" | "th" | "id" | "ms" | "lo" | "my" | "km" => Other,
            "pt" if tag.eq_ignore_ascii_case("pt-PT") && n != 1 => Other,
            "fr" | "pt" | "hy" | "hi" | "bn" | "fa" | "am" if n <= 1 => One,
            "ru" | "uk" | "be" => match d {
                1 if h != 11 => One,
                _ if few => Few,
                _ => Many,
            },
            "pl" => match n {
                1 => One,
                _ if few => Few,
                _ => Many,
            },
            "sr" | "hr" | "bs" => match d {
                1 if h != 11 => One,
                _ if few => Few,
                _ => Other,
            },
            "cs" | "sk" if (2..=4).contains(&n) => Few,
            "sl" => match h {
                1 => One,
                2 => Two,
                3 | 4 => Few,
                _ => Other,
            },
            "lt" => match d {
                1 if !teen => One,
                2..=9 if !teen => Few,
                _ => Other,
            },
            "lv" => match d {
                _ if d == 0 || teen => Zero,
                1 => One,
                _ => Other,
            },
            "ro" if n != 1 && (n == 0 || (1..=19).contains(&h)) => Few,
            "ar" => match (n, h) {
                (0, _) => Zero,
                (1, _) => One,
                (2, _) => Two,
                (_, 3..=10) => Few,
                (_, 11..) => Many,
                _ => Other,
            },
            "he" if n == 2 => Two,
            _ if n == 1 => One,
            _ => Other,
        }
    }

    /// The key part: `"zero"`, `"one"`, `"two"`, `"few"`, `"many"`, `"other"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Plural::Zero => "zero",
            Plural::One => "one",
            Plural::Two => "two",
            Plural::Few => "few",
            Plural::Many => "many",
            Plural::Other => "other",
        }
    }
}

impl fmt::Display for Locale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error returned by `Locale::from_str` for an unrecognised tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseLocaleError;

impl fmt::Display for ParseLocaleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("unknown locale tag")
    }
}

impl std::error::Error for ParseLocaleError {}

impl std::str::FromStr for Locale {
    type Err = ParseLocaleError;

    fn from_str(s: &str) -> Result<Locale, ParseLocaleError> {
        Locale::parse(s).ok_or(ParseLocaleError)
    }
}

/// Interpolation: replace each `{name}` with the first param of
/// that name. Single left-to-right pass; an unknown placeholder
/// stays verbatim, unused params are ignored, and a `{` with no
/// closing `}` leaves the rest of the template verbatim. There
/// is no brace escaping: `{` always starts a placeholder.
pub fn interpolate_tpl(tpl: &str, params: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(tpl.len());
    let mut i = 0;
    while i < tpl.len() {
        match tpl[i..].find('{') {
            Some(rel_open) => {
                if rel_open > 0 {
                    out.push_str(&tpl[i..i + rel_open]);
                }
                let brace_pos = i + rel_open;
                match tpl[brace_pos + 1..].find('}') {
                    Some(rel_close) => {
                        let name = &tpl[brace_pos + 1..brace_pos + 1 + rel_close];
                        match params.iter().find(|(n, _)| *n == name) {
                            Some((_, value)) => out.push_str(value),
                            None => out.push_str(&tpl[brace_pos..=brace_pos + 1 + rel_close]),
                        }
                        i = brace_pos + rel_close + 2;
                    }
                    None => {
                        out.push_str(&tpl[brace_pos..]);
                        break;
                    }
                }
            }
            None => {
                out.push_str(&tpl[i..]);
                break;
            }
        }
    }
    out
}

/// Long-lived i18n context: owns the locale signal (the source of
/// truth), the fallback locale, and the app-supplied dictionary.
/// Create once at app setup and keep alive for the tree's lifetime.
pub struct I18n {
    pub locale: Signal<Locale>,
    pub fallback: Locale,
    pub dict: HashMap<(Locale, &'static str), &'static str>,
}

impl I18n {
    /// New context with an initial locale, a fallback locale, and
    /// a `(locale, key) -> template` dictionary.
    pub fn new(
        locale: Locale,
        fallback: Locale,
        dict: HashMap<(Locale, &'static str), &'static str>,
    ) -> Self {
        Self {
            locale: signal(locale),
            fallback,
            dict,
        }
    }

    /// New context from `(locale, key, template)` entries.
    pub fn with_entries(
        locale: Locale,
        fallback: Locale,
        entries: &[(Locale, &'static str, &'static str)],
    ) -> Self {
        let dict = entries
            .iter()
            .map(|(loc, key, tpl)| ((*loc, *key), *tpl))
            .collect();
        Self::new(locale, fallback, dict)
    }

    /// New context with an empty dictionary.
    pub fn empty(locale: Locale, fallback: Locale) -> Self {
        Self::new(locale, fallback, HashMap::new())
    }

    /// Add or replace one entry. Returns the previous template.
    pub fn insert(
        &mut self,
        locale: Locale,
        key: &'static str,
        value: &'static str,
    ) -> Option<&'static str> {
        self.dict.insert((locale, key), value)
    }

    /// Switch the active locale. Clones of `locale` handed out
    /// earlier observe the change.
    pub fn set_locale(&self, locale: Locale) {
        self.locale.set(locale);
    }

    /// Current locale, read untracked (event handlers, setup).
    pub fn current_locale(&self) -> Locale {
        self.locale.get_untracked()
    }

    /// Untracked lookup: a snapshot of the current locale.
    /// Resolution: active -> fallback -> the key itself verbatim.
    /// Never panics on missing data.
    pub fn t(&self, key: &str) -> String {
        self.lookup_str(self.current_locale(), key).to_owned()
    }

    /// Tracked lookup for use inside an effect/computed: reads
    /// the locale signal with `get()`, so the caller re-runs when
    /// the locale switches. Same fallback chain as [`I18n::t`].
    pub fn t_tracked(&self, key: &str) -> String {
        self.lookup_str(self.locale.get(), key).to_owned()
    }

    /// Untracked lookup plus [`interpolate_tpl`] over the template.
    pub fn t_with(&self, key: &str, params: &[(&str, String)]) -> String {
        interpolate_tpl(self.lookup_str(self.current_locale(), key), params)
    }

    /// Tracked lookup plus [`interpolate_tpl`].
    pub fn t_tracked_with(&self, key: &str, params: &[(&str, String)]) -> String {
        interpolate_tpl(self.lookup_str(self.locale.get(), key), params)
    }

    /// Untracked plural lookup: the template under `key` plus the category
    /// of `n`, for example `"items.one"`, else `"items.other"`. `{n}` is the
    /// number, `params` fill the other placeholders.
    ///
    /// ```rust
    /// use lumivy_i18n::{I18n, Locale};
    ///
    /// let pl = Locale::new("pl");
    /// let i18n = I18n::with_entries(pl, Locale::En, &[
    ///     (pl, "files.one", "{n} plik"),
    ///     (pl, "files.few", "{n} pliki"),
    ///     (pl, "files.many", "{n} plików"),
    ///     (Locale::En, "users.one", "{n} user"),
    ///     (Locale::En, "users.other", "{n} users"),
    /// ]);
    /// assert_eq!(i18n.t_plural("files", 3, &[]), "3 pliki");
    /// assert_eq!(i18n.t_plural("files", 5, &[]), "5 plików");
    /// // Missing in Polish: the fallback locale with its own rule.
    /// assert_eq!(i18n.t_plural("users", 5, &[]), "5 users");
    /// ```
    pub fn t_plural(&self, key: &str, n: u64, params: &[(&str, String)]) -> String {
        self.plural(self.current_locale(), key, n, params)
    }

    /// Tracked [`I18n::t_plural`].
    pub fn t_tracked_plural(&self, key: &str, n: u64, params: &[(&str, String)]) -> String {
        self.plural(self.locale.get(), key, n, params)
    }

    fn plural(&self, active: Locale, key: &str, n: u64, params: &[(&str, String)]) -> String {
        for locale in [active, self.fallback] {
            for cat in [Plural::of(locale, n), Plural::Other] {
                if let Some(tpl) = self.raw(locale, &[key, ".", cat.as_str()].concat()) {
                    let mut all = vec![("n", n.to_string())];
                    all.extend(params.iter().cloned());
                    return interpolate_tpl(tpl, &all);
                }
            }
        }
        key.to_owned()
    }

    /// The dictionary's locale for a browser or `Accept-Language` tag: the
    /// same tag, else one with the same language. Case and `_` do not matter.
    ///
    /// ```rust
    /// use lumivy_i18n::{I18n, Locale};
    ///
    /// let fr = Locale::new("fr");
    /// let i18n = I18n::with_entries(fr, Locale::En, &[(fr, "hi", "Salut")]);
    /// assert_eq!(i18n.find_locale("fr-CH"), Some(fr));
    /// assert_eq!(i18n.find_locale("it"), None);
    /// ```
    pub fn find_locale(&self, tag: &str) -> Option<Locale> {
        let norm = |t: &str| t.trim().to_ascii_lowercase().replace('_', "-");
        let lang = |t: &str| t.split('-').next().unwrap_or("").to_owned();
        let want = norm(tag);
        let mut best: Option<(bool, String, Locale)> = None;
        for (locale, _) in self.dict.keys() {
            let have = norm(locale.as_str());
            if lang(&have) != lang(&want) {
                continue;
            }
            // Exact first, then the shortest and first tag, whatever the map order.
            let rank = (have != want, have, *locale);
            let better = best.as_ref().map_or(true, |b| {
                (rank.0, rank.1.len(), &rank.1) < (b.0, b.1.len(), &b.1)
            });
            if better {
                best = Some(rank);
            }
        }
        best.map(|(_, _, locale)| locale)
    }

    fn lookup_str<'a>(&self, locale: Locale, key: &'a str) -> &'a str {
        if let Some(tpl) = self.raw(locale, key) {
            return tpl;
        }
        if locale != self.fallback {
            if let Some(tpl) = self.raw(self.fallback, key) {
                return tpl;
            }
        }
        key
    }

    fn raw(&self, locale: Locale, key: &str) -> Option<&'static str> {
        // `key` borrows from the caller, the map owns 'static keys.
        // Tuple lookup works through the shared (Locale, &str) form.
        self.dict.get(&(locale, key)).copied()
    }
}

impl Default for I18n {
    /// English, English fallback, empty dictionary.
    fn default() -> Self {
        Self::empty(Locale::En, Locale::En)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumivy_core::Effect;
    use std::rc::Rc;

    fn sample() -> I18n {
        I18n::with_entries(
            Locale::En,
            Locale::En,
            &[
                (Locale::En, "nav.home", "Home"),
                (Locale::De, "nav.home", "Start"),
                (Locale::En, "nav.settings", "Settings"),
                (Locale::En, "greeting", "Hello, {name}!"),
                (Locale::De, "greeting", "Hallo, {name}!"),
                (Locale::En, "empty", ""),
                (Locale::De, "empty", ""),
            ],
        )
    }

    #[test]
    fn locale_tags_round_trip() {
        for loc in Locale::ALL {
            assert_eq!(Locale::parse(loc.as_str()), Some(loc));
            assert_eq!(loc.to_string(), loc.as_str());
        }
        assert_eq!(Locale::En.as_str(), "en");
        assert_eq!(Locale::De.as_str(), "de");
    }

    #[test]
    fn locale_parses_primary_subtag() {
        assert_eq!(Locale::parse("de-DE"), Some(Locale::De));
        assert_eq!(Locale::parse("de-AT"), Some(Locale::De));
        assert_eq!(Locale::parse("en-US"), Some(Locale::En));
        assert_eq!(Locale::parse("EN"), Some(Locale::En));
        assert_eq!(Locale::parse("De"), Some(Locale::De));
        assert_eq!(Locale::parse("de_DE"), Some(Locale::De));
        assert_eq!(Locale::parse("  en  "), Some(Locale::En));
    }

    #[test]
    fn locale_rejects_unknown_and_empty() {
        assert_eq!(Locale::parse(""), None);
        assert_eq!(Locale::parse("fr"), None);
        assert_eq!(Locale::parse("fr-FR"), None);
        assert_eq!(Locale::parse("-DE"), None);
        assert_eq!(Locale::parse("english"), None);
    }

    #[test]
    fn plural_categories_follow_cldr() {
        let check = |tag: &'static str, want: &[(&str, &[u64])]| {
            for (cat, numbers) in want {
                for n in *numbers {
                    let got = Plural::of(Locale::new(tag), *n).as_str();
                    assert_eq!(got, *cat, "{tag} {n}");
                }
            }
        };
        check("en", &[("one", &[1]), ("other", &[0, 2, 11, 21])]);
        check("ja", &[("other", &[0, 1, 2])]);
        check("pt-PT", &[("one", &[1]), ("other", &[0, 2])]);
        check("pt-BR", &[("one", &[0, 1]), ("other", &[2, 10])]);
        check(
            "ru",
            &[
                ("one", &[1, 21, 101]),
                ("few", &[2, 24, 103]),
                ("many", &[0, 5, 11, 12, 14, 111, 112]),
            ],
        );
        check(
            "pl",
            &[("one", &[1]), ("few", &[2, 22]), ("many", &[0, 12, 21])],
        );
        check(
            "cs",
            &[("one", &[1]), ("few", &[2, 4]), ("other", &[0, 5, 22])],
        );
        check(
            "sl",
            &[
                ("one", &[1, 101]),
                ("two", &[2, 102]),
                ("few", &[3, 4]),
                ("other", &[0, 5]),
            ],
        );
        check(
            "lt",
            &[
                ("one", &[1, 21]),
                ("few", &[2, 29]),
                ("other", &[0, 10, 11, 15]),
            ],
        );
        check(
            "lv",
            &[
                ("zero", &[0, 10, 11, 30]),
                ("one", &[1, 21]),
                ("other", &[2, 22]),
            ],
        );
        check(
            "ro",
            &[
                ("one", &[1]),
                ("few", &[0, 2, 19, 101]),
                ("other", &[20, 100]),
            ],
        );
        check(
            "ar",
            &[
                ("zero", &[0]),
                ("one", &[1]),
                ("two", &[2]),
                ("few", &[3, 110]),
                ("many", &[11, 99]),
                ("other", &[100, 102]),
            ],
        );
        check("he", &[("one", &[1]), ("two", &[2]), ("other", &[0, 20])]);
    }

    #[test]
    fn other_locales_switch_and_match_browser_tags() {
        let (fr, pt, br) = (
            Locale::new("fr"),
            Locale::new("pt-PT"),
            Locale::new("pt-BR"),
        );
        let i18n = I18n::with_entries(
            Locale::En,
            Locale::En,
            &[
                (Locale::En, "hi", "Hi {name}"),
                (fr, "hi", "Salut {name}"),
                (pt, "hi", "Oi"),
                (br, "hi", "Opa"),
                (fr, "n.one", "{n} chose de {who}"),
            ],
        );
        i18n.set_locale(i18n.find_locale("FR_ca").unwrap());
        assert_eq!(i18n.t_with("hi", &[("name", "Zoé".into())]), "Salut Zoé");
        assert_eq!(
            i18n.t_plural("n", 0, &[("who", "Zoé".into())]),
            "0 chose de Zoé"
        );
        assert_eq!(i18n.t_tracked_plural("n", 2, &[]), "n");
        assert_eq!(i18n.find_locale("pt-br"), Some(br));
        assert_eq!(i18n.find_locale("pt"), Some(br));
        assert_eq!(i18n.find_locale("en-GB"), Some(Locale::En));
        assert_eq!(i18n.find_locale(""), None);
        assert_eq!(br.to_string(), "pt-BR");
    }

    #[test]
    fn t_resolves_active_locale() {
        let i18n = sample();
        assert_eq!(i18n.t("nav.home"), "Home");
        i18n.set_locale(Locale::De);
        assert_eq!(i18n.current_locale(), Locale::De);
        assert_eq!(i18n.t("nav.home"), "Start");
    }

    #[test]
    fn t_falls_back_then_to_key() {
        let i18n = sample();
        i18n.set_locale(Locale::De);
        // Missing in De, present in the En fallback.
        assert_eq!(i18n.t("nav.settings"), "Settings");
        // Missing everywhere: the key itself, verbatim, no panic.
        assert_eq!(i18n.t("nav.missing"), "nav.missing");
    }

    #[test]
    fn t_prefers_active_over_fallback_and_empty_is_legit() {
        let i18n = sample();
        i18n.set_locale(Locale::De);
        assert_eq!(i18n.t("empty"), "");
    }

    #[test]
    fn t_tracked_subscribes_but_t_does_not() {
        let i18n = Rc::new(sample());

        let tracked_seen = signal(String::new());
        let _tracked = Effect::new({
            let i18n = i18n.clone();
            let seen = tracked_seen;
            move || seen.set(i18n.t_tracked("nav.home"))
        });
        assert_eq!(tracked_seen.get_untracked(), "Home");

        let snapshot_seen = signal(String::new());
        let _snapshot = Effect::new({
            let i18n = i18n.clone();
            let seen = snapshot_seen;
            move || seen.set(i18n.t("nav.home"))
        });
        assert_eq!(snapshot_seen.get_untracked(), "Home");

        i18n.set_locale(Locale::De);
        assert_eq!(tracked_seen.get_untracked(), "Start");
        // Untracked read never subscribed the second effect.
        assert_eq!(snapshot_seen.get_untracked(), "Home");
    }

    #[test]
    fn set_locale_updates_shared_signal_clones() {
        let i18n = sample();
        let shared = i18n.locale;
        i18n.set_locale(Locale::De);
        assert_eq!(shared.get_untracked(), Locale::De);
    }

    #[test]
    fn new_accepts_a_hashmap_dictionary() {
        let dict = HashMap::from([((Locale::En, "k"), "v"), ((Locale::De, "k"), "x")]);
        let i18n = I18n::new(Locale::De, Locale::En, dict);
        assert_eq!(i18n.t("k"), "x");
        assert_eq!(i18n.fallback, Locale::En);
    }

    #[test]
    fn interpolate_substitutes_and_repeats() {
        let params: Vec<(&str, String)> = vec![("name", "Ada".to_string())];
        assert_eq!(interpolate_tpl("Hello, {name}!", &params), "Hello, Ada!");
        assert_eq!(interpolate_tpl("{name} / {name}", &params), "Ada / Ada");
        assert_eq!(interpolate_tpl("plain", &params), "plain");
        assert_eq!(interpolate_tpl("", &params), "");
    }

    #[test]
    fn interpolate_missing_verbatim_unused_ignored_first_wins() {
        let params: Vec<(&str, String)> = vec![
            ("a", "1".to_string()),
            ("a", "2".to_string()),
            ("unused", "zzz".to_string()),
        ];
        assert_eq!(
            interpolate_tpl("{a} {missing} {}", &params),
            "1 {missing} {}"
        );
        assert_eq!(interpolate_tpl("{a}", &params), "1");
    }

    #[test]
    fn interpolate_unclosed_and_unicode_stay_intact() {
        let params: Vec<(&str, String)> = vec![("name", "Wörld".to_string())];
        assert_eq!(
            interpolate_tpl("Grüße {name} {oops", &params),
            "Grüße Wörld {oops"
        );
    }

    #[test]
    fn t_with_interpolates_the_template() {
        let i18n = sample();
        let params = vec![("name", "Ada".to_string())];
        assert_eq!(i18n.t_with("greeting", &params), "Hello, Ada!");
        i18n.set_locale(Locale::De);
        assert_eq!(i18n.t_tracked_with("greeting", &params), "Hallo, Ada!");
    }
}
