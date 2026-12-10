//! The inline `<script>` elements in a package's templates: `blog theme check` holds a theme or
//! plugin to the number it declares (`[capabilities] inline_scripts`), because the reader page's
//! script policy (`crates/worker/src/pages/script_policy.rs`) allows by hash every inline script
//! the markup prints, so what a package may print should be a decision its author wrote down.

use crate::ThemeFiles;

/// `(path, count)` of the executable inline scripts in each `.html` file under `dirs` (the
/// top-level folders to read, e.g. `templates` for a theme, `partials` for a plugin), in path
/// order. A script with `src`, and JSON-LD, speculation rules and other data blocks, are not
/// counted: the browser runs none of them as code.
#[must_use]
pub fn inline_scripts(files: &dyn ThemeFiles, dirs: &[&str]) -> Vec<(String, usize)> {
    let mut paths = files.paths();
    paths.sort_unstable();
    let mut out = Vec::new();
    for path in paths {
        let top = path.split('/').next().unwrap_or_default();
        if !dirs.contains(&top)
            || !std::path::Path::new(path)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("html"))
        {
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
        // `<scripts-box>` is another element: the name ends at a space, `/` or `>`.
        if !lower[start..].starts_with(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/') {
            continue;
        }
        let Some(end) = lower[start..].find('>') else {
            n += 1;
            break;
        };
        let attrs = &lower[start..start + end];
        if runs_as_code(attrs) && !has_attr(attrs, "src") {
            n += 1;
        }
        from = start + end;
    }
    n
}

/// No `type`, or one the browser runs: empty, `module`, or a JavaScript MIME type.
fn runs_as_code(attrs: &str) -> bool {
    match attr_value(attrs, "type") {
        None => true,
        Some(t) => {
            let t = t.trim();
            t.is_empty() || t == "module" || t.contains("javascript") || t.contains("ecmascript")
        }
    }
}

fn has_attr(attrs: &str, name: &str) -> bool {
    attr_value(attrs, name).is_some()
}

/// The value of attribute `name` in a tag's attribute text (`""` when it has none), `None`
/// when the attribute is absent. Quoted or bare values; a name only counts at a word start.
fn attr_value<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let b = attrs.as_bytes();
    let mut i = 0;
    while let Some(p) = attrs[i..].find(name) {
        let at = i + p;
        i = at + name.len();
        let before_ok =
            at == 0 || b[at - 1].is_ascii_whitespace() || b[at - 1] == b'"' || b[at - 1] == b'\'';
        let after = attrs[i..].trim_start();
        if !before_ok
            || !(after.is_empty()
                || after.starts_with('=')
                || after.starts_with(|c: char| c.is_ascii_whitespace()))
        {
            continue;
        }
        let Some(rest) = after.strip_prefix('=') else {
            return Some("");
        };
        let rest = rest.trim_start();
        return Some(match rest.chars().next() {
            Some(q @ ('"' | '\'')) => rest[1..].split(q).next().unwrap_or_default(),
            _ => rest
                .split(|c: char| c.is_ascii_whitespace())
                .next()
                .unwrap_or_default(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(html: &str) -> usize {
        count(html)
    }

    #[test]
    fn only_executable_scripts_without_src_count() {
        assert_eq!(n("<script>a()</script>"), 1);
        assert_eq!(
            n("<SCRIPT type=module>a()</SCRIPT><script type=\"text/javascript\">b()</script>"),
            2
        );
        assert_eq!(
            n("<script src=\"/a.js\" defer></script><script src={{ x }}></script>"),
            0
        );
        assert_eq!(
            n(
                "<script type=\"application/ld+json\">{}</script><script type=\"speculationrules\">{}</script>"
            ),
            0
        );
        assert_eq!(n("<scripts-box>x</scripts-box><p>no script here</p>"), 0);
        // An attribute that merely contains the name is not the attribute.
        assert_eq!(n("<script data-src=\"x\">a()</script>"), 1);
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
                ("templates/b.html".to_owned(), 2)
            ]
        );
    }
}
