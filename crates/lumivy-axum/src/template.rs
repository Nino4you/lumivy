//! The HTML around the app, split where rendered markup goes in.

use std::ops::Range;

/// `index.html` in three parts.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Template {
    /// Up to and including the start tag of the mount element.
    pub(crate) before: String,
    /// The end tag of the mount element.
    pub(crate) close: String,
    pub(crate) after: String,
    /// Where tags from views go in `before`: the end of `<head>`.
    head: Option<usize>,
    /// The `<title>` in `before`, which a title from a view replaces.
    title: Option<Range<usize>>,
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
        // Lowercase ASCII keeps all byte positions.
        let lower = html[..open].to_ascii_lowercase();
        let head = lower.find("</head").or_else(|| lower.find("<body"));
        let title = head.and_then(|end| {
            let start = lower[..end].find("<title")?;
            let close = "</title>";
            Some(start..start + lower[start..end].find(close)? + close.len())
        });
        Ok(Self {
            head,
            title,
            before: html[..open].into(),
            close: rest[..=end].into(),
            after: rest[end + 1..].into(),
        })
    }

    /// Append the part in front of the app with `tags` from the views in it.
    pub(crate) fn open(&self, tags: &str, out: &mut Vec<u8>) {
        let before = &self.before;
        let Some(head) = self.head.filter(|_| !tags.is_empty()) else {
            return out.extend_from_slice(before.as_bytes());
        };
        // `lumivy::head` writes the title first.
        let own_title = self.title.clone().filter(|_| tags.starts_with("<title"));
        let gap = own_title.unwrap_or(head..head);
        for part in [
            &before[..gap.start],
            &before[gap.end..head],
            tags,
            &before[head..],
        ] {
            out.extend_from_slice(part.as_bytes());
        }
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
    fn puts_tags_into_the_head() {
        let open = |html: &str, tags: &str| {
            let mut out = Vec::new();
            let html = format!("{html}<div id=\"app\"></div>");
            Template::parse(&html, "app").unwrap().open(tags, &mut out);
            let out = String::from_utf8(out).unwrap();
            out.strip_suffix("<div id=\"app\">").unwrap().to_string()
        };
        let html = "<HEAD><Title>Ä</Title><style></style></HEAD><body>";
        assert_eq!(open(html, ""), html);
        assert_eq!(
            open(html, "<title x>B</title><meta>"),
            "<HEAD><style></style><title x>B</title><meta></HEAD><body>"
        );
        assert_eq!(
            open(html, "<meta>"),
            "<HEAD><Title>Ä</Title><style></style><meta></HEAD><body>"
        );
        assert_eq!(open("<p>", "<meta>"), "<p>");
        // A title in the body belongs to a graphic.
        let svg = "<head></head><body><svg><title>S</title></svg>";
        assert_eq!(
            open(svg, "<title>B</title>"),
            "<head><title>B</title></head><body><svg><title>S</title></svg>"
        );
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
