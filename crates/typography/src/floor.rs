//! The readability floor: warnings, never refusals. Only the data and the computation live
//! here; `blog theme check` prints them in a later change. A finding is a code and named
//! values; its words are locale keys (`typography.finding.<code>.what` and `.fix`).

use crate::profile::Profile;
use crate::set::Recommend;
use crate::size::num;
use plumblog_i18n::{Key, key};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingCode {
    SizeOutOfRange,
    LeadingOutOfRange,
    MeasureOutOfRange,
    /// The set has no subset for the page language.
    NoScript,
    /// The set ships a text face with no metric-matched fallback.
    NoMetricFallback,
    /// A level 0 theme without its four values.
    Level0Incomplete,
}

impl FindingCode {
    /// The stable id agents and tests match on.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::SizeOutOfRange => "size_out_of_range",
            Self::LeadingOutOfRange => "leading_out_of_range",
            Self::MeasureOutOfRange => "measure_out_of_range",
            Self::NoScript => "no_script",
            Self::NoMetricFallback => "no_metric_fallback",
            Self::Level0Incomplete => "level0_incomplete",
        }
    }

    /// `(what is wrong, how to fix it)`.
    #[must_use]
    pub fn keys(self) -> (Key, Key) {
        match self {
            Self::SizeOutOfRange => (
                key!("typography.finding.size_out_of_range.what"),
                key!("typography.finding.size_out_of_range.fix"),
            ),
            Self::LeadingOutOfRange => (
                key!("typography.finding.leading_out_of_range.what"),
                key!("typography.finding.leading_out_of_range.fix"),
            ),
            Self::MeasureOutOfRange => (
                key!("typography.finding.measure_out_of_range.what"),
                key!("typography.finding.measure_out_of_range.fix"),
            ),
            Self::NoScript => (
                key!("typography.finding.no_script.what"),
                key!("typography.finding.no_script.fix"),
            ),
            Self::NoMetricFallback => (
                key!("typography.finding.no_metric_fallback.what"),
                key!("typography.finding.no_metric_fallback.fix"),
            ),
            Self::Level0Incomplete => (
                key!("typography.finding.level0_incomplete.what"),
                key!("typography.finding.level0_incomplete.fix"),
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub code: FindingCode,
    /// The `{placeholders}` of both messages and their values.
    pub params: BTreeMap<&'static str, String>,
}

fn finding(code: FindingCode, params: &[(&'static str, String)]) -> Finding {
    Finding {
        code,
        params: params.iter().cloned().collect(),
    }
}

/// Average glyph width in em when a set has no measurement (a system stack): Latin text in
/// most sans fonts sits near this.
const DEFAULT_AVG_WIDTH: f64 = 0.5;
/// Below this a phone reader squints, whatever the font.
pub const MIN_BODY_PX: f64 = 16.0;

/// Characters per line a column of `measure_em` holds, from the set's average glyph width.
#[must_use]
pub fn measure_chars(measure_em: f64, avg_width: Option<f64>) -> f64 {
    measure_em / avg_width.unwrap_or(DEFAULT_AVG_WIDTH)
}

/// What the floor needs besides the profile.
pub(crate) struct Facts<'a> {
    pub(crate) rec: &'a Recommend,
    pub(crate) lang: &'a str,
    /// A subset the page language needs that the set does not carry.
    pub(crate) missing_subset: Option<&'a str>,
    /// The text family, when the set ships it without a metric-matched fallback.
    pub(crate) no_fallback: Option<&'a str>,
    pub(crate) avg_width: Option<f64>,
}

pub(crate) fn check(profile: &Profile, facts: &Facts<'_>) -> Vec<Finding> {
    let rec = facts.rec;
    let mut out = Vec::new();
    let (lo, hi) = (profile.size.min_px, profile.size.max_px);
    if lo < MIN_BODY_PX.max(rec.size_px[0]) || hi > rec.size_px[1] {
        out.push(finding(
            FindingCode::SizeOutOfRange,
            &[
                ("min", num(lo)),
                ("max", num(hi)),
                ("rec_min", num(rec.size_px[0])),
                ("rec_max", num(rec.size_px[1])),
                ("floor", num(MIN_BODY_PX)),
            ],
        ));
    }
    if profile.leading < rec.leading[0] || profile.leading > rec.leading[1] {
        out.push(finding(
            FindingCode::LeadingOutOfRange,
            &[
                ("value", num(profile.leading)),
                ("rec_min", num(rec.leading[0])),
                ("rec_max", num(rec.leading[1])),
            ],
        ));
    }
    let chars = measure_chars(profile.measure_em, facts.avg_width);
    if chars < rec.measure_chars[0] || chars > rec.measure_chars[1] {
        out.push(finding(
            FindingCode::MeasureOutOfRange,
            &[
                ("chars", format!("{chars:.0}")),
                ("rec_min", num(rec.measure_chars[0])),
                ("rec_max", num(rec.measure_chars[1])),
            ],
        ));
    }
    if let Some(subset) = facts.missing_subset {
        out.push(finding(
            FindingCode::NoScript,
            &[
                ("lang", facts.lang.to_owned()),
                ("subset", subset.to_owned()),
            ],
        ));
    }
    if let Some(family) = facts.no_fallback {
        out.push(finding(
            FindingCode::NoMetricFallback,
            &[("family", family.to_owned())],
        ));
    }
    out
}

pub(crate) fn level0_incomplete(missing: &[&str]) -> Finding {
    finding(
        FindingCode::Level0Incomplete,
        &[("missing", missing.join(", "))],
    )
}
