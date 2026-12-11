//! `theme.comments_replies`: a template loops `comments.items` and no template reads `.replies`.
//! Since the threaded view model `items` holds root comments only, so such a theme silently
//! drops every reply.
//!
//! `theme.comments_field`: a template reads `comments.X` or `c.X` (`c` looping `comments.items`,
//! or `c.replies`) where the view model has no `X`. The real names come from the serialized view
//! model (`plumblog_render::comments_fields`), never a list written here. Both checks read the
//! template text only.

use super::finding::{Finding, Kind, Level};
use plumblog_i18n::key;
use plumblog_render::comments_fields;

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

/// One error per unknown field a `templates/` file reads on the comments view model, at its
/// line; `files` is `(path, text)` pairs.
pub(super) fn unknown_fields<'a>(
    files: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Vec<Finding> {
    let (top, item) = comments_fields();
    let mut out = Vec::new();
    for (path, text) in files {
        if !(path.starts_with("templates/") && path.contains(".html")) {
            continue;
        }
        for (line, shown, name, is_top) in reads_in(text) {
            let known = if is_top { &top } else { &item };
            if known.contains(&name) {
                continue;
            }
            let near = nearest(&name, known);
            let what = if near.is_some() {
                key!("cli.finding.theme_comments_field.what_near")
            } else {
                key!("cli.finding.theme_comments_field.what")
            };
            out.push(
                Finding::new(Level::Error, Kind::ThemeCommentsField, path, Some(line))
                    .what(what)
                    .arg("field", format!("{shown}.{name}"))
                    .arg("near", near.unwrap_or_default())
                    .arg("known", known.join(", ")),
            );
        }
    }
    out
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Every `comments.X` and `c.X` read (`c` a loop variable bound to one comment, followed through
/// `for r in c.replies`) inside `{{ }}` and `{% %}`, as `(line, root, name, root is comments)`.
/// Loop scopes are followed, so a `c` of another loop (the table of contents) is not a comment,
/// and text in quotes (`t("comments.title")`) is not a read.
fn reads_in(text: &str) -> Vec<(usize, String, String, bool)> {
    let mut out = Vec::new();
    let mut scope: Vec<(String, bool)> = Vec::new(); // (loop variable, is a comment)
    let mut rest = text;
    let mut line = 1;
    while let Some(at) = rest.find("{{").into_iter().chain(rest.find("{%")).min() {
        line += rest[..at].matches('\n').count();
        let close = if rest[at..].starts_with("{{") {
            "}}"
        } else {
            "%}"
        };
        let end = rest[at..].find(close).map_or(rest.len(), |e| at + e + 2);
        let body = &rest[at + 2..end.saturating_sub(2).max(at + 2)];
        let tag = close == "%}";
        let words = body.trim_matches(|c: char| c == '-' || c.is_whitespace());
        let mut expr = body;
        let mut bind: Option<(String, bool)> = None;
        if tag
            && words.starts_with("for ")
            && let Some((var, over)) = words[4..].split_once(" in ")
        {
            let over_name: String = over
                .trim()
                .chars()
                .take_while(|c| is_word(*c) || *c == '.')
                .collect();
            let comment = over_name == "comments.items"
                || over_name
                    .strip_suffix(".replies")
                    .is_some_and(|v| scope.iter().rev().find(|s| s.0 == v).is_some_and(|s| s.1));
            bind = Some((var.trim().to_owned(), comment));
            expr = over;
        }
        for (off, root, name) in reads(expr) {
            let at_line = line + expr_lines(body, expr, off);
            if root == "comments" {
                out.push((at_line, root, name, true));
            } else if scope
                .iter()
                .rev()
                .find(|s| s.0 == root)
                .is_some_and(|s| s.1)
            {
                out.push((at_line, root, name, false));
            }
        }
        if let Some(b) = bind {
            scope.push(b);
        } else if tag && words == "endfor" {
            scope.pop();
        }
        line += rest[at..end].matches('\n').count();
        rest = &rest[end..];
    }
    out
}

/// Newlines in `body` before the point `off` of `expr` (`expr` is a tail of `body`).
fn expr_lines(body: &str, expr: &str, off: usize) -> usize {
    let start = body.len() - expr.len();
    body[..start + off].matches('\n').count()
}

/// `(byte offset, root, name)` for every `root.name` in an expression, outside quotes, where
/// `root` does not itself continue a longer path.
fn reads(expr: &str) -> Vec<(usize, String, String)> {
    let chars: Vec<(usize, char)> = expr.char_indices().collect();
    let mut out = Vec::new();
    let mut quote: Option<char> = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i].1;
        if let Some(q) = quote {
            quote = (c != q).then_some(q);
            i += 1;
            continue;
        }
        let after_path = i > 0 && (is_word(chars[i - 1].1) || chars[i - 1].1 == '.');
        if c == '"' || c == '\'' {
            quote = Some(c);
            i += 1;
        } else if !is_word(c) || after_path {
            i += 1;
        } else {
            let start = i;
            while i < chars.len() && is_word(chars[i].1) {
                i += 1;
            }
            if i + 1 < chars.len() && chars[i].1 == '.' && is_word(chars[i + 1].1) {
                let mut j = i + 1;
                while j < chars.len() && is_word(chars[j].1) {
                    j += 1;
                }
                let root = chars[start..i].iter().map(|c| c.1).collect();
                let name = chars[i + 1..j].iter().map(|c| c.1).collect();
                out.push((chars[start].0, root, name));
                i = j;
            }
        }
    }
    out
}

