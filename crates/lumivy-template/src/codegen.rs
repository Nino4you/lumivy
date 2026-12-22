use crate::ast::{AttrKind, ElementNode, Node, Prop};
use crate::tok::{Delimiter, Group, Ident, Literal, Punct, Spacing, Span, TokenStream, TokenTree};

fn push_path(out: &mut Vec<TokenTree>, krate: &[TokenTree], item: &str) {
    out.extend(krate.iter().cloned());
    out.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
    out.push(TokenTree::Punct(Punct::new(':', Spacing::Alone)));
    out.push(TokenTree::Ident(Ident::new(item, Span::call_site())));
}

// `::a::b` with every token at `span`.
fn push_std_path_at(out: &mut Vec<TokenTree>, parts: &[&str], span: Span) {
    for p in parts {
        let mut j = Punct::new(':', Spacing::Joint);
        j.set_span(span);
        let mut a = Punct::new(':', Spacing::Alone);
        a.set_span(span);
        out.push(TokenTree::Punct(j));
        out.push(TokenTree::Punct(a));
        out.push(TokenTree::Ident(Ident::new(p, span)));
    }
}

pub(crate) fn push_std_path(out: &mut Vec<TokenTree>, parts: &[&str]) {
    let s = Span::call_site();
    for p in parts {
        out.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
        out.push(TokenTree::Punct(Punct::new(':', Spacing::Alone)));
        out.push(TokenTree::Ident(Ident::new(p, s)));
    }
}

fn paren(ts: TokenStream) -> TokenTree {
    TokenTree::Group(Group::new(Delimiter::Parenthesis, ts))
}

fn brace(ts: TokenStream) -> TokenTree {
    TokenTree::Group(Group::new(Delimiter::Brace, ts))
}

fn bracket(ts: TokenStream) -> TokenTree {
    TokenTree::Group(Group::new(Delimiter::Bracket, ts))
}

fn emit_vec(items: Vec<TokenStream>) -> TokenStream {
    if items.is_empty() {
        let mut out = Vec::new();
        push_std_path(&mut out, &["std", "vec", "Vec", "new"]);
        out.push(paren(TokenStream::new()));
        return out.into_iter().collect();
    }
    let mut inner = Vec::new();
    for (i, item) in items.into_iter().enumerate() {
        if i > 0 {
            inner.push(TokenTree::Punct(Punct::new(',', Spacing::Alone)));
        }
        inner.extend(item);
    }
    let mut out = Vec::new();
    push_std_path(&mut out, &["std", "vec"]);
    out.push(TokenTree::Punct(Punct::new('!', Spacing::Alone)));
    out.push(bracket(inner.into_iter().collect()));
    out.into_iter().collect()
}

fn emit_merged_class_static_str(lits: Vec<Literal>) -> TokenStream {
    if lits.len() == 1 {
        return TokenStream::from(TokenTree::Literal(lits.into_iter().next().unwrap()));
    }
    let mut concat_args = Vec::new();
    for (i, lit) in lits.into_iter().enumerate() {
        if i > 0 {
            concat_args.push(TokenTree::Punct(Punct::new(',', Spacing::Alone)));
            concat_args.push(TokenTree::Literal(Literal::string(" ")));
            concat_args.push(TokenTree::Punct(Punct::new(',', Spacing::Alone)));
        }
        concat_args.push(TokenTree::Literal(lit));
    }
    let mut concat_call = Vec::new();
    push_std_path(&mut concat_call, &["std", "concat"]);
    concat_call.push(TokenTree::Punct(Punct::new('!', Spacing::Alone)));
    concat_call.push(paren(concat_args.into_iter().collect()));
    concat_call.into_iter().collect()
}

fn is_expr_prefix_keyword(s: &str) -> bool {
    matches!(
        s,
        "move"
            | "return"
            | "break"
            | "yield"
            | "if"
            | "else"
            | "while"
            | "match"
            | "in"
            | "as"
            | "let"
            | "mut"
            | "ref"
            | "dyn"
            | "async"
            | "await"
            | "unsafe"
            | "const"
            | "static"
            | "loop"
            | "for"
    )
}

fn find_closure_param_end(tokens: &[TokenTree], start: usize) -> Option<usize> {
    let mut j = start;
    while j < tokens.len() {
        match &tokens[j] {
            TokenTree::Punct(p) if p.as_char() == '|' => return Some(j + 1),
            TokenTree::Punct(p) if p.as_char() == ';' => return None,
            TokenTree::Punct(p)
                if p.as_char() == '='
                    && p.spacing() == Spacing::Joint
                    && matches!(tokens.get(j + 1), Some(TokenTree::Punct(p2)) if p2.as_char() == '>') =>
            {
                return None;
            }
            TokenTree::Group(g) if g.delimiter() == Delimiter::Brace => return None,
            _ => {}
        }
        j += 1;
    }
    None
}

