//! The typography profile: the resolved values as plain data, for the admin editor and the
//! theme check. Serialises to JSON; the admin applies it to the writing column.

use crate::set::Metrics;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Profile {
    pub level: u8,
    pub font_set: Option<String>,
    pub families: Families,
    /// Body size in px at a 375 px and at a 1440 px viewport.
    pub size_px: [f64; 2],
    pub leading: f64,
    /// Column width in body-size units.
    pub measure_em: f64,
    pub track: Track,
    pub weights: Weights,
    /// Every face of the set (files relative to its fonts folder), so the editor can load them.
    pub faces: Vec<ProfileFace>,
    pub metrics: Option<Metrics>,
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

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ProfileFace {
    pub family: String,
    pub style: String,
    pub weight: String,
    pub file: String,
    pub ranges: String,
}
