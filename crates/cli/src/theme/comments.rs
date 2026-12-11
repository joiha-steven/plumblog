//! Two checks on how templates read the comments view model; both look at the template text.
//! `theme.comments_replies`: a template loops `comments.items` and no template reads `.replies`.
//! Since the threaded view model `items` holds root comments only, so such a theme silently
//! drops every reply. `theme.comments_field`: `comments.<name>`, or `<name>` on a variable of a
//! `for` over `comments.items` or `.replies`, that the view model does not have (a typo prints
//! nothing, without an error). The known names come from what the renderer serializes.

use super::finding::{Finding, Kind, Level};

/// The identifier right after `prefix` at `at` in `line` (`comments.` then `more`), when `prefix`
/// starts a word.
fn after<'l>(line: &'l str, prefix: &str) -> Vec<(usize, &'l str)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = line[from..].find(prefix) {
        let at = from + i;
        from = at + prefix.len();
        let word_start = line[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || matches!(c, '_' | '.' | '/' | '-')));
        if !word_start {
            continue;
        }
        let name: &str = &line[from..];
        let len = name
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(name.len());
        if len > 0 {
            out.push((at, &name[..len]));
        }
    }
    out
}

/// The loop variable of `{% for X in comments.items %}` or `{% for X in V.replies %}` when `V`
/// is already a comment variable.
fn loop_var<'l>(line: &'l str, vars: &[&str]) -> Option<&'l str> {
    let rest = line.split_once("for ")?.1;
    let (var, tail) = rest.split_once(" in ")?;
    let src = tail
        .split(|c: char| c == '%' || c == '|' || c.is_whitespace())
        .next()?;
    let ok = src == "comments.items"
        || src
            .strip_suffix(".replies")
            .is_some_and(|v| vars.contains(&v));
    (ok && !var.is_empty() && var.chars().all(|c| c.is_alphanumeric() || c == '_'))
        .then_some(var.trim())
}

/// The unknown names in `text`, as `(path, fields the view model has)`: `comments.<name>`, and
/// `<var>.<name>` for each comment variable in scope.
fn unknown_in(
    text: &str,
    vars: &[(&str, usize)],
    top: &[String],
    item: &[String],
) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = after(text, "comments.")
        .into_iter()
        .filter(|(_, f)| !top.contains(&(*f).to_owned()))
        .map(|(_, f)| (format!("comments.{f}"), top.join(", ")))
        .collect();
    for (v, _) in vars {
        found.extend(
            after(text, &format!("{v}."))
                .into_iter()
                .filter(|(_, f)| !item.contains(&(*f).to_owned()))
                .map(|(_, f)| (format!("{v}.{f}"), item.join(", "))),
        );
    }
    found
}

/// One error per unknown name and file: `comments.<name>`, and `<var>.<name>` inside a loop over
/// comments. `top` and `item` are the names the view model has. Tags are read in order, so
/// two loops on one line scope their variables right.
fn unknown_fields(files: &[(&str, &str)], top: &[String], item: &[String]) -> Vec<Finding> {
    let mut out = Vec::new();
    for (path, text) in files {
        let mut seen: Vec<String> = Vec::new();
        // (variable, nesting depth of its `for`).
        let mut vars: Vec<(&str, usize)> = Vec::new();
        let mut depth = 0usize;
        for (n, line) in text.lines().enumerate() {
            let mut found = Vec::new();
            for (i, seg) in line.split("{%").enumerate() {
                let (tag, rest) = if i == 0 {
                    ("", seg)
                } else {
                    seg.split_once("%}").unwrap_or((seg, ""))
                };
                found.extend(unknown_in(tag, &vars, top, item));
                if tag
                    .trim_start_matches('-')
                    .trim_start()
                    .starts_with("endfor")
                {
                    depth = depth.saturating_sub(1);
                    vars.retain(|(_, d)| *d <= depth);
                } else if tag.trim_start_matches('-').trim_start().starts_with("for ") {
                    let names: Vec<&str> = vars.iter().map(|(v, _)| *v).collect();
                    depth += 1;
                    if let Some(v) = loop_var(tag, &names) {
                        vars.push((v, depth));
                    }
                }
                found.extend(unknown_in(rest, &vars, top, item));
            }
            for (name, list) in found {
                if !seen.contains(&name) {
                    seen.push(name.clone());
                    out.push(
                        Finding::new(Level::Error, Kind::ThemeCommentsField, path, Some(n + 1))
                            .arg("path", name)
                            .arg("fields", list),
                    );
                }
            }
        }
    }
    out
}

/// One warning at the first `comments.items` line when no `templates/` file mentions `replies`;
/// `files` is `(path, text)` pairs.
pub(super) fn check<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<Finding> {
    let templates: Vec<(&str, &str)> = files
        .into_iter()
        .filter(|(p, _)| p.starts_with("templates/") && p.contains(".html"))
        .collect();
    let (top, item) = plumblog_render::comments_fields();
    let mut found = unknown_fields(&templates, &top, &item);
    found.extend(replies(&templates));
    found
}

fn replies(templates: &[(&str, &str)]) -> Vec<Finding> {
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

#[cfg(test)]
mod field_tests {
    use super::*;

    fn run(text: &str) -> Vec<String> {
        let files = [("templates/post.html", text)];
        check(files)
            .into_iter()
            .filter(|f| f.kind == Kind::ThemeCommentsField)
            .map(|f| f.args[0].1.clone())
            .collect()
    }

    #[test]
    fn the_real_fields_pass_and_a_typo_is_named_once() {
        let ok = "{% if comments.open %}{{ comments.count }}{% for c in comments.items %}{{ c.author }}{{ c.html }}{% for r in c.replies %}{{ r.date_iso }}{{ r.reply_to }}{% endfor %}{% endfor %}{% endif %}";
        assert!(run(ok).is_empty(), "{:?}", run(ok));
        let typo = "{{ comments.moar }}\n{{ comments.moar }}{% for c in comments.items %}{{ c.replies }}{{ c.autor }}{% endfor %}{{ c.autor }}";
        assert_eq!(run(typo), ["comments.moar", "c.autor"]);
    }

    #[test]
    fn a_nested_reply_variable_is_checked_and_a_later_loop_is_not() {
        let t = "{% for c in comments.items %}{% for r in c.replies %}{{ r.nope }}{% endfor %}{% endfor %}{% for c in posts %}{{ c.title }}{% endfor %}";
        assert_eq!(run(t), ["r.nope"]);
    }

    #[test]
    fn a_name_that_merely_ends_in_comments_is_not_the_model() {
        assert!(run("{{ post.comments.x }}{{ all_comments.x }}").is_empty());
    }
}
