//! The typography profile: the resolved values as plain data, for the admin editor and the
//! theme check. Serialises to JSON; the admin applies it to the writing column.

use crate::set::Metrics;
use crate::size::Ramp;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Profile {
    pub level: u8,
    pub font_set: Option<String>,
    pub families: Families,
    /// The body size ramp; `size.px_at(width)` is what the reader gets at a viewport width.
    pub size: Ramp,
    pub leading: f64,
    /// Column width in body-size units.
    pub measure_em: f64,
    pub track: Track,
    pub weights: Weights,
    pub elements: Elements,
    /// Every face of the set (files relative to its fonts folder), so the editor can load them.
    pub faces: Vec<ProfileFace>,
    /// Measured metrics by family name (the families the set measures).
    pub metrics: BTreeMap<String, Metrics>,
    /// Language -> the reader's own font families for scripts the set has no subset for (put
    /// them after the set's web fonts).
    pub script_fonts: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Families {
    pub text: String,
    pub head: String,
    pub mono: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Track {
    pub body: String,
    pub h2: String,
    pub h3: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Weights {
    pub strong: u32,
    pub head: u32,
}

/// How a style sets a few elements beyond the body: each is the CSS value the reader's `--ty-*`
/// variable takes (the text sheet's defaults change nothing), so the editor reads the same values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Elements {
    /// `--ty-lg`, the h2 size.
    pub h2_size: String,
    pub h3_style: String,
    pub h3_weight: String,
    pub h3_font: String,
    pub quote_font: String,
    pub quote_style: String,
    pub quote_weight: String,
    pub quote_size: String,
    pub quote_lh: String,
    pub caption_font: String,
    pub caption_style: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ProfileFace {
    pub family: String,
    pub style: String,
    pub weight: String,
    pub file: String,
    pub ranges: String,
}
