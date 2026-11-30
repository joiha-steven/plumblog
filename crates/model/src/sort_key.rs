//! Sort keys for display names, compared as raw bytes.
//!
//! D1 compares TEXT with SQLite's BINARY collation (UTF-8 bytes), and Rust compares `String`
//! the same way, so a key stored in a column orders rows identically in memory and in D1, and
//! an index on the key gives a bounded keyset page. Every byte of a key is printable ASCII.

use unicode_normalization::UnicodeNormalization;

/// Between the three levels; lower than any weight, so a shorter name sorts first ("abc" <
/// "abcd") and a later level only breaks ties of the earlier ones.
const LEVEL: char = ' ';

/// Primary lead bytes, in class order: whitespace < punctuation < numbers < letters < the rest.
const SPACE: char = '!';
const PUNCT: char = '"';
const NUMBER: char = '0';
const LETTER: u8 = b'A';
const OTHER: char = '~';

/// The Vietnamese alphabet (CLDR `vi`), which keeps English a..z in order: a-breve,
/// a-circumflex, d-stroke, e-circumflex, o-circumflex, o-horn and u-horn are letters of their
/// own, each right after its base letter.
const ALPHABET: [char; 33] = [
    'a', '\u{103}', '\u{e2}', 'b', 'c', 'd', '\u{111}', 'e', '\u{ea}', 'f', 'g', 'h', 'i', 'j',
    'k', 'l', 'm', 'n', 'o', '\u{f4}', '\u{1a1}', 'p', 'q', 'r', 's', 't', 'u', '\u{1b0}', 'v',
    'w', 'x', 'y', 'z',
];

/// Secondary weights: the five Vietnamese tones in CLDR `vi` order, then other diacritics.
const NO_MARK: u8 = b'0';
const GRAVE: u8 = b'1';
const HOOK: u8 = b'2';
const TILDE: u8 = b'3';
const ACUTE: u8 = b'4';
const DOT_BELOW: u8 = b'5';
const CIRCUMFLEX: u8 = b'6';
const DIAERESIS: u8 = b'7';
const RING: u8 = b'8';
const CEDILLA: u8 = b'9';
const CARON: u8 = b'A';
const STROKE: u8 = b'B';
const MACRON: u8 = b'C';
const OGONEK: u8 = b'D';
const DOUBLE_ACUTE: u8 = b'E';
const DOT_ABOVE: u8 = b'F';
const BREVE: u8 = b'G';
const OTHER_MARK: u8 = b'H';

/// Lowercase Latin letters that have no canonical decomposition (so NFD leaves them whole):
/// (mark, letters, their base letters). o-slash, l-stroke, h-stroke, t-stroke, eth; dotless i,
/// kra, eng, apostrophe-n, long s, l with middle dot.
const UNDECOMPOSED: [(u8, &str, &str); 2] = [
    (STROKE, "\u{f8}\u{142}\u{127}\u{167}\u{f0}", "olhtd"),
    (
        OTHER_MARK,
        "\u{131}\u{138}\u{14b}\u{149}\u{17f}\u{140}",
        "iknnsl",
    ),
];

/// Ligatures and letters written as two (ae, oe, sharp s, thorn, ij): each part is a letter
/// with [`OTHER_MARK`].
const EXPANDED: [(char, &str); 5] = [
    ('\u{e6}', "ae"),
    ('\u{153}', "oe"),
    ('\u{df}', "ss"),
    ('\u{fe}', "th"),
    ('\u{133}', "ij"),
];

#[derive(Debug)]
enum Primary {
    Space,
    Punct(char),
    /// Digits without leading zeros ("0" for zero).
    Number(String),
    /// Index in [`ALPHABET`].
    Letter(usize),
    Other(char),
}

#[derive(Debug)]
struct Unit {
    primary: Primary,
    mark: u8,
    upper: bool,
    /// Leading zeros of a number.
    zeros: usize,
}

impl Unit {
    fn new(primary: Primary, upper: bool) -> Self {
        Self {
            primary,
            mark: NO_MARK,
            upper,
            zeros: 0,
        }
    }
}

