//! `blog theme check`: the readability floor for a theme's type, once for the theme's own
//! `[typography]` and once for each style that brings its own (`[typography.styles.<o>.<v>]`),
//! so a style (Book's airy serif, Magazine's tight grid) cannot slip under the floor the
//! theme meets. The numbers (size, leading, measure) come from the engine; contrast, light and
//! dark, is `palette`. Warnings, never refusals.

use super::check::line_of;
use super::finding::{Finding, Kind, Level};

pub(super) fn findings(src: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    for (style, found) in plumblog_render::convert::typography_floor(src) {
        let table = match &style {
            None => "typography".to_owned(),
            Some(s) => {
                let (option, value) = s.split_once(':').unwrap_or((s, ""));
                format!("typography.styles.{option}.{value}")
            }
        };
        // The table that names the offending key is the style's own when it sets it, else the
        // theme's: point at the first line of the table that exists.
        let line = line_of(src, &table, "size")
            .or_else(|| line_of(src, &table, "leading"))
            .or_else(|| line_of(src, &table, "measure"))
            .or_else(|| line_of(src, "typography", "size"));
        for f in found {
            let mut finding =
                Finding::new(Level::Warning, Kind::ThemeReadability, "theme.toml", line)
                    .what(f.code.keys().0)
                    .arg("table", format!("[{table}]"))
                    .arg("style", style.clone().unwrap_or_default());
            for (k, v) in f.params {
                finding = finding.arg(k, v);
            }
            out.push(finding);
        }
    }
    out
}