fn find_bare_get_span(ts: TokenStream) -> Option<Span> {
    let tokens: Vec<TokenTree> = ts.into_iter().collect();
    let mut i = 0;
    let mut expect_expr = true;
    while i < tokens.len() {
        if expect_expr {
            if let TokenTree::Punct(p) = &tokens[i] {
                if p.as_char() == '|' {
                    let after_params = if p.spacing() == Spacing::Joint
                        && matches!(tokens.get(i + 1), Some(TokenTree::Punct(p2)) if p2.as_char() == '|')
                    {
                        Some(i + 2)
                    } else {
                        find_closure_param_end(&tokens, i + 1)
                    };
                    if let Some(mut j) = after_params {
                        if matches!(tokens.get(j), Some(TokenTree::Punct(p1)) if p1.as_char() == '-' && p1.spacing() == Spacing::Joint)
                            && matches!(tokens.get(j + 1), Some(TokenTree::Punct(p2)) if p2.as_char() == '>')
                        {
                            j += 2;
                            while j < tokens.len() {
                                if matches!(tokens[j], TokenTree::Group(ref g) if g.delimiter() == Delimiter::Brace)
                                {
                                    break;
                                }
                                j += 1;
                            }
                        }
                        if matches!(tokens.get(j), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace)
                        {
                            i = j + 1;
                            expect_expr = false;
                        } else {
                            while j < tokens.len() {
                                if let TokenTree::Punct(p2) = &tokens[j] {
                                    if matches!(p2.as_char(), ',' | ';') {
                                        break;
                                    }
                                }
                                j += 1;
                            }
                            i = j;
                            expect_expr = true;
                        }
                        continue;
                    }
                }
            }
        }

        if let TokenTree::Punct(p) = &tokens[i] {
            if p.as_char() == '.' && p.spacing() == Spacing::Alone {
                if let (Some(TokenTree::Ident(id)), Some(TokenTree::Group(g))) =
                    (tokens.get(i + 1), tokens.get(i + 2))
                {
                    if id.to_string() == "get"
                        && g.delimiter() == Delimiter::Parenthesis
                        && g.stream().is_empty()
                    {
                        return Some(id.span());
                    }
                }
            }
        }

        match &tokens[i] {
            TokenTree::Group(g) => {
                if let Some(span) = find_bare_get_span(g.stream()) {
                    return Some(span);
                }
                expect_expr = false;
            }
            TokenTree::Ident(id) => {
                expect_expr = is_expr_prefix_keyword(&id.to_string());
            }
            TokenTree::Literal(_) => {
                expect_expr = false;
            }
            TokenTree::Punct(p) => {
                expect_expr = !matches!(p.as_char(), '.' | '?');
            }
        }
        i += 1;
    }
    None
}

fn wrap_snapshot_get(krate: &[TokenTree], expr: TokenStream) -> TokenStream {
    let Some(span) = find_bare_get_span(expr.clone()) else {
        return expr;
    };
    let mut out = Vec::new();
    push_path(&mut out, krate, "__view_convert");
    out.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
    out.push(TokenTree::Punct(Punct::new(':', Spacing::Alone)));
    out.push(TokenTree::Ident(Ident::new("snapshot_get", span)));
    out.push(paren(expr));
    out.into_iter().collect()
}

pub(crate) fn emit_autoref_wrap(
    krate: &[TokenTree],
    wrap_name: &str,
    method_name: &str,
    ref_count: usize,
    expr: TokenStream,
) -> TokenStream {
    let expr = wrap_snapshot_get(krate, expr);
    let s = expr
        .clone()
        .into_iter()
        .next()
        .map_or_else(Span::call_site, |t| t.span());
    let mut block = Vec::new();
    block.push(TokenTree::Ident(Ident::new("use", s)));
    push_path(&mut block, krate, "__view_convert");
    block.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
    block.push(TokenTree::Punct(Punct::new(':', Spacing::Alone)));
    block.push(TokenTree::Punct(Punct::new('*', Spacing::Alone)));
    block.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));

    let mut some = Vec::new();
    push_std_path(&mut some, &["std", "option", "Option", "Some"]);
    some.push(paren(expr));

    let mut cell = Vec::new();
    push_std_path(&mut cell, &["std", "cell", "Cell", "new"]);
    cell.push(paren(some.into_iter().collect()));

    let mut wrap = Vec::new();
    push_path(&mut wrap, krate, wrap_name);
    wrap.push(paren(cell.into_iter().collect()));

    let mut refs = Vec::new();
    for _ in 0..ref_count {
        refs.push(TokenTree::Punct(Punct::new('&', Spacing::Alone)));
    }
    refs.extend(wrap);

    block.push(paren(refs.into_iter().collect()));
    block.push(TokenTree::Punct(Punct::new('.', Spacing::Alone)));
    block.push(TokenTree::Ident(Ident::new(method_name, s)));
    block.push(paren(TokenStream::new()));

    TokenStream::from(brace(block.into_iter().collect()))
}

