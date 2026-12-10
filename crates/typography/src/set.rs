//! A font set as data: what `typography/sets/<name>.toml` (hand-written) and
//! `<name>.gen.toml` (written by `scripts/subset-fonts`) say, read from the JSON that
//! `build.rs` made of them. Every struct refuses unknown keys, so a typo in a set is an error
//! the tests report, never a value that silently does nothing.

use serde::Deserialize;
use std::collections::BTreeMap;

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Set {
    pub(crate) label: String,
    // The next four are read by scripts/subset-fonts, not by the engine.
    #[serde(default)]
    #[allow(dead_code)]
    license_note: String,
    #[serde(default)]
    #[allow(dead_code)]
    install: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    source: Vec<Source>,
    #[serde(default)]
    #[allow(dead_code)]
    subset: Vec<Subset>,
    #[serde(default)]
    #[allow(dead_code)]
    features: BTreeMap<String, Vec<String>>,
    // Read by the script, and by the test that ties the generated preload flags to it.
    #[serde(default)]
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) build: Vec<Build>,
    #[serde(default)]
    pub(crate) fallback: Vec<FallbackDef>,
    pub(crate) recommend: Recommend,
    pub(crate) stack: Stack,
    pub(crate) tokens: SetTokens,
    pub(crate) scripts: Scripts,
    #[serde(default)]
    pub(crate) generated: Generated,
}

/// A release archive, pinned by hash. Read by `scripts/subset-fonts`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct Source {
    name: String,
    url: String,
    sha256: String,
    #[serde(default)]
    license: Option<String>,
    #[serde(default)]
    license_out: Option<String>,
    #[serde(default)]
    measure_only: bool,
}

/// A unicode-range group a code point is claimed by, in order.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct Subset {
    name: String,
    ranges: String,
}

/// A variable axis: a number pins it, `[min, max]` keeps a range.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
#[allow(dead_code)]
enum Axis {
    Pin(f64),
    Range([f64; 2]),
}

/// The axes a build may pin or range; a misspelt axis is an error, not a silent no-op.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct Axes {
    wght: Option<Axis>,
    wdth: Option<Axis>,
    opsz: Option<Axis>,
    ital: Option<Axis>,
    slnt: Option<Axis>,
    // Fraunces's softness and wonk axes (the font's own uppercase tags): Magazine pins both to 0.
    #[serde(rename = "SOFT")]
    soft: Option<Axis>,
    #[serde(rename = "WONK")]
    wonk: Option<Axis>,
}

/// One variable-font instance the script builds into subsets.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub(crate) struct Build {
    source: String,
    file: String,
    pub(crate) family: String,
    style: String,
    pub(crate) stem: String,
    axes: Axes,
    features: String,
    #[serde(default)]
    subsets: Option<Vec<String>>,
    #[serde(default)]
    metrics: bool,
    /// Subsets of this build the reader preloads (a face a page's first paint needs).
    #[serde(default)]
    pub(crate) preload: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FallbackDef {
    pub(crate) name: String,
    // The next four are read by scripts/subset-fonts.
    #[allow(dead_code)]
    family: String,
    #[allow(dead_code)]
    local: Vec<String>,
    #[allow(dead_code)]
    source: String,
    #[allow(dead_code)]
    file: String,
    /// Symbol blocks (arrows, math, shapes) this fallback covers besides the family's own
    /// ranges: themes print them in chrome text, and the matched local font (Arial) has them
    /// where the family's subsets do not, so they must not fall to the system font. Only where
    /// the fallback is what the page showed before (a mono fallback was not).
    #[serde(default)]
    pub(crate) symbols: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Recommend {
    pub(crate) size_px: [f64; 2],
    pub(crate) leading: [f64; 2],
    pub(crate) measure_chars: [f64; 2],
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Stack {
    pub(crate) text: String,
    pub(crate) display: String,
    pub(crate) mono: String,
    /// A sans stack for small labels, for a set that ships one more face than the three roles (the
    /// theme's CSS names it itself; the engine only checks its fallback face belongs to a stack).
    #[allow(dead_code)] // read by the fallback-coverage test; the theme's CSS uses the stack
    pub(crate) label: Option<String>,
    /// The family whose measured width estimates the measure in characters.
    pub(crate) text_family: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetTokens {
    pub(crate) track: String,
    pub(crate) h2_track: String,
    pub(crate) h3_track: String,
    pub(crate) strong: u32,
    pub(crate) head: u32,
}

/// What the set covers. `by_lang` names the subsets a language needs; a language it does not
/// list but `system` does is set in the reader's own fonts for that script; any other language
/// is Latin (latin and latin-ext).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scripts {
    pub(crate) covers: Vec<String>,
    #[serde(default)]
    pub(crate) by_lang: BTreeMap<String, Vec<String>>,
    /// Language -> font families to put after the set's web fonts (CJK and other scripts no
    /// subset carries).
    #[serde(default)]
    pub(crate) system: BTreeMap<String, String>,
}

/// Written by `scripts/subset-fonts`; absent for a set with no files.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Generated {
    #[serde(default, rename = "file")]
    pub(crate) files: Vec<GenFile>,
    #[serde(default, rename = "family")]
    pub(crate) families: Vec<GenFamily>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GenFile {
    pub(crate) name: String,
    pub(crate) family: String,
    pub(crate) style: String,
    pub(crate) weight: String,
    pub(crate) subset: String,
    pub(crate) ranges: String,
    /// A face a page's first paint needs: preloaded, and `swap` instead of `optional`.
    pub(crate) preload: bool,
}

/// A measured family: its metrics, and the metric-matched local fallback face when the set
/// defines one. Fallback numbers are percentages, ready for CSS.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GenFamily {
    pub(crate) name: String,
    pub(crate) units_per_em: u32,
    pub(crate) ascent: i32,
    pub(crate) descent: i32,
    pub(crate) line_gap: i32,
    pub(crate) x_height: i32,
    pub(crate) avg_width: f64,
    #[serde(default)]
    pub(crate) fallback: Option<String>,
    #[serde(default)]
    pub(crate) local: Vec<String>,
    #[serde(default)]
    pub(crate) size_adjust: Option<String>,
    #[serde(default)]
    pub(crate) ascent_override: Option<String>,
    #[serde(default)]
    pub(crate) descent_override: Option<String>,
    #[serde(default)]
    pub(crate) line_gap_override: Option<String>,
}

/// Measured on a family's text face (font units; `avg_width` in em).
#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
pub struct Metrics {
    pub units_per_em: u32,
    pub ascent: i32,
    pub descent: i32,
    pub line_gap: i32,
    pub x_height: i32,
    pub avg_width: f64,
}

impl GenFamily {
    pub(crate) fn metrics(&self) -> Metrics {
        Metrics {
            units_per_em: self.units_per_em,
            ascent: self.ascent,
            descent: self.descent,
            line_gap: self.line_gap,
            x_height: self.x_height,
            avg_width: self.avg_width,
        }
    }
}

/// The names of the sets this core ships.
#[must_use]
pub fn set_names() -> Vec<&'static str> {
    SETS.iter().map(|(n, _)| *n).collect()
}

