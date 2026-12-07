//! Reader stylesheets that ship with the core, for the themes that name them in `core_css`
//! (theme.toml). A new sheet is one file in `core-css/` and one row in [`SHEETS`].

use crate::css;
use crate::theme::{MANIFEST, ThemeFiles};
use serde_json::Value;

const SHEETS: &[(&str, &str)] = &[
    ("motion", include_str!("../core-css/motion.css")),
    ("text", include_str!("../core-css/text.css")),
];

/// The named sheets, minified, in the order asked; a name listed twice is inlined once. A
/// name this core does not ship is skipped: a theme written for a later core must still
/// load. [`unknown_core_css`] is how the caller reports it.
pub(crate) fn load(names: &[String]) -> String {
    let mut out = String::new();
    for (i, name) in names.iter().enumerate() {
        let sheet = SHEETS.iter().find(|(n, _)| n == name);
        if let Some((_, sheet)) = sheet.filter(|_| !names[..i].contains(name)) {
            out.push_str(&css::minify(sheet));
        }
    }
    out
}

/// The names of the sheets this core ships.
#[must_use]
pub fn core_css_names() -> Vec<&'static str> {
    SHEETS.iter().map(|(n, _)| *n).collect()
}

/// What the theme's `core_css` asks for that this core does not ship, each name once.
#[must_use]
pub fn unknown_core_css(theme: &dyn ThemeFiles) -> Vec<String> {
    let manifest: Value = theme
        .read(MANIFEST)
        .and_then(|src| serde_json::from_str(src).ok())
        .unwrap_or(Value::Null);
    let asked = manifest.get("core_css").and_then(Value::as_array);
    let mut out: Vec<String> = Vec::new();
    for name in asked.into_iter().flatten().filter_map(Value::as_str) {
        if SHEETS.iter().all(|(n, _)| *n != name) && !out.iter().any(|o| o == name) {
            out.push(name.to_owned());
        }
    }
    out
}