fn emit_some(expr: TokenStream) -> TokenStream {
    let mut some = Vec::new();
    push_std_path(&mut some, &["std", "option", "Option", "Some"]);
    some.push(paren(expr));
    some.into_iter().collect()
}

fn emit_some_rc(expr: TokenStream) -> TokenStream {
    let mut rc_new = Vec::new();
    push_std_path(&mut rc_new, &["std", "rc", "Rc", "new"]);
    rc_new.push(paren(expr));
    emit_some(rc_new.into_iter().collect())
}

pub(crate) fn emit_view_convert_call(
    krate: &[TokenTree],
    fn_name: &str,
    args: Vec<TokenStream>,
) -> TokenStream {
    let mut out = Vec::new();
    push_path(&mut out, krate, "__view_convert");
    out.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
    out.push(TokenTree::Punct(Punct::new(':', Spacing::Alone)));
    out.push(TokenTree::Ident(Ident::new(fn_name, Span::call_site())));
    let mut joined = Vec::new();
    for (i, a) in args.into_iter().enumerate() {
        if i > 0 {
            joined.push(TokenTree::Punct(Punct::new(',', Spacing::Alone)));
        }
        joined.extend(a);
    }
    out.push(paren(joined.into_iter().collect()));
    out.into_iter().collect()
}

pub(crate) fn emit_mut_ref_ident(ident: &Ident) -> TokenStream {
    let s = Span::call_site();
    let tokens = vec![
        TokenTree::Punct(Punct::new('&', Spacing::Alone)),
        TokenTree::Ident(Ident::new("mut", s)),
        TokenTree::Ident(ident.clone()),
    ];
    tokens.into_iter().collect()
}

fn push_field_assign(out: &mut Vec<TokenTree>, target: &Ident, field: &str, val: TokenStream) {
    let s = Span::call_site();
    out.push(TokenTree::Ident(target.clone()));
    out.push(TokenTree::Punct(Punct::new('.', Spacing::Alone)));
    out.push(TokenTree::Ident(Ident::new(field, s)));
    out.push(TokenTree::Punct(Punct::new('=', Spacing::Alone)));
    out.extend(val);
    out.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));
}

/// Whether `use path` can import the component. Associated functions and
/// enum variants (`Type::name`) stay plain calls.
fn is_importable(path: &[Ident]) -> bool {
    match path {
        [.., parent, _] => !parent.to_string().starts_with(char::is_uppercase),
        _ => true,
    }
}

/// `#[allow(unused_imports)] use target;`
fn push_use(out: &mut Vec<TokenTree>, target: impl IntoIterator<Item = TokenTree>) {
    let s = Span::call_site();
    out.push(TokenTree::Punct(Punct::new('#', Spacing::Alone)));
    out.push(bracket(
        [
            TokenTree::Ident(Ident::new("allow", s)),
            paren(TokenStream::from(TokenTree::Ident(Ident::new(
                "unused_imports",
                s,
            )))),
        ]
        .into_iter()
        .collect(),
    ));
    out.push(TokenTree::Ident(Ident::new("use", s)));
    out.extend(target);
    out.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));
}