fn letter(c: char) -> Option<usize> {
    ALPHABET.iter().position(|&l| l == c)
}

/// Punctuation and symbols that sort before numbers: ASCII, Latin-1 (U+00A1-U+00BF except the
/// letters U+00AA, U+00B5, U+00BA; plus U+00D7 and U+00F7) and General Punctuation
/// (U+2010-U+205E).
fn is_punct(c: char) -> bool {
    c.is_ascii_punctuation()
        || (('\u{a1}'..='\u{bf}').contains(&c) && !matches!(c, '\u{aa}' | '\u{b5}' | '\u{ba}'))
        || matches!(c, '\u{d7}' | '\u{f7}')
        || ('\u{2010}'..='\u{205e}').contains(&c)
}

/// A lowercase character after NFD as alphabet letters (more than one for ligatures) and its
/// mark. `None`: not a Latin letter.
fn base_letter(c: char) -> Option<(Vec<usize>, u8)> {
    if let Some(i) = letter(c) {
        return Some((vec![i], NO_MARK));
    }
    for (mark, letters, bases) in UNDECOMPOSED {
        if let Some(i) = letters.chars().position(|x| x == c) {
            return Some((vec![letter(bases.chars().nth(i)?)?], mark));
        }
    }
    let (_, parts) = EXPANDED.iter().find(|(x, _)| *x == c)?;
    Some((parts.chars().filter_map(letter).collect(), OTHER_MARK))
}

/// Applies a combining mark (U+0300-U+036F) to the unit before it. Breve, circumflex and horn
/// make the Vietnamese letters (a-breve, a/e/o-circumflex, o/u-horn) on the right base; every
/// other mark goes to the secondary level (the first one counts). `false`: the unit takes no
/// marks, or this is not a combining mark, so the caller keeps it as a character of its own.
fn combine(u: &mut Unit, m: char) -> bool {
    if !('\u{300}'..='\u{36f}').contains(&m) {
        return false;
    }
    let base = match u.primary {
        Primary::Letter(i) => Some(ALPHABET[i]),
        Primary::Other(_) => None,
        _ => return false,
    };
    let to = match (m, base) {
        ('\u{306}', Some('a')) => Some('\u{103}'),
        ('\u{302}', Some('a')) => Some('\u{e2}'),
        ('\u{302}', Some('e')) => Some('\u{ea}'),
        ('\u{302}', Some('o')) => Some('\u{f4}'),
        ('\u{31b}', Some('o')) => Some('\u{1a1}'),
        ('\u{31b}', Some('u')) => Some('\u{1b0}'),
        _ => None,
    };
    if let Some(i) = to.and_then(letter) {
        u.primary = Primary::Letter(i);
        return true;
    }
    let mark = match m {
        '\u{300}' | '\u{340}' => GRAVE,
        '\u{301}' | '\u{341}' => ACUTE,
        '\u{303}' => TILDE,
        '\u{309}' => HOOK,
        '\u{323}' => DOT_BELOW,
        '\u{302}' => CIRCUMFLEX,
        '\u{306}' => BREVE,
        '\u{308}' => DIAERESIS,
        '\u{30a}' => RING,
        '\u{327}' | '\u{326}' => CEDILLA,
        '\u{30c}' => CARON,
        '\u{304}' => MACRON,
        '\u{328}' => OGONEK,
        '\u{30b}' => DOUBLE_ACUTE,
        '\u{307}' => DOT_ABOVE,
        _ => OTHER_MARK,
    };
    if u.mark == NO_MARK {
        u.mark = mark;
    }
    true
}

