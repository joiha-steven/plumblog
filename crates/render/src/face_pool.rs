//! Font rules shared between a theme's own `faces_css` and its style choices' are stored once in
//! the pushed document (`fonts.faces_pool`, spring's book and magazine share most of writer's):
//! a style's `faces_css` names a shared rule by a comment, `/*f3*/` for the theme's fourth rule and
//! `/*p0*/` for the first pooled one, and the Worker puts the rule back at load. A document that
//! uses markers is stamped `THEME_API_POOL`, so a Worker from before this refuses it at install
//! instead of serving styles without their shared rules. `pack` runs at build or push time,
//! `expand` at load, and only when the document carries `faces_pool`.

use std::collections::BTreeMap;

const FACE: &str = "@font-face{";

/// A theme saves at least this many bytes or stays in the old shape: a document with markers
/// needs a newer Worker (`THEME_API_POOL`), which a few hundred bytes do not justify.
const MIN_SAVING: usize = 4096;

/// The rules of a font sheet, each starting at `@font-face{`. Anything before the first rule
/// stays attached to it, so joining the pieces gives the sheet back.
fn rules(css: &str) -> Vec<&str> {
    // Byte scans, not `match_indices`/`find`: those pull the substring searcher into the Worker.
    let mut at = vec![0];
    for (i, &b) in css.as_bytes().iter().enumerate() {
        if b == b'@' && i > 0 && css[i..].starts_with(FACE) {
            at.push(i);
        }
    }
    at.push(css.len());
    at.windows(2).map(|w| &css[w[0]..w[1]]).collect()
}

/// Where the next `/*` at or after `from` starts.
fn open_comment(css: &str, from: usize) -> Option<usize> {
    let b = css.as_bytes();
    (from..b.len().saturating_sub(1)).find(|&i| b[i] == b'/' && b[i + 1] == b'*')
}

/// The sheets with shared rules replaced by markers, and the pool those markers point past the
/// theme's own rules. A sheet that would not expand back to itself is left whole. `None`, and
/// nothing changed, when it saves under [`MIN_SAVING`] or any input already holds something shaped like a marker: the loader
/// would take it for one.
#[must_use]
pub fn pack(theme: &str, styles: &mut [&mut String]) -> Option<Vec<String>> {
    pack_saving(theme, styles, MIN_SAVING)
}

fn pack_saving(theme: &str, styles: &mut [&mut String], min: usize) -> Option<Vec<String>> {
    if has_marker(theme) || styles.iter().any(|s| has_marker(s)) {
        return None;
    }
    let own = rules(theme);
    let own_at: BTreeMap<&str, usize> =
        own.iter().enumerate().rev().map(|(i, r)| (*r, i)).collect();
    let mut uses: BTreeMap<String, usize> = BTreeMap::new();
    for s in styles.iter() {
        let mut seen = std::collections::BTreeSet::new();
        for r in rules(s) {
            if !own_at.contains_key(r) && r.starts_with(FACE) && seen.insert(r.to_owned()) {
                *uses.entry(r.to_owned()).or_default() += 1;
            }
        }
    }
    let before: Vec<String> = styles.iter().map(|s| (**s).clone()).collect();
    let mut pool: Vec<String> = Vec::new();
    let mut pool_at: BTreeMap<String, usize> = BTreeMap::new();
    for s in styles.iter_mut() {
        let packed: String = rules(s)
            .into_iter()
            .map(|r| {
                if !r.starts_with(FACE) || r.contains("/*") {
                    r.to_owned()
                } else if let Some(i) = own_at.get(r) {
                    format!("/*f{i}*/")
                } else if uses.get(r).is_some_and(|&n| n > 1) {
                    let i = *pool_at.entry(r.to_owned()).or_insert_with(|| {
                        pool.push(r.to_owned());
                        pool.len() - 1
                    });
                    format!("/*p{i}*/")
                } else {
                    r.to_owned()
                }
            })
            .collect();
        if expand(&packed, theme, &pool).is_ok_and(|e| e == **s) {
            **s = packed;
        }
    }
    let kept: usize =
        styles.iter().map(|s| s.len()).sum::<usize>() + pool.iter().map(String::len).sum::<usize>();
    if before.iter().map(String::len).sum::<usize>() < kept + min {
        for (s, b) in styles.iter_mut().zip(before) {
            **s = b;
        }
        return None;
    }
    Some(pool)
}

