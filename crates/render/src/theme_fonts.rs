//! The typography engine's output as a theme manifest carries it (`fonts` in `theme.toml.json`,
//! written by `crate::convert`), for the theme and for each style choice that has its own type.

use serde::Deserialize;
use std::collections::BTreeMap;

/// What the manifest's `fonts` table holds: the theme's own `[fonts]`, or the engine's output.
#[derive(Default, Deserialize)]
pub(crate) struct Fonts {
    pub(crate) faces: Option<String>,
    /// The typography engine's output for the theme's `[typography]`, written into the JSON
    /// when `theme.toml` was converted (`crate::convert`): the Worker never runs the engine.
    /// The font rules (`{{fonts}}` for the URLs) and the variable block; the engine also fills
    /// `preload` and `preload_by_lang` here.
    #[serde(default)]
    pub(crate) faces_css: Option<String>,
    #[serde(default)]
    pub(crate) vars_css: Option<String>,
    /// Every variable the admin's editor reads, at any level; the reader's CSS is unchanged.
    #[serde(default)]
    editor_css: Option<String>,
    /// The admin ships this set's font files already: the editor CSS leaves the rules out.
    #[serde(default)]
    editor_baked: bool,
    #[serde(default)]
    pub(crate) preload: Vec<String>,
    #[serde(default)]
    pub(crate) preload_by_lang: BTreeMap<String, Vec<String>>,
    /// A style choice's own type, by `option:value` (`[typography.styles.<option>.<value>]`).
    #[serde(default)]
    by_style: BTreeMap<String, ForStyle>,
}

/// One style choice's engine output, as written: a whole variable block, so it overrides the
/// theme's whatever the theme set.
#[derive(Deserialize)]
struct ForStyle {
    faces_css: String,
    vars_css: String,
    #[serde(default)]
    preload: Vec<String>,
    #[serde(default)]
    preload_by_lang: BTreeMap<String, Vec<String>>,
}

/// A style choice's type as the renderer uses it, font URLs filled in.
pub(crate) struct StyleFonts {
    pub(crate) faces_css: String,
    pub(crate) vars_css: String,
    pub(crate) preload: Vec<String>,
    pub(crate) preload_by_lang: BTreeMap<String, Vec<String>>,
}

impl Fonts {
    /// The type the admin editor takes from this theme (`Theme::editor_css`): the theme's own
    /// set, whatever style a site picks.
    pub(crate) fn editor_sheet(&self, fonts_url: &str) -> String {
        let (vars, faces) = (self.editor_css.as_deref(), self.faces_css.as_deref());
        crate::editor_css::for_theme(vars, faces, self.editor_baked, fonts_url)
    }

    /// Each style choice's type, `{{fonts}}` and asset paths turned into URLs by `asset`.
    pub(crate) fn for_styles(
        &self,
        asset: &dyn Fn(&str) -> String,
    ) -> BTreeMap<String, StyleFonts> {
        let urls = |v: &[String]| v.iter().map(|p| asset(p)).collect::<Vec<_>>();
        self.by_style
            .iter()
            .map(|(key, f)| {
                let fonts = StyleFonts {
                    faces_css: f.faces_css.replace("{{fonts}}", &asset("assets/fonts")),
                    vars_css: f.vars_css.clone(),
                    preload: urls(&f.preload),
                    preload_by_lang: f
                        .preload_by_lang
                        .iter()
                        .map(|(l, v)| (l.clone(), urls(v)))
                        .collect(),
                };
                (key.clone(), fonts)
            })
            .collect()
    }
}
