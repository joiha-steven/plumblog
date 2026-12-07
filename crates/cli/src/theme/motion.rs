//! `blog theme check`: motion written as a literal in a theme's CSS. Durations and easings
//! belong in `--dur*` / `--ease*` / `--state` tokens (the core `motion` sheet has them), so one change
//! retimes the whole site. A theme that asked for that sheet must use it; others are warned.
//! `tools/motion-cases.txt` fixes what counts, for this scanner and any other.

use super::finding::{Finding, Kind, Level};

const EASINGS: &[&str] = &[
    "ease",
    "ease-in",
    "ease-out",
    "ease-in-out",
    "linear",
    "step-start",
    "step-end",
];
const EASING_FUNCTIONS: &[&str] = &["cubic-bezier", "steps", "linear"];

/// The 1-based line of byte `at`.
pub(super) fn line_at(src: &str, at: usize) -> usize {
    src[..at].matches('\n').count() + 1
}

/// One finding per declaration of the stylesheet `path` that holds a literal.
pub(super) fn findings(path: &str, css: &str, manifest: Option<&toml::Table>) -> Vec<Finding> {
    let opted_in = manifest
        .and_then(|m| m.get("core_css")?.as_array())
        .is_some_and(|a| a.iter().any(|v| v.as_str() == Some("motion")));
    let level = if opted_in {
        Level::Error
    } else {
        Level::Warning
    };
    literals(css)
        .into_iter()
        .map(|(line, text)| {
            Finding::new(level, Kind::ThemeMotion, path, Some(line)).arg("text", text)
        })
        .collect()
}

/// `css` with comments and strings turned into spaces, byte for byte, so offsets and line
/// numbers stay and nothing written inside them is read as CSS.
fn blank(css: &str) -> String {
    let mut out = css.as_bytes().to_vec();
    let mut i = 0;
    while i < out.len() {
        let end = match out[i] {
            b'/' if out.get(i + 1) == Some(&b'*') => {
                css[i + 2..].find("*/").map_or(out.len(), |n| i + n + 4)
            }
            quote @ (b'"' | b'\'') => {
                let mut j = i + 1;
                // An unclosed string ends with its line, as in a browser.
                while j < out.len() && out[j] != quote && out[j] != b'\n' {
                    j += if out[j] == b'\\' { 2 } else { 1 };
                }
                (j + 1).min(out.len())
            }
            _ => {
                i += 1;
                continue;
            }
        };
        for b in &mut out[i..end] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
        i = end;
    }
    // Whole comments and strings were replaced, so no character was cut in half.
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether a declaration of `name` may not hold a literal time or easing.
fn watched(name: &str) -> bool {
    if name.starts_with("--") {
        // The tokens themselves are where the literals belong.
        return !(name.starts_with("--dur") || name.starts_with("--ease") || name == "--state");
    }
    let name = name.to_ascii_lowercase();
    let name = ["-webkit-", "-moz-", "-ms-", "-o-"]
        .iter()
        .find_map(|p| name.strip_prefix(p))
        .unwrap_or(&name);
    name.starts_with("transition") || name.starts_with("animation")
}

/// A time above 1ms (`200ms`, `.2s`, `-1s`). Up to that nothing is seen to move: zero, and
/// the `.01ms` of a common reduced-motion reset.
fn is_time(word: &str) -> bool {
    let w = word.to_ascii_lowercase();
    let in_ms = w.strip_suffix("ms").map(|n| (n, 1.0));
    let Some((n, ms)) = in_ms.or_else(|| w.strip_suffix('s').map(|n| (n, 1000.0))) else {
        return false;
    };
    // `parse` alone would take `inf` and `nan`.
    n.ends_with(|c: char| c.is_ascii_digit()) && n.parse::<f64>().is_ok_and(|v| v.abs() * ms > 1.0)
}

/// The first literal time or easing in a value. Words are whole identifiers, so
/// `var(--ease-linear)`, `linear-gradient(` and `ease-in-panel` are not easings, while a
/// `var()` fallback is read like any other value.
fn literal(value: &str) -> Option<&str> {
    let is_word = |c: char| c.is_alphanumeric() || "-_.+\\".contains(c);
    let mut rest = value;
    while let Some(start) = rest.find(is_word) {
        let tail = &rest[start..];
        let len = tail.find(|c| !is_word(c)).unwrap_or(tail.len());
        let (word, mut after) = tail.split_at(len);
        // A file name is not a value: `url(img/ease.svg)`.
        if word.eq_ignore_ascii_case("url") && after.starts_with('(') {
            after = after.find(')').map_or("", |n| &after[n..]);
        }
        let list = if after.starts_with('(') {
            EASING_FUNCTIONS
        } else {
            EASINGS
        };
        if list.iter().any(|e| word.eq_ignore_ascii_case(e)) || is_time(word) {
            return Some(word);
        }
        rest = after;
    }
    None
}

/// `(line, literal)` of each declaration that holds one.
fn literals(css: &str) -> Vec<(usize, String)> {
    let css = blank(css);
    let mut out = Vec::new();
    let mut start = 0;
    let ends = css
        .match_indices(['{', '}', ';'])
        .chain(std::iter::once((css.len(), "")));
    for (end, mark) in ends {
        let part = &css[start..end];
        // What a `{` follows is a selector or an at-rule (`a:hover`), not a declaration.
        if mark != "{"
            && let Some((name, value)) = part.split_once(':')
            && watched(name.trim())
            && let Some(word) = literal(value)
        {
            let at = start + (part.len() - part.trim_start().len());
            out.push((line_at(&css, at), word.to_owned()));
        }
        start = end + mark.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::literals;

    #[test]
    fn shared_cases() {
        let cases = include_str!("../../../../tools/motion-cases.txt");
        let mut seen = [0, 0];
        for line in cases.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (verdict, declaration) = line.split_once('\t').expect(line);
            assert!(["ok", "bad"].contains(&verdict), "{line}");
            let bad = verdict == "bad";
            let found = literals(&format!("a:hover {{ {declaration} }}"));
            assert_eq!(!found.is_empty(), bad, "{line}: {found:?}");
            seen[usize::from(bad)] += 1;
        }
        assert!(seen[0] > 10 && seen[1] > 10, "{seen:?}");
    }

    #[test]
    fn lines_comments_strings_and_custom_properties() {
        let css = "/* transition: 1s */\na::after { content: \"; transition: 1s\"; }\n.\u{e9} {\n  color: red;\n  transition:\n    color 200ms }\n:root { --dur-x: 1s; --ease-x: linear; --state: var(--dur-x) ease-out; }\n@media (min-width: 1px) { b:hover { --t: .3s; --bg: linear-gradient(red, blue) } }\n";
        let found = literals(css);
        let found: Vec<(usize, &str)> = found.iter().map(|(n, w)| (*n, w.as_str())).collect();
        assert_eq!(found, [(5, "200ms"), (8, ".3s")]);
    }
}