/// Calls a component. Its props are named if the function has
/// `#[component]` and positional if not, which only name resolution knows:
/// the attribute defines a macro with the component's name. So a macro alias
/// is set twice, and the inner import wins where that macro exists:
///
/// ```text
/// {
///     use krate::__positional_call as __lumivy_component;
///     {
///         use Card as __lumivy_component; // fn, plus macro if there is one
///         {
///             use {}; // own scope, or the import waits for the call below
///             Into::<View>::into(__lumivy_component! { .. })
///         }
///     }
/// }
/// ```
fn emit_component(
    krate: &[TokenTree],
    path: Vec<Ident>,
    props: Vec<Prop>,
    children: Option<Vec<Node>>,
) -> TokenStream {
    const ALIAS: &str = "__lumivy_component";
    let s = Span::call_site();
    let tag_span = path.last().map_or(s, Ident::span);
    let importable = is_importable(&path);
    let mut callee = Vec::new();
    for (i, seg) in path.into_iter().enumerate() {
        if i > 0 {
            callee.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
            callee.push(TokenTree::Punct(Punct::new(':', Spacing::Alone)));
        }
        callee.push(TokenTree::Ident(seg));
    }

    let call: TokenStream = if importable {
        // alias! { (krate) (path) { name (value) .. } [children] (wrapper) }
        let mut input = vec![
            paren(krate.iter().cloned().collect()),
            paren(callee.iter().cloned().collect()),
        ];
        // Two unnamed props can be swapped without an error.
        let mut wrapper = Vec::new();
        if props.len() > 1 {
            push_path(&mut wrapper, krate, "__view_convert");
            wrapper.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
            wrapper.push(TokenTree::Punct(Punct::new(':', Spacing::Alone)));
            wrapper.push(TokenTree::Ident(Ident::new("positional_props", tag_span)));
        }
        let mut named = Vec::new();
        for p in props {
            named.push(TokenTree::Ident(p.name));
            named.push(paren(p.value));
        }
        input.push(brace(named.into_iter().collect()));
        input.push(bracket(match children {
            None => TokenStream::new(),
            Some(ch) if ch.is_empty() => {
                TokenStream::from(TokenTree::Ident(Ident::new("empty", s)))
            }
            Some(ch) => TokenStream::from(paren(emit_nodes(krate, ch))),
        }));
        input.push(paren(wrapper.into_iter().collect()));
        [
            TokenTree::Ident(Ident::new(ALIAS, s)),
            TokenTree::Punct(Punct::new('!', Spacing::Alone)),
            brace(input.into_iter().collect()),
        ]
        .into_iter()
        .collect()
    } else {
        let mut args = Vec::new();
        let children = children.map(|ch| emit_nodes(krate, ch));
        for value in props.into_iter().map(|p| p.value).chain(children) {
            args.extend(value);
            args.push(TokenTree::Punct(Punct::new(',', Spacing::Alone)));
        }
        let mut call = callee.clone();
        call.push(paren(args.into_iter().collect()));
        call.into_iter().collect()
    };

    let mut into_call = Vec::new();
    push_std_path(&mut into_call, &["core", "convert", "Into"]);
    into_call.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
    into_call.push(TokenTree::Punct(Punct::new(':', Spacing::Alone)));
    into_call.push(TokenTree::Punct(Punct::new('<', Spacing::Alone)));
    push_path(&mut into_call, krate, "View");
    into_call.push(TokenTree::Punct(Punct::new('>', Spacing::Alone)));
    into_call.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
    into_call.push(TokenTree::Punct(Punct::new(':', Spacing::Alone)));
    into_call.push(TokenTree::Ident(Ident::new("into", s)));
    into_call.push(paren(call));
    if !importable {
        return into_call.into_iter().collect();
    }

    let alias = [
        TokenTree::Ident(Ident::new("as", s)),
        TokenTree::Ident(Ident::new(ALIAS, s)),
    ];
    let mut scope = Vec::new();
    push_use(&mut scope, [brace(TokenStream::new())]);
    scope.extend(into_call);
    let mut inner = Vec::new();
    push_use(&mut inner, callee.into_iter().chain(alias.clone()));
    inner.push(brace(scope.into_iter().collect()));
    let mut outer = Vec::new();
    let mut fallback = Vec::new();
    push_path(&mut fallback, krate, "__positional_call");
    push_use(&mut outer, fallback.into_iter().chain(alias));
    outer.push(brace(inner.into_iter().collect()));
    TokenStream::from(brace(outer.into_iter().collect()))
}

fn has_no_extras(el: &ElementNode) -> bool {
    el.dyn_classes.is_empty()
        && el.dyn_styles.is_empty()
        && el.node_ref.is_none()
        && el.on_mount.is_none()
        && el.on_click.is_none()
        && el.on_input.is_none()
        && el.on_submit.is_none()
        && el.on_change.is_none()
        && el.on_keydown.is_none()
        && el.on_blur.is_none()
        && el.on_focus.is_none()
        && el.events.is_empty()
        && el.bind_value.is_none()
        && el.bind_checked.is_none()
}

