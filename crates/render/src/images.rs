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
    /// A video (mp4 or webm) written with image syntax: drawn as a `<video>`, never sized or
    /// wrapped in a `<picture>`; `width`, `height` and `variants` mean nothing for it.
    pub video: bool,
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

/// `sizes` of a picture in a gallery grid (`core-css/gallery.css`: 2 columns, 3 from 32rem; the
/// Spring column is 38rem from 42rem). A tile is a third of the room at most, so the browser must
/// not fetch the full-column variant 17 times. Keep the 32rem hinge the same as the sheet's.
const GALLERY_SIZES: &str = "(min-width: 42rem) 13rem, (min-width: 32rem) 33vw, 50vw";

/// What the Markdown renderer ends every image tag with.
const TAIL: &str = " loading=\"lazy\" decoding=\"async\">";
const PREFIX: &str = "<img src=\"/media/";

/// Formats a browser can be offered, best first.
const FORMATS: [&str; 2] = ["image/avif", "image/webp"];

/// Visible text before an image, in characters, up to which the image still counts as in the
/// first screen. A phone shows about 15 lines of about 40 characters before the fold, so 600
/// is roughly one screen of intro; past it the image is below the fold and lazy.
const FIRST_SCREEN_TEXT: usize = 600;

/// Characters of text (outside tags) in `html`, stopping once past `FIRST_SCREEN_TEXT`.
fn text_len(html: &str) -> usize {
    let (mut n, mut in_tag) = (0, false);
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => n += 1,
            _ => {}
        }
        if n > FIRST_SCREEN_TEXT {
            break;
        }
    }
    n
}

