//! What a post save derives from the rendered HTML (the store never parses HTML): the media
//! it uses, its plain text for search, a word count, and the table of contents as JSON; and
//! the size its Markdown may have.

use plumblog_markdown::TocEntry;
use plumblog_model::api::MAX_POST_BODY;
use plumblog_model::{Error, ErrorCode, Result};

use crate::api::body::{Out, object};

/// The codes of the renderer's warnings, for the save's answer.
pub fn warning_codes(r: &plumblog_markdown::Rendered) -> Vec<&'static str> {
    r.warnings.iter().map(|w| w.code).collect()
}

/// The request cap leaves room for escaped JSON, so the text itself is held to the post cap
/// here, once decoded; the answer names the cap so a client can split or trim (#447).
pub fn markdown_fits(m: &str) -> Result<()> {
    if m.len() <= MAX_POST_BODY {
        return Ok(());
    }
    let n = |v: usize| i64::try_from(v).unwrap_or(i64::MAX);
    Err(Error::new(
        ErrorCode::BodyTooLarge,
        format!("markdown of {} bytes > {MAX_POST_BODY}", m.len()),
    )
    .at("markdown")
    .with_number("max_bytes", n(MAX_POST_BODY))
    .with_number("bytes", n(m.len())))
}

/// Our media URL: `/media/<id>` then `/`, `.` or the end (`/media/12/heron.avif`,
/// `/media/12.avif`), site-relative. Anything else (other hosts, names without an id) is not
/// a library item, so it does not hold media against deletion.
const MEDIA_PREFIX: &str = "/media/";

fn media_id(src: &str) -> Option<i64> {
    let rest = src.strip_prefix(MEDIA_PREFIX)?;
    let end = rest.find(['/', '.']).unwrap_or(rest.len());
    let digits = &rest[..end];
    let ok = !digits.is_empty()
        && digits.len() <= 18
        && digits.bytes().all(|b| b.is_ascii_digit())
        && !digits.starts_with('0');
    if ok { digits.parse().ok() } else { None }
}

/// The value of `attr` (written as ` attr="..."`, the only way the renderer quotes) in one tag's
/// attributes, without its quotes.
fn attr<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    let key = format!(" {attr}=\"");
    let at = tag
        .find(&key)
        .map(|i| i + key.len())
        .or_else(|| tag.starts_with(&key[1..]).then_some(key.len() - 1))?;
    let value = &tag[at..];
    Some(&value[..value.find('"')?])
}

