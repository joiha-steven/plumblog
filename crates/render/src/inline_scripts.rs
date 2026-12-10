//! The `<script>` elements a package writes in its templates: `blog theme check` and the
//! install and push paths hold a theme or plugin to the number it declares
//! (`[capabilities] inline_scripts`), because the reader page's script policy
//! (`crates/worker/src/pages/script_policy.rs`) allows by hash every inline script the markup
//! prints, so what a package may print should be a decision its author wrote down. The count is
//! of tags in the files, not of what a page prints: a loop counts once, both branches of an
//! `if` count.

use crate::ThemeFiles;
use crate::problem::{Problem, ProblemKind};

/// `type` values the browser never runs as code: the only scripts that are not counted besides
/// those with a `src`. Anything else, including a type built from a template expression, counts.
fn is_data_type(t: &str) -> bool {
    let t = t.trim().to_ascii_lowercase();
    matches!(
        t.as_str(),
        "speculationrules" | "importmap" | "text/plain" | "text/html" | "text/template"
    ) || t.ends_with("json")
}

/// `(path, count)` of the `<script>` tags that can run code and have no `src` in each file under
/// `dirs` (the top-level folders to read, e.g. `templates` for a theme, `partials` for a
/// plugin), in path order. Every file counts, whatever its extension: the template engine
/// loads each one under `templates/`, so any of them can be pulled in by an include.
#[must_use]
pub fn inline_scripts(files: &dyn ThemeFiles, dirs: &[&str]) -> Vec<(String, usize)> {
    let mut paths = files.paths();
    paths.sort_unstable();
    let mut out = Vec::new();
    for path in paths {
        let top = path.split('/').next().unwrap_or_default();
        if !dirs.contains(&top) {
            continue;
        }
        let n = files.read(path).map_or(0, count);
        if n > 0 {
            out.push((path.to_owned(), n));
        }
    }
    out
}

fn count(text: &str) -> usize {
    let lower = text.to_ascii_lowercase();
    let mut n = 0;
    let mut from = 0;
    while let Some(p) = lower[from..].find("<script") {
        let start = from + p + "<script".len();
        from = start;
        // `<scripts-box>` is another element: the name ends at a space, `/`, `>` or a template
        // expression (`<script{{ attrs }}>`), which can be anything.
        if !lower[start..]
            .starts_with(|c: char| c.is_ascii_whitespace() || matches!(c, '>' | '/' | '{'))
        {
            continue;
        }
        let (attrs, end) = attributes(&text[start..]);
        from = start + end;
        // A `{% %}` block inside the tag may add or drop `src` or `type`, so the tag is counted.
        let conditional = text[start..from].contains("{%");
        // The browser reads the first `type`; a later one changes nothing.
        let src = attrs.iter().any(|(k, _)| k == "src");
        let data = attrs
            .iter()
            .find(|(k, _)| k == "type")
            .is_some_and(|(_, v)| is_data_type(v));
        if conditional || (!src && !data) {
            n += 1;
        }
    }
    n
}

/// The attributes of the tag whose text (after the name) starts `s`, as lowercase name and
/// value, and where the tag ends. Quoted values may hold anything, `>` included.
fn attributes(s: &str) -> (Vec<(String, String)>, usize) {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    loop {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
            i += 1;
        }
        if i >= b.len() || b[i] == b'>' {
            return (out, (i + 1).min(b.len()));
        }
        let ns = i;
        while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'=' | b'>' | b'/') {
            i += 1;
        }
        let name = s[ns..i].to_ascii_lowercase();
        while i < b.len() && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if b.get(i) == Some(&b'=') {
            i += 1;
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            match b.get(i) {
                Some(&q) if q == b'"' || q == b'\'' => {
                    let vs = i + 1;
                    let len = s[vs..].find(q as char).unwrap_or(s.len() - vs);
                    s[vs..vs + len].clone_into(&mut value);
                    i = (vs + len + 1).min(b.len());
                }
                _ => {
                    let vs = i;
                    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                        i += 1;
                    }
                    s[vs..i].clone_into(&mut value);
                }
            }
        }
        if name.is_empty() {
            i += 1;
        } else {
            out.push((name, value));
        }
    }
}