fn emit_element(krate: &[TokenTree], mut el: ElementNode) -> TokenStream {
    // Compact helpers for the three most common HTML tag shapes. With
    // `lens` every element takes the general path to record its origin.
    if !cfg!(feature = "lens") && has_no_extras(&el) && el.children.len() == 1 {
        if el.attrs.is_empty() && el.class_lits.is_empty() {
            let child = el.children.pop().unwrap();
            if let Node::TextLit(lit) = child {
                return emit_view_convert_call(
                    krate,
                    "el_text",
                    vec![
                        TokenStream::from(TokenTree::Literal(Literal::string(&el.tag))),
                        TokenStream::from(TokenTree::Literal(lit)),
                    ],
                );
            }
            return emit_view_convert_call(
                krate,
                "el_child",
                vec![
                    TokenStream::from(TokenTree::Literal(Literal::string(&el.tag))),
                    emit_node(krate, child),
                ],
            );
        }
        if el.attrs.is_empty() && !el.class_lits.is_empty() {
            let child = el.children.pop().unwrap();
            return emit_view_convert_call(
                krate,
                "el_attr1_child",
                vec![
                    TokenStream::from(TokenTree::Literal(Literal::string(&el.tag))),
                    TokenStream::from(TokenTree::Literal(Literal::string("class"))),
                    emit_merged_class_static_str(el.class_lits),
                    emit_node(krate, child),
                ],
            );
        }
        if el.class_lits.is_empty()
            && el.attrs.len() == 1
            && matches!(
                el.attrs[0].value,
                AttrKind::StaticLit(_) | AttrKind::StaticEmpty
            )
        {
            let attr = el.attrs.pop().unwrap();
            let child = el.children.pop().unwrap();
            let val_ts = match attr.value {
                AttrKind::StaticLit(lit) => TokenStream::from(TokenTree::Literal(lit)),
                _ => TokenStream::from(TokenTree::Literal(Literal::string(""))),
            };
            return emit_view_convert_call(
                krate,
                "el_attr1_child",
                vec![
                    TokenStream::from(TokenTree::Literal(Literal::string(&el.tag))),
                    TokenStream::from(TokenTree::Literal(Literal::string(&attr.name))),
                    val_ts,
                    emit_node(krate, child),
                ],
            );
        }
    }

    let s = Span::call_site();
    let ElementNode {
        tag,
        tag_span,
        attrs,
        dyn_classes,
        dyn_styles,
        mut class_lits,
        node_ref,
        on_mount,
        on_click,
        on_input,
        on_submit,
        on_change,
        on_keydown,
        on_blur,
        on_focus,
        events,
        bind_value,
        bind_checked,
        children,
    } = el;

    let mixed = Span::mixed_site();
    let el_local = Ident::new("__lumivy_el", mixed);
    let bind_value_local = Ident::new("__lumivy_bind_value", mixed);
    let bind_checked_local = Ident::new("__lumivy_bind_checked", mixed);

    let mut block = Vec::new();
    if let Some(expr) = bind_value.as_ref() {
        block.push(TokenTree::Ident(Ident::new("let", s)));
        block.push(TokenTree::Ident(bind_value_local.clone()));
        block.push(TokenTree::Punct(Punct::new('=', Spacing::Alone)));
        block.extend(emit_view_convert_call(
            krate,
            "bind_value_signal",
            vec![expr.clone()],
        ));
        block.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));
    }
    if let Some(expr) = bind_checked.as_ref() {
        block.push(TokenTree::Ident(Ident::new("let", s)));
        block.push(TokenTree::Ident(bind_checked_local.clone()));
        block.push(TokenTree::Punct(Punct::new('=', Spacing::Alone)));
        block.extend(emit_view_convert_call(
            krate,
            "bind_checked_signal",
            vec![expr.clone()],
        ));
        block.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));
    }

    // let mut __lumivy_el = <krate>::__view_convert::el_new(tag);
    block.push(TokenTree::Ident(Ident::new("let", s)));
    block.push(TokenTree::Ident(Ident::new("mut", s)));
    block.push(TokenTree::Ident(el_local.clone()));
    block.push(TokenTree::Punct(Punct::new('=', Spacing::Alone)));
    block.extend(emit_view_convert_call(
        krate,
        "el_new",
        vec![TokenStream::from(TokenTree::Literal(Literal::string(&tag)))],
    ));
    block.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));
    if cfg!(feature = "lens") {
        // el_origin(&mut el, file!(), line!(), column!()) with the macros at
        // the tag's span, so they report the tag, not the `view!` call.
        let at = |name: &str| -> TokenStream {
            let mut call = Vec::new();
            push_std_path_at(&mut call, &["core", name], tag_span);
            call.push(TokenTree::Punct(Punct::new('!', Spacing::Alone)));
            let mut g = Group::new(Delimiter::Parenthesis, TokenStream::new());
            g.set_span(tag_span);
            call.push(TokenTree::Group(g));
            call.into_iter().collect()
        };
        block.extend(emit_view_convert_call(
            krate,
            "el_origin",
            vec![
                emit_mut_ref_ident(&el_local),
                at("file"),
                at("line"),
                at("column"),
            ],
        ));
        block.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));
    }

    let has_class_expr = attrs
        .iter()
        .any(|a| matches!(a.value, AttrKind::ClassExpr(_)));
    let merge_with_lits = has_class_expr && !class_lits.is_empty();
    let mut merged_lits = if merge_with_lits {
        Some(std::mem::take(&mut class_lits))
    } else {
        None
    };

    if !class_lits.is_empty() && !merge_with_lits {
        block.extend(emit_view_convert_call(
            krate,
            "el_attr_str",
            vec![
                emit_mut_ref_ident(&el_local),
                TokenStream::from(TokenTree::Literal(Literal::string("class"))),
                emit_merged_class_static_str(class_lits),
            ],
        ));
        block.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));
    }

    for attr in attrs {
        match attr.value {
            AttrKind::StaticLit(lit) => {
                block.extend(emit_view_convert_call(
                    krate,
                    "el_attr_str",
                    vec![
                        emit_mut_ref_ident(&el_local),
                        TokenStream::from(TokenTree::Literal(Literal::string(&attr.name))),
                        TokenStream::from(TokenTree::Literal(lit)),
                    ],
                ));
            }
            AttrKind::StaticEmpty => {
                block.extend(emit_view_convert_call(
                    krate,
                    "el_attr_str",
                    vec![
                        emit_mut_ref_ident(&el_local),
                        TokenStream::from(TokenTree::Literal(Literal::string(&attr.name))),
                        TokenStream::from(TokenTree::Literal(Literal::string(""))),
                    ],
                ));
            }
            AttrKind::Expr(expr) => {
                let val = emit_autoref_wrap(krate, "__AttrWrap", "__lumivy_into_attr", 7, expr);
                block.extend(emit_view_convert_call(
                    krate,
                    "el_attr",
                    vec![
                        emit_mut_ref_ident(&el_local),
                        TokenStream::from(TokenTree::Literal(Literal::string(&attr.name))),
                        val,
                    ],
                ));
            }
            AttrKind::BindValue => {
                let mut val = Vec::new();
                push_path(&mut val, krate, "AttrValue");
                val.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
                val.push(TokenTree::Punct(Punct::new(':', Spacing::Alone)));
                val.push(TokenTree::Ident(Ident::new("Bound", s)));
                val.push(paren(TokenStream::from(TokenTree::Ident(
                    bind_value_local.clone(),
                ))));
                block.extend(emit_view_convert_call(
                    krate,
                    "el_attr",
                    vec![
                        emit_mut_ref_ident(&el_local),
                        TokenStream::from(TokenTree::Literal(Literal::string(&attr.name))),
                        val.into_iter().collect(),
                    ],
                ));
            }
            AttrKind::BindChecked => {
                let mut val = Vec::new();
                push_path(&mut val, krate, "AttrValue");
                val.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
                val.push(TokenTree::Punct(Punct::new(':', Spacing::Alone)));
                val.push(TokenTree::Ident(Ident::new("BoundBool", s)));
                val.push(paren(TokenStream::from(TokenTree::Ident(
                    bind_checked_local.clone(),
                ))));
                block.extend(emit_view_convert_call(
                    krate,
                    "el_attr",
                    vec![
                        emit_mut_ref_ident(&el_local),
                        TokenStream::from(TokenTree::Literal(Literal::string(&attr.name))),
                        val.into_iter().collect(),
                    ],
                ));
            }
            AttrKind::ClassExpr(expr) => {
                let wrap =
                    emit_autoref_wrap(krate, "__AttrWrap", "__lumivy_into_class_attr", 8, expr);
                let val = if merge_with_lits {
                    emit_view_convert_call(
                        krate,
                        "merge_class",
                        vec![
                            emit_merged_class_static_str(
                                merged_lits.take().expect("merged class literals"),
                            ),
                            wrap,
                        ],
                    )
                } else {
                    wrap
                };
                block.extend(emit_view_convert_call(
                    krate,
                    "el_attr",
                    vec![
                        emit_mut_ref_ident(&el_local),
                        TokenStream::from(TokenTree::Literal(Literal::string(&attr.name))),
                        val,
                    ],
                ));
            }
        }
        block.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));
    }

    for (cls, expr) in dyn_classes {
        let cond = emit_autoref_wrap(krate, "__CondWrap", "__lumivy_into_cond", 4, expr);
        block.extend(emit_view_convert_call(
            krate,
            "el_dyn_class",
            vec![
                emit_mut_ref_ident(&el_local),
                TokenStream::from(TokenTree::Literal(Literal::string(&cls))),
                cond,
            ],
        ));
        block.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));
    }

    for (prop, expr) in dyn_styles {
        let style = emit_autoref_wrap(krate, "__StyleWrap", "__lumivy_into_style", 5, expr);
        block.extend(emit_view_convert_call(
            krate,
            "el_dyn_style",
            vec![
                emit_mut_ref_ident(&el_local),
                TokenStream::from(TokenTree::Literal(Literal::string(&prop))),
                style,
            ],
        ));
        block.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));
    }

    if !children.is_empty() {
        let child_exprs: Vec<TokenStream> = children
            .into_iter()
            .map(|ch| emit_node(krate, ch))
            .collect();
        push_field_assign(&mut block, &el_local, "children", emit_vec(child_exprs));
    }

    if let Some(nr) = node_ref {
        push_field_assign(&mut block, &el_local, "node_ref", emit_some(nr));
    }
    if let Some(cb) = on_mount {
        push_field_assign(&mut block, &el_local, "on_mount", emit_some_rc(cb));
    }
    if let Some(cb) = on_click {
        push_field_assign(&mut block, &el_local, "on_click", emit_some_rc(cb));
    }

    let on_input = match (bind_value.is_some(), on_input) {
        (true, Some(user)) => Some(emit_some(emit_view_convert_call(
            krate,
            "bind_value_with",
            vec![
                TokenStream::from(TokenTree::Ident(bind_value_local.clone())),
                user,
            ],
        ))),
        (true, None) => Some(emit_some(emit_view_convert_call(
            krate,
            "bind_value",
            vec![TokenStream::from(TokenTree::Ident(
                bind_value_local.clone(),
            ))],
        ))),
        (false, Some(user)) => Some(emit_some_rc(user)),
        (false, None) => None,
    };
    if let Some(val) = on_input {
        push_field_assign(&mut block, &el_local, "on_input", val);
    }

    if let Some(cb) = on_submit {
        push_field_assign(&mut block, &el_local, "on_submit", emit_some_rc(cb));
    }

    let on_change = match (bind_checked.is_some(), on_change) {
        (true, Some(user)) => Some(emit_some(emit_view_convert_call(
            krate,
            "bind_checked_with",
            vec![
                TokenStream::from(TokenTree::Ident(bind_checked_local.clone())),
                user,
            ],
        ))),
        (true, None) => Some(emit_some(emit_view_convert_call(
            krate,
            "bind_checked",
            vec![TokenStream::from(TokenTree::Ident(
                bind_checked_local.clone(),
            ))],
        ))),
        (false, Some(user)) => Some(emit_some_rc(user)),
        (false, None) => None,
    };
    if let Some(val) = on_change {
        push_field_assign(&mut block, &el_local, "on_change", val);
    }

    if let Some(cb) = on_keydown {
        push_field_assign(&mut block, &el_local, "on_keydown", emit_some_rc(cb));
    }
    if let Some(cb) = on_blur {
        push_field_assign(&mut block, &el_local, "on_blur", emit_some_rc(cb));
    }
    if let Some(cb) = on_focus {
        push_field_assign(&mut block, &el_local, "on_focus", emit_some_rc(cb));
    }

    if !events.is_empty() {
        let event_items = events
            .into_iter()
            .map(|(name, handler)| {
                let mut item = vec![
                    TokenTree::Literal(Literal::string(&name)),
                    TokenTree::Punct(Punct::new(',', Spacing::Alone)),
                ];
                item.extend(emit_view_convert_call(
                    krate,
                    "event_handler",
                    vec![handler],
                ));
                TokenStream::from(paren(item.into_iter().collect()))
            })
            .collect();
        push_field_assign(&mut block, &el_local, "events", emit_vec(event_items));
    }

    // View::Element(__lumivy_el)
    push_path(&mut block, krate, "View");
    block.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
    block.push(TokenTree::Punct(Punct::new(':', Spacing::Alone)));
    block.push(TokenTree::Ident(Ident::new("Element", s)));
    block.push(paren(TokenStream::from(TokenTree::Ident(el_local))));
    TokenStream::from(brace(block.into_iter().collect()))
}

