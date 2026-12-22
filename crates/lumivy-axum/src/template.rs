//! The HTML around the app, split where rendered markup goes in.

/// `index.html` in three parts.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Template {
    /// Up to and including the start tag of the mount element.
    pub(crate) before: String,
    /// The end tag of the mount element.
    pub(crate) close: String,
    pub(crate) after: String,
}

impl Template {
    pub(crate) fn parse(html: &str, mount_id: &str) -> Result<Self, String> {
        let start = [format!("id=\"{mount_id}\""), format!("id='{mount_id}'")]
            .iter()
            .filter_map(|attr| {
                html.match_indices(attr.as_str())
                    .find(|(at, _)| html[..*at].ends_with(|c: char| c.is_ascii_whitespace()))
            })
            .map(|(at, attr)| at + attr.len())
            .min()
            .ok_or_else(|| format!("the HTML template has no element with id=\"{mount_id}\""))?;
        let open = html[start..]
            .find('>')
            .map(|i| start + i + 1)
            .ok_or_else(|| format!("the start tag of #{mount_id} is not closed"))?;
        let rest = html[open..].trim_start();
        let end = rest
            .starts_with("</")
            .then(|| rest.find('>'))
            .flatten()
            .ok_or_else(|| {
                format!("#{mount_id} must be empty in the HTML template, the server fills it")
            })?;
        Ok(Self {
            before: html[..open].into(),
            close: rest[..=end].into(),
            after: rest[end + 1..].into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_at_the_mount_element() {
        let t = Template::parse(
            "<body data-id=\"app\"><div class=\"x\" id='app' hidden>\n  </div><script></script>",
            "app",
        )
        .unwrap();
        assert_eq!(
            t.before,
            "<body data-id=\"app\"><div class=\"x\" id='app' hidden>"
        );
        assert_eq!(t.close, "</div>");
        assert_eq!(t.after, "<script></script>");
    }

    #[test]
    fn explains_unusable_templates() {
        let err = |html| Template::parse(html, "app").unwrap_err();
        assert!(err("<body></body>").contains("no element"));
        assert!(err("<div id=\"app\">Loading</div>").contains("must be empty"));
        assert!(err("<div id=\"app\"><p></p></div>").contains("must be empty"));
        assert!(err("<div id=\"app\"").contains("not closed"));
    }
}