/// The inline scripts a manifest (its JSON form) declares in `[capabilities] inline_scripts`:
/// `Ok(0)` when it says nothing, `Err(())` when it is not a whole number from 0 to `u32::MAX`.
///
/// # Errors
/// When the value is there and is not a whole number in range.
pub fn declared(manifest_json: &str) -> Result<usize, ()> {
    let m: serde_json::Value = serde_json::from_str(manifest_json).map_err(|_| ())?;
    match m.get("capabilities").and_then(|c| c.get("inline_scripts")) {
        None | Some(serde_json::Value::Null) => Ok(0),
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| u32::try_from(n).is_ok())
            .ok_or(()),
    }
}

/// Why a package of `files` may not install or be pushed on account of its inline scripts:
/// the declaration is not a whole number, or the folder `dir` holds more of them than it says.
/// `manifest` is the manifest's path in `files`. Empty when it is fine.
#[must_use]
pub fn problems(files: &dyn ThemeFiles, manifest: &str, dir: &str) -> Vec<Problem> {
    let found = inline_scripts(files, &[dir]);
    let total: usize = found.iter().map(|(_, n)| n).sum();
    let Ok(declared) = files.read(manifest).map_or(Ok(0), declared) else {
        return vec![Problem::new(ProblemKind::InlineScriptsInvalid, &[])];
    };
    if total <= declared {
        return Vec::new();
    }
    let (total, declared) = (total.to_string(), declared.to_string());
    found
        .into_iter()
        .map(|(path, n)| {
            Problem::new(
                ProblemKind::InlineScriptsUndeclared,
                &[
                    ("path", &path),
                    ("count", &n.to_string()),
                    ("total", &total),
                    ("declared", &declared),
                ],
            )
        })
        .collect()
}

