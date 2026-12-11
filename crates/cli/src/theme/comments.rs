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
        let vars = item_vars(text);
        for (i, line) in text.lines().enumerate() {
            for (root, name) in reads(line) {
                let (known, shown) = if root == "comments" {
                    (&top, "comments")
                } else if vars.contains(&root) {
                    (&item, root.as_str())
                } else {
                    continue;
                };
                if known.contains(&name) {
                    continue;
                }
                let shown = format!("{shown}.{name}");
                let near = nearest(&name, known);
                let what = if near.is_some() {
                    key!("cli.finding.theme_comments_field.what_near")
                } else {
                    key!("cli.finding.theme_comments_field.what")
                };
                out.push(
                    Finding::new(Level::Error, Kind::ThemeCommentsField, path, Some(i + 1))
                        .what(what)
                        .arg("field", shown)
                        .arg("near", near.unwrap_or_default())
                        .arg("known", known.join(", ")),
                );
            }
        }
    }
    out
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Loop variables bound to one comment: `for c in comments.items`, then `for r in c.replies`
/// (repeated until no new name shows up, so nesting of any depth is followed).
fn item_vars(text: &str) -> Vec<String> {
    let loops: Vec<(String, String)> = text
        .split("{%")
        .skip(1)
        .filter_map(|tag| {
            let tag = tag.split("%}").next()?.trim_start_matches('-').trim();
            let rest = tag.strip_prefix("for ")?;
            let (var, over) = rest.split_once(" in ")?;
            let over: String = over
                .trim()
                .chars()
                .take_while(|c| is_word(*c) || *c == '.')
                .collect();
            Some((var.trim().to_owned(), over))
        })
        .collect();
    let mut vars: Vec<String> = Vec::new();
    loop {
        let before = vars.len();
        for (var, over) in &loops {
            let comment = over == "comments.items"
                || over
                    .strip_suffix(".replies")
                    .is_some_and(|v| vars.iter().any(|x| x == v));
            if comment && !vars.contains(var) {
                vars.push(var.clone());
            }
        }
        if vars.len() == before {
            return vars;
        }
    }
}

/// Every `root.name` read in a line, where `root` does not itself continue a longer path.
fn reads(line: &str) -> Vec<(String, String)> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !is_word(chars[i])
            || (i > 0 && (is_word(chars[i - 1]) || matches!(chars[i - 1], '.' | '/')))
        {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && is_word(chars[i]) {
            i += 1;
        }
        if i + 1 < chars.len() && chars[i] == '.' && is_word(chars[i + 1]) {
            let mut j = i + 1;
            while j < chars.len() && is_word(chars[j]) {
                j += 1;
            }
            out.push((
                chars[start..i].iter().collect(),
                chars[i + 1..j].iter().collect(),
            ));
            i = j;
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
}
