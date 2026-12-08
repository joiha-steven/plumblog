//! What a post save stores besides its Markdown, from the rendered HTML: the media it uses,
//! its plain text (search, word count), the table of contents as JSON. One copy for the
//! Worker's saves and `blog posts rerender` (#491), so the two never disagree on a row.

use crate::{Options, TocEntry, render};
use std::fmt::Write as _;

/// Everything a save writes from a post's Markdown but the excerpt choice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stored {
    pub html: String,
    pub toc_json: String,
    pub word_count: i64,
    pub reading_minutes: i64,
    /// The automatic excerpt; a post with a written one keeps that.
    pub excerpt: String,
    /// The visible text, which the search index holds (folded).
    pub search_text: String,
}

/// What a save of `markdown` stores, with the renderer and options the Worker uses.
#[must_use]
pub fn stored(markdown: &str) -> Stored {
    let r = render(markdown, Options::default());
    let search_text = plain_text(&r.html);
    Stored {
        toc_json: toc_json(&r.toc),
        word_count: words(&search_text),
        reading_minutes: i64::from(r.reading_minutes),
        excerpt: r.excerpt,
        html: r.html,
        search_text,
    }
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

/// Words as the renderer counts them for reading time: each Han, Kana or Thai-like character is
/// one, so unspaced scripts are not counted as a single word per sentence.
#[must_use]
pub fn words(text: &str) -> i64 {
    i64::try_from(crate::word_count(text)).unwrap_or(i64::MAX)
}

/// `[{"level":2,"id":"...","text":"..."}, ...]`, keys in that order, strings escaped as the
/// Worker's JSON writer does (`crates/worker/src/api/body.rs`, `quote`).
#[must_use]
pub fn toc_json(toc: &[TocEntry]) -> String {
    let items: Vec<String> = toc
        .iter()
        .map(|t| {
            format!(
                "{{\"level\":{},\"id\":{},\"text\":{}}}",
                t.level,
                quote(&t.id),
                quote(&t.text)
            )
        })
        .collect();
    format!("[{}]", items.join(","))
}

/// A JSON string literal, as the Worker writes one.
fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 || c == '\u{2028}' || c == '\u{2029}' => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
