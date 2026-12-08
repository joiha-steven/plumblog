//! Whether a `SETUP_SECRET` is too weak to create the first owner with
//! (docs/decisions/2026-12-08-first-run-setup.md). The secret is typed by a person into the
//! Deploy to Cloudflare form, and until the owner exists anyone on the internet may guess at
//! it, rate-limited like sign-in; so a short or patterned one is refused outright, before any
//! comparison. A heuristic, deliberately strict: a refusal costs the owner one edit in the
//! Cloudflare dashboard, a weak secret costs the blog.

/// Fewest characters (Unicode scalar values) a secret may have.
pub const MIN_CHARS: usize = 20;
/// Fewest different characters: rules out `aaaa...`, `abab...` and most keyboard mashing.
pub const MIN_DISTINCT: usize = 8;
/// Fewest characters left once common words, sequences, keyboard rows, repeats and a
/// repeated block are taken out.
pub const MIN_LEFT: usize = 12;

/// Why a secret is refused. Never carries the secret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weakness {
    TooShort,
    TooFewDistinct,
    Pattern,
}

/// Words people put in a secret they mean to remember, lowercase.
const WORDS: &[&str] = &[
    "password", "passw0rd", "qwerty", "letmein", "welcome", "admin", "secret", "changeme",
    "iloveyou", "monkey", "dragon", "plumblog", "setup", "blog", "login", "master",
];

/// Keyboard rows; a stretch of 4 or more of one, either way, counts as a pattern.
const ROWS: &[&str] = &["1234567890", "qwertyuiop", "asdfghjkl", "zxcvbnm"];

/// `b` follows `a` in a sequence (`1` then `2`, `c` then `b`, `9` then `0`).
fn steps(a: char, b: char) -> bool {
    let (x, y) = (u32::from(a), u32::from(b));
    x.checked_add(1) == Some(y)
        || y.checked_add(1) == Some(x)
        || matches!((a, b), ('9', '0') | ('0', '9'))
}

/// Marks every character of every occurrence of `pat` in `s`.
fn mark_all(s: &[char], pat: &[char], marked: &mut [bool]) {
    if pat.is_empty() || pat.len() > s.len() {
        return;
    }
    for i in 0..=s.len() - pat.len() {
        if s[i..i + pat.len()] == *pat {
            marked[i..i + pat.len()].iter_mut().for_each(|m| *m = true);
        }
    }
}

/// Marks runs of 3+ characters that step by one in the same direction, and runs of 3+ of
/// one character.
fn mark_runs(s: &[char], marked: &mut [bool]) {
    let mut start = 0;
    for i in 1..=s.len() {
        let go = i < s.len()
            && (steps(s[i - 1], s[i]) || s[i - 1] == s[i])
            && (i - start < 2 || same_way(s[i - 2], s[i - 1], s[i]));
        if !go {
            if i - start >= 3 {
                marked[start..i].iter_mut().for_each(|m| *m = true);
            }
            start = if i < s.len() && (steps(s[i - 1], s[i]) || s[i - 1] == s[i]) {
                i - 1
            } else {
                i
            };
        }
    }
}

/// `a b c` keep one direction: all equal, or all up, or all down (digits wrap).
fn same_way(a: char, b: char, c: char) -> bool {
    let up = |x: char, y: char| {
        u32::from(x).checked_add(1) == Some(u32::from(y)) || (x, y) == ('9', '0')
    };
    let down = |x: char, y: char| up(y, x);
    (a == b && b == c) || (up(a, b) && up(b, c)) || (down(a, b) && down(b, c))
}

/// The shortest block the whole string repeats, if it repeats one at least twice.
fn period(s: &[char]) -> Option<usize> {
    (1..=s.len() / 2).find(|&p| s.len().is_multiple_of(p) && s.chunks(p).all(|c| c == &s[..p]))
}

/// `None` when `secret` may be used; otherwise the first rule it breaks.
#[must_use]
pub fn weakness(secret: &str) -> Option<Weakness> {
    let s: Vec<char> = secret.chars().flat_map(char::to_lowercase).collect();
    if secret.chars().count() < MIN_CHARS {
        return Some(Weakness::TooShort);
    }
    let mut distinct = s.clone();
    distinct.sort_unstable();
    distinct.dedup();
    if distinct.len() < MIN_DISTINCT {
        return Some(Weakness::TooFewDistinct);
    }
    let mut marked = vec![false; s.len()];
    for w in WORDS {
        mark_all(&s, &w.chars().collect::<Vec<_>>(), &mut marked);
    }
    for row in ROWS {
        let row: Vec<char> = row.chars().collect();
        for len in 4..=row.len() {
            for part in row.windows(len) {
                mark_all(&s, part, &mut marked);
                let back: Vec<char> = part.iter().rev().copied().collect();
                mark_all(&s, &back, &mut marked);
            }
        }
    }
    mark_runs(&s, &mut marked);
    let mut left = marked.iter().filter(|m| !**m).count();
    if let Some(p) = period(&s) {
        left = left.min(p);
    }
    (left < MIN_LEFT).then_some(Weakness::Pattern)
}

#[cfg(test)]
mod tests {
    use super::{Weakness, weakness};

    #[test]
    fn strong_secrets_pass() {
        for ok in [
            "kV9#tq2Lw7!xRb4Zp0Mf",
            "Xq7vN2pL9cR4tY8wB3mK6hJ1",
            "correct horse battery staple",
            "otter-maple-quartz-violin-81",
            "9f3a1c77e2b04d58aa6c0e91b7d24f60",
        ] {
            assert_eq!(weakness(ok), None, "{ok}");
        }
    }

    #[test]
    fn short_ones_fail_first() {
        assert_eq!(weakness(""), Some(Weakness::TooShort));
        assert_eq!(weakness("kV9#tq2Lw7!xRb4Zp0M"), Some(Weakness::TooShort));
        // Twenty characters counted as characters, not bytes.
        assert_eq!(
            weakness(
                "\u{103}\u{e2}\u{111}\u{ea}\u{f4}\u{1a1}\u{1b0}\u{e1}\u{e0}\u{1ea3}\u{e3}\u{1ea1}\u{e9}\u{e8}\u{1ebb}\u{1ebd}\u{1eb9}\u{ed}\u{ec}\u{1ec9}"
            ),
            None
        );
    }

    #[test]
    fn few_distinct_characters_fail() {
        for bad in [
            "aaaaaaaaaaaaaaaaaaaaaaaa",
            "abababababababababababab",
            "1122334411223344112233",
        ] {
            assert_eq!(weakness(bad), Some(Weakness::TooFewDistinct), "{bad}");
        }
    }

    #[test]
    fn patterns_fail() {
        for bad in [
            "12345678901234567890",
            "abcdefghijklmnopqrstuvwxyz",
            "zyxwvutsrqponmlkjihgfedcba",
            "Password1234567890!!",
            "Password!Password!Password!",
            "qwertyuiopasdfghjkl123",
            "Ab3$xY7!Ab3$xY7!Ab3$xY7!",
            "my-blog-admin-setup-2026",
            "letmein-letmein-welcome-99",
        ] {
            assert_eq!(weakness(bad), Some(Weakness::Pattern), "{bad}");
        }
    }
}
