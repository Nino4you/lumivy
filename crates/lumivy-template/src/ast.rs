use crate::tok::{Ident, Literal, Span, TokenStream};

#[derive(Clone)]
pub(crate) struct AttrItem {
    pub(crate) name: String,
    pub(crate) value: AttrKind,
}

#[derive(Clone)]
pub(crate) enum AttrKind {
    StaticLit(Literal),
    StaticEmpty,
    Expr(TokenStream),
    ClassExpr(TokenStream),
    BindValue,
    BindChecked,
}

#[derive(Clone)]
pub(crate) struct ElementNode {
    pub(crate) tag: String,
    /// Span of the opening tag name. The element constructor call carries
    /// it, so `#[track_caller]` (feature `lens`) reports the tag's line.
    pub(crate) tag_span: Span,
    pub(crate) attrs: Vec<AttrItem>,
    pub(crate) dyn_classes: Vec<(String, TokenStream)>,
    pub(crate) dyn_styles: Vec<(String, TokenStream)>,
    pub(crate) class_lits: Vec<Literal>,
    pub(crate) node_ref: Option<TokenStream>,
    pub(crate) on_mount: Option<TokenStream>,
    pub(crate) on_click: Option<TokenStream>,
    pub(crate) on_input: Option<TokenStream>,
    pub(crate) on_submit: Option<TokenStream>,
    pub(crate) on_change: Option<TokenStream>,
    pub(crate) on_keydown: Option<TokenStream>,
    pub(crate) on_blur: Option<TokenStream>,
    pub(crate) on_focus: Option<TokenStream>,
    pub(crate) events: Vec<(String, TokenStream)>,
    pub(crate) bind_value: Option<TokenStream>,
    pub(crate) bind_checked: Option<TokenStream>,
    pub(crate) children: Vec<Node>,
}

#[derive(Clone)]
pub(crate) struct Prop {
    /// Name with `-` replaced by `_`.
    pub(crate) name: Ident,
    pub(crate) value: TokenStream,
}

#[derive(Clone)]
pub(crate) enum Node {
    Element(ElementNode),
    Component {
        path: Vec<Ident>,
        props: Vec<Prop>,
        children: Option<Vec<Node>>,
    },
    Fragment(Vec<Node>),
    TextLit(Literal),
    Expr(TokenStream),
}