fn push_cfg_attr(out: &mut Vec<TokenTree>, negated: bool) {
    let s = Span::call_site();
    let mut target_eq = vec![
        TokenTree::Ident(Ident::new("target_arch", s)),
        TokenTree::Punct(Punct::new('=', Spacing::Alone)),
        TokenTree::Literal(Literal::string("wasm32")),
    ];
    let inner = if negated {
        let mut not_inner = vec![TokenTree::Ident(Ident::new("not", s))];
        not_inner.push(paren(target_eq.into_iter().collect()));
        not_inner
    } else {
        std::mem::take(&mut target_eq)
    };
    let mut cfg_tokens = vec![TokenTree::Ident(Ident::new("cfg", s))];
    cfg_tokens.push(paren(inner.into_iter().collect()));
    out.push(TokenTree::Punct(Punct::new('#', Spacing::Alone)));
    out.push(bracket(cfg_tokens.into_iter().collect()));
}

fn emit_wasm_cfg_pair(wasm_ts: TokenStream, native_ts: TokenStream) -> TokenStream {
    if crate::template::skeleton() {
        return TokenStream::from(brace(wasm_ts));
    }
    let mut out = Vec::new();
    push_cfg_attr(&mut out, false);
    out.push(brace(wasm_ts));
    push_cfg_attr(&mut out, true);
    out.push(brace(native_ts));
    TokenStream::from(brace(out.into_iter().collect()))
}