fn units(name: &str) -> Vec<Unit> {
    let mut out: Vec<Unit> = Vec::new();
    let mut space = false;
    let mut digits = String::new();
    let flush = |out: &mut Vec<Unit>, digits: &mut String| {
        if digits.is_empty() {
            return;
        }
        let value = digits.trim_start_matches('0');
        let value = if value.is_empty() { "0" } else { value };
        out.push(Unit {
            zeros: digits.len() - value.len(),
            ..Unit::new(Primary::Number(value.to_owned()), false)
        });
        digits.clear();
    };
    // Canonical decomposition first, so every precomposed letter is its base plus combining
    // marks and one rule handles NFC and NFD input alike.
    for c in name.trim().nfd() {
        if c.is_ascii_digit() {
            if space {
                out.push(Unit::new(Primary::Space, false));
                space = false;
            }
            digits.push(c);
            continue;
        }
        flush(&mut out, &mut digits);
        if c.is_whitespace() {
            // Runs of whitespace count as one space; trimmed names have none at the ends.
            space = true;
            continue;
        }
        if std::mem::take(&mut space) {
            out.push(Unit::new(Primary::Space, false));
        }
        let upper = !c.to_lowercase().eq(std::iter::once(c));
        for l in c.to_lowercase() {
            if let Some(last) = out.last_mut()
                && combine(last, l)
            {
                continue;
            }
            if let Some((letters, mark)) = base_letter(l) {
                for i in letters {
                    out.push(Unit {
                        mark,
                        ..Unit::new(Primary::Letter(i), upper)
                    });
                }
            } else if is_punct(l) {
                out.push(Unit::new(Primary::Punct(l), false));
            } else {
                out.push(Unit::new(Primary::Other(l), upper));
            }
        }
    }
    flush(&mut out, &mut digits);
    out
}

/// A non-negative number as bytes that sort numerically: its digit count's length, the
/// digit count, then the digits. Any length works and no encoding is a prefix of another.
fn push_number(out: &mut String, digits: &str) {
    let len = digits.len().to_string();
    out.push(char::from(
        b'0' + u8::try_from(len.len()).unwrap_or(u8::MAX - b'0'),
    ));
    out.push_str(&len);
    out.push_str(digits);
}

/// `lead`, then the code point as 6 uppercase hex digits (they sort in value order).
fn push_code(out: &mut String, lead: char, c: char) {
    out.push(lead);
    let n = u32::from(c);
    for shift in (0..6).rev() {
        let digit = char::from_digit((n >> (shift * 4)) & 0xf, 16).unwrap_or('0');
        out.push(digit.to_ascii_uppercase());
    }
}

/// The sort key of a tag name, compared as raw bytes (SQLite BINARY = Rust `String` order).
///
/// Collation follows CLDR Vietnamese, then three levels separated by a space (lower than any
/// weight, so "abc" < "abcd" and a later level only breaks ties):
/// 1. Primary, one unit per character, case-insensitive:
///    - `!` a whitespace run (trimmed at the ends, a run counts as one space);
///    - `"` + 6 hex digits: punctuation and symbols (ASCII, Latin-1, U+2010-U+205E), by code
///      point;
///    - `0` + a number: an ASCII digit run without its leading zeros, as its length's length,
///      its length, its digits ("Card 2" < "Card 10" < "Card 100");
///    - `A`.. one byte per letter of the Vietnamese alphabet: a, a-breve, a-circumflex, b, c,
///      d, d-stroke, e, e-circumflex, f ... o, o-circumflex, o-horn, p ... u, u-horn, v ... z
///      (so a name starting with d-stroke sorts after every d word); other Latin letters fold
///      to their base letter (e-acute to e, n-tilde to n), ligatures expand (ae, sharp s to ss);
///    - `~` + 6 hex digits: anything else (emoji, CJK, other scripts), lowercased, by code
///      point, so after letters.
/// 2. Secondary, one byte per unit: `0` none, then the tones grave `1` < hook `2` < tilde `3`
///    < acute `4` < dot below `5` (CLDR `vi`), then other diacritics `6`..`H`.
/// 3. Tertiary, per unit: `0` lowercase < `1` uppercase; for a number, its count of leading
///    zeros (so "Card 2" < "Card 02" < "Card 002").
///
/// The name is put in NFD (canonical decomposition) first, so NFC and NFD input give the same
/// key and every Latin letter with combining marks folds by one rule; marks on a non-Latin
/// character also count at the secondary level. Never
/// empty (an empty name is two separators), so an empty stored key always means "not yet
/// computed". Equal keys ("a  b" and "a b") tie, and the caller breaks ties by id.
#[must_use]
pub fn tag_sort_key(name: &str) -> String {
    let units = units(name);
    let mut key = String::with_capacity(units.len() * 3 + 2);
    for u in &units {
        match &u.primary {
            Primary::Space => key.push(SPACE),
            Primary::Punct(c) => push_code(&mut key, PUNCT, *c),
            Primary::Number(d) => {
                key.push(NUMBER);
                push_number(&mut key, d);
            }
            Primary::Letter(i) => {
                key.push(char::from(LETTER + u8::try_from(*i).unwrap_or(0)));
            }
            Primary::Other(c) => push_code(&mut key, OTHER, *c),
        }
    }
    key.push(LEVEL);
    key.extend(units.iter().map(|u| char::from(u.mark)));
    key.push(LEVEL);
    for u in &units {
        if matches!(u.primary, Primary::Number(_)) {
            push_number(&mut key, &u.zeros.to_string());
        } else {
            key.push(if u.upper { '1' } else { '0' });
        }
    }
    key
}

