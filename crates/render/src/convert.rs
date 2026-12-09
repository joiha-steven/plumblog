//! Authored TOML to the JSON the loaders read (feature `toml`, off for the Worker).
//!
//! The Worker links no TOML parser, so `theme.toml`, `plugin.toml` and `locales/*.toml` reach
//! it as JSON under the same name plus `.json` (`theme.toml.json`). `blog` converts when it
//! checks and pushes a theme; the Worker's build script converts what it embeds. Both use
//! [`json_name`] and [`file`], so there is one rule and one converter.

use crate::{plugin, theme};

/// The key a TOML file has at runtime: its path plus `.json`. `None` for any other file.
#[must_use]
pub fn json_name(path: &str) -> Option<String> {
    // Exactly `.toml`: the loaders look for these names, so a differently cased one is not TOML.
    path.strip_suffix(".toml").map(|_| format!("{path}.json"))
}

/// The JSON for the TOML file `path` (relative to its theme or plugin folder).
///
/// A manifest is also read as the type the loader expects, so a misspelt or mistyped key is
/// reported with the TOML parser's line and column, naming the file, as an author expects.
///
/// # Errors
/// What is wrong with the file, prefixed with its path.
pub fn file(path: &str, src: &str) -> Result<String, String> {
    let shape = match path {
        "theme.toml" => toml::from_str::<theme::Manifest>(src).map(drop),
        "plugin.toml" => toml::from_str::<plugin::Manifest>(src).map(drop),
        _ => Ok(()),
    };
    shape.map_err(|e| format!("{path}: {e}"))?;
    let json = plumblog_i18n::toml_to_json(src).map_err(|e| format!("{path}: {}", e.detail))?;
    if path == "theme.toml" {
        return with_typography(src, &json).map_err(|e| format!("{path}: {e}"));
    }
    Ok(json)
}

/// What the engine refuses in a theme's `[typography]` table, as its typed error (a locale key
/// and values), so a caller with a language says it in that language. `None` when the table is
/// absent or accepted.
#[must_use]
pub fn typography_error(src: &str) -> Option<plumblog_typography::Error> {
    use plumblog_typography::{Declaration, Prepared};
    let table: toml::Table = toml::from_str(src).ok()?;
    let decl: Declaration = table.get("typography")?.clone().try_into().ok()?;
    Prepared::new(&decl, "{{fonts}}").err()
}

/// `theme.toml` as JSON, plus what the typography engine makes of its `[typography]` table
/// (the font rules, the variable block, the preload lists) under `fonts`: the engine
/// runs here, at build or push time, and the Worker only reads the result. Font URLs carry the
/// `{{fonts}}` placeholder, filled in at load like the theme's own `faces.css`. A theme with no
/// `[typography]`, or at level 0 (no fonts to write), gets nothing.
///
/// # Errors
/// A `[typography]` the engine refuses, with its locale key and values.
pub fn with_typography(src: &str, json: &str) -> Result<String, String> {
    use plumblog_typography::{Declaration, Prepared, Scope};
    let table: toml::Table = toml::from_str(src).map_err(|e| e.to_string())?;
    let Some(decl) = table.get("typography") else {
        return Ok(json.to_owned());
    };
    let decl: Declaration = decl
        .clone()
        .try_into()
        .map_err(|e| format!("[typography]: {e}"))?;
    let prepared = Prepared::new(&decl, "{{fonts}}").map_err(|e| {
        let params: Vec<String> = e
            .params()
            .iter()
            .map(|(k, v)| format!("{k}={v:?}"))
            .collect();
        format!("[typography]: {} {}", e.key().as_str(), params.join(" "))
    })?;
    let faces_css = prepared.faces_css(Scope::All);
    let vars_css = prepared.vars_css();
    // Level 0 writes nothing. A set with no font files (`system`) still writes its variables,
    // so the loader can tell "built by a current blog" from "pushed by an older one".
    if faces_css.is_empty() && vars_css.is_empty() {
        // Level 0: the reader keeps what the theme styles itself; the editor still gets the
        // values the theme declared, beside whatever `[fonts]` it wrote.
        let editor = prepared.editor_vars();
        if editor.is_empty() {
            return Ok(json.to_owned());
        }
        let mut doc: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
        doc["fonts"]["editor_css"] = serde_json::Value::String(editor);
        return serde_json::to_string(&doc).map_err(|e| e.to_string());
    }
    // Paths under `assets/`, like a hand-written `[fonts] preload`, filled in at load.
    let paths = |urls: Vec<String>| -> Vec<String> {
        urls.into_iter()
            .map(|u| u.replace("{{fonts}}", "assets/fonts"))
            .collect()
    };
    let base = paths(prepared.preload("en", &[]));
    let by_lang: serde_json::Map<String, serde_json::Value> = prepared
        .languages()
        .into_iter()
        .filter_map(|l| {
            let extra: Vec<String> = paths(prepared.preload(&l, &[]))
                .into_iter()
                .filter(|u| !base.contains(u))
                .collect();
            (!extra.is_empty()).then(|| (l, serde_json::json!(extra)))
        })
        .collect();
    let mut doc: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    // Beside what the theme wrote itself in `[fonts]`, which the engine's output replaces.
    doc["fonts"] = serde_json::json!({
        "faces_css": faces_css,
        "vars_css": vars_css,
        "preload": base,
        "preload_by_lang": by_lang,
        "editor_css": prepared.editor_vars(),
        "editor_baked": decl.font_set.as_deref() == Some(plumblog_typography::ADMIN_SET),
    });
    serde_json::to_string(&doc).map_err(|e| e.to_string())
}