pub(crate) fn parse(json: &str) -> Result<Set, serde_json::Error> {
    serde_json::from_str(json)
}

pub(crate) fn load(name: &str) -> Option<Set> {
    let (_, json) = SETS.iter().find(|(n, _)| *n == name)?;
    // Embedded at build time from files the repo's tests parse: a failure here is a bug.
    Some(parse(json).unwrap_or_else(|e| panic!("font set {name}: {e}")))
}

/// The display name of a set, for the admin's picker.
#[must_use]
pub fn set_label(name: &str) -> Option<String> {
    load(name).map(|s| s.label)
}

/// The font files of a set, by name: what a theme on the set must ship in its `assets/fonts`.
#[must_use]
pub fn set_files(name: &str) -> Option<Vec<String>> {
    load(name).map(|s| s.generated.files.iter().map(|f| f.name.clone()).collect())
}

/// A set's data as JSON, hand-written part and generated part together: what
/// `scripts/subset-fonts` reads, so the script never needs a TOML parser.
#[must_use]
pub fn set_json(name: &str) -> Option<&'static str> {
    SETS.iter().find(|(n, _)| *n == name).map(|(_, j)| *j)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shipped_set_parses_strictly() {
        for (name, json) in SETS {
            parse(json).unwrap_or_else(|e| panic!("{name}: {e}"));
        }
    }

    #[test]
    fn a_typo_in_a_set_is_an_error() {
        let (_, json) = SETS[0];
        let mut v: serde_json::Value = serde_json::from_str(json).unwrap();
        v["recommend"]["leadng"] = 1.into();
        assert!(
            parse(&v.to_string())
                .unwrap_err()
                .to_string()
                .contains("leadng")
        );
        let mut v: serde_json::Value = serde_json::from_str(json).unwrap();
        v["labell"] = "x".into();
        assert!(parse(&v.to_string()).is_err());
        let (_, json) = SETS.iter().find(|(n, _)| *n == "writer").unwrap();
        let mut v: serde_json::Value = serde_json::from_str(json).unwrap();
        v["generated"]["file"][0]["subsett"] = "x".into();
        assert!(parse(&v.to_string()).is_err());
        for (table, key) in [
            ("source", "urll"),
            ("subset", "rangess"),
            ("build", "stemm"),
            ("fallback", "locall"),
        ] {
            let mut v: serde_json::Value = serde_json::from_str(json).unwrap();
            v[table][0][key] = "x".into();
            assert!(parse(&v.to_string()).is_err(), "{table}.{key}");
        }
        let (_, json) = SETS.iter().find(|(n, _)| *n == "writer").unwrap();
        let mut v: serde_json::Value = serde_json::from_str(json).unwrap();
        v["build"][2]["axes"]["wgth"] = 650.into();
        assert!(parse(&v.to_string()).is_err(), "a misspelt axis");
        let mut v: serde_json::Value = serde_json::from_str(json).unwrap();
        v["features"]["text"] = "not a list".into();
        assert!(parse(&v.to_string()).is_err());
    }

    #[test]
    fn the_generated_preload_flags_are_the_builds_preload_lists() {
        for (name, json) in SETS {
            let set = parse(json).unwrap();
            for f in &set.generated.files {
                let build = set
                    .build
                    .iter()
                    .find(|b| f.name == format!("{}-{}.woff2", b.stem, f.subset))
                    .unwrap_or_else(|| panic!("{name}: {} has no build", f.name));
                assert_eq!(f.family, build.family, "{}", f.name);
                assert_eq!(
                    f.preload,
                    build.preload.contains(&f.subset),
                    "{name}: {} preload flag is stale: rerun scripts/subset-fonts",
                    f.name
                );
            }
        }
    }

    #[test]
    fn every_fallback_family_is_named_in_a_stack() {
        for (name, json) in SETS {
            let set = parse(json).unwrap();
            let stacks = format!(
                "{} {} {} {}",
                set.stack.text,
                set.stack.display,
                set.stack.mono,
                set.stack.label.as_deref().unwrap_or("")
            );
            for fam in &set.generated.families {
                if let Some(fb) = &fam.fallback {
                    assert!(stacks.contains(fb.as_str()), "{name}: {fb} is in no stack");
                }
            }
        }
    }
}
