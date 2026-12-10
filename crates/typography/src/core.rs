//! The core defaults: what the `text` sheet gives every value nobody overrides. Read from
//! `typography/sheets/text.css` by `build.rs`, never copied by hand.

use crate::profile::{Elements, Families, Profile, Track, Weights};
use crate::size::Ramp;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Core {
    font: String,
    mono: String,
    size: Ramp,
    leading: f64,
    measure_em: f64,
    track: String,
    h2_track: String,
    h3_track: String,
    strong: u32,
    head: u32,
    elements: Elements,
}

/// The profile of a page that sets nothing: the text sheet's own values.
///
/// # Panics
/// Never at run time: the data is produced and checked by the build script.
#[must_use]
pub fn core_profile() -> Profile {
    let c: Core = serde_json::from_str(crate::set::CORE).expect("core defaults are valid");
    Profile {
        level: 0,
        font_set: None,
        families: Families {
            text: c.font.clone(),
            // The sheet says `--ty-head-font: var(--ty-font)`: headings follow the text font.
            head: c.font,
            mono: c.mono,
        },
        size: c.size,
        leading: c.leading,
        measure_em: c.measure_em,
        track: Track {
            body: c.track,
            h2: c.h2_track,
            h3: c.h3_track,
        },
        weights: Weights {
            strong: c.strong,
            head: c.head,
        },
        elements: c.elements,
        faces: Vec::new(),
        metrics: BTreeMap::new(),
        script_fonts: BTreeMap::new(),
    }
}