/// The marker at the start of `s` (`/*f3*/`, `/*p0*/`): its kind, number and length.
fn marker(s: &str) -> Option<(char, usize, usize)> {
    let b = s.as_bytes();
    if b.len() < 6 || b[0] != b'/' || b[1] != b'*' || !matches!(b[2], b'f' | b'p') {
        return None;
    }
    let mut n = 0usize;
    let mut end = 3;
    while end < b.len() && b[end].is_ascii_digit() {
        n = n.checked_mul(10)?.checked_add(usize::from(b[end] - b'0'))?;
        end += 1;
    }
    if end == 3 || b.get(end) != Some(&b'*') || b.get(end + 1) != Some(&b'/') {
        return None;
    }
    Some((char::from(b[2]), n, end + 2))
}

fn has_marker(css: &str) -> bool {
    let mut at = 0;
    while let Some(i) = open_comment(css, at) {
        if marker(&css[i..]).is_some() {
            return true;
        }
        at = i + 2;
    }
    false
}

/// `css` with its `/*f<n>*/` and `/*p<n>*/` markers replaced by the rules they name; any other
/// text, comments included, stays as it is.
///
/// # Errors
/// A marker names a rule that is not there.
pub fn expand(css: &str, theme: &str, pool: &[String]) -> Result<String, String> {
    let Some(mut next) = open_comment(css, 0) else {
        return Ok(css.to_owned());
    };
    let own = rules(theme);
    let mut out = String::with_capacity(css.len() * 2);
    let mut at = 0;
    loop {
        let i = next;
        out.push_str(&css[at..i]);
        let Some((kind, n, len)) = marker(&css[i..]) else {
            out.push_str("/*");
            at = i + 2;
            match open_comment(css, at) {
                Some(j) => next = j,
                None => break,
            }
            continue;
        };
        let rule = if kind == 'f' {
            own.get(n).copied()
        } else {
            pool.get(n).map(String::as_str)
        };
        let Some(rule) = rule else {
            return Err(["font rule marker ", &css[i..i + len], " names no rule"].concat());
        };
        out.push_str(rule);
        at = i + len;
        match open_comment(css, at) {
            Some(j) => next = j,
            None => break,
        }
    }
    out.push_str(&css[at..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_rules_round_trip_and_cost_a_marker() {
        let a = "@font-face{x:1}@font-face{x:2}";
        let mut b = "@font-face{x:2}@font-face{x:3}@font-face{x:9}".to_owned();
        let mut c = "@font-face{x:3}@font-face{x:2}".to_owned();
        let (b0, c0) = (b.clone(), c.clone());
        let pool = pack_saving(a, &mut [&mut b, &mut c], 0).unwrap();
        assert_eq!(pool, vec!["@font-face{x:3}"]);
        assert_eq!(b, "/*f1*//*p0*/@font-face{x:9}");
        assert_eq!(c, "/*p0*//*f1*/");
        assert_eq!(expand(&b, a, &pool).unwrap(), b0);
        assert_eq!(expand(&c, a, &pool).unwrap(), c0);
    }

    #[test]
    fn a_sheet_without_markers_is_returned_as_is() {
        assert_eq!(expand("a{b:c}", "", &[]).unwrap(), "a{b:c}");
        assert_eq!(expand("", "", &[]).unwrap(), "");
    }

    #[test]
    fn other_comments_and_an_unclosed_one_stay_as_written() {
        let css = "a{}/*x*/b{}/*f/*p1*/c{}/*";
        assert_eq!(
            expand(css, "", &["P".into(), "Q".into()]).unwrap(),
            "a{}/*x*/b{}/*fQc{}/*"
        );
        assert_eq!(expand("a/*b", "", &[]).unwrap(), "a/*b");
    }

    #[test]
    fn a_marker_naming_nothing_is_an_error() {
        assert!(expand("/*p3*/", "", &["x".into()]).is_err());
        assert!(expand("/*f1*/", "@font-face{a}", &[]).is_err());
    }

    #[test]
    fn a_small_saving_leaves_everything_whole() {
        let a = "@font-face{x:1}";
        let mut b = "@font-face{x:1}@font-face{x:9}".to_owned();
        assert!(pack(a, &mut [&mut b]).is_none());
        assert_eq!(b, "@font-face{x:1}@font-face{x:9}");
    }

    #[test]
    fn a_sheet_that_already_holds_a_marker_stops_packing() {
        let mut b = "@font-face{x:2}/*f0*/".to_owned();
        assert!(pack_saving("@font-face{x:2}", &mut [&mut b], 0).is_none());
        assert_eq!(b, "@font-face{x:2}/*f0*/");
    }
}
