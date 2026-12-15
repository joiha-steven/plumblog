//! Authored TOML to the JSON the loaders read (feature `toml`, off for the Worker).
//!
//! The Worker links no TOML parser, so `theme.toml`, `plugin.toml` and `locales/*.toml` reach
//! it as JSON under the same name plus `.json` (`theme.toml.json`). `blog` converts when it
//! checks and pushes a theme; the Worker's build script converts what it embeds. Both use
//! [`json_name`] and [`file`], so there is one rule and one converter.

use crate::{plugin, theme};
use serde::Deserialize;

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

/// The `[typography]` declarations of a theme: the theme's own (`None` as its key) and one per
/// `[typography.styles.<option>.<value>]` table, each the theme's table with that table's keys
/// laid over it (a style names only what differs: its font set, its size, its leading).
fn declarations(
    typography: &toml::Value,
) -> Result<Vec<(Option<String>, plumblog_typography::Declaration)>, String> {
    use plumblog_typography::Declaration;
    let mut base = typography
        .as_table()
        .ok_or("[typography]: a table is expected")?
        .clone();
    let styles = base.remove("styles");
    let one = |t: toml::Table| {
        Declaration::deserialize(toml::Value::Table(t)).map_err(|e| format!("[typography]: {e}"))
    };
    let mut tables = vec![(None, base.clone())];
    let Some(styles) = styles else {
        return Ok(vec![(None, one(base)?)]);
    };
    let by_option = styles
        .as_table()
        .ok_or("[typography.styles]: a table is expected")?;
    // A table for a toggle that is on (`[typography.styles.system_fonts.true]`) lies over the theme's own:
    // the key is `+<option>:true`. The renderer lays its font tokens over whatever style is picked.
    let mut toggles = Vec::new();
    for (option, values) in by_option {
        let values = values
            .as_table()
            .ok_or(format!("[typography.styles.{option}]: a table is expected"))?;
        for (value, over) in values {
            let over = over.as_table().ok_or(format!(
                "[typography.styles.{option}.{value}]: a table is expected"
            ))?;
            if value == "true" {
                toggles.push((option, over));
                continue;
            }
            let mut merged = base.clone();
            merged.extend(over.clone());
            tables.push((Some(format!("{option}:{value}")), merged));
        }
    }
    for (option, over) in toggles {
        let mut merged = base.clone();
        merged.extend(over.clone());
        tables.push((Some(format!("+{option}:true")), merged));
    }
    tables.into_iter().map(|(k, t)| Ok((k, one(t)?))).collect()
}

/// Whether `key` (`option:true`) names a toggle the theme's `[options.<option>]` declares.
fn toggle_offered(manifest: &toml::Table, key: &str) -> bool {
    key.split_once(':').is_some_and(|(option, value)| {
        value == "true"
            && manifest
                .get("options")
                .and_then(|o| o.get(option))
                .and_then(|o| o.get("type"))
                .and_then(toml::Value::as_str)
                == Some("toggle")
    })
}

/// Whether `key` (`option:value`) names a choice the theme's `[options.<option>]` offers, so a
/// style table with a typo cannot sit there unused.
fn offered(manifest: &toml::Table, key: &str) -> bool {
    let Some((option, value)) = key.split_once(':') else {
        return false;
    };
    manifest
        .get("options")
        .and_then(|o| o.get(option))
        .and_then(|o| o.get("choices"))
        .and_then(toml::Value::as_array)
        .is_some_and(|c| {
            c.iter()
                .any(|c| c.get("value").and_then(toml::Value::as_str) == Some(value))
        })
}

/// Everything wrong with a theme's `[typography]` (and its style tables) as typed errors (a
/// locale key and values), so a caller with a language says each in that language: the shape of
/// the style tables first, then what the engine refuses in each declaration. Empty when the
/// table is absent or accepted.
#[must_use]
pub fn typography_errors(src: &str) -> Vec<plumblog_typography::Error> {
    use plumblog_typography::Prepared;
    let Ok(table) = toml::from_str::<toml::Table>(src) else {
        return Vec::new();
    };
    let Some(Ok(decls)) = table.get("typography").map(declarations) else {
        return Vec::new();
    };
    let mut out = style_shape(&table, &decls);
    out.extend(
        decls
            .iter()
            .filter_map(|(_, decl)| Prepared::new(decl, "{{fonts}}").err()),
    );
    out
}