/// The real name a typo is plainly meant for: within two edits, or a prefix of it.
fn nearest(name: &str, known: &[String]) -> Option<String> {
    known
        .iter()
        .map(|k| (edits(name, k), k))
        .filter(|(d, k)| {
            *d <= 2 || (name.len() >= 3 && (k.starts_with(name) || name.starts_with(k.as_str())))
        })
        .min_by_key(|(d, _)| *d)
        .map(|(_, k)| k.clone())
}

fn edits(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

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

    #[test]
    fn an_unknown_item_field_is_named_with_the_nearest_real_one() {
        let t = "{% for c in comments.items %}{{ c.autor }}{% endfor %}";
        let out = unknown_fields([("templates/post.html", t)]);
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0].line, Some(1));
        assert_eq!(out[0].level, Level::Error);
        let arg = |k: &str| out[0].args.iter().find(|a| a.0 == k).unwrap().1.clone();
        assert_eq!(arg("field"), "c.autor");
        assert_eq!(arg("near"), "author");
    }

    #[test]
    fn an_unknown_top_field_with_no_close_match_names_no_suggestion() {
        let t = "a\n{{ comments.zzzzzzzz }}";
        let out = unknown_fields([("templates/post.html", t)]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].line, Some(2));
        assert!(out[0].args.iter().any(|a| a.0 == "near" && a.1.is_empty()));
    }

    #[test]
    fn reply_loops_use_the_comment_fields_too() {
        let t = "{% for c in comments.items %}{% for r in c.replies %}{{ r.bogus }}{% endfor %}{% endfor %}";
        assert_eq!(unknown_fields([("templates/post.html", t)]).len(), 1);
    }

    #[test]
    fn every_real_field_passes() {
        let (top, item) = comments_fields();
        let mut t = String::new();
        for f in &top {
            let _ = write!(t, "{{{{ comments.{f} }}}}");
        }
        t.push_str("{% for c in comments.items %}");
        for f in &item {
            let _ = write!(t, "{{{{ c.{f} }}}}");
        }
        t.push_str("{% endfor %}");
        assert!(unknown_fields([("templates/post.html", t.as_str())]).is_empty());
        assert!(top.contains(&"items".to_owned()) && item.contains(&"replies".to_owned()));
    }

    #[test]
    fn other_variables_and_the_core_partial_are_left_alone() {
        let t = "{{ post.title }}{% for p in posts %}{{ p.nope }}{% endfor %}{% include \"core/comments.html\" %}";
        assert!(unknown_fields([("templates/post.html", t)]).is_empty());
    }

    #[test]
    fn quoted_text_and_other_loops_are_not_comment_reads() {
        // What a v0.1.1 theme has: a locale key in a string, and a `c` over the contents list.
        let t = "{% for c in toc %}{{ c.text }}{% endfor %}\n<h2>{{ t(\"comments.title\") }}</h2>\n{% for c in comments.items %}{{ c.author }}{% endfor %}{{ c.text }}";
        assert!(unknown_fields([("templates/post.html", t)]).is_empty());
    }

    #[test]
    fn a_read_after_a_loop_closes_is_not_checked_and_the_line_is_right() {
        let t = "{% for c in comments.items %}\n{{ c.html }}\n{{ c.nope }}\n{% endfor %}";
        let out = unknown_fields([("templates/post.html", t)]);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].line, Some(3));
    }

    #[test]
    fn the_paging_fields_are_real() {
        let t = "{{ comments.page }}{{ comments.older_url }}{{ comments.newer_url }}";
        assert!(unknown_fields([("templates/post.html", t)]).is_empty());
    }
}
