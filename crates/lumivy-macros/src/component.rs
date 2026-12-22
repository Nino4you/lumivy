//! `#[component]`: named props for component functions.
//!
//! The function stays as written. Next to it, a `macro_rules!` macro with
//! the component's name (macros have their own namespace) hands the prop
//! names to [`call`], which `view!` reaches through a tag. [`call`] sorts the
//! props into signature order and fills in defaults, so the result is a
//! plain function call: no builder, no cost at run time, and closures and
//! literals infer their types from the signature.

use crate::lazy::{comma, error, path, span_of, Fail};
use proc_macro::{Delimiter, Group, Ident, Literal, Punct, Spacing, Span, TokenStream, TokenTree};
use std::sync::atomic::{AtomicU32, Ordering};

const CHILDREN: &str = "children";

#[derive(Clone, Copy, PartialEq)]
enum Fill {
    Required,
    /// `#[prop(default)]`: `Default::default()`.
    Default,
    /// `#[prop(default = expr)]`: the function `Name::__default_<prop>`.
    Expr,
    /// `#[prop(optional)]`: `None`, given values are wrapped in `Some`.
    Optional,
}

impl Fill {
    /// Marker in the token form between the two macros.
    fn mark(self) -> &'static str {
        match self {
            Fill::Required => "required",
            Fill::Default => "default",
            Fill::Expr => "expr",
            Fill::Optional => "optional",
        }
    }

    fn from_mark(s: &str) -> Self {
        match s {
            "default" => Fill::Default,
            "expr" => Fill::Expr,
            "optional" => Fill::Optional,
            _ => Fill::Required,
        }
    }
}

struct Prop {
    name: Ident,
    fill: Fill,
    into: bool,
    default: Option<(Vec<TokenTree>, Vec<TokenTree>)>,
    docs: Vec<Literal>,
}

fn id(s: &str) -> TokenTree {
    TokenTree::Ident(Ident::new(s, Span::call_site()))
}

fn punct(ch: char) -> TokenTree {
    TokenTree::Punct(Punct::new(ch, Spacing::Alone))
}

fn group(delim: Delimiter, inner: impl IntoIterator<Item = TokenTree>) -> TokenTree {
    TokenTree::Group(Group::new(delim, inner.into_iter().collect()))
}

fn is_punct(t: Option<&TokenTree>, ch: char) -> bool {
    matches!(t, Some(TokenTree::Punct(p)) if p.as_char() == ch)
}

fn is_ident(t: Option<&TokenTree>, s: &str) -> bool {
    matches!(t, Some(TokenTree::Ident(i)) if i.to_string() == s)
}

/// Prop name without `r#`.
fn plain(ident: &Ident) -> String {
    let s = ident.to_string();
    s.strip_prefix("r#").map_or(s.clone(), str::to_string)
}

/// Parses fixed source text.
fn code(src: &str) -> TokenStream {
    src.parse().expect("generated code is valid Rust")
}

pub(crate) fn expand(attr: TokenStream, item: TokenStream) -> TokenStream {
    if let Some(t) = attr.into_iter().next() {
        return error("`#[component]` takes no arguments", t.span());
    }
    let tokens: Vec<TokenTree> = item.into_iter().collect();
    match component(&tokens) {
        Ok(out) => out,
        Err((msg, span)) => error(&msg, span),
    }
}

