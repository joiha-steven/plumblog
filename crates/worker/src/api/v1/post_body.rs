//! What a post save derives from the rendered HTML (the store never parses HTML): the media
//! it uses, its plain text for search, a word count, and the table of contents as JSON; and
//! the size its Markdown may have.

use plumblog_model::api::MAX_POST_BODY;
use plumblog_model::{Error, ErrorCode, Result};

pub use plumblog_markdown::stored::{
    linked_only_ids, media_ids, plain_text, toc_json, words as word_count,
};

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

#[cfg(test)]
mod tests {
    use super::{linked_only_ids, media_ids, plain_text, toc_json, word_count};

    /// #491: the table of contents moved to `plumblog_markdown::stored`, shared with `blog posts
    /// rerender`; it must write what the API's JSON writer wrote, byte for byte, or every post
    /// would read as changed.
    #[test]
    fn toc_json_matches_the_api_writer() {
        use crate::api::body::{Out, object};
        use plumblog_markdown::TocEntry;
        let toc = [
            TocEntry {
                level: 2,
                id: "a\"b\\c".into(),
                text: "tab\tline\nret\r\u{1}\u{1f}\u{2028}\u{2029}\u{e9} <x> & '".into(),
            },
            TocEntry {
                level: 3,
                id: String::new(),
                text: "\u{7f}\u{1f600}".into(),
            },
        ];
        let old: Vec<String> = toc
            .iter()
            .map(|t| {
                object(&[
                    ("level", Out::Int(i64::from(t.level))),
                    ("id", Out::Str(t.id.clone())),
                    ("text", Out::Str(t.text.clone())),
                ])
            })
            .collect();
        assert_eq!(toc_json(&toc), format!("[{}]", old.join(",")));
        assert_eq!(toc_json(&[]), "[]");
    }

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
