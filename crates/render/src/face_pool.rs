//! Font rules shared between a theme's own `faces_css` and its style choices' are stored once in
//! the pushed document (`fonts.faces_pool`, spring's book and magazine share most of writer's):
//! a style's `faces_css` names a shared rule by a comment, `/*f3*/` for the theme's fourth rule and
//! `/*p0*/` for the first pooled one, and the Worker puts the rule back at load. A Worker from
//! before this reads the comment as plain CSS (it is stripped), so such a style only loses the
//! shared rules; it never fails to load. `pack` runs at build or push time, `expand` at load.

use std::collections::BTreeMap;

const FACE: &str = "@font-face{";

/// The rules of a font sheet, each starting at `@font-face{`. Anything before the first rule
/// stays attached to it, so joining the pieces gives the sheet back.
fn rules(css: &str) -> Vec<&str> {
    let mut at: Vec<usize> = css.match_indices(FACE).map(|(i, _)| i).collect();
    if at.first().is_none_or(|&i| i != 0) {
        at.insert(0, 0);
    }
    at.push(css.len());
    at.windows(2).map(|w| &css[w[0]..w[1]]).collect()
}

/// The sheets with shared rules replaced by markers, and the pool those markers point past the
/// theme's own rules. A sheet that would not expand back to itself is left whole.
#[must_use]
pub fn pack(theme: &str, styles: &mut [&mut String]) -> Vec<String> {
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
        if expand(&packed, theme, &pool) == **s {
            **s = packed;
        }
    }
    pool
}

/// `css` with its `/*f<n>*/` and `/*p<n>*/` markers replaced by the rules they name.
#[must_use]
pub fn expand(css: &str, theme: &str, pool: &[String]) -> String {
    if !css.contains("/*") {
        return css.to_owned();
    }
    let own = rules(theme);
    let mut out = String::with_capacity(css.len() * 2);
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 2..];
        let Some(end) = tail.find("*/") else { break };
        let body = &tail[..end];
        let rule = body.split_at_checked(1).and_then(|(k, n)| {
            let n: usize = n.parse().ok()?;
            match k {
                "f" => own.get(n).copied(),
                "p" => pool.get(n).map(String::as_str),
                _ => None,
            }
        });
        out.push_str(rule.unwrap_or_default());
        rest = &tail[end + 2..];
    }
    out.push_str(rest);
    out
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
        let pool = pack(a, &mut [&mut b, &mut c]);
        assert_eq!(pool, vec!["@font-face{x:3}"]);
        assert_eq!(b, "/*f1*//*p0*/@font-face{x:9}");
        assert_eq!(c, "/*p0*//*f1*/");
        assert_eq!(expand(&b, a, &pool), b0);
        assert_eq!(expand(&c, a, &pool), c0);
    }

    #[test]
    fn a_sheet_without_markers_is_returned_as_is() {
        assert_eq!(expand("a{b:c}", "", &[]), "a{b:c}");
        assert_eq!(expand("", "", &[]), "");
    }
}
