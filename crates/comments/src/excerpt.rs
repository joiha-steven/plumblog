//! The short plain-text excerpt of a comment that leaves the site (webhook notices). One function
//! owns the cap and the markup strip, so no sender builds its own.

use crate::rules::invisible;

/// Most characters of a comment in an excerpt, before the an ellipsis that marks a cut.
pub const EXCERPT_MAX: usize = 140;

const ZWJ: char = '\u{200d}';
const KEYCAP: char = '\u{20e3}';

/// Plain text of the reader's Markdown, at most [`EXCERPT_MAX`] characters then an ellipsis if cut:
/// - markup is dropped: tags and comments, and `<script>`/`<style>` with what is inside them;
///   a stray `<` or `>` goes too. Entities are left as typed, never decoded, so `&lt;b&gt;`
///   cannot become markup on the receiving side;
/// - controls and invisible characters go (bidi overrides included, so a comment cannot reorder
///   the text around it), except the joiner and variation selectors an emoji needs;
/// - any run of whitespace is one space, the ends trimmed;
/// - the cut never splits one drawn character: a ZWJ sequence, a flag, a skin tone, an accent.
#[must_use]
pub fn excerpt(body: &str) -> String {
    let text = squeeze(&strip_markup(body));
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= EXCERPT_MAX {
        return text;
    }
    let mut cut = EXCERPT_MAX;
    // Back up to where the character straddling the cut begins.
    while cut > 0 && (joins(chars[cut]) || chars[cut - 1] == ZWJ || odd_flag(&chars, cut)) {
        cut -= 1;
    }
    let mut out: String = chars[..cut].iter().collect();
    let end = out.trim_end().len();
    out.truncate(end);
    out.push('\u{2026}');
    out
}

/// Whether `<` at the start of `tail` opens a tag, comment or declaration (a letter, `/`, `!` or
/// `?` follows) and not a plain "less than" in the text.
fn opens_tag(tail: &str) -> bool {
    tail[1..]
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?'))
}

/// Tags, comments and script or style elements removed; every `<` and `>` left over removed.
fn strip_markup(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if tail.starts_with("<!--") {
            rest = tail.find("-->").map_or("", |end| &tail[end + 3..]);
            continue;
        }
        let close = tail.find('>').filter(|_| opens_tag(tail));
        let Some(close) = close else {
            // Not a tag: keep its text without the `<`.
            rest = &tail[1..];
            continue;
        };
        rest = &tail[close + 1..];
        let name: String = tail[1..close]
            .trim_start_matches('/')
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase();
        if (name == "script" || name == "style") && !tail.starts_with("</") {
            rest = skip_element(rest, &name);
        }
    }
    out.push_str(rest);
    out.retain(|c| c != '<' && c != '>');
    out
}

/// `rest` after the closing tag of the element `name` (nothing when it is never closed).
fn skip_element<'a>(rest: &'a str, name: &str) -> &'a str {
    let lower = rest.to_ascii_lowercase();
    let close = format!("</{name}");
    match lower.find(&close) {
        Some(at) => rest[at..].find('>').map_or("", |end| &rest[at + end + 1..]),
        None => "",
    }
}

/// Invisible characters out (the emoji joiner and variation selectors stay), whitespace runs
/// to one space.
fn squeeze(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut gap = false;
    for c in text.chars() {
        if c.is_whitespace() {
            gap = !out.is_empty();
            continue;
        }
        if invisible(c) && !matches!(c, ZWJ | '\u{fe0e}' | '\u{fe0f}') {
            continue;
        }
        if gap {
            out.push(' ');
            gap = false;
        }
        out.push(c);
    }
    out
}

/// Whether `c` continues the character before it: a joiner, variation selector, combining
/// mark, keycap, or skin tone.
fn joins(c: char) -> bool {
    matches!(
        c,
        ZWJ | KEYCAP | '\u{fe0e}' | '\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}'
    ) || ('\u{300}'..='\u{36f}').contains(&c)
        || ('\u{1ab0}'..='\u{1aff}').contains(&c)
        || ('\u{1dc0}'..='\u{1dff}').contains(&c)
        || ('\u{20d0}'..='\u{20ff}').contains(&c)
        || ('\u{fe20}'..='\u{fe2f}').contains(&c)
}

fn regional(c: char) -> bool {
    ('\u{1f1e6}'..='\u{1f1ff}').contains(&c)
}

/// Whether a cut at `cut` would leave the first half of a flag (two regional indicators).
fn odd_flag(chars: &[char], cut: usize) -> bool {
    if !regional(chars[cut]) {
        return false;
    }
    let run = chars[..cut]
        .iter()
        .rev()
        .take_while(|c| regional(**c))
        .count();
    run % 2 == 1
}

#[cfg(test)]
mod tests {
    use super::{EXCERPT_MAX, excerpt};

    #[test]
    fn plain_text_passes_through_and_whitespace_is_one_space() {
        assert_eq!(excerpt("  Hello\n\n  world\t!  "), "Hello world !");
        assert_eq!(excerpt(""), "");
        assert_eq!(excerpt(" \n "), "");
    }

