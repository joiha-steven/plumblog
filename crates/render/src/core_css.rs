//! Reader stylesheets that ship with the core, for the themes that name them in `core_css`
//! (theme.toml). A new sheet is one file in `core-css/` (`text` lives in `typography/sheets/`) and one row in [`SHEETS`].

use crate::css;
use crate::theme::Theme;

const SHEETS: &[(&str, &str)] = &[
    ("motion", include_str!("../core-css/motion.css")),
    ("text", include_str!("../../../typography/sheets/text.css")),
];

/// The named sheets, minified, in the order asked; a name listed twice is inlined once. A
/// name this core does not ship is skipped: a theme written for a later core must still
/// load. [`Theme::unknown_core_css`] is how the caller reports it.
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

impl Theme {
    /// The theme declares `[typography] engine` but was converted by a `blog` that did not run
    /// it (an older one), so its fonts are missing: re-push with a current `blog`.
    #[must_use]
    pub fn engine_output_missing(&self) -> bool {
        self.shared.engine_output_missing
    }

    /// What the theme's `core_css` asks for that this core does not ship, each name once.
    #[must_use]
    pub fn unknown_core_css(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for name in self.shared.core_css.iter().map(String::as_str) {
            if SHEETS.iter().all(|(n, _)| *n != name) && !out.contains(&name) {
                out.push(name);
            }
        }
        out
    }
}
