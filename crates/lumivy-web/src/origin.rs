//! Tell Lens which element is being built. Plain calls without `lens`.

use lumivy_view::{Element, TemplateView};

/// Effects created by `f` report the `view!` tag or `el` call of `e`.
#[inline(always)]
pub(crate) fn with_element_origin<R>(_e: &Element, f: impl FnOnce() -> R) -> R {
    #[cfg(feature = "lens")]
    return lumivy_core::lens::with_binding_origin(_e.origin, f);
    #[cfg(not(feature = "lens"))]
    f()
}

/// Effects created by `f` report the `view!` call of `tpl`.
#[inline(always)]
pub(crate) fn with_template_origin<R>(_tpl: &TemplateView, f: impl FnOnce() -> R) -> R {
    #[cfg(feature = "lens")]
    return lumivy_core::lens::with_binding_origin(_tpl.origin, f);
    #[cfg(not(feature = "lens"))]
    f()
}
