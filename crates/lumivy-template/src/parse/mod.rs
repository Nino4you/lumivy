mod attrs;

use crate::ast::{Node, Prop};
use crate::cursor::{
    compile_error, is_nondecimal_numeric, is_string_literal, numeric_literal_text, Cursor,
    BAD_NUMERIC_MSG,
};
use crate::tok::{Delimiter, Ident, Span, TokenStream, TokenTree};
use crate::validate::is_void_tag;
use attrs::parse_element_attrs;

pub(crate) fn parse_krate_prefix(c: &mut Cursor) -> Result<Vec<TokenTree>, TokenStream> {
    if !c.peek_punct('@') {
        return Err(compile_error(
            c.cur_span(),
            "internal view! error: expected @crate",
        ));
    }
    c.next();
    match c.next() {
        Some(TokenTree::Ident(id)) if id.to_string() == "crate" => {}
        other => {
            let span = other.map_or_else(Span::call_site, |t| t.span());
            return Err(compile_error(span, "internal view! error: expected crate"));
        }
    }
    match c.next() {
        Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis => {
            Ok(g.stream().into_iter().collect())
        }
        other => {
            let span = other.map_or_else(Span::call_site, |t| t.span());
            Err(compile_error(
                span,
                "internal view! error: expected (@crate path)",
            ))
        }
    }
}

pub(crate) fn parse_optional_hooks_prefix(
    c: &mut Cursor,
) -> Result<Option<Vec<TokenTree>>, TokenStream> {
    if !c.peek_punct('@') {
        return Ok(None);
    }
    c.next();
    match c.next() {
        Some(TokenTree::Ident(id)) if id.to_string() == "hooks" => {}
        other => {
            let span = other.map_or_else(Span::call_site, |t| t.span());
            return Err(compile_error(span, "internal view! error: expected hooks"));
        }
    }
    match c.next() {
        Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis => {
            Ok(Some(g.stream().into_iter().collect()))
        }
        other => {
            let span = other.map_or_else(Span::call_site, |t| t.span());
            Err(compile_error(
                span,
                "internal view! error: expected (@hooks path)",
            ))
        }
    }
}

/// Parse an identifier or hyphenated name like `my-tag`, `aria-label`, `type`, `for`.
pub(super) fn parse_name(c: &mut Cursor) -> Result<(String, Span), TokenStream> {
    let first = match c.next() {
        Some(TokenTree::Ident(id)) => id,
        other => {
            let span = other.map_or_else(|| c.last_span(), |t| t.span());
            return Err(compile_error(span, "expected tag or attribute name"));
        }
    };
    let span = first.span();
    let mut name = first.to_string();
    // Handle `r#type` style raw idents cleanly.
    if let Some(stripped) = name.strip_prefix("r#") {
        name = stripped.to_string();
    }
    while c.peek_punct('-') && matches!(c.peek_at(1), Some(TokenTree::Ident(_))) {
        c.next(); // '-'
        if let Some(TokenTree::Ident(part)) = c.next() {
            name.push('-');
            let s = part.to_string();
            name.push_str(s.strip_prefix("r#").unwrap_or(&s));
        }
    }
    Ok((name, span))
}

pub(crate) fn parse_nodes(c: &mut Cursor, until_close: bool) -> Result<Vec<Node>, TokenStream> {
    let mut nodes = Vec::new();
    while !c.is_eof() {
        if c.peek_punct('<') {
            if c.peek_punct_at(1, '/') {
                if until_close {
                    break;
                }
                return Err(compile_error(c.cur_span(), "unexpected closing tag `</`"));
            }
            nodes.push(parse_element_or_fragment(c)?);
        } else if let Some(TokenTree::Group(g)) = c.peek() {
            if g.delimiter() == Delimiter::Brace {
                let inner = g.stream();
                let span = g.span();
                c.next();
                if inner.is_empty() {
                    return Err(compile_error(span, "empty `{}` expression in view!"));
                }
                nodes.push(Node::Expr(inner));
            } else {
                return Err(compile_error(
                    g.span(),
                    "unexpected group in view!; wrap dynamic expressions in `{ ... }`",
                ));
            }
        } else if let Some(TokenTree::Literal(lit)) = c.peek() {
            let lit = lit.clone();
            c.next();
            if !is_string_literal(&lit) {
                return Err(compile_error(
                    lit.span(),
                    "bare non-string literal in view!; wrap expressions in `{ ... }`",
                ));
            }
            nodes.push(Node::TextLit(lit));
        } else {
            let span = c.cur_span();
            return Err(compile_error(
                span,
                "unexpected token in view!; wrap text in `\"...\"` or expressions in `{ ... }`",
            ));
        }
    }
    Ok(nodes)
}

