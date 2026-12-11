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
    block(profile, Some(core))
}

/// `:root{...}` with every token of the schema: for a page that has no core sheet under it
/// (the admin's editor, whose own defaults are not the core's).
pub(crate) fn vars_all(profile: &Profile) -> String {
    block(profile, None)
}

fn block(profile: &Profile, core: Option<&Profile>) -> String {
    let p = serde_json::to_value(profile).expect("a profile is JSON");
    let c = core.map(|c| serde_json::to_value(c).expect("a profile is JSON"));
    let mut out = String::new();
    for t in tokens() {
        let value = at(&p, &t.profile);
        let same = match (core, &c) {
            (Some(core), Some(c)) if t.kind == "ramp" => profile.size.same_as(&core.size),
            (Some(_), Some(c)) => value == at(c, &t.profile),
            _ => false,
        };
        if !same {
            // Writing to a String cannot fail.
            let _ = write!(out, "{}:{};", t.var, css_value(&t.kind, value));
        }
    }
    format!(":root{{{out}}}")
}

/// Words that end a font stack's named families: system fonts for a script go before them.
const GENERIC: [&str; 7] = [
    "system-ui",
    "-apple-system",
    "ui-monospace",
    "sans-serif",
    "serif",
    "monospace",
    "cursive",
];

/// `stack` with `extra` placed before its first generic family (or at the end): after the web
/// fonts and their metric-fallback faces, which are limited to the set's own characters.
fn with_system(stack: &str, extra: &str) -> String {
    let mut items: Vec<&str> = stack.split(',').map(str::trim).collect();
    let at = items
        .iter()
        .position(|i| GENERIC.contains(i))
        .unwrap_or(items.len());
    items.insert(at, extra);
    items.join(", ")
}

/// The `:lang()` selectors that reach a normalised tag: `zh-hans` is `zh` and the Simplified
/// regions, `zh-hant` the Traditional script and regions (emitted after, so it wins for
/// `zh-TW`, which `:lang(zh)` also matches).
fn selectors(tag: &str) -> String {
    let langs: Vec<&str> = match tag {
        "zh-hans" => vec!["zh", "zh-Hans", "zh-CN", "zh-SG"],
        "zh-hant" => vec!["zh-Hant", "zh-TW", "zh-HK", "zh-MO"],
        other => vec![other],
    };
    langs
        .iter()
        .map(|l| format!(":lang({l})"))
        .collect::<Vec<_>>()
        .join(",")
}

/// `--ty-label-font`, the set's stack for small labels, when it declares one.
pub(crate) fn label_css(set: &crate::set::Set) -> String {
    set.stack
        .label
        .as_deref()
        .map_or_else(String::new, |l| format!(":root{{--ty-label-font:{l};}}"))
}

/// For each script the set has no subset for, a rule that puts the reader's own fonts for it
/// into the text and heading stacks, after the set's web fonts and their fallback faces (both
/// limited to the characters the set carries, so the script's own characters fall to these).
pub(crate) fn script_css(set: &crate::set::Set) -> String {
    let mut out = String::new();
    for (tag, system) in &set.scripts.system {
        // Writing to a String cannot fail.
        let _ = write!(
            out,
            "{}{{--ty-font:{};--ty-head-font:{};}}",
            selectors(tag),
            with_system(&set.stack.text, system),
            with_system(&set.stack.display, system)
        );
    }
    if set.scripts.system.is_empty() {
        return out;
    }
    // Custom properties redefined by the rules above reach only the elements that declare
    // `font-family: var(--ty-font)` themselves; a `lang="ja"` excerpt in an English page would
    // inherit the body's computed stack. So an element that carries its own `lang` re-reads the
    // variables: zero specificity, so every rule of the theme still wins, and only elements with
    // a `lang` attribute (not every descendant of a ja page: code spans keep their font). Inside
    // a heading it takes the heading stack.
    let all = set
        .scripts
        .system
        .keys()
        .map(|t| format!("[lang]{}", selectors(t).replace(",:", ",[lang]:")))
        .collect::<Vec<_>>()
        .join(",");
    let h = "h1,h2,h3,h4,h5,h6";
    let _ = write!(
        out,
        ":where({all}){{font-family:var(--ty-font)}}:where({h}) :where({all}),:where({h}):where({all}){{font-family:var(--ty-head-font)}}"
    );
    out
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
        let e = &mut p.elements;
        for v in [
            &mut e.h2_size,
            &mut e.h3_style,
            &mut e.h3_weight,
            &mut e.h3_font,
            &mut e.quote_font,
            &mut e.quote_style,
            &mut e.quote_weight,
            &mut e.quote_size,
            &mut e.quote_lh,
            &mut e.caption_font,
            &mut e.caption_style,
        ] {
            v.push_str(" x");
        }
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
