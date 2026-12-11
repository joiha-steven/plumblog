//! A declaration the engine refuses. Each error is a locale key (`typography.error.*`) and
//! named values for its message; the engine writes no user-facing text.

use plumblog_i18n::{Key, key};
use std::fmt;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// `font_set` names a set this core does not ship.
    UnknownSet(String),
    /// `engine` is newer than [`crate::ENGINE_VERSION`].
    UnsupportedEngine(u32),
    /// `level0` is not a version of the level 0 contract this core knows.
    UnsupportedLevel0(u32),
    /// `engine = 0`: level 0 is `level0 = 1`, not an engine version.
    BadEngine,
    /// The engine is on but `font_set` is missing.
    NoSet,
    /// `font_set` without `engine`.
    SetWithoutEngine,
    /// Both `engine` and `level0`.
    BothLevels,
    /// `font` at level 1 and up: the set owns the fonts.
    FontAtLevel1,
    /// Level 0 values without `level0 = <version>`.
    Level0Unversioned,
    /// A key level 0 does not read.
    Level0Field(&'static str),
    /// A `size` or `size_ramp` that cannot be drawn.
    BadSize,
    /// An element key (`h2_size`, `h3_*`, `quote_*`, `caption_font`) out of range or not a known word.
    BadElement(&'static str),
    /// A `[typography.styles.<option>.<value>]` table for a choice the theme does not offer.
    StyleNotOffered(String),
    /// Style tables with a theme `[typography]` that does not run the engine.
    StylesNeedEngine,
    /// Style tables for more than one option: only one option can carry style type.
    OneStyleOption,
}

impl Error {
    /// The locale key of the message.
    #[must_use]
    pub fn key(&self) -> Key {
        match self {
            Self::UnknownSet(_) => key!("typography.error.unknown_set"),
            Self::UnsupportedEngine(_) => key!("typography.error.unsupported_engine"),
            Self::UnsupportedLevel0(_) => key!("typography.error.unsupported_level0"),
            Self::BadEngine => key!("typography.error.bad_engine"),
            Self::NoSet => key!("typography.error.no_set"),
            Self::SetWithoutEngine => key!("typography.error.set_without_engine"),
            Self::BothLevels => key!("typography.error.both_levels"),
            Self::FontAtLevel1 => key!("typography.error.font_at_level1"),
            Self::Level0Unversioned => key!("typography.error.level0_unversioned"),
            Self::Level0Field(_) => key!("typography.error.level0_field"),
            Self::BadSize => key!("typography.error.bad_size"),
            Self::BadElement(_) => key!("typography.error.bad_element"),
            Self::StyleNotOffered(_) => key!("typography.error.style_not_offered"),
            Self::StylesNeedEngine => key!("typography.error.styles_need_engine"),
            Self::OneStyleOption => key!("typography.error.one_style_option"),
        }
    }

    /// The `{placeholders}` of the message and their values.
    #[must_use]
    pub fn params(&self) -> Vec<(&'static str, String)> {
        match self {
            Self::UnknownSet(s) => vec![("set", s.clone())],
            Self::UnsupportedEngine(v) => {
                vec![
                    ("version", v.to_string()),
                    ("newest", crate::ENGINE_VERSION.to_string()),
                ]
            }
            Self::UnsupportedLevel0(v) => vec![("version", v.to_string())],
            Self::Level0Field(f) | Self::BadElement(f) => vec![("field", (*f).to_owned())],
            Self::StyleNotOffered(k) => vec![("style", k.clone())],
            _ => Vec::new(),
        }
    }
}

/// The key and values, for logs and tests; users read the locale text.
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.key().as_str())?;
        for (k, v) in self.params() {
            write!(f, " {k}={v}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Error {}
