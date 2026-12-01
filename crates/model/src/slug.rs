//! What a slug is, and how it travels in a URL (issue #245). One rule for posts, pages, tags,
//! series and authors; only the length differs. A slug is stored decoded (NFC Unicode) and
//! every URL carries it percent-encoded, so an ASCII slug's URL is the slug itself.

use unicode_normalization::is_nfkc;
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

/// Longest post or page slug, in chars.
pub const MAX_POST: usize = 100;
/// Longest tag, series or author slug, in chars.
pub const MAX_TAXON: usize = 64;

/// Whether `s` is a slug of at most `max` chars: NFKC, segments joined by single `-`. ASCII may
/// only be `a-z 0-9 -`; any other char must be a lowercase-stable letter (Ll, Lo, Lm), a
/// decimal or letter number (Nd, Nl), or a combining mark (Mn, Mc) after the first char of its
/// segment. A spelling that is not NFKC is refused, never fixed: one word must not have two
/// URLs, and fullwidth `\u{ff41}\u{ff42}\u{ff43}` or the ligature `\u{fb01}` must not pass for `abc` or `fi`.
#[must_use]
pub fn is_valid(s: &str, max: usize) -> bool {
    if s.is_empty() || s.chars().count() > max || !is_nfkc(s) {
        return false;
    }
    s.split('-').all(|seg| {
        let mut chars = seg.chars();
        chars.next().is_some_and(|c| slug_char(c, true)) && chars.all(|c| slug_char(c, false))
    })
}

fn slug_char(c: char, first: bool) -> bool {
    if c.is_ascii() {
        return c.is_ascii_lowercase() || c.is_ascii_digit();
    }
    let ok = match c.general_category() {
        GeneralCategory::LowercaseLetter
        | GeneralCategory::OtherLetter
        | GeneralCategory::ModifierLetter
        | GeneralCategory::DecimalNumber
        | GeneralCategory::LetterNumber => true,
        GeneralCategory::NonspacingMark | GeneralCategory::SpacingMark => !first,
        _ => false,
    };
    ok && c.to_lowercase().eq(std::iter::once(c))
}

/// Whether `s` may be a slug already stored: [`is_valid`], or any `a-z 0-9 -` of at most
/// `max` bytes, the rule slugs were written under before (`a--b` included). For reading only
/// (reader URLs, cursors, an unchanged slug sent back); a new or changed slug is [`is_valid`].
#[must_use]
pub fn is_legacy_or_valid(s: &str, max: usize) -> bool {
    let legacy = !s.is_empty()
        && s.len() <= max
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    legacy || is_valid(s, max)
}

/// `path` as every URL the Worker emits spells it: each non-ASCII UTF-8 byte as `%XX` (upper
/// hex) and the hex of an existing escape uppercased; ASCII as is. Requests arrive encoded this
/// way (up to hex case), so a built link or a stored redirect equals the path the reader sees.
#[must_use]
pub fn encode_path(path: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let bytes = path.as_bytes();
    let mut out = String::with_capacity(path.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
        {
            out.push('%');
            out.push(char::from(bytes[i + 1].to_ascii_uppercase()));
            out.push(char::from(bytes[i + 2].to_ascii_uppercase()));
            i += 3;
        } else if b >= 0x80 {
            out.push('%');
            out.push(char::from(HEX[usize::from(b >> 4)]));
            out.push(char::from(HEX[usize::from(b & 15)]));
            i += 1;
        } else {
            out.push(char::from(b));
            i += 1;
        }
    }
    out
}

