//! Contrast of a theme's text colors (WCAG AA, 4.5:1), light and dark: `[colors]` in theme.toml
//! with each `color` option's default, then each style sheet's own `--c-*` palette laid over it,
//! as the page ships it (the style sheet comes after the token block, so its tokens win).

use super::check::{has_ext, line_of, tokens};
use super::contrast;
use super::files::DirFiles;
use super::finding::{Finding, Kind, Level};
use std::collections::{BTreeMap, BTreeSet};

const NEED: f64 = 4.5;
const MODES: [&str; 2] = ["light", "dark"];

type Palette = BTreeMap<String, String>;

/// Text pairs a palette must keep readable: `(text, background)`.
fn pairs(palette: &Palette) -> Vec<(String, String)> {
    let pair = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    let mut v = Vec::new();
    // Body text, secondary text and links sit on the page and on surface (cards, code, notes).
    for bg in ["bg", "surface"] {
        for fg in ["text", "text-2", "accent"] {
            v.push(pair(fg, bg));
        }
    }
    v.push(pair("on-accent", "accent"));
    v.push(pair("code", "surface"));
    v.extend(
        palette
            .keys()
            .filter(|k| k.starts_with("syn-") || k.starts_with("callout-"))
            .map(|k| pair(k, "surface")),
    );
    // Highlighter colors are optional (browsers draw `mark` themselves); text sits on them,
    // and so can the accent (a link or note number inside a highlight).
    for k in palette.keys().filter(|k| k.starts_with("mark-")) {
        v.push(pair("text", k));
        v.push(pair("accent", k));
    }
    v
}

/// The palette with no style: `[colors.<mode>]` plus each `color` option's default (what ships
/// until the owner picks), and which option set which token.
fn base(manifest: &toml::Table, mode: &str) -> (Palette, BTreeMap<String, String>) {
    let mut palette = tokens(manifest, mode);
    let mut origin = BTreeMap::new();
    if let Some(opts) = manifest.get("options").and_then(toml::Value::as_table) {
        for (name, o) in opts {
            let (Some(token), Some(v)) = (
                o.get("token").and_then(toml::Value::as_str),
                o.get("default")
                    .and_then(|d| d.get(mode))
                    .and_then(toml::Value::as_str),
            ) else {
                continue;
            };
            palette.insert(token.to_owned(), v.to_owned());
            origin.insert(token.to_owned(), name.clone());
        }
    }
    (palette, origin)
}

/// One pair's ratio, when both colors are opaque hex.
fn ratio(palette: &Palette, fg: &str, bg: &str) -> Option<f64> {
    let hex = |k: &str| palette.get(k).and_then(|s| contrast::parse_hex(s));
    Some(contrast::ratio(hex(fg)?, hex(bg)?))
}

fn low(
    mode: &str,
    fg: String,
    bg: String,
    r: f64,
    kind: Kind,
    file: &str,
    line: Option<usize>,
) -> Finding {
    Finding::new(Level::Error, kind, file, line)
        .arg("mode", mode)
        .arg("fg", fg)
        .arg("bg", bg)
        .arg("ratio", format!("{r:.2}"))
        .arg("need", "4.5")
}

/// Every finding: the theme's own palette, then each style sheet's.
pub(super) fn findings(src: &str, manifest: &toml::Table, files: &DirFiles) -> Vec<Finding> {
    let mut out = theme_findings(src, manifest);
    for (path, css) in files.iter() {
        if path.starts_with("styles/") && has_ext(path, "css") {
            out.extend(style_findings(path, css, manifest));
        }
    }
    out
}

fn theme_findings(src: &str, manifest: &toml::Table) -> Vec<Finding> {
    let mut out = Vec::new();
    for mode in MODES {
        let (palette, origin) = base(manifest, mode);
        for (fg, bg) in pairs(&palette) {
            let Some(r) = ratio(&palette, &fg, &bg).filter(|r| *r < NEED) else {
                continue;
            };
            let line = match origin.get(&fg).or_else(|| origin.get(&bg)) {
                Some(opt) => line_of(src, &format!("options.{opt}"), "default")
                    .or_else(|| line_of(src, &format!("options.{opt}"), "token")),
                // A highlighter pair is fixed by changing the highlighter color.
                None if bg.starts_with("mark-") => line_of(src, &format!("colors.{mode}"), &bg),
                None => line_of(src, &format!("colors.{mode}"), &fg),
            };
            out.push(low(
                mode,
                fg,
                bg,
                r,
                Kind::ThemeContrast,
                "theme.toml",
                line,
            ));
        }
    }
    out
}

