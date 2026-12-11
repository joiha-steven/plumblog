//! `was = "old_key"` (or a list) on an option: the key(s) it replaced in earlier versions.
//! Read-time only: [`carry`] lends an old stored value to the new key when that has no row of
//! its own; nothing is rewritten or deleted, so rolling back to the old version still reads
//! the old key. Saving in the admin writes the new key.

use crate::options::{OptionDecl, check_value, is_key};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};

const MAX_WAS: usize = 8;

/// The old keys, in the order the declaration lists them (a single string is a list of one).
#[derive(Serialize, Debug)]
pub(crate) struct Was(pub Vec<String>);

impl<'de> Deserialize<'de> for Was {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum OneOrMany {
            One(String),
            Many(Vec<String>),
        }
        Ok(Self(match OneOrMany::deserialize(d)? {
            OneOrMany::One(k) => vec![k],
            OneOrMany::Many(v) => v,
        }))
    }
}

fn olds(d: &OptionDecl) -> &[String] {
    d.was.as_ref().map_or(&[], |w| &w.0)
}

/// Checks every `was` against the other declarations; the error names the option.
pub(crate) fn check(decls: &BTreeMap<String, OptionDecl>) -> Result<(), String> {
    let mut claimed: BTreeMap<&str, &str> = BTreeMap::new();
    for (key, d) in decls {
        let list = olds(d);
        if d.was.is_some() && list.is_empty() {
            return Err(format!("options.{key}: was is empty"));
        }
        if list.len() > MAX_WAS {
            return Err(format!("options.{key}: was has more than {MAX_WAS} keys"));
        }
        let mut seen = BTreeSet::new();
        for old in list {
            let at = format!("options.{key}: was {old:?}");
            if !is_key(old) {
                return Err(format!(
                    "{at}: option keys are lowercase letters, digits and _"
                ));
            }
            if old == key {
                return Err(format!("{at} is the option's own key"));
            }
            if decls.contains_key(old) {
                return Err(format!("{at} is a declared option"));
            }
            if !seen.insert(old.as_str()) {
                return Err(format!("{at} is listed twice"));
            }
            if let Some(other) = claimed.insert(old, key) {
                return Err(format!("{at} is also the was of options.{other}"));
            }
        }
    }
    Ok(())
}

/// A stored key some option names in `was`: an expected leftover, not an unknown key.
pub(crate) fn claimed(decls: &BTreeMap<String, OptionDecl>, stored_key: &str) -> bool {
    decls
        .values()
        .any(|d| olds(d).iter().any(|o| o == stored_key))
}

/// For each declared option with no stored row of its own, the first old key that has a row
/// is its candidate: validated like any stored value. `Ok` is the value, `Err` the reason it
/// failed (the default stays); the option key and the old key it came from ride along.
fn candidates<'a>(
    decls: &'a BTreeMap<String, OptionDecl>,
    stored: &'a [(String, String)],
) -> impl Iterator<Item = (&'a str, &'a str, Result<Json, String>)> {
    let row = move |k: &str| stored.iter().find(|(s, _)| s == k).map(|(_, raw)| raw);
    decls.iter().filter_map(move |(key, d)| {
        if row(key).is_some() {
            return None;
        }
        let (old, raw) = olds(d).iter().find_map(|o| row(o).map(|r| (o, r)))?;
        let checked = serde_json::from_str::<Json>(raw)
            .map_err(|e| format!("not JSON: {e}"))
            .and_then(|v| check_value(d, &v));
        Some((key.as_str(), old.as_str(), checked))
    })
}

/// Lends each candidate to `out` (the resolved values); a refused one reports one problem
/// and leaves the default.
pub(crate) fn carry(
    decls: &BTreeMap<String, OptionDecl>,
    owner: &str,
    stored: &[(String, String)],
    out: &mut BTreeMap<String, Json>,
    problems: &mut Vec<String>,
) {
    for (key, old, checked) in candidates(decls, stored) {
        match checked {
            Ok(v) => {
                out.insert(key.to_owned(), v);
            }
            Err(reason) => problems.push(format!(
                "option.invalid owner={owner} key={key} reason=carried from {old}: {reason}; using the default"
            )),
        }
    }
}

