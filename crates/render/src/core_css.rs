//! Reader stylesheets that ship with the core, for the themes that name them in `core_css`
//! (theme.toml). A new sheet is one file in `core-css/` and one row in [`SHEETS`].

use crate::{ThemeError, css};

const SHEETS: &[(&str, &str)] = &[("motion", include_str!("../core-css/motion.css"))];

/// The named sheets, minified, in the order asked; a name listed twice is inlined once.
pub(crate) fn load(names: &[String]) -> Result<String, ThemeError> {
    let mut out = String::new();
    for (i, name) in names.iter().enumerate() {
        let Some((_, sheet)) = SHEETS.iter().find(|(n, _)| n == name) else {
            let known: Vec<&str> = SHEETS.iter().map(|(n, _)| *n).collect();
            return Err(ThemeError::new(format!(
                "theme.toml: unknown core_css {name:?}; known: {}",
                known.join(", ")
            )));
        };
        if !names[..i].contains(name) {
            out.push_str(&css::minify(sheet));
        }
    }
    Ok(out)
}