/// A style's palette over the theme's: only pairs with a color the style sets are reported
/// here (the rest is the theme's finding). A color the check cannot read is a warning, once.
fn style_findings(path: &str, css: &str, manifest: &toml::Table) -> Vec<Finding> {
    let own = root_tokens(css);
    if own.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut unread = BTreeSet::new();
    for mode in MODES {
        let mut palette = base(manifest, mode).0;
        for (k, (v, _)) in &own {
            palette.insert(
                k.clone(),
                mode_value(v, mode).unwrap_or_default().to_owned(),
            );
        }
        for (fg, bg) in pairs(&palette) {
            let Some(at) = own.get(&fg).or_else(|| own.get(&bg)).map(|t| t.1) else {
                continue;
            };
            match ratio(&palette, &fg, &bg) {
                Some(r) if r < NEED => out.push(low(
                    mode,
                    fg,
                    bg,
                    r,
                    Kind::ThemeStyleContrast,
                    path,
                    Some(at),
                )),
                Some(_) => {}
                None => unread.extend([fg, bg].into_iter().filter(|k| {
                    own.contains_key(k)
                        && palette
                            .get(k)
                            .and_then(|s| contrast::parse_hex(s))
                            .is_none()
                })),
            }
        }
    }
    out.extend(unread.into_iter().map(|k| {
        Finding::new(Level::Warning, Kind::ThemeStyleColor, path, Some(own[&k].1)).arg("name", k)
    }));
    out
}

/// `light-dark(a, b)` gives `a` in light mode and `b` in dark; any other value is both.
fn mode_value<'a>(v: &'a str, mode: &str) -> Option<&'a str> {
    let Some(inner) = v
        .strip_prefix("light-dark(")
        .and_then(|r| r.strip_suffix(')'))
    else {
        return Some(v);
    };
    let (light, dark) = inner.split_once(',')?;
    Some(if mode == "light" {
        light.trim()
    } else {
        dark.trim()
    })
}

/// The `--c-*` declarations of a sheet's top-level `:root` rules: token -> (value, line). A
/// token set inside another selector or an at-rule colors only part of the page, so it is
/// not the style's palette.
fn root_tokens(css: &str) -> BTreeMap<String, (String, usize)> {
    let code = without_comments(css);
    let mut out = BTreeMap::new();
    let (mut depth, mut start, mut body) = (0usize, 0usize, None);
    for (i, ch) in code.char_indices() {
        match ch {
            '{' => {
                if depth == 0 && code[start..i].trim() == ":root" {
                    body = Some(i + 1);
                }
                depth += 1;
            }
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if let Some(b) = body.take() {
                        declarations(&code, b, i, &mut out);
                    }
                    start = i + 1;
                }
            }
            ';' if depth == 0 => start = i + 1,
            _ => {}
        }
    }
    out
}

fn declarations(code: &str, from: usize, to: usize, out: &mut BTreeMap<String, (String, usize)>) {
    let mut at = from;
    for decl in code[from..to].split(';') {
        let lead = decl.len() - decl.trim_start().len();
        if let Some((name, value)) = decl.trim().split_once(':')
            && let Some(token) = name.trim().strip_prefix("--c-")
        {
            let line = code[..at + lead].matches('\n').count() + 1;
            out.insert(token.to_owned(), (value.trim().to_owned(), line));
        }
        at += decl.len() + 1;
    }
}

/// The sheet with each comment blanked out, newlines kept, so offsets keep their line.
fn without_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(s) = rest.find("/*") {
        out.push_str(&rest[..s]);
        let end = rest[s..].find("*/").map_or(rest.len(), |e| s + e + 2);
        out.extend(
            rest[s..end]
                .chars()
                .map(|c| if c == '\n' { '\n' } else { ' ' }),
        );
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_top_level_root_tokens() {
        let css = "/* --c-text: #fff; */\n:root {\n  --u: 1; --c-text: light-dark(#111, #eee);\n}\n\
                   .card { --c-bg: #000; }\n@media print { :root { --c-accent: #f00; } }\n";
        let t = root_tokens(css);
        assert_eq!(t.len(), 1, "{t:?}");
        assert_eq!(t["text"], ("light-dark(#111, #eee)".to_owned(), 3));
        assert_eq!(mode_value(&t["text"].0, "light"), Some("#111"));
        assert_eq!(mode_value(&t["text"].0, "dark"), Some("#eee"));
        assert_eq!(mode_value("#abc", "dark"), Some("#abc"));
    }
}