fn component(tokens: &[TokenTree]) -> Result<TokenStream, Fail> {
    let fn_pos = tokens
        .iter()
        .position(|t| is_ident(Some(t), "fn"))
        .ok_or_else(|| {
            let msg = "`#[component]` applies to functions".to_string();
            (msg, span_of(tokens.first()))
        })?;
    let name = match tokens.get(fn_pos + 1) {
        Some(TokenTree::Ident(i)) => i.clone(),
        other => return Err(("expected a function name".into(), span_of(other))),
    };
    if !name.to_string().starts_with(|c: char| c.is_uppercase()) {
        return Err((
            "component names start with an uppercase letter, so `view!` can tell them from HTML tags"
                .into(),
            name.span(),
        ));
    }
    let (generics, params_pos) = generic_names(tokens, fn_pos + 2);
    let params = match tokens.get(params_pos) {
        Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis => g,
        other => return Err(("expected `(`".into(), span_of(other))),
    };
    let (props, clean_params) = parse_params(params, &generics)?;
    let head = &tokens[..fn_pos];
    let vis = visibility(head);
    let is_pub = vis.len() == 1;
    let cfgs = cfg_attrs(head);

    // The function, without `#[prop]` attributes.
    let mut out: TokenStream = code("#[allow(non_snake_case, clippy::too_many_arguments)]");
    let attrs_end = attrs_end(head);
    out.extend(head[..attrs_end].iter().cloned());
    out.extend(prop_docs(&props));
    out.extend(head[attrs_end..].iter().cloned());
    out.extend(tokens[fn_pos..params_pos].iter().cloned());
    out.extend([TokenTree::Group(clean_params)]);
    out.extend(tokens[params_pos + 1..].iter().cloned());

    // Exported macros share one namespace per crate, so number them.
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let macro_name = Ident::new(
        &format!(
            "__lumivy_component_{}_{}",
            plain(&name),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ),
        Span::call_site(),
    );
    out.extend(cfgs.iter().cloned());
    out.extend(code(
        "#[doc(hidden)] #[allow(unused_macros, non_local_definitions)]",
    ));
    if is_pub {
        out.extend(code("#[macro_export]"));
    }
    // macro_rules! m {
    //     (($($k:tt)*) $($t:tt)*) => { $($k)*::__component_call! { {sig} $($t)* } };
    // }
    let rep = |var: &str| {
        let var = var.to_string();
        [
            punct('$'),
            group(Delimiter::Parenthesis, [punct('$'), id(&var)]),
            punct('*'),
        ]
    };
    let pat = |var: &str| {
        [
            punct('$'),
            group(
                Delimiter::Parenthesis,
                [punct('$'), id(var), punct(':'), id("tt")],
            ),
            punct('*'),
        ]
    };
    let mut matcher = vec![group(Delimiter::Parenthesis, pat("k"))];
    matcher.extend(pat("t"));
    let mut sig = Vec::new();
    for p in &props {
        sig.extend([
            TokenTree::Ident(p.name.clone()),
            id(p.fill.mark()),
            id(if p.into { "into" } else { "as_is" }),
        ]);
    }
    let mut call_input = vec![group(Delimiter::Brace, sig)];
    call_input.extend(rep("t"));
    let mut body: Vec<TokenTree> = rep("k").into();
    body.extend(path(&["__component_call"]));
    body.extend([punct('!'), group(Delimiter::Brace, call_input)]);
    out.extend([
        id("macro_rules"),
        punct('!'),
        TokenTree::Ident(macro_name.clone()),
        group(
            Delimiter::Brace,
            [
                group(Delimiter::Parenthesis, matcher),
                TokenTree::Punct(Punct::new('=', Spacing::Joint)),
                punct('>'),
                group(Delimiter::Brace, body),
            ],
        ),
    ]);
    // #vis use m as Name;
    out.extend(cfgs.iter().cloned());
    out.extend(code("#[doc(hidden)] #[allow(unused_imports)]"));
    out.extend(vis.iter().cloned());
    out.extend([
        id("use"),
        TokenTree::Ident(macro_name),
        id("as"),
        TokenTree::Ident(name.clone()),
        punct(';'),
    ]);

    if props.iter().any(|p| p.default.is_some()) {
        out.extend(default_fns(&name, &vis, &cfgs, props));
    }
    Ok(out)
}

