//! What a theme says about its typography: the `[typography]` table of `theme.toml`.

use crate::Error;
use serde::Deserialize;

/// The newest engine this core runs. A theme that asks for a later one is told so, never
/// half-served: [`Error::UnsupportedEngine`].
pub const ENGINE_VERSION: u32 = 1;
/// The version of the level 0 contract (`level0 = 1`): which four values a theme declares.
pub const LEVEL0_VERSION: u32 = 1;

/// Level 0 (`level0 = 1`, or nothing at all): the theme styles itself and declares `font`,
/// `size`, `leading` and `measure` so the editor can match it. Level 1 and up (`engine = 1`,
/// `font_set`): the set owns the fonts; the other keys override its values. Mixing the two is
/// an error, as is any key the level does not read.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
    /// Engine version, from 1. Absent: level 0.
    #[serde(default)]
    pub engine: Option<u32>,
    /// Level 0 contract version; the contract has only version 1.
    #[serde(default)]
    pub level0: Option<u32>,
    #[serde(default)]
    pub font_set: Option<String>,
    /// Body font stack (CSS `font-family`). Level 0 only: a set owns it from level 1.
    #[serde(default)]
    pub font: Option<String>,
    /// Body size in px: `[min, max]`.
    #[serde(default)]
    pub size: Option<[f64; 2]>,
    /// The viewport widths in px where the size is at its min and reaches its max,
    /// `[min_at, max_at]`; the core's own ramp when absent.
    #[serde(default)]
    pub size_ramp: Option<[f64; 2]>,
    /// Line height, unitless.
    #[serde(default)]
    pub leading: Option<f64>,
    /// Text column width in body-size units (em); 32 is about 66 characters in Inter.
    #[serde(default)]
    pub measure: Option<f64>,
    /// Letter-spacing overrides, CSS lengths (`-.011em`).
    #[serde(default)]
    pub track: Option<String>,
    #[serde(default)]
    pub h2_track: Option<String>,
    #[serde(default)]
    pub h3_track: Option<String>,
    #[serde(default)]
    pub strong: Option<u32>,
    #[serde(default)]
    pub head: Option<u32>,
    /// h2 size in body sizes (`1.45`).
    #[serde(default)]
    pub h2_size: Option<f64>,
    /// `normal` or `italic`.
    #[serde(default)]
    pub h3_style: Option<String>,
    #[serde(default)]
    pub h3_weight: Option<u32>,
    /// `text` or `head`.
    #[serde(default)]
    pub h3_font: Option<String>,
    /// `text` or `head`.
    #[serde(default)]
    pub quote_font: Option<String>,
    /// `normal` or `italic`.
    #[serde(default)]
    pub quote_style: Option<String>,
    #[serde(default)]
    pub quote_weight: Option<u32>,
    /// Quote size in px: `[min, max]`, over `quote_size_ramp` (the body's widths when absent).
    #[serde(default)]
    pub quote_size: Option<[f64; 2]>,
    #[serde(default)]
    pub quote_size_ramp: Option<[f64; 2]>,
    /// Quote line height, unitless.
    #[serde(default)]
    pub quote_lh: Option<f64>,
    /// `text`, `head` or `label` (the set's label stack).
    #[serde(default)]
    pub caption_font: Option<String>,
    /// `normal` or `italic`.
    #[serde(default)]
    pub caption_style: Option<String>,
}

impl Declaration {
    /// 0 without the engine, 1 with a font set. Call [`Declaration::validate`] first.
    #[must_use]
    pub fn level(&self) -> u8 {
        u8::from(self.engine.is_some())
    }

    /// Refuses a declaration that mixes levels, names a version the core does not know, or sets
    /// a key its level does not read.
    ///
    /// # Errors
    /// The first problem found, as an [`Error`] with a locale key.
    pub fn validate(&self) -> Result<(), Error> {
        match (self.engine, self.level0) {
            (Some(_), Some(_)) => return Err(Error::BothLevels),
            (Some(0), None) => return Err(Error::BadEngine),
            (Some(v), None) if v > ENGINE_VERSION => return Err(Error::UnsupportedEngine(v)),
            (None, Some(v)) if v != LEVEL0_VERSION => return Err(Error::UnsupportedLevel0(v)),
            _ => {}
        }
        if self.engine.is_some() {
            if self.font.is_some() {
                return Err(Error::FontAtLevel1);
            }
            if self.font_set.is_none() {
                return Err(Error::NoSet);
            }
        } else {
            if self.font_set.is_some() {
                return Err(Error::SetWithoutEngine);
            }
            // An empty declaration is "nothing"; declaring any value states its contract version.
            let declares = self.font.is_some()
                || self.size.is_some()
                || self.size_ramp.is_some()
                || self.leading.is_some()
                || self.measure.is_some();
            if declares && self.level0.is_none() {
                return Err(Error::Level0Unversioned);
            }
            let own = [
                ("track", self.track.is_some()),
                ("h2_track", self.h2_track.is_some()),
                ("h3_track", self.h3_track.is_some()),
                ("strong", self.strong.is_some()),
                ("head", self.head.is_some()),
                ("h2_size", self.h2_size.is_some()),
                ("h3_style", self.h3_style.is_some()),
                ("h3_weight", self.h3_weight.is_some()),
                ("h3_font", self.h3_font.is_some()),
                ("quote_font", self.quote_font.is_some()),
                ("quote_style", self.quote_style.is_some()),
                ("quote_weight", self.quote_weight.is_some()),
                ("quote_size", self.quote_size.is_some()),
                ("quote_size_ramp", self.quote_size_ramp.is_some()),
                ("quote_lh", self.quote_lh.is_some()),
                ("caption_font", self.caption_font.is_some()),
                ("caption_style", self.caption_style.is_some()),
            ];
            if let Some((name, _)) = own.iter().find(|(_, set)| *set) {
                return Err(Error::Level0Field(name));
            }
        }
        Ok(())
    }
}
