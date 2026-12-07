//! `theme.text_metric`: a theme that takes the core `text` sheet changes how post text is set
//! through its `--ty-*` values, not by writing the metrics again on the same elements.

use super::finding::{Finding, Kind, Level};
use plumblog_render::ThemeFiles;

/// Properties that decide how text is set. Colour and spacing stay the theme's.
const METRICS: [&str; 10] = [
    "font",
    "font-size",
    "line-height",
    "letter-spacing",
    "hyphens",
    "-webkit-hyphens",
    "text-decoration",
    "text-decoration-line",
    "text-decoration-thickness",
    "text-underline-offset",
];

/// Elements and classes the sheet sets wherever they are.
const ALWAYS: [&str; 10] = [
    "u",
    "del",
    "mark",
    "code",
    "kbd",
    "math",
    "mtext",
    "mn",
    ".fnref",
    ".footnotes",
];

/// Elements the sheet sets inside `.prose`.
const IN_PROSE: [&str; 6] = ["h2", "h3", "h4", "p", "li", "a"];

/// A theme with the sheet gets an error per declaration; any other theme gets one warning, as
/// a pointer to the sheet. Draft styles are never offered or shipped, so they are not read.
pub(super) fn check(files: &dyn ThemeFiles, manifest: &str) -> Vec<Finding> {
    let Ok(manifest) = manifest.parse::<toml::Table>() else {
        return Vec::new(); // the loader reports a manifest that does not parse
    };
    let uses = manifest
        .get("core_css")
        .and_then(toml::Value::as_array)
        .is_some_and(|a| a.iter().any(|v| v.as_str() == Some("text")));
    let level = if uses { Level::Error } else { Level::Warning };
    let mut out = Vec::new();
    for path in shipped_sheets(&manifest) {
        let Some(css) = files.read(&path) else {
            continue;
        };
        for (line, selector, property) in hits(css) {
            out.push(
                Finding::new(level, Kind::ThemeTextMetric, &path, Some(line))
                    .arg("selector", selector)
                    .arg("property", property),
            );
        }
    }
    if !uses {
        out.truncate(1);
    }
    out
}

/// `style.css` and every sheet an offered option can add.
fn shipped_sheets(manifest: &toml::Table) -> Vec<String> {
    let mut out = vec!["style.css".to_owned()];
    let options = manifest.get("options").and_then(toml::Value::as_table);
    for option in options.into_iter().flat_map(toml::Table::values) {
        let choices = option.get("choices").and_then(toml::Value::as_array);
        for entry in std::iter::once(option).chain(choices.into_iter().flatten()) {
            let draft = entry.get("draft").and_then(toml::Value::as_bool);
            let path = entry.get("css").and_then(toml::Value::as_str);
            if let Some(path) = path.filter(|_| draft != Some(true))
                && out.iter().all(|p| p != path)
            {
                out.push(path.to_owned());
            }
        }
    }
    out
}

/// `(line, selector, property)` for each metric written on an element the sheet sets.
fn hits(css: &str) -> Vec<(usize, String, String)> {
    let css = without_comments(css);
    let mut out = Vec::new();
    let mut from = 0;
    let mut selector: Option<(String, usize)> = None;
    for (at, c) in css.char_indices() {
        match c {
            '{' => {
                let head = css[from..at].trim();
                let line = css[..at].matches('\n').count() + 1;
                selector = (!head.starts_with('@')).then(|| (head.to_owned(), line));
                from = at + 1;
            }
            '}' => {
                if let Some((head, line)) = selector.take() {
                    out.extend(rule_hits(&head, &css[from..at], line));
                }
                from = at + 1;
            }
            _ => {}
        }
    }
    out
}

fn rule_hits(head: &str, body: &str, line: usize) -> Vec<(usize, String, String)> {
    // A rule for one language is a correction the sheet cannot know about.
    let Some(selector) = split_list(head)
        .into_iter()
        .find(|s| !s.contains(":lang(") && owned(s))
    else {
        return Vec::new();
    };
    body.split(';')
        .filter_map(|d| d.split_once(':'))
        .map(|(p, _)| p.trim())
        .filter(|p| METRICS.contains(p))
        .map(|p| (line, selector.to_owned(), p.to_owned()))
        .collect()
}

/// A selector list split at its top-level commas.
fn split_list(head: &str) -> Vec<&str> {
    let mut depth = 0_i32;
    let mut from = 0;
    let mut out = Vec::new();
    for (at, c) in head.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                out.push(head[from..at].trim());
                from = at + 1;
            }
            _ => {}
        }
    }
    out.push(head[from..].trim());
    out
}

/// Whether the selector's subject is something the sheet sets. A pseudo-element is not: what a
/// theme generates beside a link or a line is its own.
fn owned(selector: &str) -> bool {
    let subject = selector
        .rsplit([' ', '>', '+', '~'])
        .next()
        .unwrap_or_default();
    if subject.contains("::") {
        return false;
    }
    // The leading tag or class, without attributes and pseudo parts.
    let end = subject
        .char_indices()
        .skip(1)
        .find(|(_, c)| matches!(c, '.' | ':' | '[' | '#'))
        .map_or(subject.len(), |(i, _)| i);
    let name = &subject[..end];
    ALWAYS.contains(&name)
        || selector == ".prose"
        || (selector.starts_with(".prose ") && IN_PROSE.contains(&name))
}

/// Comments blanked, line breaks kept so line numbers still match the file.
fn without_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(open) = rest.find("/*") {
        out.push_str(&rest[..open]);
        let end = rest[open + 2..]
            .find("*/")
            .map_or(rest.len(), |i| open + 2 + i + 2);
        out.extend(rest[open..end].chars().filter(|c| *c == '\n'));
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::{Level, check};

    const STYLE: &str = "/* u { line-height: 1 } */\n.prose p, .x { line-height: 2; color: red }\n@media print {\n  u { text-underline-offset: 1px; }\n}\n.toc h2 { letter-spacing: 0 }\n.prose h2:lang(ja) { letter-spacing: 0 }\n.site a { text-decoration: none }\n.prose a::after { font-size: .8em }\n.prose { --space: 1em }\n";
    const DRAFT: &str = "mark { font-size: 2em }";

    fn found(core_css: &str) -> Vec<(Level, String, usize)> {
        let manifest = format!(
            "{core_css}\n[options.style]\nchoices = [{{ css = \"styles/d.css\", draft = true }}]\n"
        );
        let files = [("style.css", STYLE), ("styles/d.css", DRAFT)];
        check(&&files[..], &manifest)
            .into_iter()
            .map(|f| (f.level, f.file, f.line.unwrap_or_default()))
            .collect()
    }

    #[test]
    fn a_theme_with_the_sheet_may_not_write_its_metrics_again() {
        let style = |line| (Level::Error, "style.css".to_owned(), line);
        // The draft sheet's `mark` is not read.
        assert_eq!(found("core_css = [\"text\"]"), [style(2), style(4)]);
    }

    #[test]
    fn a_theme_without_the_sheet_gets_one_warning() {
        let one = (Level::Warning, "style.css".to_owned(), 2);
        assert_eq!(found(""), [one]);
    }
}
