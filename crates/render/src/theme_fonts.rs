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
    pub(crate) editor_css: Option<String>,
    /// Font rules shared by two styles but not in `faces_css`, which a style's `faces_css` names
    /// by marker (`crate::face_pool`); absent when the document uses no markers.
    #[serde(default)]
    faces_pool: Option<Vec<String>>,
    /// The admin ships this set's font files already: the editor CSS leaves the rules out.
    #[serde(default)]
    editor_baked: bool,
    #[serde(default)]
    pub(crate) preload: Vec<String>,
    #[serde(default)]
    pub(crate) preload_by_lang: BTreeMap<String, Vec<String>>,
    /// A style choice's own type, by `option:value` (`[typography.styles.<option>.<value>]`).
    /// Each entry is a whole `Fonts` of its own (faces, a whole variable block, preloads), so
    /// the Worker has one set of readers for the theme's type and a style's.
    #[serde(default)]
    by_style: BTreeMap<String, Fonts>,
}

impl Fonts {
    /// The type the admin editor takes from this theme (`Theme::editor_css`): the theme's own
    /// set, whatever style a site picks.
    pub(crate) fn editor_sheet(&self, fonts_url: &str) -> String {
        let (vars, faces) = (self.editor_css.as_deref(), self.faces_css.as_deref());
        crate::editor_css::for_theme(vars, faces, self.editor_baked, fonts_url)
    }

    /// Each style choice's type, `{{fonts}}` and asset paths turned into URLs by `asset`.
    ///
    /// # Errors
    /// A style's font rules name a shared rule the document does not hold.
    pub(crate) fn for_styles(
        &self,
        asset: &dyn Fn(&str) -> String,
    ) -> Result<BTreeMap<String, Fonts>, crate::theme::ThemeError> {
        let urls = |v: &[String]| v.iter().map(|p| asset(p)).collect::<Vec<_>>();
        let fonts_url = asset("assets/fonts");
        // Expanded first, in a plain loop, so the map below stays an infallible collect (a
        // `Result` collect here is a second copy of this whole body in the wasm).
        let mut expanded = Vec::with_capacity(self.by_style.len());
        for (key, f) in &self.by_style {
            expanded.push(self.own_faces(key, f)?);
        }
        let mut map: BTreeMap<String, Fonts> = self
            .by_style
            .iter()
            .zip(expanded)
            .map(|((key, f), own_faces)| {
                let fonts = Fonts {
                    faces_css: own_faces
                        .as_ref()
                        .map(|c| c.replace("{{fonts}}", &fonts_url)),
                    vars_css: f.vars_css.clone(),
                    // A style's variable block is whole (every token the editor reads), so
                    // the editor's sheet for the style is built from it, as for the theme.
                    editor_css: Some(crate::editor_css::for_theme(
                        f.vars_css.as_deref(),
                        own_faces.as_deref(),
                        f.editor_baked,
                        &fonts_url,
                    )),
                    preload: urls(&f.preload),
                    preload_by_lang: f
                        .preload_by_lang
                        .iter()
                        .map(|(l, v)| (l.clone(), urls(v)))
                        .collect(),
                    ..Fonts::default()
                };
                (key.clone(), fonts)
            })
            .collect();
        self.add_toggled_editor_sheets(&mut map, &fonts_url);
        Ok(map)
    }

    /// A style's font rules with the markers of `faces_pool` put back.
    fn own_faces(&self, key: &str, f: &Fonts) -> Result<Option<String>, crate::theme::ThemeError> {
        let (Some(c), Some(pool)) = (&f.faces_css, &self.faces_pool) else {
            return Ok(f.faces_css.clone());
        };
        let theme = self.faces_css.as_deref().unwrap_or_default();
        crate::face_pool::expand(c, theme, pool)
            .map(Some)
            .map_err(|e| {
                // `concat`, not `format!` with `{key:?}`: the Worker keeps its formatting small.
                crate::theme::ThemeError::parsed(
                    ["theme.toml: fonts.by_style \"", key, "\": ", &e].concat(),
                )
            })
    }

    /// The editor's sheet for a style with a font-set toggle on: the style's own variables (the
    /// theme's when none) and the toggle's font tokens after them, no font rules (the admin has
    /// the system set's files: none). Stored under the look's key (`style+toggle:true`), read
    /// only by `Theme::editor_css`.
    fn add_toggled_editor_sheets(&self, map: &mut BTreeMap<String, Fonts>, fonts_url: &str) {
        let overlays: Vec<(String, String)> = map
            .iter()
            .filter(|(k, _)| k.starts_with('+'))
            .filter_map(|(k, f)| Some((k.clone(), f.vars_css.clone()?)))
            .collect();
        let bases: Vec<(String, Option<String>)> =
            std::iter::once((String::new(), self.editor_css.clone()))
                .chain(
                    map.iter()
                        .filter(|(k, _)| !k.starts_with('+'))
                        .map(|(k, f)| (k.clone(), f.vars_css.clone())),
                )
                .collect();
        for (over, tokens) in &overlays {
            for (style, vars) in &bases {
                let both = format!("{}{tokens}", vars.as_deref().unwrap_or_default());
                let sheet = crate::editor_css::for_theme(Some(&both), None, true, fonts_url);
                map.entry(format!("{style}{over}")).or_default().editor_css = Some(sheet);
            }
        }
    }
}

/// The font rules to inline: the picked style's own, else the theme's.
pub(crate) fn faces_of<'a>(own: Option<&'a Fonts>, theme: &'a str) -> &'a str {
    own.and_then(|f| f.faces_css.as_deref()).unwrap_or(theme)
}

/// The picked style's whole variable block (after the theme's), or nothing.
pub(crate) fn vars_of(own: Option<&Fonts>) -> &str {
    own.and_then(|f| f.vars_css.as_deref()).unwrap_or_default()
}

/// A look's font key split in the picked style's (`option:value`) and a toggle's (`+toggle:true`,
/// laid over the style: its set replaces the style's fonts, the style's numbers stay).
pub(crate) fn split_key(key: Option<&str>) -> (Option<&str>, Option<&str>) {
    let Some(key) = key else { return (None, None) };
    match key.find('+') {
        Some(0) => (None, Some(key)),
        Some(i) => (Some(&key[..i]), Some(&key[i..])),
        None => (Some(key), None),
    }
}
