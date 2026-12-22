//! `#[lazy]`: turns `fn f(args) -> T` into `async fn f(args) -> T` whose
//! body can live in a WebAssembly chunk loaded on first call. The split
//! itself is decided in the facade's `__lazy!`, so builds without
//! splitting call the body directly.

use proc_macro::{Delimiter, Group, Ident, Punct, Spacing, Span, TokenStream, TokenTree};

pub(crate) fn expand(attr: TokenStream, item: TokenStream) -> TokenStream {
    match parse(attr, item) {
        Ok(f) => f.emit(),
        Err((msg, span)) => error(&msg, span),
    }
}

struct LazyFn {
    /// Attributes and visibility before `fn`.
    head: Vec<TokenTree>,
    name: Ident,
    chunk: String,
    params: Group,
    /// `(pattern ident, type tokens)` per parameter.
    args: Vec<(Ident, Vec<TokenTree>)>,
    ret: Vec<TokenTree>,
    body: Group,
}

pub(crate) type Fail = (String, Span);

fn parse(attr: TokenStream, item: TokenStream) -> Result<LazyFn, Fail> {
    let chunk_attr = match attr.into_iter().collect::<Vec<_>>().as_slice() {
        [] => None,
        [TokenTree::Ident(id)] => Some(id.to_string()),
        [TokenTree::Literal(lit)] => Some(lit.to_string().trim_matches('"').to_string()),
        [first, ..] => {
            return Err((
                "expected `#[lazy]` or `#[lazy(chunk_name)]`".into(),
                first.span(),
            ))
        }
    };
    let tokens: Vec<TokenTree> = item.into_iter().collect();
    let fn_pos = tokens
        .iter()
        .position(|t| matches!(t, TokenTree::Ident(i) if i.to_string() == "fn"))
        .ok_or_else(|| {
            (
                "#[lazy] applies to functions".to_string(),
                Span::call_site(),
            )
        })?;
    let head = tokens[..fn_pos].to_vec();
    for t in &head {
        if let TokenTree::Ident(i) = t {
            let s = i.to_string();
            if matches!(s.as_str(), "async" | "const" | "unsafe" | "extern") {
                return Err((
                    format!(
                        "#[lazy] functions cannot be `{s}`; write a plain `fn`, it becomes async"
                    ),
                    i.span(),
                ));
            }
        }
    }
    let mut rest = tokens[fn_pos + 1..].iter();
    let name = match rest.next() {
        Some(TokenTree::Ident(i)) => i.clone(),
        other => return Err(("expected a function name".into(), span_of(other))),
    };
    let params = match rest.next() {
        Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis => g.clone(),
        Some(TokenTree::Punct(p)) if p.as_char() == '<' => {
            return Err((
                "#[lazy] functions cannot be generic: each one is compiled once into its chunk"
                    .into(),
                p.span(),
            ))
        }
        other => return Err(("expected `(`".into(), span_of(other))),
    };
    let mut ret = Vec::new();
    let mut body = None;
    for t in rest {
        match t {
            TokenTree::Group(g) if g.delimiter() == Delimiter::Brace => {
                body = Some(g.clone());
                break;
            }
            TokenTree::Ident(i) if i.to_string() == "where" => {
                return Err((
                    "#[lazy] functions cannot have a `where` clause".into(),
                    i.span(),
                ))
            }
            t => ret.push(t.clone()),
        }
    }
    let body = body.ok_or_else(|| ("expected a function body".to_string(), name.span()))?;
    // `-> T` or nothing.
    let ret = match ret.as_slice() {
        [] => vec![TokenTree::Group(Group::new(
            Delimiter::Parenthesis,
            TokenStream::new(),
        ))],
        [TokenTree::Punct(a), TokenTree::Punct(b), ty @ ..]
            if a.as_char() == '-' && b.as_char() == '>' && !ty.is_empty() =>
        {
            ty.to_vec()
        }
        [t, ..] => return Err(("expected `-> Type` or a body".into(), t.span())),
    };
    let args = split_params(&params)?;
    Ok(LazyFn {
        chunk: chunk_attr.unwrap_or_else(|| name.to_string()),
        head,
        name,
        params,
        args,
        ret,
        body,
    })
}

pub(crate) fn span_of(t: Option<&TokenTree>) -> Span {
    t.map_or_else(Span::call_site, TokenTree::span)
}

/// `a: A, b: Vec<(u8, u8)>` -> `[(a, A), (b, Vec<(u8, u8)>)]`.
fn split_params(params: &Group) -> Result<Vec<(Ident, Vec<TokenTree>)>, Fail> {
    let tokens: Vec<TokenTree> = params.stream().into_iter().collect();
    let mut parts: Vec<Vec<TokenTree>> = vec![Vec::new()];
    let mut angle = 0i32;
    let mut prev_dash = false;
    for t in tokens {
        if let TokenTree::Punct(p) = &t {
            match p.as_char() {
                '<' => angle += 1,
                '>' if !prev_dash => angle -= 1,
                ',' if angle == 0 => {
                    parts.push(Vec::new());
                    prev_dash = false;
                    continue;
                }
                _ => {}
            }
            prev_dash = p.as_char() == '-' && p.spacing() == Spacing::Joint;
        } else {
            prev_dash = false;
        }
        parts.last_mut().expect("one part").push(t);
    }
    let mut out = Vec::new();
    for part in parts.into_iter().filter(|p| !p.is_empty()) {
        match part.as_slice() {
            [TokenTree::Ident(i), TokenTree::Punct(c), ty @ ..]
                if c.as_char() == ':' && !ty.is_empty() && i.to_string() != "self" =>
            {
                out.push((i.clone(), ty.to_vec()));
            }
            [TokenTree::Ident(m), TokenTree::Ident(i), TokenTree::Punct(c), ty @ ..]
                if m.to_string() == "mut" && c.as_char() == ':' && !ty.is_empty() =>
            {
                out.push((i.clone(), ty.to_vec()));
            }
            [first, ..] => {
                return Err((
                    "#[lazy] parameters must be `name: Type` (no `self`, no patterns)".into(),
                    first.span(),
                ))
            }
            [] => {}
        }
    }
    Ok(out)
}