/// The readability floor's findings (size, leading, measure) for the theme's own type (`None`)
/// and for each style that brings its own (`option:value`), so a style cannot slip under the
/// floor the theme meets (level 0 themes too: their four values are checked). Empty when the declaration is absent or refused (that is
/// [`typography_errors`]'s to say).
#[must_use]
pub fn typography_floor(src: &str) -> Vec<(Option<String>, Vec<plumblog_typography::Finding>)> {
    use plumblog_typography::{FindingCode, Prepared, Scope};
    let Ok(table) = toml::from_str::<toml::Table>(src) else {
        return Vec::new();
    };
    let Some(Ok(decls)) = table.get("typography").map(declarations) else {
        return Vec::new();
    };
    let all: Vec<_> = decls
        .into_iter()
        .filter_map(|(style, d)| {
            let prepared = Prepared::new(&d, "{{fonts}}").ok()?;
            // The numbers do not depend on the page language.
            let found = prepared
                .resolve("en", &[], Scope::All)
                .findings
                .into_iter()
                .filter(|f| {
                    matches!(
                        f.code,
                        FindingCode::SizeOutOfRange
                            | FindingCode::LeadingOutOfRange
                            | FindingCode::MeasureOutOfRange
                    )
                })
                .collect();
            Some((style, found))
        })
        .collect();
    // A toggle's table over a style (`book+system_fonts:true`) says nothing new when it carries
    // the same numbers: the style's own finding already names them.
    all.iter()
        .filter(|(k, f)| {
            let Some((base, _)) = k.as_deref().and_then(|k| k.rsplit_once('+')) else {
                return true;
            };
            let base = (!base.is_empty()).then(|| base.to_owned());
            all.iter()
                .find(|(b, _)| *b == base)
                .is_none_or(|(_, bf)| format!("{bf:?}") != format!("{f:?}"))
        })
        .cloned()
        .collect()
}

/// The first of [`typography_errors`].
#[must_use]
pub fn typography_error(src: &str) -> Option<plumblog_typography::Error> {
    typography_errors(src).into_iter().next()
}

/// What is wrong with the style tables as a whole: no engine under them, a table for a choice
/// the theme does not offer, or tables under more than one option (the renderer takes the type
/// of the first option that carries one, so a second would be silently ignored).
fn style_shape(
    manifest: &toml::Table,
    decls: &[(Option<String>, plumblog_typography::Declaration)],
) -> Vec<plumblog_typography::Error> {
    use plumblog_typography::Error;
    let all: Vec<&String> = decls.iter().filter_map(|(k, _)| k.as_ref()).collect();
    if all.is_empty() {
        return Vec::new();
    }
    // `<other>+<toggle>:true`: the toggle's table over another; the toggle must be offered.
    let (combined, keys): (Vec<&String>, Vec<&String>) =
        all.into_iter().partition(|k| k.contains('+'));
    let mut out = Vec::new();
    for key in combined {
        let toggle = key.rsplit_once('+').map(|(_, t)| t).unwrap_or_default();
        if !toggle_offered(manifest, toggle) {
            out.push(plumblog_typography::Error::StyleNotOffered(
                toggle.to_owned(),
            ));
        }
    }
    if decls[0].1.engine.is_none() {
        out.push(Error::StylesNeedEngine);
    }
    let options: std::collections::BTreeSet<_> = keys
        .iter()
        .filter_map(|k| k.split_once(':').map(|(o, _)| o))
        .collect();
    if options.len() > 1 {
        out.push(Error::OneStyleOption);
    }
    out.extend(
        keys.into_iter()
            .filter(|k| !offered(manifest, k))
            .map(|k| Error::StyleNotOffered(k.clone())),
    );
    out
}

/// The first `:root{...}` block of a variable sheet cut to its font tokens: what a toggle's set
/// lays over a style's type (sizes, leading and measure stay the style's).
fn font_tokens(vars: &str) -> String {
    let block = vars
        .strip_prefix(":root{")
        .and_then(|r| r.split_once('}'))
        .map_or("", |(b, _)| b);
    let keep: Vec<&str> = block
        .split(';')
        .filter(|d| {
            ["--ty-font:", "--ty-head-font:", "--ty-mono:"]
                .iter()
                .any(|k| d.starts_with(k))
        })
        .collect();
    format!(":root{{{};}}", keep.join(";"))
}

/// The engine's refusal as the `[typography]: key params` line a caller reports.
fn refused(e: &plumblog_typography::Error) -> String {
    let params: Vec<String> = e
        .params()
        .iter()
        .map(|(k, v)| format!("{k}={v:?}"))
        .collect();
    format!("[typography]: {} {}", e.key().as_str(), params.join(" "))
}

/// A set's preload lists as paths under `assets/`, like a hand-written `[fonts] preload`, filled
/// in at load: the base list and, for each language, the subsets beyond it.
fn preload_lists(
    prepared: &plumblog_typography::Prepared,
) -> (Vec<String>, serde_json::Map<String, serde_json::Value>) {
    let paths = |urls: Vec<String>| -> Vec<String> {
        urls.into_iter()
            .map(|u| u.replace("{{fonts}}", "assets/fonts"))
            .collect()
    };
    let base = paths(prepared.preload("en", &[]));
    let by_lang = prepared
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
    (base, by_lang)
}

