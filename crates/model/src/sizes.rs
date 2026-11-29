//! Which sizes (variants) an image gets, and whether a stored one lacks any. The admin makes
//! them in the browser; the Worker never encodes (10 ms CPU), so it only judges. Pure; the
//! admin keeps a TypeScript copy (`web/admin/src/encode/plan.ts`, `media/logic.ts`) that
//! `tests/sizes-cases.json` pins to this one.

/// Variant widths, in pixels (docs/ARCHITECTURE.md, Images).
pub const WIDTHS: [i64; 4] = [480, 960, 1600, 2400];

/// The image types a size is made in.
pub const VARIANT_MIMES: [&str; 2] = ["image/avif", "image/webp"];

/// The code of the `notices` entry (and the system log kind) for a published post whose media
/// lacks sizes: the save is never refused, the writer is told.
pub const NOTICE_MISSING_SIZES: &str = "media.missing_sizes";

/// An original this much wider than the largest step under it also gets a copy at its own
/// width. Compared as `f64`, exactly as the TypeScript does, so both agree on every boundary.
const OWN_WIDTH_GAIN: f64 = 1.1;

/// Widths to make for an image `width` pixels wide: the listed ones that do not exceed it, and
/// the image's own width when it is narrower than all of them or at least `OWN_WIDTH_GAIN`
/// past the step under it (and there is a step above). Never upscaled.
#[must_use]
pub fn pick_widths(width: i64) -> Vec<i64> {
    if width < 1 {
        return Vec::new();
    }
    let fit: Vec<i64> = WIDTHS.iter().copied().filter(|&w| w <= width).collect();
    let Some(&below) = fit.last() else {
        return vec![width];
    };
    let has_above = fit.len() < WIDTHS.len();
    // Sides are far under i32::MAX, so the conversion is exact.
    let f = |n: i64| f64::from(i32::try_from(n).unwrap_or(i32::MAX));
    if has_above && f(width) >= f(below) * OWN_WIDTH_GAIN {
        let mut out = fit;
        out.push(width);
        out
    } else {
        fit
    }
}

/// One stored size, as much of it as the rule reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stored<'a> {
    pub mime: &'a str,
    pub width: i64,
    /// `None` when the entry has no height (older rows).
    pub height: Option<i64>,
}

/// Whether an item `width` x `height` lacks sizes: none stored, or any expected
/// (type, width) pair missing for AVIF and WebP. A JPEG or AVIF may be stored in header order
/// while the encoder works in display order (EXIF turn); a stored size whose shape matches the
/// quarter-turned item says so, and the expected widths are then those of the turned width.
#[must_use]
pub fn lacks_sizes(width: i64, height: i64, stored: &[Stored<'_>]) -> bool {
    if stored.is_empty() {
        return true;
    }
    let fits = |v: &Stored<'_>, w: i64, h: i64| {
        v.height.is_some_and(|vh| (vh * w - v.width * h).abs() <= w)
    };
    let turned = stored
        .iter()
        .any(|v| !fits(v, width, height) && fits(v, height, width));
    let own = if turned { height } else { width };
    pick_widths(own).iter().any(|&w| {
        VARIANT_MIMES
            .iter()
            .any(|m| !stored.iter().any(|v| v.mime == *m && v.width == w))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kv(v: &serde_json::Value, k: &str) -> i64 {
        v[k].as_i64().unwrap()
    }

    /// The cases the admin's node tests run too (tools/admin-test/media-backfill.test.mjs).
    #[test]
    fn shared_cases() {
        let all: serde_json::Value =
            serde_json::from_str(include_str!("../tests/sizes-cases.json")).unwrap();
        assert_eq!(
            all["widths"]
                .as_array()
                .unwrap()
                .iter()
                .map(|w| w.as_i64().unwrap())
                .collect::<Vec<_>>(),
            WIDTHS
        );
        for c in all["cases"].as_array().unwrap() {
            let name = c["name"].as_str().unwrap();
            let (w, h) = (kv(c, "width"), kv(c, "height"));
            let want: Vec<i64> = c["expected_widths"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_i64().unwrap())
                .collect();
            assert_eq!(pick_widths(w), want, "{name}: widths");
            let stored: Vec<Stored> = c["variants"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| Stored {
                    mime: v["mime"].as_str().unwrap(),
                    width: kv(v, "width"),
                    height: v["height"].as_i64(),
                })
                .collect();
            assert_eq!(
                lacks_sizes(w, h, &stored),
                c["lacks"].as_bool().unwrap(),
                "{name}: lacks"
            );
        }
    }

    #[test]
    fn nothing_is_made_from_nothing() {
        assert!(pick_widths(0).is_empty());
        assert!(pick_widths(-5).is_empty());
    }
}
