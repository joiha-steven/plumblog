//! Reader stylesheets that ship with the core, for the themes that name them in `core_css`
//! (theme.toml). A new sheet is one file in `core-css/` (`text` and `layout` live in `typography/sheets/`) and one row in [`SHEETS`] and in `build.rs`.

use crate::theme::Theme;

/// Minified by `build.rs`, once, so the wasm holds no comments and runs no minifier for them.
const SHEETS: &[(&str, &str)] = &[
    (
        "motion",
        include_str!(concat!(env!("OUT_DIR"), "/motion.css")),
    ),
    (
        "comments",
        include_str!(concat!(env!("OUT_DIR"), "/comments.css")),
    ),
    (
        "gallery",
        include_str!(concat!(env!("OUT_DIR"), "/gallery.css")),
    ),
    ("text", include_str!(concat!(env!("OUT_DIR"), "/text.css"))),
    (
        "layout",
        include_str!(concat!(env!("OUT_DIR"), "/layout.css")),
    ),
];

/// The named sheets, minified, in the order asked; a name listed twice is inlined once. A
/// name this core does not ship is skipped: a theme written for a later core must still
/// load. [`Theme::unknown_core_css`] is how the caller reports it.
pub(crate) fn load(names: &[String]) -> String {
    let mut out = String::new();
    for (i, name) in names.iter().enumerate() {
        let sheet = SHEETS.iter().find(|(n, _)| n == name);
        if let Some((_, sheet)) = sheet.filter(|_| !names[..i].contains(name)) {
            out.push_str(sheet);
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
    /// The font rules and variables the admin's editor takes its type from: the theme's typography
    /// as the reader sees it. Empty for a theme with no `[typography]`: the editor then keeps
    /// the core defaults.
    #[must_use]
    pub fn editor_css(&self) -> &str {
        // The picked style's own type when it has one (Book's serif), else the theme's.
        self.look
            .fonts
            .as_deref()
            .and_then(|k| self.shared.style_fonts.get(k))
            .and_then(|f| f.editor_css.as_deref())
            // Empty (a style with no variables) is no sheet: the theme's own then.
            .filter(|c| !c.is_empty())
            .unwrap_or(&self.shared.editor_css)
    }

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

#[cfg(test)]
mod tests {
    use super::load;
    use crate::css;

    /// `build.rs` minifies the sheets; what post pages get must be what `css::minify` makes of the
    /// source, so a change to the build step cannot alter the reader's CSS unnoticed.
    #[test]
    fn the_build_time_minify_is_the_theme_loaders() {
        let sources = [
            ("motion", include_str!("../core-css/motion.css")),
            ("comments", include_str!("../core-css/comments.css")),
            ("gallery", include_str!("../core-css/gallery.css")),
            ("text", include_str!("../../../typography/sheets/text.css")),
            (
                "layout",
                include_str!("../../../typography/sheets/layout.css"),
            ),
        ];
        // Every sheet the core ships is checked: a fourth one must be added to `sources` too.
        let names = super::core_css_names();
        assert_eq!(
            names.len(),
            sources.len(),
            "a sheet is missing from this test"
        );
        for name in names {
            let (_, src) = sources.iter().find(|(n, _)| *n == name).expect(name);
            let sheet = load(&[name.to_owned()]);
            assert_eq!(css::with_post_only(&sheet), css::minify(src), "{name}");
            assert!(css::marks_balanced(&sheet), "{name}");
        }
    }
}