/// `enum Name {}` with one function per `#[prop(default = expr)]`. An empty
/// enum takes the name only as a type, the function keeps it as a value.
fn default_fns(
    name: &Ident,
    vis: &[TokenTree],
    cfgs: &[TokenTree],
    props: Vec<Prop>,
) -> TokenStream {
    let mut fns = TokenStream::new();
    for p in props {
        let Some((ty, expr)) = p.default else {
            continue;
        };
        fns.extend(code("#[inline(always)] #[allow(non_snake_case)] pub fn"));
        fns.extend([
            TokenTree::Ident(default_fn(&p.name)),
            group(Delimiter::Parenthesis, []),
            TokenTree::Punct(Punct::new('-', Spacing::Joint)),
            punct('>'),
        ]);
        fns.extend(static_lifetimes(&ty));
        fns.extend([group(Delimiter::Brace, expr)]);
    }
    let mut out = TokenStream::new();
    out.extend(cfgs.iter().cloned());
    out.extend(code("#[doc(hidden)] #[allow(dead_code)]"));
    out.extend(vis.iter().cloned());
    out.extend([
        id("enum"),
        TokenTree::Ident(name.clone()),
        group(Delimiter::Brace, []),
    ]);
    out.extend(cfgs.iter().cloned());
    out.extend(code("#[doc(hidden)] #[allow(dead_code)] impl"));
    out.extend([
        TokenTree::Ident(name.clone()),
        TokenTree::Group(Group::new(Delimiter::Brace, fns)),
    ]);
    out
}

fn default_fn(prop: &Ident) -> Ident {
    Ident::new(&format!("__default_{}", plain(prop)), Span::call_site())
}

/// Names of the type and const parameters in `<..>` at `start`, and the
/// position after it.
fn generic_names(tokens: &[TokenTree], start: usize) -> (Vec<String>, usize) {
    if !is_punct(tokens.get(start), '<') {
        return (Vec::new(), start);
    }
    let mut names = Vec::new();
    let mut depth = 0;
    let mut i = start;
    let mut at_name = false;
    while let Some(t) = tokens.get(i) {
        match t {
            TokenTree::Punct(p) => match p.as_char() {
                '<' => {
                    depth += 1;
                    at_name = depth == 1;
                }
                '>' if !is_arrow_end(tokens, i) => {
                    depth -= 1;
                    if depth == 0 {
                        return (names, i + 1);
                    }
                }
                ',' => at_name = depth == 1,
                // A lifetime parameter needs no care: defaults use `'static`.
                _ => at_name = false,
            },
            TokenTree::Ident(n) if at_name && n.to_string() != "const" => {
                names.push(n.to_string());
                at_name = false;
            }
            _ => {}
        }
        i += 1;
    }
    (names, i)
}

/// Whether the `>` at `i` ends a `->`.
fn is_arrow_end(tokens: &[TokenTree], i: usize) -> bool {
    i > 0
        && matches!(&tokens[i - 1], TokenTree::Punct(p) if p.as_char() == '-' && p.spacing() == Spacing::Joint)
}

/// Position after the leading `#[..]` attributes.
fn attrs_end(head: &[TokenTree]) -> usize {
    let mut i = 0;
    while is_punct(head.get(i), '#') {
        i += 2;
    }
    i.min(head.len())
}

fn cfg_attrs(head: &[TokenTree]) -> Vec<TokenTree> {
    let mut out = Vec::new();
    for pair in head[..attrs_end(head)].chunks(2) {
        if let [hash, TokenTree::Group(g)] = pair {
            if is_ident(g.stream().into_iter().next().as_ref(), "cfg") {
                out.extend([hash.clone(), TokenTree::Group(g.clone())]);
            }
        }
    }
    out
}

/// `pub`, `pub(..)` or nothing.
fn visibility(head: &[TokenTree]) -> Vec<TokenTree> {
    let rest = &head[attrs_end(head)..];
    if !is_ident(rest.first(), "pub") {
        return Vec::new();
    }
    match rest.get(1) {
        Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis => rest[..2].to_vec(),
        _ => rest[..1].to_vec(),
    }
}