/// `html` with each `<img>` of a known media item sized (`width`, `height`) and, when it has
/// variants, wrapped in a `<picture>`. Every image is lazy except, on a post without a cover
/// (`cover` false), the first `<img>` of the body, whatever its source, when at most
/// `FIRST_SCREEN_TEXT` characters of text come before it: it may be the LCP element. With a
/// cover, the cover is the LCP element and no body image is eager. A media image that is not
/// rewritten (unknown id, other name) keeps its tag as written.
#[must_use]
pub fn sized<'a>(
    html: &'a str,
    media: &BTreeMap<i64, PostImage>,
    sizes: &str,
    cover: bool,
) -> Cow<'a, str> {
    if !html.contains("<img") {
        return Cow::Borrowed(html);
    }
    let mut out = String::with_capacity(html.len() + 256);
    let (mut rest, mut first) = (html, !cover);
    let mut in_gallery = false;
    while let Some(at) = rest.find("<img") {
        let (before, tag_on) = rest.split_at(at);
        // The renderer opens a gallery with `<ul class="gallery">` and closes it with `</ul>`;
        // forward searches only, a gallery holds at least two pictures.
        if before.contains("</ul>") {
            in_gallery = false;
        }
        if before.contains("<ul class=\"gallery\">") {
            in_gallery = true;
        }
        let Some(end) = tag_on.find('>') else { break };
        // Only the first image can be eager, and only near the top of the body.
        if first && text_len(&html[..html.len() - rest.len() + at]) > FIRST_SCREEN_TEXT {
            first = false;
        }
        out.push_str(before);
        let (tag, after) = tag_on.split_at(end + 1);
        match rewrite(
            tag,
            media,
            if in_gallery { GALLERY_SIZES } else { sizes },
            first,
        ) {
            Some(new) => {
                // A video is never the first-screen image: the slot stays for a picture after it.
                let is_video = new.starts_with("<video");
                out.push_str(&new);
                if is_video {
                    rest = after;
                    continue;
                }
            }
            // A foreign image follows the same rule: eager only when it is the first-screen one.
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
    if name != escaped(&image.name) || (!image.video && (image.width == 0 || image.height == 0)) {
        return None;
    }
    // Only the exact tail our renderer writes; any other shape is not ours to edit.
    let alt = attrs.strip_suffix(TAIL)?;
    if image.video {
        return Some(video(id, name, alt));
    }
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

/// A video element for `![description](/media/<id>/<name>)` of a video item. `preload="none"`:
/// a page that holds a video loads exactly as one with a link. The description becomes the
/// accessible name; the link inside is for a browser that cannot play it (and for no-JS readers
/// of the plain HTML, who need nothing else: the element works without script).
fn video(id: &str, name: &str, attrs: &str) -> String {
    // `attrs` is ` alt="..."` plus an optional ` title="..."`, already escaped by the renderer.
    let attrs = attrs.replacen(" alt=\"", " aria-label=\"", 1);
    format!(
        "<video src=\"/media/{id}/{name}\"{attrs} controls preload=\"none\"><a href=\"/media/{id}/{name}\">{name}</a></video>"
    )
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
                video: false,
            },
        )])
    }

    fn clip() -> BTreeMap<i64, PostImage> {
        BTreeMap::from([(
            9,
            PostImage {
                name: "clip.mp4".into(),
                width: 0,
                height: 0,
                variants: vec![],
                video: true,
            },
        )])
    }

    #[test]
    fn a_video_becomes_a_player_that_loads_nothing_until_played() {
        let md = "<img src=\"/media/9/clip.mp4\" alt=\"How it works\" title=\"T\" loading=\"lazy\" decoding=\"async\">";
        let out = sized(md, &clip(), "100vw", false);
        assert_eq!(
            out,
            "<video src=\"/media/9/clip.mp4\" aria-label=\"How it works\" title=\"T\" controls preload=\"none\"><a href=\"/media/9/clip.mp4\">clip.mp4</a></video>"
        );
        // Never a picture, never sized, never eager.
        assert!(!out.contains("<img") && !out.contains("width=") && !out.contains("<picture"));
    }

    #[test]
    fn a_video_does_not_take_the_eager_slot_and_a_plain_link_stays_a_link() {
        let mut media = clip();
        media.extend(one(vec![]));
        let html = format!(
            "<p><a href=\"/media/9/clip.mp4\">watch</a></p><img src=\"/media/9/clip.mp4\" alt=\"v\" loading=\"lazy\" decoding=\"async\">{IMG}"
        );
        let out = sized(&html, &media, "100vw", false);
        assert!(
            out.starts_with("<p><a href=\"/media/9/clip.mp4\">watch</a></p><video "),
            "{out}"
        );
        // The picture after the video is still the first image: eager (no loading attribute).
        assert!(
            out.ends_with("width=\"1200\" height=\"800\" decoding=\"async\">"),
            "{out}"
        );
    }

    #[test]
    fn an_empty_description_is_an_empty_label_and_a_video_with_another_name_is_left_alone() {
        let out = sized(
            "<img src=\"/media/9/clip.mp4\" alt=\"\" loading=\"lazy\" decoding=\"async\">",
            &clip(),
            "100vw",
            false,
        );
        assert!(out.contains(" aria-label=\"\" controls"), "{out}");
        let other = "<img src=\"/media/9/other.mp4\" alt=\"\" loading=\"lazy\" decoding=\"async\">";
        assert_eq!(sized(other, &clip(), "100vw", false), other);
    }

    const IMG: &str =
        "<img src=\"/media/7/cat.jpg\" alt=\"A cat\" loading=\"lazy\" decoding=\"async\">";

    #[test]
    fn sizes_an_image_without_variants() {
        let out = sized(IMG, &one(vec![]), "100vw", false);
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
        let out = sized(IMG, &m, "(min-width: 48rem) 46rem, 100vw", false);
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
            false,
        );
        assert!(out.contains("<source type=\"image/avif\""));
        assert!(!out.contains("image/webp"));
    }

    #[test]
    fn old_eight_hex_names_work() {
        let m = one(vec![variant("a1b2c3d4.avif", "image/avif", 480)]);
        assert!(sized(IMG, &m, "100vw", false).contains("/media/7/a1b2c3d4.avif 480w"));
    }

    #[test]
    fn a_gallery_tile_gets_the_small_sizes_and_the_picture_after_it_does_not() {
        let html = format!(
            "<ul class=\"gallery\">\n<li><a href=\"/media/7/cat.jpg\">{IMG}</a></li>\n</ul>\n<p>{IMG}</p>"
        );
        let out = sized(
            &html,
            &one(vec![variant("cat-600.webp", "image/webp", 600)]),
            "100vw",
            true,
        );
        assert_eq!(
            out.matches("sizes=\"(min-width: 42rem) 13rem, (min-width: 32rem) 33vw, 50vw\"")
                .count(),
            1,
            "{out}"
        );
        assert_eq!(out.matches("sizes=\"100vw\"").count(), 1, "{out}");
    }

    #[test]
    fn figure_with_caption_keeps_its_shape() {
        let html = format!("<figure>{IMG}<figcaption>Nap time</figcaption></figure>\n");
        let m = one(vec![variant("480-a.avif", "image/avif", 480)]);
        let out = sized(&html, &m, "100vw", false);
        assert!(out.starts_with("<figure><picture><source"));
        assert!(out.ends_with("</picture><figcaption>Nap time</figcaption></figure>\n"));
    }

    #[test]
    fn only_the_first_image_is_eager() {
        let html = format!("<p>{IMG}</p><p>{IMG}</p>");
        let out = sized(&html, &one(vec![]), "100vw", false);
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
        assert_eq!(sized(html, &one(vec![]), "100vw", false), html);
    }

    #[test]
    fn a_failed_row_size_changes_nothing() {
        let mut m = one(vec![]);
        m.get_mut(&7).unwrap().height = 0;
        assert_eq!(sized(IMG, &m, "100vw", false), IMG);
    }

    #[test]
    fn attributes_are_escaped_and_unsafe_names_skipped() {
        let m = one(vec![
            variant("a b.avif", "image/avif", 480),
            variant("a,b.avif", "image/avif", 960),
            variant("ok.webp", "image/webp", 480),
        ]);
        let out = sized(IMG, &m, "x\" onload=\"y", false);
        assert!(!out.contains("a b"));
        assert!(!out.contains("a,b"));
        assert!(out.contains("sizes=\"x&quot; onload=&quot;y\""));
        // An original whose name needs escaping still matches the tag the renderer wrote.
        let mut odd = one(vec![]);
        odd.get_mut(&7).unwrap().name = "a&b.jpg".into();
        let tag = "<img src=\"/media/7/a&amp;b.jpg\" alt=\"\" loading=\"lazy\" decoding=\"async\">";
        assert!(sized(tag, &odd, "100vw", false).contains("width=\"1200\""));
    }

    #[test]
    fn an_unclosed_tag_is_written_once() {
        let html = "abc<img src=\"/media/1/x";
        assert_eq!(sized(html, &one(vec![]), "100vw", false), html);
    }

    #[test]
    fn a_foreign_first_image_is_eager_and_the_media_image_after_it_is_lazy() {
        let html = format!(
            "<p><img src=\"https://x.test/a.jpg\" alt=\"\" loading=\"lazy\" decoding=\"async\"></p><p>{IMG}</p>"
        );
        let out = sized(&html, &one(vec![]), "100vw", false);
        assert!(out.contains("<img src=\"https://x.test/a.jpg\" alt=\"\" decoding=\"async\">"));
        assert!(out.contains("height=\"800\" loading=\"lazy\" decoding=\"async\">"));
    }

    #[test]
    fn no_image_borrows() {
        assert!(matches!(
            sized("<p>text</p>", &BTreeMap::new(), "100vw", false),
            Cow::Borrowed(_)
        ));
    }

    const FOREIGN: &str =
        "<img src=\"https://x.test/a.jpg\" alt=\"\" loading=\"lazy\" decoding=\"async\">";

    #[test]
    fn a_cover_makes_every_body_image_lazy() {
        let html = format!("<p>{IMG}</p><p>{FOREIGN}</p>");
        let out = sized(&html, &one(vec![]), "100vw", true);
        assert_eq!(out.matches("loading=\"lazy\"").count(), 2);
    }

    #[test]
    fn without_a_cover_an_image_at_the_top_is_eager() {
        let html = format!("<p>Hi.</p>{IMG}");
        let out = sized(&html, &one(vec![]), "100vw", false);
        assert!(!out.contains("loading"));
    }

    #[test]
    fn without_a_cover_an_image_after_a_long_intro_is_lazy() {
        let intro = format!("<p>{}</p>", "word ".repeat(150));
        let html = format!("{intro}{IMG}");
        let out = sized(&html, &one(vec![]), "100vw", false);
        assert!(out.contains("loading=\"lazy\""));
        // Markup is not text: many short tags before the image do not count.
        let tags = "<div></div>".repeat(200);
        let html = format!("{tags}{IMG}");
        let out = sized(&html, &one(vec![]), "100vw", false);
        assert!(!out.contains("loading"));
    }

    #[test]
    fn a_foreign_first_image_follows_the_same_rules() {
        let eager = "<img src=\"https://x.test/a.jpg\" alt=\"\" decoding=\"async\">";
        let m = &one(vec![]);
        assert!(sized(FOREIGN, m, "100vw", false).contains(eager));
        assert_eq!(sized(FOREIGN, m, "100vw", true), FOREIGN);
        let html = format!("<p>{}</p>{FOREIGN}", "word ".repeat(150));
        assert_eq!(sized(&html, m, "100vw", false), html);
    }

    #[test]
    fn no_media_still_makes_the_first_foreign_image_eager() {
        let out = sized(FOREIGN, &BTreeMap::new(), "100vw", false);
        assert!(!out.contains("loading"));
    }
}