#[cfg(test)]
mod tests {
    use super::tag_sort_key;

    /// The expected order, top to bottom.
    const SORTED: &[&str] = &[
        "",
        "2024",
        "a",
        "A",
        "\u{e0}",
        "\u{1ea3}",
        "\u{e3}",
        "\u{e1}",
        "\u{1ea1}",
        "\u{1ea0}",
        "a b",
        "a-b",
        "ab",
        "abc",
        "abcd",
        "\u{103}n chay",
        "\u{103}n v\u{1eb7}t",
        "\u{e2}m nh\u{1ea1}c",
        "\u{1ea8}m th\u{1ef1}c",
        "Ba",
        "Caf\u{e9}",
        "Cafe 2",
        "Ch\u{e8}",
        "Du l\u{1ecb}ch",
        "D\u{1eeb}a",
        "dz\u{f4}",
        "\u{110}\u{e0} L\u{1ea1}t",
        "\u{110}\u{e0} N\u{1eb5}ng",
        "Eclair",
        "\u{c9}cole",
        "\u{e9}lan",
        "\u{ca}-\u{111}\u{ea}",
        "H\u{e0} N\u{1ed9}i",
        "na\u{ef}ve",
        "\u{f1}andu",
        "Nguy\u{1ec5}n",
        "Ostrich",
        "\u{d4} mai",
        "\u{1ed1}ng h\u{fa}t",
        "\u{1a0} k\u{ec}a",
        "Ph\u{1edf}",
        "Strasse",
        "Stra\u{df}e",
        "Th\u{1ebb} 1",
        "Th\u{1ebb} 2",
        "Th\u{1ebb} 02",
        "Th\u{1ebb} 10",
        "Th\u{1ebb} 100",
        "Th\u{1ebb} 2024",
        "Ti\u{1ebf}ng Anh",
        "U\u{1ed1}ng",
        "\u{1af}u \u{111}\u{e3}i",
        "V\u{1ecb}t",
        "Zebra",
        "zebra 1",
        "\u{3a9}mega",
        "\u{4e2d}\u{6587}",
        "\u{1f35c} Ph\u{1edf}",
    ];

    #[test]
    fn a_shuffled_list_sorts_by_key() {
        let mut list: Vec<&str> = SORTED.to_vec();
        // A fixed shuffle (reverse, then interleave) so the test is deterministic.
        list.reverse();
        let (a, b) = list.split_at(list.len() / 2);
        let mut mixed: Vec<&str> = b.iter().zip(a).flat_map(|(x, y)| [*x, *y]).collect();
        mixed.extend(b.iter().skip(a.len()));
        assert_eq!(mixed.len(), SORTED.len());
        mixed.sort_by_key(|n| tag_sort_key(n));
        assert_eq!(mixed, SORTED);
    }

    #[test]
    fn every_pair_in_order_and_distinct() {
        for w in SORTED.windows(2) {
            let (a, b) = (tag_sort_key(w[0]), tag_sort_key(w[1]));
            assert!(a < b, "{:?} ({a:?}) < {:?} ({b:?})", w[0], w[1]);
        }
    }

