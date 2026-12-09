//! The theme's stylesheets as the loader reads them: the font rules (the typography engine's, or
//! the theme's own `faces.css`), `style.css`, and each offered style's sheet.

use crate::options::{FieldType, Schema};
use crate::problem::{Problem, ProblemKind};
use crate::theme::ThemeFiles;
use crate::{css, theme::ThemeError};
use std::collections::BTreeMap;
use std::fmt::Write as _;

/// What loading the theme's stylesheets yields: the typography engine's answer (when the theme
/// is on it and has fonts to write), the font rules, `style.css` with the engine's variable
/// block in front, and the style choices' sheets.
pub(crate) struct Sheets {
    pub(crate) typography: Option<plumblog_typography::Prepared>,
    pub(crate) faces_css: String,
    pub(crate) style_css: String,
    pub(crate) styles: BTreeMap<String, String>,
}

pub(crate) fn load_sheets(
    theme: &dyn ThemeFiles,
    declaration: Option<&plumblog_typography::Declaration>,
    own_faces: Option<&str>,
    schema: &Schema,
    asset: &dyn Fn(&str) -> String,
) -> Result<Sheets, ThemeError> {
    use plumblog_typography::{Prepared, Scope};
    let prepared = declaration
        .map(|decl| Prepared::new(decl, &asset("assets/fonts")))
        .transpose()
        .map_err(|e| ThemeError::new(typography_problem(&e)))?;
    // Level 0 writes no fonts: such a theme keeps `[fonts]`.
    let typography = prepared.filter(|t| !t.faces_css(Scope::All).is_empty());
    let own_faces = own_faces.filter(|_| typography.is_none());
    let (mut faces_css, mut style_css, styles) = load_css(theme, own_faces, schema, asset)?;
    if let Some(t) = &typography {
        faces_css = t.faces_css(Scope::All);
        // After the core sheets (which hold the defaults) and before the theme's own rules,
        // which read the variables.
        style_css.insert_str(0, t.vars_css());
    }
    Ok(Sheets {
        typography,
        faces_css,
        style_css,
        styles,
    })
}

/// The engine's refusal of a theme's `[typography]` as a typed problem: its locale key and
/// values in machine form, as every problem carries them.
fn typography_problem(e: &plumblog_typography::Error) -> Problem {
    let mut text = e.key().as_str().to_owned();
    for (k, v) in e.params() {
        let _ = write!(text, " {k}={v:?}");
    }
    Problem::new(ProblemKind::Typography, &[("error", &text)])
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
