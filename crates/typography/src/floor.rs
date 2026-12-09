//! The readability floor: warnings, never refusals. Only the data and the computation live
//! here; `blog theme check` prints them in a later change.

use crate::profile::Profile;
use crate::set::Recommend;
use serde::Serialize;

/// A finding is a warning with a fix. `code` is a stable id (a locale key suffix); `detail`
/// carries the numbers the message shows.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    pub code: &'static str,
    pub detail: String,
    pub fix: &'static str,
}

fn f(code: &'static str, detail: String, fix: &'static str) -> Finding {
    Finding { code, detail, fix }
}

/// Average glyph width in em when a set has no measurement (a system stack): Latin text in
/// most sans fonts sits near this.
const DEFAULT_AVG_WIDTH: f64 = 0.5;
/// Below this a phone reader squints, whatever the font.
const MIN_BODY_PX: f64 = 16.0;

/// Characters per line a column of `measure_em` holds, from the set's average glyph width.
#[must_use]
pub fn measure_chars(measure_em: f64, avg_width: Option<f64>) -> f64 {
    measure_em / avg_width.unwrap_or(DEFAULT_AVG_WIDTH)
}

pub(crate) fn check(
    profile: &Profile,
    rec: &Recommend,
    covers: &[String],
    lang: &str,
    needs_vi: bool,
    has_fallback: bool,
    has_files: bool,
) -> Vec<Finding> {
    let mut out = Vec::new();
    if profile.size_px[0] < MIN_BODY_PX.max(rec.size_px[0]) || profile.size_px[1] > rec.size_px[1] {
        out.push(f(
            "size_out_of_range",
            format!(
                "{}-{} px; recommended {}-{} px, never under {MIN_BODY_PX} px",
                profile.size_px[0], profile.size_px[1], rec.size_px[0], rec.size_px[1]
            ),
            "raise `size` to at least 16 px on a phone and keep it under the recommended top",
        ));
    }
    if profile.leading < rec.leading[0] || profile.leading > rec.leading[1] {
        out.push(f(
            "leading_out_of_range",
            format!(
                "{}; recommended {}-{}",
                profile.leading, rec.leading[0], rec.leading[1]
            ),
            "set `leading` inside the recommended range (stacked Vietnamese marks need room)",
        ));
    }
    let chars = measure_chars(
        profile.measure_em,
        profile.metrics.as_ref().map(|m| m.avg_width),
    );
    if chars < rec.measure_chars[0] || chars > rec.measure_chars[1] {
        out.push(f(
            "measure_out_of_range",
            format!(
                "about {chars:.0} characters; recommended {}-{}",
                rec.measure_chars[0], rec.measure_chars[1]
            ),
            "set `measure` so a line holds 45-80 characters",
        ));
    }
    if needs_vi && !covers.iter().any(|c| c == "vietnamese") {
        out.push(f(
            "no_vietnamese",
            format!("the font set has no Vietnamese subset (page language {lang})"),
            "choose a font set that covers Vietnamese",
        ));
    }
    if has_files && !has_fallback {
        out.push(f(
            "no_metric_fallback",
            "the set ships fonts but no metric-matched fallback".to_owned(),
            "rebuild the set with scripts/subset-fonts so text does not jump when the font loads",
        ));
    }
    out
}