    #[test]
    fn the_key_format() {
        assert_eq!(tag_sort_key(""), "  ");
        // "Da" with d-stroke and a-grave: d-stroke is the 7th letter (G), grave tone, first
        // letter uppercase.
        assert_eq!(tag_sort_key("\u{110}\u{e0}"), "GA 01 10");
        // "The 10" (hook on e): t h e, space, number 10 (length 2: "1" "2" "10"); T upper.
        assert_eq!(tag_sort_key("Th\u{1ebb} 10"), "ZLH!01210 00200 1000110");
        // "The 02": number 2 with one leading zero.
        assert_eq!(tag_sort_key("Th\u{1ebb} 02"), "ZLH!0112 00200 1000111");
        assert_eq!(tag_sort_key("\u{1f35c}"), "~01F35C 0 0");
        assert_eq!(tag_sort_key("a!"), "A\"000021 00 00");
    }

    #[test]
    fn nfd_and_nfc_give_the_same_key() {
        // (NFC, NFD): Vietnamese (d-stroke, a-breve with dot below in both mark orders, u-horn
        // with grave, e-circumflex with acute), then other Latin letters: s-comma, a-caron,
        // w-grave, e-acute, n-tilde, and a whole word.
        for (nfc, nfd) in [
            (
                "\u{110}\u{1eb7}c s\u{1ea3}n",
                "\u{110}a\u{323}\u{306}c sa\u{309}n",
            ),
            ("\u{1eb7}", "a\u{306}\u{323}"),
            ("\u{1eeb}", "u\u{31b}\u{300}"),
            ("\u{1ebe}", "E\u{302}\u{301}"),
            ("\u{218}osea", "S\u{326}osea"),
            ("\u{219}", "s\u{326}"),
            ("\u{1ce}", "a\u{30c}"),
            ("\u{1e80}", "W\u{300}"),
            ("\u{c9}", "E\u{301}"),
            ("\u{f1}", "n\u{303}"),
        ] {
            assert_eq!(tag_sort_key(nfc), tag_sort_key(nfd), "{nfc:?}");
        }
    }

    #[test]
    fn marked_latin_letters_fold_to_their_base() {
        // Each sorts right after its bare letter and before the next letter, not with "other".
        for (bare, marked, next) in [
            ("s", "\u{219}", "t"),
            ("a", "\u{1ce}", "b"),
            ("w", "\u{1e81}", "x"),
            ("e", "\u{e9}", "f"),
            ("n", "\u{f1}", "o"),
            ("o", "\u{f8}", "p"),
        ] {
            let (b, m, n) = (tag_sort_key(bare), tag_sort_key(marked), tag_sort_key(next));
            assert!(
                b < m && m < n,
                "{bare:?} {b:?} < {marked:?} {m:?} < {next:?} {n:?}"
            );
        }
    }

    #[test]
    fn whitespace_is_trimmed_and_collapsed() {
        assert_eq!(tag_sort_key("  a \t b "), tag_sort_key("a b"));
        assert_eq!(
            tag_sort_key("Th\u{1ebb}  10"),
            tag_sort_key("Th\u{1ebb} 10")
        );
    }

    #[test]
    fn long_numbers_compare_by_value() {
        let big = format!("n {}", "9".repeat(150));
        let bigger = format!("n 1{}", "0".repeat(150));
        assert!(tag_sort_key(&big) < tag_sort_key(&bigger));
        assert!(tag_sort_key("n 0") < tag_sort_key("n 1"));
        assert_eq!(&tag_sort_key("n 000")[..6], &tag_sort_key("n 0")[..6]);
    }

    #[test]
    fn keys_are_printable_ascii_and_never_empty() {
        for n in SORTED {
            let k = tag_sort_key(n);
            assert!(!k.is_empty());
            assert!(k.bytes().all(|b| (0x20..0x7f).contains(&b)), "{n:?}: {k:?}");
        }
    }
}
