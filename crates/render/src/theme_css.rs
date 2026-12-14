//! The theme's stylesheets as the loader reads them: the font rules (the typography engine's, or
//! the theme's own `faces.css`), `style.css`, and each offered style's sheet.

use crate::options::{FieldType, Schema};
use crate::problem::{Problem, ProblemKind};
use crate::theme::ThemeFiles;
use crate::{css, theme::ThemeError};
use std::collections::BTreeMap;

/// What a number option's `css` and `sizes` use for the number.
pub(crate) const VALUE: &str = crate::options::VALUE_PLACEHOLDER;

/// Minified `faces.css` (font URLs filled in), `style.css` and each offered style's sheet.
pub(crate) fn load_css(
    theme: &dyn ThemeFiles,
    (faces, faces_inline): (Option<&str>, Option<&str>),
    schema: &Schema,
    asset: &dyn Fn(&str) -> String,
) -> Result<(String, String, BTreeMap<String, String>), ThemeError> {
    let read = |path: &str| {
        theme.read(path).ok_or_else(|| {
            ThemeError::new(Problem::new(ProblemKind::FileMissing, &[("path", path)]))
        })
    };
    let faces_css = match (faces_inline, faces) {
        // The engine's rules, minified already, with `{{fonts}}` for the font folder.
        (Some(css), _) => css.replace("{{fonts}}", &asset("assets/fonts")),
        (None, Some(faces)) => {
            let dir = faces.rsplit_once('/').map_or("", |(d, _)| d);
            css::minify(&read(faces)?.replace("{{fonts}}", &asset(dir)))
        }
        (None, None) => String::new(),
    };
    let style_css = balanced("style.css", css::minify_marked(read("style.css")?))?;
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
            let sheet = balanced(path, css::minify_keeping(VALUE, read(path)?))?;
            styles.insert(path.to_owned(), sheet);
        }
        if let Some(path) = &decl.css {
            let sheet = read(path)?;
            if decl.kind == FieldType::Number && !sheet.contains(VALUE) {
                return Err(ThemeError::new(Problem::new(
                    ProblemKind::ValueMarkerMissing,
                    &[("path", path), ("marker", VALUE)],
                )));
            }
            let sheet = balanced(path, css::minify_keeping(VALUE, sheet))?;
            styles.insert(path.clone(), sheet);
        }
    }

    Ok((faces_css, style_css, styles))
}

/// The sheet, or the theme error for post-only marks that would cut past it.
fn balanced(path: &str, sheet: String) -> Result<String, ThemeError> {
    if css::marks_balanced(&sheet) {
        return Ok(sheet);
    }
    Err(ThemeError::new(Problem::new(
        ProblemKind::PostOnlyUnbalanced,
        &[("path", path)],
    )))
}
