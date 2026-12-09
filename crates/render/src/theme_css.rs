//! The theme's stylesheets as the loader reads them: the font rules (the typography engine's, or
//! the theme's own `faces.css`), `style.css`, and each offered style's sheet.

use crate::options::{FieldType, Schema};
use crate::problem::{Problem, ProblemKind};
use crate::theme::ThemeFiles;
use crate::{css, theme::ThemeError};
use serde::Deserialize;
use std::collections::BTreeMap;

/// What the typography engine made of a theme's `[typography]`, written into `theme.toml.json`
/// at conversion time (`crate::convert`): the Worker reads it, it never runs the engine. Font
/// URLs carry `{{fonts}}`, the theme's `assets/fonts` once loaded.
#[derive(Deserialize)]
pub(crate) struct TypographyOut {
    faces_css: String,
    vars_css: String,
    preload: Vec<String>,
    preload_by_lang: BTreeMap<String, Vec<String>>,
}

impl TypographyOut {
    /// The preload lists with the font URLs filled in.
    pub(crate) fn preload(
        &self,
        asset: &dyn Fn(&str) -> String,
    ) -> (Vec<String>, BTreeMap<String, Vec<String>>) {
        let fill = |u: &String| u.replace("{{fonts}}", &asset("assets/fonts"));
        (
            self.preload.iter().map(fill).collect(),
            self.preload_by_lang
                .iter()
                .map(|(l, v)| (l.clone(), v.iter().map(fill).collect()))
                .collect(),
        )
    }
}

/// What loading the theme's stylesheets yields: the font rules (the engine's, or the theme's
/// own `faces.css`), `style.css` with the engine's variable block in front, and the style
/// choices' sheets.
pub(crate) struct Sheets {
    pub(crate) faces_css: String,
    pub(crate) style_css: String,
    pub(crate) styles: BTreeMap<String, String>,
}

pub(crate) fn load_sheets(
    theme: &dyn ThemeFiles,
    typography: Option<&TypographyOut>,
    own_faces: Option<&str>,
    schema: &Schema,
    asset: &dyn Fn(&str) -> String,
) -> Result<Sheets, ThemeError> {
    let own_faces = own_faces.filter(|_| typography.is_none());
    let (mut faces_css, mut style_css, styles) = load_css(theme, own_faces, schema, asset)?;
    if let Some(t) = typography {
        faces_css = t.faces_css.replace("{{fonts}}", &asset("assets/fonts"));
        // After the core sheets (which hold the defaults) and before the theme's own rules,
        // which read the variables.
        style_css.insert_str(0, &t.vars_css);
    }
    Ok(Sheets {
        faces_css,
        style_css,
        styles,
    })
}

/// What a number option's `css` and `sizes` use for the number.
pub(crate) const VALUE: &str = crate::options::VALUE_PLACEHOLDER;

/// Minified `faces.css` (font URLs filled in), `style.css` and each offered style's sheet.
fn load_css(
    theme: &dyn ThemeFiles,
    faces: Option<&str>,
    schema: &Schema,
    asset: &dyn Fn(&str) -> String,
) -> Result<(String, String, BTreeMap<String, String>), ThemeError> {
    let read = |path: &str| {
        theme.read(path).ok_or_else(|| {
            ThemeError::new(Problem::new(ProblemKind::FileMissing, &[("path", path)]))
        })
    };
    let faces_css = match faces {
        Some(faces) => {
            let dir = faces.rsplit_once('/').map_or("", |(d, _)| d);
            css::minify(&read(faces)?.replace("{{fonts}}", &asset(dir)))
        }
        None => String::new(),
    };
    let style_css = css::minify(read("style.css")?);
    let mut styles = BTreeMap::new();
    for decl in schema.decls.values() {
        // Drafts are never chosen (a stored draft falls back), so their files may not
        // exist yet.
        for path in decl
            .choices
            .iter()
            .filter(|c| !c.draft)
            .filter_map(|c| c.css.as_deref())
        {
            styles.insert(path.to_owned(), css::minify_keeping(VALUE, read(path)?));
        }
        if let Some(path) = &decl.css {
            let sheet = read(path)?;
            if decl.kind == FieldType::Number && !sheet.contains(VALUE) {
                return Err(ThemeError::new(Problem::new(
                    ProblemKind::ValueMarkerMissing,
                    &[("path", path), ("marker", VALUE)],
                )));
            }
            styles.insert(path.clone(), css::minify_keeping(VALUE, sheet));
        }
    }

    Ok((faces_css, style_css, styles))
}
