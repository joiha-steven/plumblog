//! The header logo: the `site_logo` and `site_logo_dark` settings (same value rule as
//! `site_icon`, `site_image_ok`) and the pixel size recorded beside each picture. The size is
//! what lets a theme print `width`/`height`; an SVG has none here (reading it cost the Worker
//! 1.9 KB, and a theme that fixes the height moves nothing without it). It is written by the settings API, never by hand, and names the value it was read from, so a
//! record left behind by another value is ignored.

/// The logo, then the one for dark color schemes.
pub const LOGO_SETTINGS: [&str; 2] = ["site_logo", "site_logo_dark"];
/// The recorded size of each, in [`LOGO_SETTINGS`] order: a JSON string `"<w>x<h> <value>"`.
pub const LOGO_SIZE_SETTINGS: [&str; 2] = ["site_logo_size", "site_logo_dark_size"];
/// The types an uploaded logo may be. An https address is not checked: nothing is fetched.
pub const LOGO_MIMES: [&str; 4] = ["image/svg+xml", "image/png", "image/webp", "image/jpeg"];

/// The media id of a `/media/<id>` or `/media/<id>/<name>` value.
#[must_use]
pub fn media_id(value: &str) -> Option<i64> {
    let rest = value.strip_prefix("/media/")?;
    let id = rest.split(['/', '?', '#']).next()?;
    id.parse().ok().filter(|n| *n > 0)
}

/// The record stored under a [`LOGO_SIZE_SETTINGS`] key.
#[must_use]
pub fn size_record(value: &str, (w, h): (u32, u32)) -> String {
    format!("{w}x{h} {value}")
}

/// The size in `record` when it was read from `value`.
#[must_use]
pub fn recorded_size(record: &str, value: &str) -> Option<(u32, u32)> {
    let (size, of) = record.split_once(' ')?;
    let (w, h) = size.split_once('x')?;
    let (w, h) = (w.parse().ok()?, h.parse().ok()?);
    (of == value && w > 0 && h > 0).then_some((w, h))
}

#[cfg(test)]
mod tests {
    use super::{media_id, recorded_size, size_record};

    #[test]
    fn a_record_counts_only_for_the_value_it_was_read_from() {
        let r = size_record("/media/3/a.svg", (240, 60));
        assert_eq!(recorded_size(&r, "/media/3/a.svg"), Some((240, 60)));
        assert_eq!(recorded_size(&r, "/media/4/a.svg"), None);
        for bad in ["", "240x60", "x /media/3/a.svg", "0x0 /media/3/a.svg"] {
            assert_eq!(recorded_size(bad, "/media/3/a.svg"), None, "{bad}");
        }
    }

    #[test]
    fn a_media_path_names_its_item() {
        assert_eq!(media_id("/media/12/logo.svg"), Some(12));
        assert_eq!(media_id("/media/12"), Some(12));
        for no in [
            "/media/a.png",
            "/media/-1/a.png",
            "https://x.test/media/1/a",
        ] {
            assert_eq!(media_id(no), None, "{no}");
        }
    }
}
