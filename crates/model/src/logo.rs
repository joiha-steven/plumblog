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
/// `viewBox`. Only the ratio matters (themes set the height), so fractions are scaled up before
/// rounding. `None` when the file states neither.
#[must_use]
pub fn svg_size(head: &[u8]) -> Option<(u32, u32)> {
    let text = String::from_utf8_lossy(head);
    let tag = root_tag(&text)?;
    let length = |name: &str| {
        let v = attribute(tag, name)?.trim();
        positive(v.strip_suffix("px").unwrap_or(v))
    };
    let (w, h) = if let (Some(w), Some(h)) = (length("width"), length("height")) {
        (w, h)
    } else {
        let mut parts = attribute(tag, "viewBox")?
            .split([' ', ',', '\t', '\n', '\r'])
            .filter(|p| !p.is_empty())
            .skip(2);
        (positive(parts.next()?)?, positive(parts.next()?)?)
    };
    let whole = w.fract() == 0.0 && h.fract() == 0.0;
    let scale = if whole { 1.0 } else { 100.0 };
    Some((pixels(w * scale)?, pixels(h * scale)?))
}

fn positive(v: &str) -> Option<f64> {
    v.trim()
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite() && *n > 0.0)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // range checked
fn pixels(v: f64) -> Option<u32> {
    let v = v.round();
    (1.0..=1_000_000.0).contains(&v).then_some(v as u32)
}

/// The attributes of the first `<svg` element that is not inside a comment.
fn root_tag(text: &str) -> Option<&str> {
    let mut rest = text;
    loop {
        let at = rest.find('<')?;
        rest = &rest[at..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = &comment[comment.find("-->")? + 3..];
            continue;
        }
        if let Some(tag) = rest.strip_prefix("<svg")
            && tag.starts_with(|c: char| c.is_ascii_whitespace() || c == '>')
        {
            let mut quote = None;
            for (i, c) in tag.char_indices() {
                match (quote, c) {
                    (None, '"' | '\'') => quote = Some(c),
                    (Some(q), c) if c == q => quote = None,
                    (None, '>') => return Some(&tag[..i]),
                    _ => {}
                }
            }
            return None;
        }
        rest = &rest[1..];
    }
}

/// The value of attribute `name` in `tag`, whole names only (`width`, not `stroke-width`).
fn attribute<'t>(tag: &'t str, name: &str) -> Option<&'t str> {
    let mut from = 0;
    while let Some(at) = tag[from..].find(name) {
        let start = from + at;
        from = start + name.len();
        if !tag[..start].ends_with(|c: char| c.is_ascii_whitespace()) {
            continue;
        }
        let Some(value) = tag[from..].trim_start().strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start();
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        return value[1..].split(quote).next();
    }
    None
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
