//! The header logo: the `site_logo` and `site_logo_dark` settings (same value rule as
//! `site_icon`, `site_image_ok`) and the pixel size recorded beside each. The size is what
//! lets a theme print `width`/`height`, so nothing moves when the picture arrives; it is
//! written by the settings API, never by hand, and names the value it was read from, so a
//! record left behind by another value is ignored.

/// The logo, then the one for dark color schemes.
pub const LOGO_SETTINGS: [&str; 2] = ["site_logo", "site_logo_dark"];
/// The recorded size of each, in [`LOGO_SETTINGS`] order: a JSON string `"<w>x<h> <value>"`.
pub const LOGO_SIZE_SETTINGS: [&str; 2] = ["site_logo_size", "site_logo_dark_size"];
/// The types an uploaded logo may be. An https address is not checked: nothing is fetched.
pub const LOGO_MIMES: [&str; 4] = ["image/svg+xml", "image/png", "image/webp", "image/jpeg"];
/// How much of an SVG is read for its size: the root tag is at the top of the file.
pub const SVG_HEAD_BYTES: u64 = 64 * 1024;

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

/// The size an SVG states on its root element: `width` and `height` in pixels, else the
/// `viewBox`. Only the ratio matters (themes set the height), so fractions are kept as
/// hundredths. `None` when the file states neither. Bytes and whole numbers on purpose: the
/// text and float routines cost the Worker about 4 KB.
#[must_use]
pub fn svg_size(head: &[u8]) -> Option<(u32, u32)> {
    let tag = root_tag(head)?;
    let length = |name: &[u8]| {
        let v = attribute(tag, name)?.trim_ascii();
        hundredths(v.strip_suffix(b"px").unwrap_or(v))
    };
    let (w, h) = if let (Some(w), Some(h)) = (length(b"width"), length(b"height")) {
        (w, h)
    } else {
        let mut parts = attribute(tag, b"viewBox")?
            .split(|b| b.is_ascii_whitespace() || *b == b',')
            .filter(|p| !p.is_empty())
            .skip(2);
        (hundredths(parts.next()?)?, hundredths(parts.next()?)?)
    };
    let unit = if w % 100 == 0 && h % 100 == 0 { 100 } else { 1 };
    Some((pixels(w / unit)?, pixels(h / unit)?))
}

/// A plain positive decimal, times 100 and rounded; `None` for anything else.
fn hundredths(v: &[u8]) -> Option<u64> {
    let (mut n, mut after) = (0_u64, None);
    for &b in v {
        match b {
            b'0'..=b'9' => {
                let digit = u64::from(b - b'0');
                match after {
                    None => n = n.saturating_mul(10).saturating_add(digit * 100),
                    Some(0) => n = n.saturating_add(digit * 10),
                    Some(1) => n = n.saturating_add(digit),
                    Some(2) => n = n.saturating_add(u64::from(digit >= 5)),
                    Some(_) => {}
                }
                after = after.map(|a: u8| a.saturating_add(1));
            }
            b'.' if after.is_none() => after = Some(0),
            _ => return None,
        }
    }
    (n > 0).then_some(n)
}

fn pixels(v: u64) -> Option<u32> {
    u32::try_from(v)
        .ok()
        .filter(|n| (1..=1_000_000).contains(n))
}

/// The inside of the first `<svg ...>` tag that is not inside a comment.
fn root_tag(mut rest: &[u8]) -> Option<&[u8]> {
    while !rest.is_empty() {
        if rest.starts_with(b"<!--") {
            let end = rest.windows(3).position(|w| w == b"-->")?;
            rest = &rest[end + 3..];
        } else if let Some(tag) = rest.strip_prefix(b"<svg")
            && tag
                .first()
                .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>')
        {
            let mut quote = 0;
            let end = tag.iter().position(|&b| {
                if quote == 0 && (b == b'"' || b == b'\'') {
                    quote = b;
                } else if b == quote {
                    quote = 0;
                }
                quote == 0 && b == b'>'
            })?;
            return Some(&tag[..end]);
        } else {
            rest = &rest[1..];
        }
    }
    None
}

/// The value of attribute `name` in `tag`: a walk over `name="value"` pairs, so only a whole
/// name matches (`width`, not `stroke-width`) and nothing inside another value does.
fn attribute<'t>(mut tag: &'t [u8], name: &[u8]) -> Option<&'t [u8]> {
    loop {
        let eq = tag.iter().position(|b| *b == b'=')?;
        let found = tag[..eq].trim_ascii();
        let value = tag[eq + 1..].trim_ascii_start();
        let (&quote, value) = value.split_first()?;
        if quote != b'"' && quote != b'\'' {
            return None;
        }
        let end = value.iter().position(|b| *b == quote)?;
        if found == name {
            return Some(&value[..end]);
        }
        tag = &value[end + 1..];
    }
}

#[cfg(test)]
mod tests {
    use super::{media_id, recorded_size, size_record, svg_size};

    #[test]
    fn an_svg_states_its_size_in_width_and_height_or_the_view_box() {
        for (svg, want) in [
            (r#"<svg width="240" height="60">"#, Some((240, 60))),
            (
                r#"<?xml version="1.0"?><!-- <svg width="1"> --><svg viewBox="0 0 512 128">"#,
                Some((512, 128)),
            ),
            // Units other than px say nothing about the ratio's pixels: the viewBox does.
            (
                r#"<svg width="100%" height="100%" viewBox="0,0,300,100">"#,
                Some((300, 100)),
            ),
            (
                r#"<svg stroke-width="3" width='120px' height='40px'>"#,
                Some((120, 40)),
            ),
            // Fractions keep their ratio.
            (r#"<svg viewBox="0 0 24.5 6">"#, Some((2450, 600))),
            (
                r#"<svg title="a > b" width="200" height="100">"#,
                Some((200, 100)),
            ),
            (r#"<svg xmlns="x">"#, None),
            (r#"<svg width="0" height="60">"#, None),
            (r#"<svgx width="10" height="10">"#, None),
            (r#"<svg width="240" height="60""#, None),
            ("not an image", None),
        ] {
            assert_eq!(svg_size(svg.as_bytes()), want, "{svg}");
        }
    }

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
