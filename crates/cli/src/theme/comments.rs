//! `theme.comments_replies`: a template loops `comments.items` and no template reads `.replies`.
//! Since the threaded view model `items` holds root comments only, so such a theme silently
//! drops every reply. The check looks at the template text; it does not reject unknown fields.

use super::finding::{Finding, Kind, Level};

/// One warning at the first `comments.items` line when no `templates/` file mentions `replies`;
/// `files` is `(path, text)` pairs.
pub(super) fn check<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<Finding> {
    let templates: Vec<(&str, &str)> = files
        .into_iter()
        .filter(|(p, _)| p.starts_with("templates/") && p.contains(".html"))
        .collect();
    if templates.iter().any(|(_, t)| t.contains(".replies")) {
        return Vec::new();
    }
    templates
        .iter()
        .filter_map(|(path, text)| {
            let line = text.lines().position(|l| l.contains("comments.items"))?;
            Some(Finding::new(
                Level::Warning,
                Kind::ThemeCommentsReplies,
                path,
                Some(line + 1),
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLAT: &str =
        "<ul>\n{% for c in comments.items %}<li>{{ c.html }}</li>{% endfor %}\n</ul>";

    #[test]
    fn a_loop_over_items_that_never_reads_replies_is_named() {
        let out = check([("templates/post.html", FLAT)]);
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0].file, "templates/post.html");
        assert_eq!(out[0].line, Some(2));
        assert_eq!(out[0].level, Level::Warning);
    }

    #[test]
    fn reading_replies_anywhere_in_the_templates_is_fine() {
        let nested = "{% for r in c.replies %}{{ r.html }}{% endfor %}";
        let files = [
            ("templates/post.html", FLAT),
            ("templates/comment.html", nested),
        ];
        assert!(check(files).is_empty());
    }

    #[test]
    fn the_word_replies_in_prose_does_not_hide_the_warning() {
        let post = format!("{FLAT}\n<p>No replies yet.</p>");
        assert_eq!(check([("templates/post.html", post.as_str())]).len(), 1);
    }

    #[test]
    fn a_theme_that_includes_the_core_partial_has_nothing_to_warn_about() {
        let post = "{% include \"core/comments.html\" %}";
        assert!(check([("templates/post.html", post)]).is_empty());
    }
}
