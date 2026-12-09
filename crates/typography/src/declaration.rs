//! What a theme says about its typography: the `[typography]` table of `theme.toml`.

use serde::Deserialize;

/// The newest engine this core runs. A theme that asks for a later one is told so, never
/// half-served: [`crate::Error::UnsupportedEngine`].
pub const ENGINE_VERSION: u32 = 1;

/// Level 0 (no `engine`): the theme styles itself and declares `font`, `size`, `leading` and
/// `measure` so the editor can match it. Level 1 and up: `engine` and `font_set` pick the set,
/// the other keys override its values.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Declaration {
    /// Engine version; absent means level 0.
    #[serde(default)]
    pub engine: Option<u32>,
    #[serde(default)]
    pub font_set: Option<String>,
    /// Body font stack (CSS `font-family`). Level 0 only: a set owns it from level 1.
    #[serde(default)]
    pub font: Option<String>,
    /// Body size in px at a 375 px and at a 1440 px viewport, `[min, max]`.
    #[serde(default)]
    pub size: Option<[f64; 2]>,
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
}

impl Declaration {
    /// 0 without the engine, 1 with a font set, 2 reserved for the layout sheet (not here yet).
    #[must_use]
    pub fn level(&self) -> u8 {
        u8::from(self.engine.is_some())
    }
}