/// `theme.toml` as JSON, plus what the typography engine makes of its `[typography]` table
/// (the font rules, the variable block, the preload lists) under `fonts`: the engine
/// runs here, at build or push time, and the Worker only reads the result. Font URLs carry the
/// `{{fonts}}` placeholder, filled in at load like the theme's own `faces.css`. A theme with no
/// `[typography]`, or at level 0 (no fonts to write), gets nothing.
///
/// A `[typography.styles.<option>.<value>]` table gives that style choice its own type (a font
/// set, size, leading...): `fonts.by_style["<option>:<value>"] = {faces_css, vars_css, preload,
/// preload_by_lang}`, which the Worker uses in place of the theme's while that choice is picked.
/// Its variable block is whole (every token), so it overrides the theme's whatever the theme set.
///
/// # Errors
/// A `[typography]` the engine refuses, with its locale key and values.
pub fn with_typography(src: &str, json: &str) -> Result<String, String> {
    typography_document(src, json, true)
}

/// [`with_typography`] with every style's font rules kept whole, as documents were written before
/// [`crate::face_pool`]: what the packed document must read back as (tests).
///
/// # Errors
/// As [`with_typography`].
#[doc(hidden)]
pub fn with_typography_whole(src: &str, json: &str) -> Result<String, String> {
    typography_document(src, json, false)
}

fn typography_document(src: &str, json: &str, pool: bool) -> Result<String, String> {
    use plumblog_typography::{Prepared, Scope};
    let table: toml::Table = toml::from_str(src).map_err(|e| e.to_string())?;
    let Some(typography) = table.get("typography") else {
        return Ok(json.to_owned());
    };
    let decls = declarations(typography)?;
    if let Some(e) = style_shape(&table, &decls).first() {
        return Err(refused(e));
    }
    let (_, decl) = &decls[0];
    let prepared = Prepared::new(decl, "{{fonts}}").map_err(|e| refused(&e))?;
    let faces_css = prepared.faces_css(Scope::All);
    let vars_css = prepared.vars_css();
    let mut by_style = serde_json::Map::new();
    for (key, style) in decls
        .iter()
        .skip(1)
        .filter_map(|(k, d)| Some((k.as_ref()?, d)))
    {
        let p = Prepared::new(style, "{{fonts}}").map_err(|e| refused(&e))?;
        if key.starts_with('+') {
            // A toggle swaps the font set only: the font tokens, no faces, no preload.
            by_style.insert(
                key.clone(),
                serde_json::json!({ "vars_css": font_tokens(p.vars_css()) }),
            );
            continue;
        }
        let (preload, preload_by_lang) = preload_lists(&p);
        by_style.insert(
            key.clone(),
            serde_json::json!({
                "faces_css": p.faces_css(Scope::All),
                "vars_css": p.editor_vars(),
                "editor_baked": style.font_set.as_deref() == Some(plumblog_typography::ADMIN_SET),
                "preload": preload,
                "preload_by_lang": preload_by_lang,
            }),
        );
    }
    let faces_pool = pool
        .then(|| pool_shared_faces(&faces_css, &mut by_style))
        .flatten();
    let mut doc: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    // Level 0 writes nothing. A set with no font files (`system`) still writes its variables,
    // so the loader can tell "built by a current blog" from "pushed by an older one".
    if faces_css.is_empty() && vars_css.is_empty() {
        // Level 0: the reader keeps what the theme styles itself; the editor still gets the
        // values the theme declared, beside whatever `[fonts]` it wrote.
        let editor = prepared.editor_vars();
        if editor.is_empty() {
            return Ok(json.to_owned());
        }
        doc["fonts"]["editor_css"] = serde_json::Value::String(editor);
        return serde_json::to_string(&doc).map_err(|e| e.to_string());
    }
    let (base, by_lang) = preload_lists(&prepared);
    // Beside what the theme wrote itself in `[fonts]`, which the engine's output replaces.
    doc["fonts"] = serde_json::json!({
        "faces_css": faces_css,
        "vars_css": vars_css,
        "preload": base,
        "preload_by_lang": by_lang,
        "editor_css": prepared.editor_vars(),
        "editor_baked": decl.font_set.as_deref() == Some(plumblog_typography::ADMIN_SET),
        "by_style": by_style,
    });
    if let Some(pool) = faces_pool {
        doc["fonts"]["faces_pool"] = serde_json::json!(pool);
    }
    serde_json::to_string(&doc).map_err(|e| e.to_string())
}

/// Replaces the font rules a style shares with the theme's, or with another style, by markers
/// ([`crate::face_pool`]); the pool they point into goes beside `by_style`.
fn pool_shared_faces(
    theme: &str,
    by_style: &mut serde_json::Map<String, serde_json::Value>,
) -> Option<Vec<String>> {
    let mut sheets: Vec<(String, String)> = by_style
        .iter()
        .filter_map(|(k, v)| Some((k.clone(), v.get("faces_css")?.as_str()?.to_owned())))
        .collect();
    let pool = crate::face_pool::pack(
        theme,
        &mut sheets.iter_mut().map(|(_, s)| s).collect::<Vec<_>>(),
    )?;
    for (k, packed) in sheets {
        by_style[&k]["faces_css"] = serde_json::Value::String(packed);
    }
    Some(pool)
}
