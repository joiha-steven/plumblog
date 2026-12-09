//! A font set as data: what `typography/sets/<name>.toml` (hand-written) and
//! `<name>.gen.toml` (written by `scripts/subset-fonts`) say, read from the JSON that
//! `build.rs` made of them.

use serde::Deserialize;
use std::collections::BTreeMap;

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

#[derive(Debug, Deserialize)]
pub(crate) struct Set {
    pub(crate) label: String,
    pub(crate) recommend: Recommend,
    pub(crate) stack: Stack,
    pub(crate) tokens: SetTokens,
    pub(crate) scripts: Scripts,
    pub(crate) preload: Preload,
    #[serde(default)]
    pub(crate) generated: Generated,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Recommend {
    pub(crate) size_px: [f64; 2],
    pub(crate) leading: [f64; 2],
    pub(crate) measure_chars: [f64; 2],
}

#[derive(Debug, Deserialize)]
pub(crate) struct Stack {
    pub(crate) text: String,
    pub(crate) display: String,
    pub(crate) mono: String,
    #[serde(default)]
    pub(crate) fallback_family: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SetTokens {
    pub(crate) track: String,
    pub(crate) h2_track: String,
    pub(crate) h3_track: String,
    pub(crate) strong: u32,
    pub(crate) head: u32,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Scripts {
    pub(crate) covers: Vec<String>,
    #[serde(default)]
    pub(crate) by_lang: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Preload {
    #[serde(default)]
    pub(crate) base: Vec<String>,
    #[serde(default)]
    pub(crate) by_lang: BTreeMap<String, Vec<String>>,
}

/// Written by `scripts/subset-fonts`; absent for a set with no files.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct Generated {
    #[serde(default, rename = "file")]
    pub(crate) files: Vec<GenFile>,
    #[serde(default)]
    pub(crate) metrics: Option<Metrics>,
    #[serde(default)]
    pub(crate) fallback: Option<GenFallback>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct GenFile {
    pub(crate) name: String,
    pub(crate) family: String,
    pub(crate) style: String,
    pub(crate) weight: String,
    pub(crate) subset: String,
    pub(crate) ranges: String,
}

/// Measured on the set's text face (font units; `avg_width` in em).
#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
pub struct Metrics {
    pub units_per_em: u32,
    pub ascent: i32,
    pub descent: i32,
    pub line_gap: i32,
    pub x_height: i32,
    pub avg_width: f64,
}

/// The metric-matched local fallback face; the strings are percentages, ready for CSS.
#[derive(Debug, Deserialize)]
pub(crate) struct GenFallback {
    pub(crate) local: Vec<String>,
    pub(crate) size_adjust: String,
    pub(crate) ascent_override: String,
    pub(crate) descent_override: String,
    pub(crate) line_gap_override: String,
}

/// The names of the sets this core ships.
#[must_use]
pub fn set_names() -> Vec<&'static str> {
    SETS.iter().map(|(n, _)| *n).collect()
}

pub(crate) fn load(name: &str) -> Option<Set> {
    let (_, json) = SETS.iter().find(|(n, _)| *n == name)?;
    // Embedded at build time from files the repo's tests parse: a failure here is a bug.
    Some(serde_json::from_str(json).unwrap_or_else(|e| panic!("font set {name}: {e}")))
}

/// The display name of a set, for the admin's picker.
#[must_use]
pub fn set_label(name: &str) -> Option<String> {
    load(name).map(|s| s.label)
}

/// A set's data as JSON, hand-written part and generated part together: what
/// `scripts/subset-fonts` reads, so the script never needs a TOML parser.
#[must_use]
pub fn set_json(name: &str) -> Option<&'static str> {
    SETS.iter().find(|(n, _)| *n == name).map(|(_, j)| *j)
}