fn parse_component(
    c: &mut Cursor,
    path_segs: Vec<Ident>,
    tag_span: Span,
) -> Result<Node, TokenStream> {
    let mut props: Vec<Prop> = Vec::new();
    let self_closing = loop {
        if c.is_eof() {
            return Err(compile_error(
                tag_span,
                "unclosed component opening tag `<`",
            ));
        }
        if c.peek_punct('/') && c.peek_punct_at(1, '>') {
            c.next();
            c.next();
            break true;
        }
        if c.peek_punct('>') {
            c.next();
            break false;
        }
        let (prop_name, prop_span) = parse_name(c)?;
        let name = Ident::new(&prop_name.replace('-', "_"), prop_span);
        let mut push = |value| {
            props.push(Prop {
                name: name.clone(),
                value,
            })
        };
        if c.peek_punct('=') {
            c.next();
            // Negative numeric prop: `-1` arrives as punct + literal.
            if c.peek_punct('-')
                && matches!(c.peek_at(1), Some(TokenTree::Literal(l)) if numeric_literal_text(l).is_some() || is_nondecimal_numeric(l))
            {
                let minus = c.next().unwrap();
                let lit = c.next().unwrap();
                if let TokenTree::Literal(l) = &lit {
                    if is_nondecimal_numeric(l) {
                        return Err(compile_error(l.span(), BAD_NUMERIC_MSG));
                    }
                }
                push(TokenStream::from_iter([minus, lit]));
                continue;
            }
            match c.next() {
                Some(TokenTree::Literal(lit))
                    if is_string_literal(&lit) || numeric_literal_text(&lit).is_some() =>
                {
                    push(TokenStream::from(TokenTree::Literal(lit)));
                }
                Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => {
                    if g.stream().is_empty() {
                        return Err(compile_error(g.span(), "empty `{}` prop expression"));
                    }
                    push(g.stream());
                }
                Some(TokenTree::Literal(lit)) if is_nondecimal_numeric(&lit) => {
                    return Err(compile_error(lit.span(), BAD_NUMERIC_MSG));
                }
                other => {
                    let span = other.map_or(prop_span, |t| t.span());
                    return Err(compile_error(
                        span,
                        "expected `\"string\"`, number, or `{expr}` after `=`",
                    ));
                }
            }
        } else {
            push(TokenStream::from(TokenTree::Ident(Ident::new(
                "true", prop_span,
            ))));
        }
    };

    let children = if self_closing {
        None
    } else {
        let children = parse_nodes(c, true)?;
        if !c.peek_punct('<') || !c.peek_punct_at(1, '/') {
            return Err(compile_error(tag_span, "unclosed component tag"));
        }
        c.next();
        c.next();
        let mut close_segs = Vec::new();
        match c.next() {
            Some(TokenTree::Ident(id)) => close_segs.push(id),
            other => {
                let span = other.map_or(tag_span, |t| t.span());
                return Err(compile_error(span, "expected component closing tag name"));
            }
        }
        while c.peek_punct(':')
            && c.peek_punct_at(1, ':')
            && matches!(c.peek_at(2), Some(TokenTree::Ident(_)))
        {
            c.next();
            c.next();
            if let Some(TokenTree::Ident(id)) = c.next() {
                close_segs.push(id);
            }
        }
        let close_matches = close_segs.len() == path_segs.len()
            && close_segs
                .iter()
                .zip(path_segs.iter())
                .all(|(a, b)| a.to_string() == b.to_string());
        if !close_matches {
            let err_span = close_segs.last().map_or(tag_span, |id| id.span());
            return Err(compile_error(err_span, "mismatched component closing tag"));
        }
        if !c.peek_punct('>') {
            return Err(compile_error(
                c.cur_span(),
                "expected `>` after closing tag",
            ));
        }
        c.next();
        Some(children)
    };

    Ok(Node::Component {
        path: path_segs,
        props,
        children,
    })
}

