//! The CSS variable block, driven by the token schema (`typography/tokens.toml`): for each
//! token, read its value from the profile by the schema's `profile` path, and write it when it
//! differs from the core's. No variable name is spelled in this file.

use crate::profile::Profile;
use crate::size::{Ramp, num};
use crate::tokens::tokens;
use serde_json::Value;
use std::fmt::Write as _;

fn at<'a>(root: &'a Value, path: &str) -> &'a Value {
    path.split('.').fold(root, |v, key| &v[key])
}

/// A token's CSS value from its profile value and the schema's `kind`.
fn css_value(kind: &str, value: &Value) -> String {
    match kind {
        "ramp" => serde_json::from_value::<Ramp>(value.clone())
            .expect("a ramp profile value is a Ramp")
            .css(),
        "measure" => format!(
            "calc({} * var(--ty-size))",
            num(value.as_f64().unwrap_or_default())
        ),
        "number" => num(value.as_f64().unwrap_or_default()),
        _ => value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_owned),
    }
}

/// `:root{...}` with only the tokens whose profile value differs from the core's, in schema
/// order; `:root{}` when none does.
pub(crate) fn vars_css(profile: &Profile, core: &Profile) -> String {
    let (p, c) = (
        serde_json::to_value(profile).expect("a profile is JSON"),
        serde_json::to_value(core).expect("a profile is JSON"),
    );
    let mut out = String::new();
    for t in tokens() {
        let (value, base) = (at(&p, &t.profile), at(&c, &t.profile));
        let same = if t.kind == "ramp" {
            profile.size.same_as(&core.size)
        } else {
            value == base
        };
        if !same {
            // Writing to a String cannot fail.
            let _ = write!(out, "{}:{};", t.var, css_value(&t.kind, value));
        }
    }
    format!(":root{{{out}}}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::core_profile;
    use std::collections::BTreeSet;

    /// A profile that differs from the core in every value the schema names.
    fn all_different() -> Profile {
        let mut p = core_profile();
        p.families.text = "A, serif".into();
        p.families.head = "B, serif".into();
        p.families.mono = "C, monospace".into();
        p.size.min_px += 1.0;
        p.leading += 0.1;
        p.measure_em += 1.0;
        p.track.body = "1em".into();
        p.track.h2 = "2em".into();
        p.track.h3 = "3em".into();
        p.weights.strong += 100;
        p.weights.head += 50;
        p
    }

    #[test]
    fn every_schema_path_resolves_in_a_serialised_profile() {
        let v = serde_json::to_value(core_profile()).unwrap();
        for t in tokens() {
            assert!(!at(&v, &t.profile).is_null(), "{} -> {}", t.var, t.profile);
        }
    }

    #[test]
    fn the_emitted_variables_are_exactly_the_schemas() {
        let css = vars_css(&all_different(), &core_profile());
        let emitted: BTreeSet<&str> = css
            .trim_start_matches(":root{")
            .trim_end_matches('}')
            .split(';')
            .filter_map(|d| d.split_once(':').map(|(n, _)| n))
            .collect();
        let schema_vars = tokens();
        let schema: BTreeSet<&str> = schema_vars.iter().map(|t| t.var.as_str()).collect();
        assert_eq!(emitted, schema);
    }

    #[test]
    fn a_profile_equal_to_the_core_emits_nothing() {
        assert_eq!(vars_css(&core_profile(), &core_profile()), ":root{}");
    }
}