/// Splits at top-level commas, `<..>` counted as nesting.
fn split_commas(ts: TokenStream) -> Vec<Vec<TokenTree>> {
    let tokens: Vec<TokenTree> = ts.into_iter().collect();
    let mut parts = vec![Vec::new()];
    let mut angle = 0i32;
    for (i, t) in tokens.iter().enumerate() {
        if let TokenTree::Punct(p) = t {
            match p.as_char() {
                '<' => angle += 1,
                '>' if !is_arrow_end(&tokens, i) => angle -= 1,
                ',' if angle == 0 => {
                    parts.push(Vec::new());
                    continue;
                }
                _ => {}
            }
        }
        parts.last_mut().expect("one part").push(t.clone());
    }
    parts.retain(|p| !p.is_empty());
    parts
}

fn parse_params(params: &Group, generics: &[String]) -> Result<(Vec<Prop>, Group), Fail> {
    let mut props: Vec<Prop> = Vec::new();
    let mut clean = TokenStream::new();
    for part in split_commas(params.stream()) {
        let mut rest = part.as_slice();
        let mut docs = Vec::new();
        let mut opts = PropAttr::default();
        while let [hash, TokenTree::Group(g), tail @ ..] = rest {
            if !is_punct(Some(hash), '#') {
                break;
            }
            rest = tail;
            let inner: Vec<TokenTree> = g.stream().into_iter().collect();
            match inner.as_slice() {
                [TokenTree::Ident(i), args @ ..] if i.to_string() == "prop" => {
                    opts.parse(args, i.span())?;
                }
                [TokenTree::Ident(i), _, TokenTree::Literal(text)] if i.to_string() == "doc" => {
                    docs.push(text.clone());
                }
                [TokenTree::Ident(i), ..]
                    if matches!(i.to_string().as_str(), "cfg" | "cfg_attr") =>
                {
                    return Err((
                        "`#[component]` props cannot depend on `cfg`: put it on the function"
                            .into(),
                        i.span(),
                    ));
                }
                _ => clean.extend([hash.clone(), TokenTree::Group(g.clone())]),
            }
        }
        clean.extend(rest.iter().cloned());
        clean.extend([comma()]);
        let named = if is_ident(rest.first(), "mut") {
            &rest[1..]
        } else {
            rest
        };
        let (name, ty) = match named {
            [TokenTree::Ident(i), colon, ty @ ..]
                if is_punct(Some(colon), ':') && !ty.is_empty() && i.to_string() != "self" =>
            {
                (i.clone(), ty)
            }
            _ => {
                return Err((
                    "component props must be `name: Type` (no `self`, no patterns)".into(),
                    span_of(named.first()),
                ))
            }
        };
        if opts.fill == Fill::Optional && !is_option(ty) {
            return Err((
                format!(
                    "`#[prop(optional)]` needs the type `Option<..>`; use `#[prop(default)]` or `#[prop(default = value)]` for `{name}`"
                ),
                span_of(ty.first()),
            ));
        }
        let default = match opts.default {
            Some(expr) => {
                if let Some(span) = mentions(ty, generics) {
                    return Err((
                        format!(
                            "`#[prop(default = ..)]` cannot be used with a generic type; use `#[prop(default)]` or `#[prop(optional)]` for `{name}`"
                        ),
                        span,
                    ));
                }
                Some((ty.to_vec(), expr))
            }
            None => None,
        };
        props.push(Prop {
            name,
            fill: opts.fill,
            into: opts.into,
            default,
            docs,
        });
    }
    let mut out = Group::new(Delimiter::Parenthesis, clean);
    out.set_span(params.span());
    Ok((props, out))
}

struct PropAttr {
    fill: Fill,
    into: bool,
    default: Option<Vec<TokenTree>>,
}

impl Default for PropAttr {
    fn default() -> Self {
        Self {
            fill: Fill::Required,
            into: false,
            default: None,
        }
    }
}