fn parse_element_or_fragment(c: &mut Cursor) -> Result<Node, TokenStream> {
    let open_span = c.cur_span();
    c.next(); // consume '<'

    // Fragment: <> ... </>
    if c.peek_punct('>') {
        c.next(); // '>'
        let children = parse_nodes(c, true)?;
        if !c.peek_punct('<') || !c.peek_punct_at(1, '/') {
            return Err(compile_error(open_span, "unclosed fragment `<>`"));
        }
        c.next(); // '<'
        c.next(); // '/'
        if !c.peek_punct('>') {
            return Err(compile_error(c.cur_span(), "expected `>` to close `</>`"));
        }
        c.next(); // '>'
        return Ok(Node::Fragment(children));
    }

    let first = match c.next() {
        Some(TokenTree::Ident(id)) => id,
        other => {
            let span = other.map_or(open_span, |t| t.span());
            return Err(compile_error(span, "expected tag or component name"));
        }
    };
    let tag_span = first.span();

    // Check for `::`-separated component path vs HTML/custom tag name.
    let mut path_segs: Vec<Ident> = vec![first];
    while c.peek_punct(':')
        && c.peek_punct_at(1, ':')
        && matches!(c.peek_at(2), Some(TokenTree::Ident(_)))
    {
        c.next();
        c.next();
        if let Some(TokenTree::Ident(id)) = c.next() {
            path_segs.push(id);
        }
    }

    let is_component = path_segs.len() > 1
        || path_segs[0]
            .to_string()
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_uppercase());

    if is_component {
        return parse_component(c, path_segs, tag_span);
    }

    let first_ident = path_segs.into_iter().next().unwrap();
    let mut tag = first_ident.to_string();
    if let Some(stripped) = tag.strip_prefix("r#") {
        tag = stripped.to_string();
    }
    while c.peek_punct('-') && matches!(c.peek_at(1), Some(TokenTree::Ident(_))) {
        c.next();
        if let Some(TokenTree::Ident(part)) = c.next() {
            tag.push('-');
            let s = part.to_string();
            tag.push_str(s.strip_prefix("r#").unwrap_or(&s));
        }
    }

    let (parsed_attrs, self_closing) = parse_element_attrs(c, &tag, tag_span)?;
    parsed_attrs.validate_bind_checked(tag_span)?;

    if !self_closing && is_void_tag(&tag) {
        let empty_close = c.peek_punct('<')
            && c.peek_punct_at(1, '/')
            && matches!(c.peek_at(2), Some(TokenTree::Ident(id)) if id.to_string() == tag)
            && c.peek_punct_at(3, '>');
        if !empty_close {
            let has_children = match parse_nodes(c, true) {
                Ok(_) => {
                    c.peek_punct('<')
                        && c.peek_punct_at(1, '/')
                        && matches!(c.peek_at(2), Some(TokenTree::Ident(id)) if id.to_string() == tag)
                }
                Err(_) => false,
            };
            if has_children {
                return Err(compile_error(
                    tag_span,
                    &format!(
                        "void element `<{tag}>` cannot have children: write `<{tag} />` and move the content outside"
                    ),
                ));
            }
            return Err(compile_error(
                tag_span,
                &format!("void element `<{tag}>` must be self-closed: end the tag with `/>`"),
            ));
        }
    }

    let children = if self_closing {
        Vec::new()
    } else {
        let children = parse_nodes(c, true)?;
        if !c.peek_punct('<') || !c.peek_punct_at(1, '/') {
            return Err(compile_error(
                tag_span,
                &format!("unclosed `<{tag}>` element"),
            ));
        }
        c.next(); // '<'
        c.next(); // '/'
        let (close_tag, close_span) = parse_name(c)?;
        if close_tag != tag {
            return Err(compile_error(
                close_span,
                &format!("mismatched closing tag `</{close_tag}>`, expected `</{tag}>`"),
            ));
        }
        if !c.peek_punct('>') {
            return Err(compile_error(
                c.cur_span(),
                &format!("expected `>` after `</{close_tag}`"),
            ));
        }
        c.next(); // '>'
        children
    };

    if tag == "textarea" && parsed_attrs.bind_value.is_some() && !children.is_empty() {
        return Err(compile_error(
            tag_span,
            "`<textarea bind:value>` takes its content from the signal: remove the children",
        ));
    }

    Ok(Node::Element(
        parsed_attrs.into_element(tag, tag_span, children),
    ))
}
