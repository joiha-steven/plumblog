//! The fluid body size, in one model for the core and for overrides: `min_px` up to a viewport
//! width `min_at`, a straight ramp to `max_px` at `max_at`, then flat. The core's own clamp in
//! `text.css` is read into the same four numbers, so a profile's `px_at` is what the reader
//! gets at any width.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ramp {
    pub min_px: f64,
    pub max_px: f64,
    /// Viewport width (px) at and below which the size is `min_px`.
    pub min_at: f64,
    /// Viewport width (px) at and above which the size is `max_px`.
    pub max_at: f64,
}

/// Trailing zeros dropped: the reader inlines this under a hard byte cap.
pub(crate) fn num(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

impl Ramp {
    /// The body size in px at a viewport `width` in px.
    #[must_use]
    pub fn px_at(&self, width: f64) -> f64 {
        if self.max_at <= self.min_at {
            return self.min_px;
        }
        let t = ((width - self.min_at) / (self.max_at - self.min_at)).clamp(0.0, 1.0);
        self.min_px + (self.max_px - self.min_px) * t
    }

    /// Whether the ramp can be drawn: sizes in order, widths in order.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.min_px > 0.0
            && self.max_px >= self.min_px
            && ((self.max_px - self.min_px).abs() < f64::EPSILON || self.max_at > self.min_at)
            && self.min_at >= 0.0
    }

    pub(crate) fn same_as(&self, other: &Self) -> bool {
        let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
        close(self.min_px, other.min_px)
            && close(self.max_px, other.max_px)
            && close(self.min_at, other.min_at)
            && close(self.max_at, other.max_at)
    }

    /// The CSS value: a plain length when flat, else `clamp(min, base + slope vw, max)`.
    #[must_use]
    pub fn css(&self) -> String {
        if (self.max_px - self.min_px).abs() < f64::EPSILON {
            return format!("{}rem", num(self.min_px / 16.0));
        }
        let slope = (self.max_px - self.min_px) / (self.max_at - self.min_at) * 100.0;
        let base = self.min_px - slope * self.min_at / 100.0;
        format!(
            "clamp({}rem,calc({}rem + {}vw),{}rem)",
            num(self.min_px / 16.0),
            num(base / 16.0),
            num(slope),
            num(self.max_px / 16.0)
        )
    }
}
