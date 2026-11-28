//! Sizes and responsive sources for body images, applied when a post page is rendered.
//!
//! Done at render time, not on save: variants arrive after a post is saved and imported posts
//! have none, so the stored HTML stays as the Markdown renderer wrote it.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write;

/// One media item a post body uses, as the Worker read it from the store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostImage {
    /// The original's file name (last segment of its storage key).
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub variants: Vec<ImageVariant>,
}

/// A stored size of an image, served at `/media/<id>/<name>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageVariant {
    pub name: String,
    pub mime: String,
    pub width: u32,
}

/// What `sizes` says when a theme sets no `image_sizes`: the image may fill the screen.
pub(crate) const DEFAULT_SIZES: &str = "100vw";

/// What the Markdown renderer ends every image tag with.
const TAIL: &str = " loading=\"lazy\" decoding=\"async\">";
const PREFIX: &str = "<img src=\"/media/";

/// Formats a browser can be offered, best first.
const FORMATS: [&str; 2] = ["image/avif", "image/webp"];

/// `html` with each `<img>` of a known media item sized (`width`, `height`) and, when it has
/// variants, wrapped in a `<picture>`. The first `<img>` of the body, whatever its source, is
/// not lazy: it may be the LCP element; the rest are. A media image that is not rewritten
/// (unknown id, other name) keeps its tag as written.
#[must_use]
pub fn sized<'a>(html: &'a str, media: &BTreeMap<i64, PostImage>, sizes: &str) -> Cow<'a, str> {
    if media.is_empty() || !html.contains(PREFIX) {
        return Cow::Borrowed(html);
    }
    let mut out = String::with_capacity(html.len() + 256);
    let (mut rest, mut first) = (html, true);
    while let Some(at) = rest.find("<img") {
        let (before, tag_on) = rest.split_at(at);
        let Some(end) = tag_on.find('>') else { break };
        out.push_str(before);
        let (tag, after) = tag_on.split_at(end + 1);
        match rewrite(tag, media, sizes, first) {
            Some(new) => out.push_str(&new),
            // A foreign first image is eager too: it is the LCP candidate, not the later ones.
            None if first && !tag.starts_with(PREFIX) && tag.ends_with(TAIL) => {
                out.push_str(&tag[..tag.len() - TAIL.len()]);
                out.push_str(" decoding=\"async\">");
            }
            None => out.push_str(tag),
        }
        first = false;
        rest = after;
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn rewrite(
    tag: &str,
    media: &BTreeMap<i64, PostImage>,
    sizes: &str,
    first: bool,
) -> Option<String> {
    let after_src = tag.strip_prefix(PREFIX)?;
    let (path, attrs) = after_src.split_once('"')?;
    let (id, name) = path.split_once('/')?;
    let key: i64 = id.parse().ok()?;
    let image = media.get(&key).filter(|_| key.to_string() == id)?;
    if name != escaped(&image.name) || image.width == 0 || image.height == 0 {
        return None;
    }
    // Only the exact tail our renderer writes; any other shape is not ours to edit.
    let alt = attrs.strip_suffix(TAIL)?;
    let mut out = String::new();
    let sources = sources(key, image, sizes);
    if !sources.is_empty() {
        out.push_str("<picture>");
        out.push_str(&sources);
    }
    let _ = write!(
        out,
        "<img src=\"/media/{id}/{name}\"{alt} width=\"{}\" height=\"{}\"{} decoding=\"async\">",
        image.width,
        image.height,
        if first { "" } else { " loading=\"lazy\"" },
    );
    if !sources.is_empty() {
        out.push_str("</picture>");
    }
    Some(out)
}

/// One `<source>` per format the image has, each listing all its widths.
fn sources(id: i64, image: &PostImage, sizes: &str) -> String {
    let mut out = String::new();
    for mime in FORMATS {
        let mut of: Vec<&ImageVariant> = image
            .variants
            .iter()
            .filter(|v| v.mime == mime && v.width > 0 && safe(&v.name))
            .collect();
        of.sort_by_key(|v| v.width);
        of.dedup_by_key(|v| v.width);
        if of.is_empty() {
            continue;
        }
        let set: Vec<String> = of
            .iter()
            .map(|v| format!("/media/{id}/{} {}w", v.name, v.width))
            .collect();
        let _ = write!(
            out,
            "<source type=\"{mime}\" srcset=\"{}\" sizes=\"{}\">",
            set.join(", "),
            escaped(sizes),
        );
    }
    out
}

/// A file name that is one URL segment and one `srcset` candidate as written.
#[must_use]
pub fn safe(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

fn escaped(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variant(name: &str, mime: &str, width: u32) -> ImageVariant {
        ImageVariant {
            name: name.into(),
            mime: mime.into(),
            width,
        }
    }

    fn one(variants: Vec<ImageVariant>) -> BTreeMap<i64, PostImage> {
        BTreeMap::from([(
            7,
            PostImage {
                name: "cat.jpg".into(),
                width: 1200,
                height: 800,
                variants,
            },
        )])
    }

    const IMG: &str =
        "<img src=\"/media/7/cat.jpg\" alt=\"A cat\" loading=\"lazy\" decoding=\"async\">";

    #[test]
    fn sizes_an_image_without_variants() {
        let out = sized(IMG, &one(vec![]), "100vw");
        assert_eq!(
            out,
            "<img src=\"/media/7/cat.jpg\" alt=\"A cat\" width=\"1200\" height=\"800\" decoding=\"async\">"
        );
    }

    #[test]
    fn wraps_in_picture_with_both_formats() {
        let m = one(vec![
            variant("960-b.webp", "image/webp", 960),
            variant("960-a.avif", "image/avif", 960),
            variant("480-a.avif", "image/avif", 480),
            variant("480-b.webp", "image/webp", 480),
        ]);
        let out = sized(IMG, &m, "(min-width: 48rem) 46rem, 100vw");
        assert_eq!(
            out,
            "<picture>\
<source type=\"image/avif\" srcset=\"/media/7/480-a.avif 480w, /media/7/960-a.avif 960w\" sizes=\"(min-width: 48rem) 46rem, 100vw\">\
<source type=\"image/webp\" srcset=\"/media/7/480-b.webp 480w, /media/7/960-b.webp 960w\" sizes=\"(min-width: 48rem) 46rem, 100vw\">\
<img src=\"/media/7/cat.jpg\" alt=\"A cat\" width=\"1200\" height=\"800\" decoding=\"async\">\
</picture>"
        );
    }

    #[test]
    fn only_avif() {
        let out = sized(
            IMG,
            &one(vec![variant("480-a.avif", "image/avif", 480)]),
            "100vw",
        );
        assert!(out.contains("<source type=\"image/avif\""));
        assert!(!out.contains("image/webp"));
    }

    #[test]
    fn old_eight_hex_names_work() {
        let m = one(vec![variant("a1b2c3d4.avif", "image/avif", 480)]);
        assert!(sized(IMG, &m, "100vw").contains("/media/7/a1b2c3d4.avif 480w"));
    }

    #[test]
    fn figure_with_caption_keeps_its_shape() {
        let html = format!("<figure>{IMG}<figcaption>Nap time</figcaption></figure>\n");
        let m = one(vec![variant("480-a.avif", "image/avif", 480)]);
        let out = sized(&html, &m, "100vw");
        assert!(out.starts_with("<figure><picture><source"));
        assert!(out.ends_with("</picture><figcaption>Nap time</figcaption></figure>\n"));
    }

    #[test]
    fn only_the_first_image_is_eager() {
        let html = format!("<p>{IMG}</p><p>{IMG}</p>");
        let out = sized(&html, &one(vec![]), "100vw");
        let (a, b) = out.split_once("</p>").unwrap();
        assert!(!a.contains("loading"));
        assert!(b.contains("loading=\"lazy\""));
    }

    #[test]
    fn unknown_ids_and_foreign_sources_are_left_alone() {
        let html = "<img src=\"/media/8/cat.jpg\" alt=\"\" loading=\"lazy\" decoding=\"async\">\
<img src=\"https://x.test/media/7/cat.jpg\" alt=\"\" loading=\"lazy\" decoding=\"async\">\
<img src=\"/media/7/other.jpg\" alt=\"\" loading=\"lazy\" decoding=\"async\">\
<img src=\"/media/07/cat.jpg\" alt=\"\" loading=\"lazy\" decoding=\"async\">";
        assert_eq!(sized(html, &one(vec![]), "100vw"), html);
    }

    #[test]
    fn a_failed_row_size_changes_nothing() {
        let mut m = one(vec![]);
        m.get_mut(&7).unwrap().height = 0;
        assert_eq!(sized(IMG, &m, "100vw"), IMG);
    }

    #[test]
    fn attributes_are_escaped_and_unsafe_names_skipped() {
        let m = one(vec![
            variant("a b.avif", "image/avif", 480),
            variant("a,b.avif", "image/avif", 960),
            variant("ok.webp", "image/webp", 480),
        ]);
        let out = sized(IMG, &m, "x\" onload=\"y");
        assert!(!out.contains("a b"));
        assert!(!out.contains("a,b"));
        assert!(out.contains("sizes=\"x&quot; onload=&quot;y\""));
        // An original whose name needs escaping still matches the tag the renderer wrote.
        let mut odd = one(vec![]);
        odd.get_mut(&7).unwrap().name = "a&b.jpg".into();
        let tag = "<img src=\"/media/7/a&amp;b.jpg\" alt=\"\" loading=\"lazy\" decoding=\"async\">";
        assert!(sized(tag, &odd, "100vw").contains("width=\"1200\""));
    }

    #[test]
    fn an_unclosed_tag_is_written_once() {
        let html = "abc<img src=\"/media/1/x";
        assert_eq!(sized(html, &one(vec![]), "100vw"), html);
    }

    #[test]
    fn a_foreign_first_image_is_eager_and_the_media_image_after_it_is_lazy() {
        let html = format!(
            "<p><img src=\"https://x.test/a.jpg\" alt=\"\" loading=\"lazy\" decoding=\"async\"></p><p>{IMG}</p>"
        );
        let out = sized(&html, &one(vec![]), "100vw");
        assert!(out.contains("<img src=\"https://x.test/a.jpg\" alt=\"\" decoding=\"async\">"));
        assert!(out.contains("height=\"800\" loading=\"lazy\" decoding=\"async\">"));
    }

    #[test]
    fn no_media_borrows() {
        assert!(matches!(
            sized(IMG, &BTreeMap::new(), "100vw"),
            Cow::Borrowed(_)
        ));
    }
}