impl LazyFn {
    fn emit(self) -> TokenStream {
        let inner = Ident::new("__lumivy_lazy_body", Span::call_site());
        let mut out = TokenStream::new();
        // Outer: `#head async fn name(params) -> ret { inner fn; __lazy!(...) }`
        out.extend(self.head.iter().cloned());
        // Outer parameters without `mut`: only the body binds them mutably.
        let mut outer = TokenStream::new();
        for (name, ty) in &self.args {
            outer.extend([
                TokenTree::Ident(name.clone()),
                TokenTree::Punct(Punct::new(':', Spacing::Alone)),
            ]);
            outer.extend(ty.iter().cloned());
            outer.extend([comma()]);
        }
        let mut outer_params = Group::new(Delimiter::Parenthesis, outer);
        outer_params.set_span(self.params.span());
        out.extend([
            TokenTree::Ident(Ident::new("async", Span::call_site())),
            TokenTree::Ident(Ident::new("fn", Span::call_site())),
            TokenTree::Ident(self.name.clone()),
            TokenTree::Group(outer_params),
        ]);
        out.extend(arrow());
        out.extend(self.ret.iter().cloned());

        let mut body = TokenStream::new();
        // #[inline(always)] fn __lumivy_lazy_body(params) -> ret { body }
        body.extend(attr_inline_always());
        body.extend([
            TokenTree::Ident(Ident::new("fn", Span::call_site())),
            TokenTree::Ident(inner.clone()),
            TokenTree::Group(self.params.clone()),
        ]);
        body.extend(arrow());
        body.extend(self.ret.iter().cloned());
        body.extend([TokenTree::Group(self.body.clone())]);

        // ::lumivy::__lazy!("chunk", name, __lumivy_lazy_body, (a, b), (A, B,), Ret)
        let mut call = TokenStream::new();
        call.extend([
            TokenTree::Literal(proc_macro::Literal::string(&self.chunk)),
            comma(),
            TokenTree::Ident(self.name.clone()),
            comma(),
            TokenTree::Ident(inner),
            comma(),
        ]);
        let mut names = TokenStream::new();
        let mut types = TokenStream::new();
        for (name, ty) in &self.args {
            names.extend([TokenTree::Ident(name.clone()), comma()]);
            let mut ty_group = TokenStream::new();
            ty_group.extend(ty.iter().cloned());
            types.extend([
                TokenTree::Group(Group::new(Delimiter::Parenthesis, ty_group)),
                comma(),
            ]);
        }
        call.extend([
            TokenTree::Group(Group::new(Delimiter::Parenthesis, names)),
            comma(),
            TokenTree::Group(Group::new(Delimiter::Parenthesis, types)),
            comma(),
        ]);
        let mut ret = TokenStream::new();
        ret.extend(self.ret.iter().cloned());
        call.extend([TokenTree::Group(Group::new(Delimiter::Parenthesis, ret))]);

        body.extend(path(&["lumivy", "__lazy"]));
        body.extend([
            TokenTree::Punct(Punct::new('!', Spacing::Alone)),
            TokenTree::Group(Group::new(Delimiter::Parenthesis, call)),
        ]);
        out.extend([TokenTree::Group(Group::new(Delimiter::Brace, body))]);
        out
    }
}

fn arrow() -> [TokenTree; 2] {
    [
        TokenTree::Punct(Punct::new('-', Spacing::Joint)),
        TokenTree::Punct(Punct::new('>', Spacing::Alone)),
    ]
}

pub(crate) fn comma() -> TokenTree {
    TokenTree::Punct(Punct::new(',', Spacing::Alone))
}

pub(crate) fn path(segments: &[&str]) -> TokenStream {
    let mut out = TokenStream::new();
    for s in segments {
        out.extend([
            TokenTree::Punct(Punct::new(':', Spacing::Joint)),
            TokenTree::Punct(Punct::new(':', Spacing::Alone)),
            TokenTree::Ident(Ident::new(s, Span::call_site())),
        ]);
    }
    out
}

fn attr_inline_always() -> TokenStream {
    let mut inner = TokenStream::new();
    inner.extend([
        TokenTree::Ident(Ident::new("inline", Span::call_site())),
        TokenTree::Group(Group::new(
            Delimiter::Parenthesis,
            TokenStream::from(TokenTree::Ident(Ident::new("always", Span::call_site()))),
        )),
    ]);
    let mut out = TokenStream::new();
    out.extend([
        TokenTree::Punct(Punct::new('#', Spacing::Alone)),
        TokenTree::Group(Group::new(Delimiter::Bracket, inner)),
    ]);
    out
}

pub(crate) fn error(msg: &str, span: Span) -> TokenStream {
    let mut out = path(&["core", "compile_error"]);
    out.extend([
        TokenTree::Punct(Punct::new('!', Spacing::Alone)),
        TokenTree::Group(Group::new(
            Delimiter::Parenthesis,
            TokenStream::from(TokenTree::Literal(proc_macro::Literal::string(msg))),
        )),
        TokenTree::Punct(Punct::new(';', Spacing::Alone)),
    ]);
    // rustc reports the span of the whole call, not of the message.
    out.into_iter()
        .map(|mut t| {
            t.set_span(span);
            t
        })
        .collect()
}
