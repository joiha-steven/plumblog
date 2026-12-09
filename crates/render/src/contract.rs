//! The version of the whole theme and plugin contract, and the load-time check of a
//! manifest's `api` range against it.

use crate::problem::{Problem, ProblemKind};
use crate::theme::{MANIFEST, ThemeError, ThemeFiles};
use plumblog_model::package::ApiRange;
use serde_json::Value;

/// Versions the whole package contract a theme or plugin is written against: the data
/// templates receive (`data.rs` types), template functions and filters, plugin slots, and the
/// `plugin.toml` / partials surface. A breaking change to any of these bumps it, and a package
/// declares the range it runs on as `api = { min, max }` in its manifest. ([`crate::THEME_API`]
/// is only the shape of the pushed `theme.json` document.)
pub const API: u32 = 1;

/// The theme's manifest text (`theme.toml.json`), after its `api` range passed [`check_api`].
pub(crate) fn read_manifest(theme: &dyn ThemeFiles) -> Result<&str, ThemeError> {
    let src = theme.read(MANIFEST).ok_or_else(|| {
        ThemeError::new(Problem::new(
            ProblemKind::FileMissing,
            &[("path", MANIFEST)],
        ))
    })?;
    let manifest: Value = serde_json::from_str(src).unwrap_or(Value::Null);
    check_api(manifest.get("api"), "theme.toml").map_err(ThemeError::new)?;
    Ok(src)
}

/// Refuses a manifest whose `api` is present but malformed or leaves out [`API`]. A missing
/// `api` passes: themes were pushed before the contract existed. `file` is the manifest's name.
pub(crate) fn check_api(api: Option<&Value>, file: &str) -> Result<(), Problem> {
    let Some(v) = api else {
        return Ok(());
    };
    let bound = |k: &str| {
        v.get(k)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    let whole = v
        .as_object()
        .is_some_and(|o| o.keys().all(|k| k == "min" || k == "max"));
    let (Some(min), Some(max), true) = (bound("min"), bound("max"), whole) else {
        return Err(Problem::new(
            ProblemKind::ApiMalformed,
            &[("file", file), ("got", &v.to_string())],
        ));
    };
    let (lo, hi, api) = (min.to_string(), max.to_string(), API.to_string());
    let args = [("file", file), ("min", &lo), ("max", &hi), ("api", &api)];
    match ApiRange::new(min, max) {
        Err(_) => Err(Problem::new(ProblemKind::ApiBadRange, &args)),
        Ok(r) if r.contains(API) => Ok(()),
        Ok(_) => Err(Problem::new(ProblemKind::ApiOutOfRange, &args)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The api cases crates/worker/js/packages.mjs runs too (crates/model/tests/package-cases.json).
    #[test]
    fn shared_cases() {
        let all: Value =
            serde_json::from_str(include_str!("../../model/tests/package-cases.json")).unwrap();
        assert_eq!(API, 1, "the cases assume API 1: update them with it");
        for v in all["api"]["valid"].as_array().unwrap() {
            assert!(check_api(Some(v), "t").is_ok(), "{v}");
        }
        for v in all["api"]["invalid"].as_array().unwrap() {
            assert!(check_api(Some(v), "t").is_err(), "{v}");
        }
    }

    #[test]
    fn missing_passes_and_a_range_must_include_the_api() {
        assert!(check_api(None, "t").is_ok());
        assert!(check_api(Some(&json!({"min": API, "max": API})), "t").is_ok());
        assert!(check_api(Some(&json!({"min": 1, "max": API + 3})), "t").is_ok());
        let e = check_api(Some(&json!({"min": API + 1, "max": API + 2})), "t").unwrap_err();
        assert_eq!(e.kind, ProblemKind::ApiOutOfRange);
        assert_eq!(e.arg("min"), Some((API + 1).to_string().as_str()));
    }

    #[test]
    fn malformed_is_refused() {
        for v in [
            json!(1),
            json!({"min": 1}),
            json!({"min": 1, "max": 1, "x": 1}),
            json!({"min": "1", "max": 1}),
            json!({"min": -1, "max": 1}),
            json!({"min": 0, "max": 1}),
            json!({"min": 2, "max": 1}),
        ] {
            assert!(check_api(Some(&v), "t").is_err(), "{v}");
        }
    }
}