/// One request path segment, percent-decoded (either hex case). `None` when an escape is
/// malformed, encodes an ASCII byte (`%2F`, `%5C`, `%2E`, `%41`: never in our URLs, and an
/// encoded `/` or `.` must not mean the plain one), or the bytes are not UTF-8.
#[must_use]
pub fn decode_segment(seg: &str) -> Option<String> {
    if !seg.contains('%') {
        return Some(seg.to_owned());
    }
    let bytes = seg.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            if !hex.bytes().all(|h| h.is_ascii_hexdigit()) {
                return None;
            }
            let b = u8::from_str_radix(hex, 16).ok()?;
            if b < 0x80 {
                return None;
            }
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::{MAX_POST, MAX_TAXON, decode_segment, encode_path, is_legacy_or_valid, is_valid};

    #[test]
    fn accepts_every_script_in_lowercase_nfc() {
        for s in [
            "\u{65e5}\u{672c}\u{8a9e}",
            "\u{43f}\u{440}\u{438}\u{432}\u{435}\u{442}-\u{43c}\u{438}\u{440}",
            "\u{645}\u{631}\u{62d}\u{628}\u{627}-\u{628}\u{627}\u{644}\u{639}\u{627}\u{644}\u{645}",
            "\u{928}\u{92e}\u{938}\u{94d}\u{924}\u{947}",
            "pho-bo-ha-noi",
            "a-1",
            "\u{e9}",
            "a",
        ] {
            assert!(is_valid(s, MAX_POST), "{s:?} should be a slug");
        }
    }

    #[test]
    fn refuses_what_is_not_one_url() {
        for s in [
            "",
            "\u{41f}\u{440}\u{438}\u{432}\u{435}\u{442}",
            "e\u{301}",
            "\u{1f389}",
            "a--b",
            "-a",
            "a-",
            "a b",
            "a/b",
            "%E6",
            "A",
            "a_b",
            "a.b",
            "\u{301}a",
            "a-\u{94d}b",
            "\u{b2}",
            "\u{2160}",
            "a\u{20dd}",
            "\u{ff41}\u{ff42}\u{ff43}",
            "\u{ff10}",
            "\u{fb01}",
            "x-\u{2460}",
        ] {
            assert!(!is_valid(s, MAX_POST), "{s:?} should not be a slug");
        }
    }

    #[test]
    fn stored_slugs_of_the_old_rule_still_read() {
        for s in ["a--b", "-a", "a-", "jane--doe", "\u{65e5}\u{672c}\u{8a9e}"] {
            assert!(is_legacy_or_valid(s, MAX_TAXON), "{s:?}");
        }
        for s in [
            "",
            "A",
            "a b",
            "\u{ff41}\u{ff42}\u{ff43}",
            "e\u{301}",
            &"a".repeat(65),
        ] {
            assert!(!is_legacy_or_valid(s, MAX_TAXON), "{s:?}");
        }
    }

    #[test]
    fn length_counts_chars_not_bytes() {
        assert!(is_valid(&"a".repeat(100), MAX_POST));
        assert!(!is_valid(&"a".repeat(101), MAX_POST));
        assert!(!is_valid(&"a".repeat(65), MAX_TAXON));
        // 64 CJK chars are 192 bytes.
        assert!(is_valid(&"\u{8a9e}".repeat(64), MAX_TAXON));
        assert!(!is_valid(&"\u{8a9e}".repeat(65), MAX_TAXON));
    }

    #[test]
    fn encodes_non_ascii_and_keeps_ascii() {
        assert_eq!(
            encode_path("/ja/\u{65e5}\u{672c}\u{8a9e}"),
            "/ja/%E6%97%A5%E6%9C%AC%E8%AA%9E"
        );
        assert_eq!(encode_path("/ja/%e6%97%a5"), "/ja/%E6%97%A5");
        assert_eq!(encode_path("/tag/a-1?q=x"), "/tag/a-1?q=x");
        let once = encode_path("/\u{43f}\u{440}\u{438}\u{432}\u{435}\u{442}");
        assert_eq!(encode_path(&once), once);
    }

    #[test]
    fn decodes_strictly() {
        let enc = "%E6%97%A5%E6%9C%AC%E8%AA%9E";
        assert_eq!(
            decode_segment(enc).as_deref(),
            Some("\u{65e5}\u{672c}\u{8a9e}")
        );
        assert_eq!(
            decode_segment(&enc.to_lowercase()).as_deref(),
            Some("\u{65e5}\u{672c}\u{8a9e}")
        );
        assert_eq!(decode_segment("a-1").as_deref(), Some("a-1"));
        assert_eq!(
            decode_segment("\u{65e5}\u{672c}\u{8a9e}").as_deref(),
            Some("\u{65e5}\u{672c}\u{8a9e}")
        );
        for bad in [
            "%2F", "%2f", "%5C", "%2E", "%41", "%E6", "%E6%97", "%FF", "%G1", "%", "a%2", "%+1",
        ] {
            assert_eq!(decode_segment(bad), None, "{bad:?}");
        }
    }
}