pub(crate) fn emit_node(krate: &[TokenTree], node: Node) -> TokenStream {
    let s = Span::call_site();
    match node {
        Node::TextLit(lit) => {
            let mut out = Vec::new();
            push_path(&mut out, krate, "View");
            out.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
            out.push(TokenTree::Punct(Punct::new(':', Spacing::Alone)));
            out.push(TokenTree::Ident(Ident::new("StaticText", s)));
            out.push(paren(TokenStream::from(TokenTree::Literal(lit))));
            out.into_iter().collect()
        }
        Node::Expr(expr) => emit_autoref_wrap(krate, "__ViewWrap", "__lumivy_into_view", 5, expr),
        Node::Fragment(children) => emit_nodes(krate, children),
        Node::Component {
            path,
            props,
            children,
        } => emit_component(krate, path, props, children),
        Node::Element(el) => {
            if let Some(tpl) = crate::template::try_emit_element_template(krate, &el) {
                emit_wasm_cfg_pair(tpl, crate::template::in_native(|| emit_element(krate, el)))
            } else {
                emit_element(krate, el)
            }
        }
    }
}

pub(crate) fn emit_nodes(krate: &[TokenTree], mut nodes: Vec<Node>) -> TokenStream {
    let s = Span::call_site();
    match nodes.len() {
        0 => {
            let mut out = Vec::new();
            push_path(&mut out, krate, "View");
            out.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
            out.push(TokenTree::Punct(Punct::new(':', Spacing::Alone)));
            out.push(TokenTree::Ident(Ident::new("Empty", s)));
            out.into_iter().collect()
        }
        1 => emit_node(krate, nodes.pop().unwrap()),
        _ => {
            let tpl = crate::template::try_emit_multi_root_template(krate, &nodes);
            let emit_items = || nodes.into_iter().map(|n| emit_node(krate, n)).collect();
            let items = if tpl.is_some() {
                crate::template::in_native(emit_items)
            } else {
                emit_items()
            };
            let mut out = Vec::new();
            push_path(&mut out, krate, "View");
            out.push(TokenTree::Punct(Punct::new(':', Spacing::Joint)));
            out.push(TokenTree::Punct(Punct::new(':', Spacing::Alone)));
            out.push(TokenTree::Ident(Ident::new("Fragment", s)));
            out.push(paren(emit_vec(items)));
            let native_ts = out.into_iter().collect();
            if let Some(wasm_ts) = tpl {
                emit_wasm_cfg_pair(wasm_ts, native_ts)
            } else {
                native_ts
            }
        }
    }
}