/// Ids of our media in the `attr` of every `open` tag of rendered HTML, ascending, deduplicated.
fn ids_in(html: &str, open: &str, name: &str) -> Vec<i64> {
    let mut ids: Vec<i64> = html
        .split(open)
        .skip(1)
        .filter_map(|tag| {
            let tag = &tag[..tag.find('>').unwrap_or(tag.len())];
            media_id(attr(tag, name)?)
        })
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Ids of our media a body uses, ascending, without duplicates: pictures and videos in
/// `<img src>`, files (and anything else) linked in `<a href>`. A linked file is in use, so it
/// is public while the post is published and cannot be deleted under it. The renderer writes
/// attributes as `src="..."` / `href="..."`, so no other quoting needs handling.
#[must_use]
pub fn media_ids(html: &str) -> Vec<i64> {
    let mut ids = ids_in(html, "<img ", "src");
    ids.extend(ids_in(html, "<a ", "href"));
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// The ids `media_ids` finds only in links, never embedded as an image. A link to an item that
/// is gone (deleted before links held media, or a typo) must not fail the save, so the caller
/// drops those that do not exist; an embedded image keeps the strict rule.
#[must_use]
pub fn linked_only_ids(html: &str) -> Vec<i64> {
    let embedded = ids_in(html, "<img ", "src");
    ids_in(html, "<a ", "href")
        .into_iter()
        .filter(|id| !embedded.contains(id))
        .collect()
}

/// Visible text of rendered HTML: tags dropped (each one a word break), the escapes the
/// renderer writes undone. Same rule as the sample-post seeder (pages/seed.rs).
#[must_use]
pub fn plain_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// Words as the renderer counts them for reading time: each CJK or Thai-like character is
/// one, so unspaced scripts are not counted as a single word per sentence.
#[must_use]
pub fn word_count(text: &str) -> i64 {
    i64::try_from(plumblog_markdown::word_count(text)).unwrap_or(i64::MAX)
}

/// `[{"level":2,"id":"...","text":"..."}, ...]`.
#[must_use]
pub fn toc_json(toc: &[TocEntry]) -> String {
    let items: Vec<String> = toc
        .iter()
        .map(|t| {
            object(&[
                ("level", Out::Int(i64::from(t.level))),
                ("id", Out::Str(t.id.clone())),
                ("text", Out::Str(t.text.clone())),
            ])
        })
        .collect();
    format!("[{}]", items.join(","))
}

#[cfg(test)]
mod tests {
    use super::{linked_only_ids, media_ids, plain_text, toc_json, word_count};

    /// #447: the text cap counts decoded UTF-8 bytes, and the refusal names the cap.
    #[test]
    fn markdown_is_held_to_the_post_cap_once_decoded() {
        use plumblog_model::api::MAX_POST_BODY;
        // A three-byte letter: 160 KiB of them escaped as JSON is twice the text.
        let at = "\u{1ea1}".repeat(MAX_POST_BODY / 3);
        assert!(super::markdown_fits(&at).is_ok());
        let over = "a".repeat(MAX_POST_BODY + 1);
        let e = super::markdown_fits(&over).unwrap_err();
        assert_eq!(e.code, plumblog_model::ErrorCode::BodyTooLarge);
        assert_eq!(e.field.as_deref(), Some("markdown"));
        let max = i64::try_from(MAX_POST_BODY).unwrap();
        assert_eq!(e.numbers, [("max_bytes", max), ("bytes", max + 1)]);
        // The edge, in bytes not letters: exactly the cap passes; one letter fewer but a
        // two-byte one at the end is a byte over.
        assert!(super::markdown_fits(&"a".repeat(MAX_POST_BODY)).is_ok());
        let wide = format!("{}\u{e9}", "a".repeat(MAX_POST_BODY - 1));
        assert_eq!(wide.chars().count(), MAX_POST_BODY);
        let e = super::markdown_fits(&wide).unwrap_err();
        assert_eq!(e.numbers, [("max_bytes", max), ("bytes", max + 1)]);
    }

    #[test]
    fn media_ids_from_rendered_markdown() {
        let md = "![a](/media/12/heron.avif \"Cap\")\n\nText ![b](/media/3.avif) and \
                  ![c](/media/12.jpg) ![d](/media/heron.avif) ![e](https://x.test/media/9.avif) \
                  ![f](/media/007.avif) ![g](/media/5)\n\n[link](/media/8.avif)";
        let html = plumblog_markdown::render(md, plumblog_markdown::Options::default()).html;
        // A link to one of our items counts too (a linked file is in use); other hosts and bad ids do not.
        assert_eq!(media_ids(&html), vec![3, 5, 8, 12], "{html}");
        assert!(media_ids("<p>no images</p>").is_empty());
        assert!(media_ids("<img src=\"/media/4.avif").is_empty());
        let links = "<p><a href=\"/media/21/guide.pdf\">Guide</a> <a href=\"https://x.test/media/22/a.pdf\">x</a> \
                     <a href=\"/media/23/a.pdf\" title=\"t\">y</a> <a href=\"/media/0/a.pdf\">z</a> <a href=\"/posts/24\">w</a></p>";
        assert_eq!(media_ids(links), vec![21, 23]);
        // Only in a link: a missing one may be dropped; the same id embedded as an image is not.
        assert_eq!(linked_only_ids(links), vec![21, 23]);
        let both = "<img src=\"/media/21/a.png\"> <a href=\"/media/21/a.png\">x</a> <a href=\"/media/22/b.pdf\">y</a>";
        assert_eq!(linked_only_ids(both), vec![22]);
    }

    #[test]
    fn text_and_words() {
        let html = plumblog_markdown::render(
            "# Hi & bye\n\nOne <b>two</b> `x<y`\n",
            plumblog_markdown::Options::default(),
        );
        let text = plain_text(&html.html);
        assert!(text.contains("Hi & bye"), "{text}");
        assert!(text.contains("x<y"), "{text}");
        assert_eq!(word_count(&text), 6, "{text}");
        // Unspaced scripts: one word per character, not one per run.
        assert_eq!(word_count("\u{65e5}\u{672c}\u{8a9e} \u{4e2d}\u{6587}"), 5);
        assert_eq!(word_count("\u{3053}\u{3093}\u{306b}\u{3061}\u{306f}"), 5);
        assert_eq!(word_count("\u{e2a}\u{e27}\u{e31}\u{e2a}\u{e14}\u{e35}"), 4);
        assert_eq!(word_count("Hello \u{4e16}\u{754c} ok"), 4);
        let toc = toc_json(&html.toc);
        assert!(toc.starts_with("[{\"level\":1,"), "{toc}");
    }
}