impl crate::options::Schema {
    /// The carried values as rows (`key`, JSON) the way they would be stored: what the admin's
    /// options answer adds, so its form shows what the page uses. A refused value adds nothing.
    #[must_use]
    pub fn carried(&self, stored: &[(String, String)]) -> Vec<(String, String)> {
        candidates(&self.decls, stored)
            .filter_map(|(key, _, checked)| Some((key.to_owned(), checked.ok()?.to_string())))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::options::{Group, OptionDecl, Owner, Schema};
    use serde_json::json;
    use std::collections::BTreeMap;

    #[derive(serde::Deserialize)]
    struct Src {
        options: BTreeMap<String, OptionDecl>,
    }

    fn schema(toml: &str) -> Result<Schema, String> {
        let src = format!("[options]\n{toml}");
        let src: Src = serde_json::from_str(&plumblog_i18n::toml_to_json(&src).unwrap()).unwrap();
        let strings = std::iter::once(("l".to_owned(), String::new())).collect();
        let groups: BTreeMap<String, Group> = BTreeMap::new();
        Schema::check("t", src.options, groups, &strings, Owner::Plugin)
    }

    const RENAMED: &str =
        "[options.size]\ntype='number'\nlabel='l'\nmin=1\nmax=9\ndefault=3\nwas='width'\n";
    const OLD: &str = "[options.width]\ntype='number'\nlabel='l'\nmin=1\nmax=9\ndefault=3\n";

    fn rows(r: &[(&str, &str)]) -> Vec<(String, String)> {
        r.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect()
    }

    #[test]
    fn carried_rows_are_what_the_page_uses_and_nothing_else() {
        let sc = schema(RENAMED).unwrap();
        assert_eq!(sc.carried(&rows(&[("width", "7")])), rows(&[("size", "7")]));
        // The admin gets the value the page uses: invalid old value, or an own row, adds nothing.
        assert!(sc.carried(&rows(&[("width", "70")])).is_empty());
        assert!(
            sc.carried(&rows(&[("width", "7"), ("size", "4")]))
                .is_empty()
        );
        assert!(sc.carried(&rows(&[])).is_empty());
    }

    #[test]
    fn rename_keeps_the_value_and_old_key_is_not_unknown() {
        let (v, p) = schema(RENAMED)
            .unwrap()
            .resolve("p", &rows(&[("width", "7")]));
        assert_eq!(v["size"], json!(7));
        assert!(p.is_empty(), "{p:?}");
    }

    #[test]
    fn invalid_old_value_falls_back_with_one_problem() {
        let (v, p) = schema(RENAMED)
            .unwrap()
            .resolve("p", &rows(&[("width", "70")]));
        assert_eq!(v["size"], json!(3));
        assert_eq!(p.len(), 1);
        assert!(p[0].starts_with("option.invalid owner=p key=size reason=carried from width:"));
    }

    #[test]
    fn own_row_wins_over_the_old_key() {
        let s = schema(RENAMED).unwrap();
        let (v, _) = s.resolve("p", &rows(&[("width", "7"), ("size", "5")]));
        assert_eq!(v["size"], json!(5));
        // An invalid own row is the default, not the old value.
        let (v, p) = s.resolve("p", &rows(&[("width", "7"), ("size", "50")]));
        assert_eq!(v["size"], json!(3));
        assert_eq!(p.len(), 1);
    }

    #[test]
    fn the_old_version_still_reads_the_old_key() {
        let stored = rows(&[("width", "7")]);
        let (v, p) = schema(OLD).unwrap().resolve("p", &stored);
        assert_eq!(v["width"], json!(7));
        assert!(p.is_empty());
    }

    #[test]
    fn first_listed_old_key_with_a_row_wins() {
        let s = schema(&RENAMED.replace("was='width'", "was=['a','b']")).unwrap();
        let (v, p) = s.resolve("p", &rows(&[("b", "6"), ("a", "4")]));
        assert_eq!(v["size"], json!(4));
        assert!(p.is_empty());
        let (v, _) = s.resolve("p", &rows(&[("b", "6")]));
        assert_eq!(v["size"], json!(6));
        let (_, p) = s.resolve("p", &rows(&[("c", "6")]));
        assert_eq!(p, ["option.unknown owner=p key=c"]);
    }

    #[test]
    fn bad_declarations_are_refused() {
        let with = |was: &str| schema(&RENAMED.replace("was='width'", was));
        for (was, why) in [
            ("was='size'", "own key"),
            ("was=['a','a']", "twice"),
            ("was='Bad-Key'", "lowercase"),
            ("was=[]", "empty"),
            ("was=['a','b','c','d','e','f','g','h','i']", "more than 8"),
        ] {
            let e = with(was).err().unwrap_or_default();
            assert!(e.contains("options.size") && e.contains(why), "{was}: {e}");
        }
        let declared = format!("{RENAMED}{OLD}");
        assert!(schema(&declared).unwrap_err().contains("declared option"));
        let two = format!(
            "{RENAMED}[options.other]\ntype='toggle'\nlabel='l'\ndefault=false\nwas='width'\n"
        );
        assert!(schema(&two).unwrap_err().contains("also the was"));
    }

    #[test]
    fn was_is_in_the_declarations_view() {
        let out = schema(&format!("{RENAMED}{}", OLD.replace("width", "plain")))
            .unwrap()
            .declarations("p", None, "en", &|k| k.to_owned())
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        let opts = v["options"].as_array().unwrap();
        let by = |k: &str| opts.iter().find(|o| o["key"] == k).unwrap();
        assert_eq!(by("size")["was"], json!(["width"]));
        assert_eq!(by("plain")["was"], json!(null));
    }
}