impl PropAttr {
    /// `(default)`, `(default = expr)`, `(optional)`, `(into)`, combined with
    /// commas.
    fn parse(&mut self, args: &[TokenTree], at: Span) -> Result<(), Fail> {
        const HELP: &str = "expected `#[prop(default)]`, `#[prop(default = value)]`, `#[prop(optional)]` or `#[prop(into)]`";
        let [TokenTree::Group(g)] = args else {
            return Err((HELP.into(), at));
        };
        // Only the start of a part is ours: a `,` between `<` and `>` in a
        // default value is one of a type.
        for part in split_commas(g.stream()) {
            let fill = match part.as_slice() {
                [TokenTree::Ident(i)] if i.to_string() == "into" => {
                    self.into = true;
                    continue;
                }
                [TokenTree::Ident(i)] if i.to_string() == "optional" => Fill::Optional,
                [TokenTree::Ident(i)] if i.to_string() == "default" => Fill::Default,
                [TokenTree::Ident(i), eq, expr @ ..]
                    if i.to_string() == "default"
                        && is_punct(Some(eq), '=')
                        && !expr.is_empty() =>
                {
                    self.default = Some(expr.to_vec());
                    Fill::Expr
                }
                other => return Err((HELP.into(), span_of(other.first()))),
            };
            if self.fill != Fill::Required {
                return Err((
                    "a prop has either one `default` or `optional`".into(),
                    span_of(part.first()),
                ));
            }
            self.fill = fill;
        }
        Ok(())
    }
}

/// `Option<..>`, also as `std::option::Option<..>`.
fn is_option(ty: &[TokenTree]) -> bool {
    ty.iter()
        .position(|t| is_punct(Some(t), '<'))
        .is_some_and(|i| i > 0 && is_ident(ty.get(i - 1), "Option"))
}

fn mentions(ty: &[TokenTree], generics: &[String]) -> Option<Span> {
    ty.iter().find_map(|t| match t {
        TokenTree::Ident(i) if generics.contains(&i.to_string()) => Some(i.span()),
        TokenTree::Group(g) => {
            let inner: Vec<TokenTree> = g.stream().into_iter().collect();
            mentions(&inner, generics).map(|_| g.span())
        }
        _ => None,
    })
}

/// A parameter type as return type: `&str` -> `&'static str`. References in
/// the signature of an `Fn(..)` keep their own lifetimes.
fn static_lifetimes(ty: &[TokenTree]) -> TokenStream {
    let quote = || TokenTree::Punct(Punct::new('\'', Spacing::Joint));
    let mut out = TokenStream::new();
    let mut i = 0;
    while let Some(t) = ty.get(i) {
        match t {
            TokenTree::Punct(p) if p.as_char() == '&' => {
                out.extend([t.clone()]);
                if !is_punct(ty.get(i + 1), '\'') {
                    out.extend([quote(), id("static")]);
                }
            }
            TokenTree::Punct(p) if p.as_char() == '\'' => {
                out.extend([quote(), id("static")]);
                i += 1;
            }
            TokenTree::Ident(f)
                if matches!(f.to_string().as_str(), "Fn" | "FnMut" | "FnOnce" | "fn") =>
            {
                out.extend([t.clone()]);
                if let Some(args @ TokenTree::Group(_)) = ty.get(i + 1) {
                    out.extend([args.clone()]);
                    i += 1;
                    if is_punct(ty.get(i + 1), '-') {
                        // The return type ends at `+`, `,` or an outer `>`.
                        let mut angle = 0;
                        let start = i + 1;
                        i = start + 1;
                        while let Some(t) = ty.get(i + 1) {
                            if let TokenTree::Punct(p) = t {
                                match p.as_char() {
                                    '<' => angle += 1,
                                    '>' if angle == 0 => break,
                                    '>' => angle -= 1,
                                    '+' | ',' if angle == 0 => break,
                                    _ => {}
                                }
                            }
                            i += 1;
                        }
                        out.extend(ty[start..=i].iter().cloned());
                    }
                }
            }
            TokenTree::Group(g) => {
                let inner: Vec<TokenTree> = g.stream().into_iter().collect();
                let mut new = Group::new(g.delimiter(), static_lifetimes(&inner));
                new.set_span(g.span());
                out.extend([TokenTree::Group(new)]);
            }
            t => out.extend([t.clone()]),
        }
        i += 1;
    }
    out
}