#[derive(Default)]
struct UsedHooks {
    element: bool,
    tpl_class: bool,
    rich_bindings: bool,
    direct_events: bool,
}

fn scan_hooks(nodes: &[Node], out: &mut UsedHooks) {
    crate::template::scan_wasm_template_hooks(nodes, &mut out.element, &mut out.tpl_class);
    scan_rich_and_direct_hooks(nodes, out);
}

fn scan_rich_and_direct_hooks(nodes: &[Node], out: &mut UsedHooks) {
    for node in nodes {
        match node {
            Node::Fragment(ch) => scan_rich_and_direct_hooks(ch, out),
            Node::Component {
                children: Some(ch), ..
            } => scan_rich_and_direct_hooks(ch, out),
            Node::Element(el) => {
                if !el.dyn_classes.is_empty()
                    || !el.dyn_styles.is_empty()
                    || el.node_ref.is_some()
                    || el.on_mount.is_some()
                    || el.bind_value.is_some()
                    || el.bind_checked.is_some()
                    || el
                        .attrs
                        .iter()
                        .any(|a| matches!(a.value, AttrKind::Expr(_) | AttrKind::ClassExpr(_)))
                {
                    out.rich_bindings = true;
                }
                if el.on_input.is_some()
                    || el.on_submit.is_some()
                    || el.on_change.is_some()
                    || el.on_keydown.is_some()
                    || el.on_blur.is_some()
                    || el.on_focus.is_some()
                    || !el.events.is_empty()
                    || el.bind_value.is_some()
                    || el.bind_checked.is_some()
                {
                    out.direct_events = true;
                }
                scan_rich_and_direct_hooks(&el.children, out);
            }
            _ => {}
        }
    }
}

pub(crate) fn emit_root(
    krate: &[TokenTree],
    hooks: Option<&[TokenTree]>,
    nodes: Vec<Node>,
) -> TokenStream {
    let mut used = UsedHooks::default();
    if hooks.is_some() {
        scan_hooks(&nodes, &mut used);
    }
    let body = emit_nodes(krate, nodes);
    let Some(hooks) = hooks else {
        return body;
    };
    let hot = crate::template::emitted_count() > 0;
    if !used.element && !used.tpl_class && !used.rich_bindings && !used.direct_events && !hot {
        return body;
    }
    let mut block = Vec::new();
    if hot {
        // #[cfg(debug_assertions)] hooks::enable_hot_templates();
        block.push(TokenTree::Punct(Punct::new('#', Spacing::Alone)));
        block.push(TokenTree::Group(Group::new(
            Delimiter::Bracket,
            vec![
                TokenTree::Ident(Ident::new("cfg", Span::call_site())),
                paren(TokenStream::from(TokenTree::Ident(Ident::new(
                    "debug_assertions",
                    Span::call_site(),
                )))),
            ]
            .into_iter()
            .collect(),
        )));
        push_path(&mut block, hooks, "enable_hot_templates");
        block.push(paren(TokenStream::new()));
        block.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));
    }
    if used.element {
        push_path(&mut block, hooks, "enable_element");
        block.push(paren(TokenStream::new()));
        block.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));
    }
    if used.tpl_class {
        push_path(&mut block, hooks, "enable_tpl_class");
        block.push(paren(TokenStream::new()));
        block.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));
    }
    if used.rich_bindings {
        push_path(&mut block, hooks, "enable_rich_bindings");
        block.push(paren(TokenStream::new()));
        block.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));
    }
    if used.direct_events {
        push_path(&mut block, hooks, "enable_direct_events");
        block.push(paren(TokenStream::new()));
        block.push(TokenTree::Punct(Punct::new(';', Spacing::Alone)));
    }
    block.extend(body);
    TokenStream::from(brace(block.into_iter().collect()))
}