/// [`problems`] of a theme: its `templates/` against `theme.toml`.
#[must_use]
pub fn theme_problems(files: &dyn ThemeFiles) -> Vec<Problem> {
    problems(files, crate::theme::MANIFEST, "templates")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(html: &str) -> usize {
        count(html)
    }

    #[test]
    fn scripts_that_can_run_code_without_src_count() {
        assert_eq!(n("<script>a()</script>"), 1);
        assert_eq!(
            n("<SCRIPT type=module>a()</SCRIPT><script type=\"text/javascript\">b()</script>"),
            2
        );
        assert_eq!(
            n("<script src=\"/a.js\" defer></script><script src={{ x }}></script>"),
            0
        );
        assert_eq!(n("<scripts-box>x</scripts-box><p>no script here</p>"), 0);
        // Loops count once and both branches of an if count.
        assert_eq!(n("{% for x in xs %}<script>a()</script>{% endfor %}"), 1);
        assert_eq!(
            n("{% if a %}<script>a()</script>{% else %}<script>b()</script>{% endif %}"),
            2
        );
    }

    #[test]
    fn a_tag_that_starts_with_a_template_expression_counts() {
        assert_eq!(n("<script{{ attrs }}>a()</script>"), 1);
        assert_eq!(n("<script{% if x %} defer{% endif %}>a()</script>"), 1);
    }

    #[test]
    fn only_known_data_types_are_skipped_anything_else_counts() {
        for t in [
            "application/ld+json",
            "speculationrules",
            "importmap",
            "text/plain",
            "application/json",
            "text/json",
            "APPLICATION/LD+JSON",
        ] {
            assert_eq!(n(&format!("<script type=\"{t}\">{{}}</script>")), 0, "{t}");
        }
        for t in [
            "text/babel",
            "{{ kind }}",
            "x-unknown",
            "module",
            "text/javascript",
        ] {
            assert_eq!(n(&format!("<script type=\"{t}\">a()</script>")), 1, "{t}");
        }
        assert_eq!(n("<script type={{ kind }}>a()</script>"), 1);
    }

    #[test]
    fn attribute_names_are_read_as_names_not_found_inside_values() {
        // `type=text/plain` and ` src` inside another attribute's value are text.
        assert_eq!(n("<script data-x=\"type=text/plain\">a()</script>"), 1);
        assert_eq!(n("<script data-n=\" src\">a()</script>"), 1);
        assert_eq!(n("<script data-n='src=\"x\"' >a()</script>"), 1);
        assert_eq!(n("<script data-src=\"x\">a()</script>"), 1);
        // A `>` inside a quoted value does not end the tag early.
        assert_eq!(n("<script data-a=\"a>b\" src=\"/x.js\"></script>"), 0);
        assert_eq!(
            n("<script src = \"/x.js\"></script><script type = 'text/plain'></script>"),
            0
        );
    }

    #[test]
    fn counts_are_per_file_in_path_order_and_only_under_the_named_folders() {
        let files: &[(&str, &str)] = &[
            ("templates/b.html", "<script>1</script><script>2</script>"),
            ("templates/a.html", "<script>1</script>"),
            ("templates/c.html", "<p>none</p>"),
            ("assets/x.html", "<script>1</script>"),
            ("templates/d.txt", "<script>1</script>"),
        ];
        let got = inline_scripts(&files, &["templates"]);
        assert_eq!(
            got,
            [
                ("templates/a.html".to_owned(), 1),
                ("templates/b.html".to_owned(), 2),
                // Every file the engine loads as a template, not only `.html`.
                ("templates/d.txt".to_owned(), 1)
            ]
        );
    }

    #[test]
    fn only_the_first_type_counts() {
        assert_eq!(
            n("<script type=\"text/plain\" type=\"module\">a()</script>"),
            0
        );
        assert_eq!(
            n("<script type=\"module\" type=\"text/plain\">a()</script>"),
            1
        );
    }

    #[test]
    fn a_src_or_type_inside_a_template_block_does_not_hide_the_tag() {
        assert_eq!(
            n("<script {% if x %}src=\"/a.js\"{% endif %}>a()</script>"),
            1
        );
        assert_eq!(
            n("<script {% if x %}type=\"text/plain\"{% endif %}>a()</script>"),
            1
        );
        // An expression inside a value is still a value.
        assert_eq!(n("<script src=\"{{ u }}\"></script>"), 0);
    }

    #[test]
    fn the_declaration_is_a_whole_number_or_it_is_invalid() {
        let d = |v: &str| declared(&format!(r#"{{"capabilities":{{"inline_scripts":{v}}}}}"#));
        assert_eq!(d("2"), Ok(2));
        assert_eq!(d("0"), Ok(0));
        for bad in ["\"1\"", "1.0", "1.5", "-1", "4294967296", "true", "[1]"] {
            assert_eq!(d(bad), Err(()), "{bad}");
        }
        assert_eq!(declared("{}"), Ok(0));
        assert_eq!(declared(r#"{"capabilities":{"hosts":[]}}"#), Ok(0));
    }

    #[test]
    fn problems_name_each_file_over_the_declaration_and_a_bad_value() {
        let manifest = r#"{"capabilities":{"inline_scripts":1}}"#;
        let files: &[(&str, &str)] = &[
            ("plugin.toml.json", manifest),
            ("partials/a.html", "<script>1</script>"),
        ];
        assert!(problems(&files, "plugin.toml.json", "partials").is_empty());
        let two: &[(&str, &str)] = &[
            ("plugin.toml.json", manifest),
            ("partials/a.html", "<script>1</script>"),
            ("partials/b.html", "<script>2</script>"),
        ];
        let got = problems(&two, "plugin.toml.json", "partials");
        assert_eq!(got.len(), 2);
        assert!(
            got.iter()
                .all(|p| p.kind == ProblemKind::InlineScriptsUndeclared)
        );
        let bad: &[(&str, &str)] = &[(
            "plugin.toml.json",
            r#"{"capabilities":{"inline_scripts":"1"}}"#,
        )];
        let got = problems(&bad, "plugin.toml.json", "partials");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].kind, ProblemKind::InlineScriptsInvalid);
    }
}
