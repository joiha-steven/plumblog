//! A post's cover as the theme gets it. `src`, `width` and `height` are what the head's
//! `og:image` and `og:image:width/height` print, so they name a format every social site
//! reads; the cover figure's `<picture>` takes AVIF and WebP from `sources`.

use plumblog_render::{Image, ImageSource, safe_file_name};
use plumblog_store::ReaderCover;

use super::warn;
use crate::media::{self, Variant};

/// Original types the networks that read `og:image` all take.
const CARD_MIMES: [&str; 4] = ["image/jpeg", "image/png", "image/webp", "image/gif"];

/// Formats offered in the `<picture>`, best first.
const FORMATS: [&str; 2] = ["image/avif", "image/webp"];

/// File name as the media route knows it (last key segment), safe in a URL path.
fn url_name(key: &str) -> String {
    use std::fmt::Write as _;
    let name = media::last_segment(key);
    let mut out = String::with_capacity(name.len());
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// One `<source>` per format the cover has, each listing all its widths; names that are not
/// one plain URL segment are skipped.
fn sources(id: i64, variants: &[Variant]) -> Vec<ImageSource> {
    FORMATS
        .iter()
        .filter_map(|mime| {
            let mut of: Vec<(i64, &str)> = variants
                .iter()
                .filter(|v| v.mime == *mime && v.width > 0)
                .map(|v| (v.width, media::last_segment(&v.key)))
                .filter(|(_, name)| safe_file_name(name))
                .collect();
            of.sort_by_key(|(w, _)| *w);
            of.dedup_by_key(|(w, _)| *w);
            (!of.is_empty()).then(|| ImageSource {
                mime: (*mime).to_owned(),
                srcset: of
                    .iter()
                    .map(|(w, name)| format!("/media/{id}/{name} {w}w"))
                    .collect::<Vec<_>>()
                    .join(", "),
            })
        })
        .collect()
}

/// The stored sizes; unreadable `variants_json` is logged and the cover is the original alone.
fn stored(c: &ReaderCover) -> Vec<Variant> {
    media::variants(&c.variants_json).unwrap_or_else(|why| {
        warn(&format!(
            "media.variants_unreadable: media {} variants_json: {why}; the cover uses the original",
            c.id.0
        ));
        Vec::new()
    })
}

/// The original when a social network reads its type; else the widest WebP (AVIF and the
/// like are not read everywhere), else the original anyway. `sources` hold the sized files.
pub(super) fn build(c: &ReaderCover) -> Image {
    let all = stored(c);
    let id = c.id.0;
    let webp = if CARD_MIMES.contains(&c.mime.as_str()) {
        None
    } else {
        all.iter()
            .filter(|v| v.mime == "image/webp" && v.width > 0 && v.height > 0)
            .max_by_key(|v| v.width)
    };
    let (name, width, height) = webp.map_or_else(
        || (url_name(&c.r2_key), c.width, c.height),
        |v| (url_name(&v.key), v.width, v.height),
    );
    Image {
        src: format!("/media/{id}/{name}"),
        srcset: None,
        width: u32::try_from(width).unwrap_or(0),
        height: u32::try_from(height).unwrap_or(0),
        alt: c.alt.clone(),
        sources: sources(id, &all),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plumblog_model::MediaId;

    fn cover(mime: &str, variants: &str) -> ReaderCover {
        ReaderCover {
            id: MediaId(7),
            r2_key: "media/7/my photo.png".into(),
            width: 3000,
            height: 1500,
            alt: "alt".into(),
            variants_json: variants.into(),
            mime: mime.into(),
        }
    }

    fn v(name: &str, w: i64, mime: &str) -> String {
        format!(
            r#"{{"key":"media/7/{name}","width":{w},"height":{},"bytes":1,"mime":"{mime}"}}"#,
            w / 2
        )
    }

    fn both() -> String {
        format!(
            "[{},{},{},{},{}]",
            v("a-960.webp", 960, "image/webp"),
            v("a-480.webp", 480, "image/webp"),
            v("a-1600.webp", 1600, "image/webp"),
            v("a-960.avif", 960, "image/avif"),
            v("a-480.avif", 480, "image/avif")
        )
    }

    #[test]
    fn avif_then_webp_sources_with_sorted_widths() {
        let img = build(&cover("image/jpeg", &both()));
        let got: Vec<(&str, &str)> = img
            .sources
            .iter()
            .map(|s| (s.mime.as_str(), s.srcset.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                (
                    "image/avif",
                    "/media/7/a-480.avif 480w, /media/7/a-960.avif 960w"
                ),
                (
                    "image/webp",
                    "/media/7/a-480.webp 480w, /media/7/a-960.webp 960w, /media/7/a-1600.webp 1600w"
                ),
            ]
        );
    }

    #[test]
    fn webp_alone_is_one_source_and_none_is_none() {
        let webp = format!("[{}]", v("a-960.webp", 960, "image/webp"));
        let img = build(&cover("image/jpeg", &webp));
        assert_eq!(img.sources.len(), 1);
        assert_eq!(img.sources[0].mime, "image/webp");
        for json in ["[]", "{}"] {
            assert!(
                build(&cover("image/jpeg", json)).sources.is_empty(),
                "{json}"
            );
        }
    }

    #[test]
    fn bad_json_gives_no_sources_and_is_an_error_to_log() {
        for json in ["not json", r#"{"a":1}"#, r#"[{"key":"k"}]"#] {
            assert!(media::variants(json).is_err(), "{json}");
            let img = build(&cover("image/jpeg", json));
            assert!(img.sources.is_empty(), "{json}");
            assert_eq!(img.src, "/media/7/my%20photo.png");
        }
    }

    #[test]
    fn unsafe_names_are_skipped() {
        let json = format!(
            "[{},{}]",
            v("bad name.webp", 480, "image/webp"),
            v("ok-960.webp", 960, "image/webp")
        );
        let img = build(&cover("image/jpeg", &json));
        assert_eq!(img.sources[0].srcset, "/media/7/ok-960.webp 960w");
    }

    #[test]
    fn card_image_keeps_a_jpeg_original() {
        let img = build(&cover("image/jpeg", &both()));
        assert_eq!(img.src, "/media/7/my%20photo.png");
        assert_eq!((img.width, img.height), (3000, 1500));
    }

    #[test]
    fn card_image_of_an_avif_original_is_the_largest_webp() {
        let img = build(&cover("image/avif", &both()));
        assert_eq!(img.src, "/media/7/a-1600.webp");
        assert_eq!((img.width, img.height), (1600, 800));
        // No WebP at all: the original, as before.
        let avif = format!("[{}]", v("a-960.avif", 960, "image/avif"));
        let img = build(&cover("image/avif", &avif));
        assert_eq!(
            (img.src.as_str(), img.width),
            ("/media/7/my%20photo.png", 3000)
        );
    }
}
