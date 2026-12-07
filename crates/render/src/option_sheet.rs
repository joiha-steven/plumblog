//! A theme toggle's stylesheet (`css`), shipped only while the toggle is on, and the options it
//! reads (`reads`): their values go in front of the sheet as custom properties, so an "off"
//! toggle costs no CSS at all and its settings (a width, a color) cost nothing either.
//!
//! `reads` names the theme's own `number` options (bounded by `min` and `max`) and `color`
//! options. A read number becomes `--<key>: <n>` (unitless, so the sheet multiplies it:
//! `calc(var(--frame-width) * 1px)`); a read color becomes `--<key>: light-dark(<light>, <dark>)`
//! and replaces no palette token. Keys write `_` as `-`. Both kinds passed `check_value`, so only a
//! number or a hex color can reach the CSS.

use crate::options::{FieldType, OptionDecl, Schema};
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::fmt::Write;

/// Checks a toggle's `css` and `reads` against the other declarations (`decls`); other kinds
/// pass. A plugin toggle may set neither.
pub(crate) fn check(
    key: &str,
    d: &OptionDecl,
    decls: &BTreeMap<String, OptionDecl>,
    plugin: bool,
) -> Result<(), String> {
    if d.kind != FieldType::Toggle || (d.css.is_none() && d.reads.is_empty()) {
        return Ok(());
    }
    if plugin {
        return Err("plugin toggles cannot set css or reads".to_owned());
    }
    let Some(css) = &d.css else {
        return Err("reads needs css".to_owned());
    };
    crate::options::safe_path(css)?;
    for r in &d.reads {
        let Some(o) = decls.get(r).filter(|_| r != key) else {
            return Err(format!("reads {r:?}: no such option"));
        };
        match o.kind {
            FieldType::Number if o.min.is_some() && o.max.is_some() => {}
            FieldType::Number => return Err(format!("reads {r:?}: a number needs min and max")),
            FieldType::Color if o.token.is_none() => {}
            FieldType::Color => {
                return Err(format!(
                    "reads {r:?}: a color read by a sheet replaces no token"
                ));
            }
            _ => return Err(format!("reads {r:?}: only numbers and colors can be read")),
        }
    }
    Ok(())
}

/// Whether a toggle's sheet reads option `key` (a color it reads replaces no palette token).
pub(crate) fn reads(decls: &BTreeMap<String, OptionDecl>, key: &str) -> bool {
    decls.values().any(|d| d.reads.iter().any(|r| r == key))
}

/// The sheet of toggle `key` when it is on: its reads as custom properties, then the sheet.
pub(crate) fn sheet(
    schema: &Schema,
    key: &str,
    values: &BTreeMap<String, Json>,
    styles: &BTreeMap<String, String>,
) -> Option<String> {
    let d = &schema.decls[key];
    let path = d.css.as_deref()?;
    if values.get(key) != Some(&Json::Bool(true)) {
        return None;
    }
    let mut out = String::from(":root{");
    for r in &d.reads {
        let v = &values[r];
        let name = r.replace('_', "-");
        // Writing to a String cannot fail.
        let _ = match (v.as_f64(), v.get("light"), v.get("dark")) {
            (Some(_), _, _) => write!(out, "--{name}:{v};"),
            (None, Some(Json::String(l)), Some(Json::String(dk))) => {
                write!(out, "--{name}:light-dark({l},{dk});")
            }
            _ => Ok(()),
        };
    }
    if out.ends_with(';') {
        out.pop();
    }
    out.push('}');
    out.push_str(&styles[path]);
    Some(out)
}