/// Doc comments on props, moved to a list on the function (Rust allows none
/// on parameters).
fn prop_docs(props: &[Prop]) -> TokenStream {
    let mut out = TokenStream::new();
    let mut line = |text: TokenTree| {
        out.extend([
            punct('#'),
            group(Delimiter::Bracket, [id("doc"), punct('='), text]),
        ]);
    };
    let text = |s: &str| TokenTree::Literal(Literal::string(s));
    let mut first = true;
    for p in props.iter().filter(|p| !p.docs.is_empty()) {
        if first {
            line(text(""));
            line(text("# Props"));
            line(text(""));
            first = false;
        }
        line(text(&format!("- `{}`:", plain(&p.name))));
        for doc in &p.docs {
            line(TokenTree::Literal(doc.clone()));
        }
    }
    out
}

struct Given {
    name: Ident,
    value: TokenStream,
    used: bool,
}

/// `{sig} (path) { name (expr) .. } [children] (..)` -> `path(args)`. The last
/// group is for components without `#[component]`.
///
/// `[children]` is `[]` for a self-closing tag, `[empty]` for a tag pair
/// with nothing in it and `[(expr)]` otherwise.
pub(crate) fn call(input: TokenStream) -> TokenStream {
    let parts: Vec<TokenStream> = input
        .into_iter()
        .filter_map(|t| match t {
            TokenTree::Group(g) => Some(g.stream()),
            _ => None,
        })
        .collect();
    let [sig, tag, given, children, _] = parts.as_slice() else {
        return error("internal component error", Span::call_site());
    };
    let sig: Vec<TokenTree> = sig.clone().into_iter().collect();
    let sig: Vec<(String, Ident, Fill, bool)> = sig
        .chunks(3)
        .filter_map(|c| match c {
            [TokenTree::Ident(name), TokenTree::Ident(fill), TokenTree::Ident(into)] => Some((
                plain(name),
                name.clone(),
                Fill::from_mark(&fill.to_string()),
                into.to_string() == "into",
            )),
            _ => None,
        })
        .collect();
    let given: Vec<TokenTree> = given.clone().into_iter().collect();
    let mut given: Vec<Given> = given
        .chunks(2)
        .filter_map(|c| match c {
            [TokenTree::Ident(name), TokenTree::Group(g)] => Some(Given {
                name: name.clone(),
                value: g.stream(),
                used: false,
            }),
            _ => None,
        })
        .collect();
    let (tag_name, tag_span) = match tag.clone().into_iter().last() {
        Some(TokenTree::Ident(i)) => (i.to_string(), i.span()),
        _ => (String::new(), Span::call_site()),
    };

    let mut errors: Vec<(String, Span)> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for g in &given {
        let name = plain(&g.name);
        if seen.contains(&name) {
            errors.push((
                format!("duplicate prop `{name}` on `<{tag_name}>`"),
                g.name.span(),
            ));
        } else if !sig.iter().any(|(n, ..)| *n == name) {
            errors.push((
                unknown_prop(&name, &tag_name, sig.iter().map(|(n, ..)| n.as_str())),
                g.name.span(),
            ));
        }
        seen.push(name);
    }
    let takes_children = sig.iter().any(|(n, ..)| n == CHILDREN);
    match children.clone().into_iter().next() {
        Some(TokenTree::Group(_)) if !takes_children => errors.push((
            format!("`<{tag_name}>` takes no children; add a `children: View` parameter to the component"),
            tag_span,
        )),
        Some(TokenTree::Group(g)) => {
            if seen.iter().any(|n| n == CHILDREN) {
                errors.push((
                    format!("`<{tag_name}>` gets `children` twice, as a prop and as content"),
                    tag_span,
                ));
            }
            given.push(Given {
                name: Ident::new(CHILDREN, tag_span),
                value: g.stream(),
                used: false,
            });
        }
        _ => {}
    }

    let mut args = TokenStream::new();
    let mut missing = Vec::new();
    for (name, ident, fill, into) in &sig {
        let value = given
            .iter_mut()
            .find(|g| !g.used && plain(&g.name) == *name);
        let arg = match value {
            Some(g) => {
                g.used = true;
                let mut v = g.value.clone();
                if *into {
                    v = wrap(path(&["core", "convert", "Into", "into"]), v);
                }
                if *fill == Fill::Optional {
                    v = wrap(path(&["core", "option", "Option", "Some"]), v);
                }
                v
            }
            None => match fill {
                Fill::Required => {
                    missing.push(name.as_str());
                    continue;
                }
                Fill::Default => wrap(
                    path(&["core", "default", "Default", "default"]),
                    TokenStream::new(),
                ),
                Fill::Optional => path(&["core", "option", "Option", "None"]),
                Fill::Expr => {
                    let mut f = tag.clone();
                    f.extend([
                        TokenTree::Punct(Punct::new(':', Spacing::Joint)),
                        punct(':'),
                        TokenTree::Ident(default_fn(ident)),
                    ]);
                    wrap(f, TokenStream::new())
                }
            },
        };
        args.extend(arg);
        args.extend([comma()]);
    }
    if !missing.is_empty() {
        let children_only = missing == [CHILDREN];
        let list = missing
            .iter()
            .map(|n| format!("`{n}`"))
            .collect::<Vec<_>>()
            .join(", ");
        errors.push((
            if children_only {
                format!("`<{tag_name}>` needs children: write `<{tag_name}>..</{tag_name}>`")
            } else {
                let s = if missing.len() == 1 { "" } else { "s" };
                format!("missing prop{s} {list} on `<{tag_name}>`")
            },
            tag_span,
        ));
    }
    if errors.is_empty() {
        return wrap(tag.clone(), args);
    }
    let mut out = TokenStream::new();
    let last = errors.len() - 1;
    for (i, (msg, span)) in errors.iter().enumerate() {
        let mut e: Vec<TokenTree> = error(msg, *span).into_iter().collect();
        if i == last {
            // Without `;` the block has the type the caller expects.
            e.pop();
        }
        out.extend(e);
    }
    TokenStream::from(group(Delimiter::Brace, out))
}

fn wrap(mut f: TokenStream, arg: TokenStream) -> TokenStream {
    f.extend([group(Delimiter::Parenthesis, arg)]);
    f
}

fn unknown_prop<'a>(name: &str, tag: &str, known: impl Iterator<Item = &'a str>) -> String {
    let known: Vec<&str> = known.collect();
    let close = known
        .iter()
        .map(|k| (distance(name, k), *k))
        .min()
        .filter(|(d, k)| *d <= 1 + k.chars().count() / 4);
    let mut msg = format!("`<{tag}>` has no prop `{name}`");
    match close {
        Some((_, k)) => msg.push_str(&format!("; did you mean `{k}`?")),
        None if known.is_empty() => msg.push_str("; it takes no props"),
        None => msg.push_str(&format!("; its props are `{}`", known.join("`, `"))),
    }
    msg
}

/// Edit distance where swapping two neighbours counts as one edit.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut d = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            d[i][j] = if i == 0 || j == 0 {
                i + j
            } else {
                let mut best = (d[i - 1][j] + 1)
                    .min(d[i][j - 1] + 1)
                    .min(d[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]));
                if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                    best = best.min(d[i - 2][j - 2] + 1);
                }
                best
            };
        }
    }
    d[a.len()][b.len()]
}