    #[test]
    fn tags_comments_and_scripts_are_dropped() {
        assert_eq!(excerpt("a <b>bold</b> move"), "a bold move");
        assert_eq!(excerpt("x<!-- hidden -->y"), "xy");
        assert_eq!(
            excerpt("before <script>alert(1)</script> after"),
            "before after"
        );
        assert_eq!(excerpt("a <SCRIPT type=x>evil()</SCRIPT>b"), "a b");
        assert_eq!(excerpt("a <style>p{}</style>b"), "a b");
        // Never closed: everything after it is the script's.
        assert_eq!(excerpt("ok <script>alert(1)"), "ok");
        assert_eq!(excerpt("<<script>>x"), "");
        // A tag split by a newline.
        assert_eq!(excerpt("a <img\nsrc=x onerror=y> b"), "a b");
        // A plain "less than" is text, not a tag.
        assert_eq!(excerpt("1 < 2 and 3 > 2"), "1 2 and 3 2");
    }

    #[test]
    fn no_angle_bracket_survives_in_any_input() {
        for s in [
            "<",
            ">",
            "<<>>",
            "a<b",
            "<a href=\"x>y\">z",
            "<![CDATA[x]]>",
            "</",
        ] {
            assert!(!excerpt(s).contains(['<', '>']), "{s}");
        }
    }

    #[test]
    fn entities_stay_as_typed() {
        let text = "&lt;script&gt;alert(1)&lt;/script&gt; &amp; &#60;b&#62;";
        let out = excerpt(text);
        assert_eq!(out, text);
        assert!(!out.contains(['<', '>']));
    }

    #[test]
    fn controls_and_bidi_overrides_are_removed_but_rtl_text_stays() {
        assert_eq!(excerpt("a\u{0}b\u{7}c"), "abc");
        // An override that would flip what follows, an isolate, a zero-width space.
        assert_eq!(
            excerpt("pay \u{202e}gnp.exe\u{202c} \u{2066}x\u{2069}\u{200b}y"),
            "pay gnp.exe xy"
        );
        assert_eq!(
            excerpt("\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd}"),
            "\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5e2}\u{5d5}\u{5dc}\u{5dd}"
        );
        assert_eq!(
            excerpt(
                "\u{645}\u{631}\u{62d}\u{628}\u{627} \u{628}\u{627}\u{644}\u{639}\u{627}\u{644}\u{645}"
            ),
            "\u{645}\u{631}\u{62d}\u{628}\u{627} \u{628}\u{627}\u{644}\u{639}\u{627}\u{644}\u{645}"
        );
    }

    #[test]
    fn exactly_the_cap_is_not_cut_and_one_over_is() {
        let at = "a".repeat(EXCERPT_MAX);
        assert_eq!(excerpt(&at), at);
        let over = "a".repeat(EXCERPT_MAX + 1);
        assert_eq!(
            excerpt(&over),
            format!("{}\u{2026}", "a".repeat(EXCERPT_MAX))
        );
    }

    #[test]
    fn a_cut_does_not_leave_a_space_before_the_mark() {
        let s = format!("{} tail", "a".repeat(EXCERPT_MAX - 1));
        assert_eq!(
            excerpt(&s),
            format!("{}\u{2026}", "a".repeat(EXCERPT_MAX - 1))
        );
    }

    /// `prefix` letters, then `unit`, then more text.
    fn with_unit(prefix: usize, unit: &str) -> String {
        excerpt(&format!("{}{unit}tail", "a".repeat(prefix)))
    }

    #[test]
    fn the_cut_never_splits_an_emoji_or_an_accent() {
        // A ZWJ family, a flag (two regional indicators), a skin tone, a variation selector, an
        // accent: whole when it fits before the cut, dropped whole when the cut falls inside it.
        for unit in [
            "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
            "\u{1f1fb}\u{1f1f3}",
            "\u{1f44d}\u{1f3fd}",
            "\u{2764}\u{fe0f}",
            "e\u{301}",
        ] {
            let len = unit.chars().count();
            assert_eq!(
                with_unit(EXCERPT_MAX - len, unit),
                format!("{}{unit}\u{2026}", "a".repeat(EXCERPT_MAX - len)),
                "{unit} fits"
            );
            for back in 1..len {
                assert_eq!(
                    with_unit(EXCERPT_MAX - back, unit),
                    format!("{}\u{2026}", "a".repeat(EXCERPT_MAX - back)),
                    "{unit} cut {back} in"
                );
            }
        }
    }

    #[test]
    fn long_mixed_text_stays_within_the_cap_and_marks_the_cut() {
        let long = "ab \u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467} \u{1f1fb}\u{1f1f3} \u{e9}\u{301} \u{5e9}\u{5dc}\u{5d5}\u{5dd} ".repeat(60);
        let out = excerpt(&long);
        assert!(out.chars().count() <= EXCERPT_MAX + 1);
        assert!(out.ends_with('\u{2026}'));
    }
}
