//! The pure parts of the daily package update check: which version of each installed theme or
//! plugin is the one to check, in what order, what the cache says, and the UTC day.

use std::collections::BTreeMap;

use plumblog_model::package::Version;
use plumblog_model::package_index::{Offer, Skip};
use plumblog_model::package_store::PackageKind;
use plumblog_render::{API, THEME_API, THEME_API_POOL};
use serde_json::{Map, Value, json};

use super::fetch::reason_code;
use crate::d1::ThemeRow;

/// The installed version of a package the check compares offers with.
#[derive(Debug, PartialEq, Eq)]
pub struct Head {
    pub kind: PackageKind,
    pub id: String,
    pub version: String,
    pub hash: String,
}

impl Head {
    /// The package's entry in the cache.
    #[must_use]
    pub fn key(&self) -> String {
        cache_key(self.kind, &self.id)
    }
}

/// The cache entry's key: a theme by its bare id (as before plugins joined), a plugin as
/// `plugin:<id>` (ids never hold a colon). packages-update.mjs `cacheKey` reads the same.
#[must_use]
pub fn cache_key(kind: PackageKind, id: &str) -> String {
    match kind {
        PackageKind::Theme => id.to_owned(),
        PackageKind::Plugin => format!("plugin:{id}"),
    }
}

/// The api an offer's `api {min, max}` must hold: a theme's is the pushed theme format's
/// (`THEME_API`, as the check has used since it began), a plugin's the contract API its
/// `plugin.toml` `api` range is checked against at load (`plumblog_render::API`).
#[must_use]
pub const fn api(kind: PackageKind) -> u32 {
    match kind {
        PackageKind::Theme => THEME_API,
        PackageKind::Plugin => API,
    }
}

/// Every api an offer's range may hold for it to be read here: a theme's document shape is
/// either `THEME_API` or the pooled `THEME_API_POOL`.
#[must_use]
pub const fn apis(kind: PackageKind) -> &'static [u32] {
    match kind {
        PackageKind::Theme => &[THEME_API, THEME_API_POOL],
        PackageKind::Plugin => &[API],
    }
}

/// Per `kind` id: the active version, else the newest installed one. A row whose version is not
/// semver is ignored (the install path never writes one).
#[must_use]
pub fn heads(kind: PackageKind, rows: &[ThemeRow]) -> Vec<Head> {
    let mut best: BTreeMap<&str, (bool, Version, &ThemeRow)> = BTreeMap::new();
    for row in rows {
        let (id, version, _, status) = row;
        let Ok(v) = Version::parse(version) else {
            continue;
        };
        let active = status == "active";
        let better = best
            .get(id.as_str())
            .is_none_or(|(a, bv, _)| (active, &v) > (*a, bv));
        if better {
            best.insert(id, (active, v, row));
        }
    }
    best.into_values()
        .map(|(_, _, (id, version, hash, _))| Head {
            kind,
            id: id.clone(),
            version: version.clone(),
            hash: hash.clone(),
        })
        .collect()
}

/// `update_url` of a stored package document (`files["theme.toml.json"]` is theme.toml as JSON,
/// `files["plugin.toml.json"]` plugin.toml).
#[must_use]
pub fn update_url(document: &str, kind: PackageKind) -> Option<String> {
    let file = match kind {
        PackageKind::Theme => "theme.toml.json",
        PackageKind::Plugin => "plugin.toml.json",
    };
    let doc: Value = serde_json::from_str(document).ok()?;
    let manifest: Value = serde_json::from_str(doc.get("files")?.get(file)?.as_str()?).ok()?;
    manifest
        .get("update_url")?
        .as_str()
        .map(str::to_owned)
        .filter(|u| !u.is_empty())
}

/// The packages cache a previous run wrote, as keys ([`cache_key`]) to entries; anything unreadable is empty.
#[must_use]
pub fn previous(cache: Option<&str>) -> Map<String, Value> {
    cache
        .and_then(|t| serde_json::from_str::<Value>(t).ok())
        .and_then(|v| match v.get("packages")? {
            Value::Object(m) => Some(m.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// At most `max` of `heads`, themes and plugins together (one budget), those checked longest ago
/// first (never checked: first), then by key.
#[must_use]
pub fn oldest_first<'a>(heads: &'a [Head], prev: &Map<String, Value>, max: usize) -> Vec<&'a Head> {
    // An entry made for another version (the owner moved on since) counts as never checked.
    let at = |h: &Head| {
        prev.get(&h.key())
            .filter(|e| e.get("from").and_then(Value::as_str) == Some(h.version.as_str()))
            .and_then(|e| e.get("checked_at")?.as_u64())
            .unwrap_or(0)
    };
    // A selection, not a sort: a handful of themes, and no sort to compile into the wasm.
    let mut all: Vec<&Head> = heads.iter().collect();
    let mut out = Vec::new();
    while out.len() < max && !all.is_empty() {
        let first = (0..all.len()).min_by_key(|&i| (at(all[i]), all[i].key()));
        out.push(all.swap_remove(first.unwrap_or(0)));
    }
    out
}

/// What the check found for one id.
pub struct Found {
    pub from: String,
    pub update: Option<Offer>,
    pub error: Option<String>,
}

impl Found {
    /// An id that could not be checked: its entry still gets a `checked_at`, so it takes its
    /// turn at the back of the queue instead of starving the ids behind it.
    #[must_use]
    pub fn failed(from: &str, code: &str) -> Self {
        Self {
            from: from.to_owned(),
            update: None,
            error: Some(code.to_owned()),
        }
    }

    fn json(&self, now: u64) -> Value {
        json!({
            "from": self.from,
            "checked_at": now,
            "update": self.update.as_ref().map(|u| json!({
                "version": u.version_text,
                "url": u.url,
                "sha256": u.sha256,
                "size": u.size,
                "changelog": u.changelog,
            })),
            "error": self.error,
        })
    }
}

/// The cache document (`installed`: key to its checked version): the entries just found, the
/// earlier ones of ids still installed at the same version, and nothing for any other. `None` when it would equal what is stored (no write).
#[must_use]
pub fn merge(
    prev: &Map<String, Value>,
    installed: &[(&str, &str)],
    fresh: &[(String, Found)],
    now: u64,
) -> Option<String> {
    let mut packages = Map::new();
    for (id, e) in prev {
        // Still installed, at the version the entry was made for, and not just rechecked.
        let from = e.get("from").and_then(Value::as_str);
        let current = installed.iter().any(|(i, v)| i == id && Some(*v) == from);
        if current && !fresh.iter().any(|(f, _)| f == id) {
            packages.insert(id.clone(), e.clone());
        }
    }
    let kept_all = packages.len() == prev.len();
    if fresh.is_empty() && kept_all {
        return None;
    }
    for (id, f) in fresh {
        packages.insert(id.clone(), f.json(now));
    }
    Some(json!({ "checked_at": now, "packages": packages }).to_string())
}

/// The log code of a skipped offer.
#[must_use]
pub fn skip_code(s: Skip) -> String {
    match s {
        Skip::Url(r) => format!("url_{}", reason_code(r)),
        other => other.code().to_owned(),
    }
}

/// `YYYY-MM-DD` of a UTC time in ms (the day mark's name for a day).
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    reason = "a cron time in ms divided into days fits i64 many times over"
)]
pub fn utc_day(ms: f64) -> String {
    // Civil-from-days (H. Hinnant): days since 1970-01-01 to a proleptic Gregorian date.
    let z = (ms / 86_400_000.0).floor() as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, v: &str, status: &str) -> ThemeRow {
        (id.into(), v.into(), "h".repeat(64), status.into())
    }

    fn head_versions(rows: &[ThemeRow]) -> Vec<(String, String)> {
        heads(PackageKind::Theme, rows)
            .into_iter()
            .map(|h| (h.id, h.version))
            .collect()
    }

    #[test]
    fn the_active_version_wins_else_the_newest() {
        let rows = [
            row("a/one", "1.0.0", "previous"),
            row("a/one", "1.2.0", "active"),
            row("a/one", "2.0.0", "installed"),
            row("a/two", "1.9.0", "installed"),
            row("a/two", "1.10.0", "installed"),
            row("a/two", "1.2.0", "previous"),
            row("a/bad", "not-semver", "active"),
        ];
        assert_eq!(
            head_versions(&rows),
            [
                ("a/one".into(), "1.2.0".into()),
                ("a/two".into(), "1.10.0".into())
            ]
        );
        assert!(heads(PackageKind::Theme, &[]).is_empty());
    }

    #[test]
    fn a_plugin_head_has_its_own_cache_key_and_api() {
        let rows = [row("a/one", "1.0.0", "active")];
        let plugin = &heads(PackageKind::Plugin, &rows)[0];
        let theme = &heads(PackageKind::Theme, &rows)[0];
        assert_eq!(plugin.key(), "plugin:a/one");
        assert_eq!(theme.key(), "a/one", "themes keep their bare id key");
        assert_eq!(api(PackageKind::Plugin), API);
        assert_eq!(api(PackageKind::Theme), THEME_API);
        assert_eq!(apis(PackageKind::Theme), [THEME_API, THEME_API_POOL]);
        assert_eq!(apis(PackageKind::Plugin), [API]);
    }

    fn document(manifest: &str) -> String {
        json!({"files": {"theme.toml.json": manifest}}).to_string()
    }

    #[test]
    fn update_url_comes_from_the_stored_manifest() {
        let url = r#"{"update_url":"https://x.example/i.json"}"#;
        let got = update_url(&document(url), PackageKind::Theme);
        assert_eq!(got.as_deref(), Some("https://x.example/i.json"));
        // A plugin's address is in plugin.toml, and a theme.toml never stands in for it.
        let plugin = json!({"files": {"plugin.toml.json": url}}).to_string();
        assert_eq!(
            update_url(&plugin, PackageKind::Plugin).as_deref(),
            Some("https://x.example/i.json")
        );
        assert_eq!(update_url(&plugin, PackageKind::Theme), None);
        assert_eq!(update_url(&document(url), PackageKind::Plugin), None);
        for none in [
            document(r#"{"name":"paper"}"#),
            document(r#"{"update_url":""}"#),
            document(r#"{"update_url":7}"#),
            document("not json"),
            "{}".to_owned(),
            "nope".to_owned(),
        ] {
            assert_eq!(update_url(&none, PackageKind::Theme), None, "{none}");
        }
    }

    fn head(id: &str) -> Head {
        Head {
            kind: PackageKind::Theme,
            id: id.into(),
            version: "1.0.0".into(),
            hash: "h".into(),
        }
    }

    #[test]
    fn the_longest_unchecked_ids_go_first_and_at_most_max() {
        let heads: Vec<Head> = ["a/a", "a/b", "a/c", "a/d"].map(head).into();
        let prev = previous(Some(
            r#"{"packages":{"a/a":{"from":"1.0.0","checked_at":50},"a/b":{"from":"1.0.0","checked_at":10},"a/c":{"from":"1.0.0","checked_at":50}}}"#,
        ));
        let ids = |max| -> Vec<&str> {
            oldest_first(&heads, &prev, max)
                .into_iter()
                .map(|h| h.id.as_str())
                .collect()
        };
        assert_eq!(ids(8), ["a/d", "a/b", "a/a", "a/c"]);
        assert_eq!(ids(2), ["a/d", "a/b"]);
    }

    #[test]
    fn a_cache_that_cannot_be_read_is_empty() {
        for bad in [None, Some("x"), Some("[]"), Some(r#"{"packages":[]}"#)] {
            assert!(previous(bad).is_empty(), "{bad:?}");
        }
    }

    fn found(from: &str, error: Option<&str>) -> Found {
        Found {
            from: from.into(),
            update: None,
            error: error.map(str::to_owned),
        }
    }

    #[test]
    fn merge_keeps_what_was_not_rechecked_and_drops_what_is_gone() {
        let prev = previous(Some(
            r#"{"packages":{"a/keep":{"from":"1.0.0","checked_at":5},"a/gone":{"from":"1.0.0"},"a/redo":{"from":"1.0.0"}}}"#,
        ));
        let installed = [("a/keep", "1.0.0"), ("a/redo", "1.1.0"), ("a/new", "2.0.0")];
        let fresh = [
            ("a/redo".to_owned(), found("1.1.0", Some("index_json"))),
            ("a/new".to_owned(), found("2.0.0", None)),
        ];
        let out: Value =
            serde_json::from_str(&merge(&prev, &installed, &fresh, 99).unwrap()).unwrap();
        assert_eq!(out["checked_at"], 99);
        let p = out["packages"].as_object().unwrap();
        assert_eq!(p.keys().collect::<Vec<_>>(), ["a/keep", "a/new", "a/redo"]);
        assert_eq!(p["a/keep"]["checked_at"], 5);
        assert_eq!(p["a/redo"]["from"], "1.1.0");
        assert_eq!(p["a/redo"]["error"], "index_json");
        assert_eq!(p["a/redo"]["update"], Value::Null);
        assert_eq!(p["a/new"]["error"], Value::Null);
        assert_eq!(p["a/new"]["checked_at"], 99);
    }

    #[test]
    fn merge_writes_nothing_when_nothing_changed() {
        let prev = previous(Some(r#"{"packages":{"a/keep":{"from":"1.0.0"}}}"#));
        assert_eq!(merge(&prev, &[("a/keep", "1.0.0")], &[], 1), None);
        // An id that left the list is a change: the cache drops it.
        let out = merge(&prev, &[], &[], 1).unwrap();
        assert!(out.contains(r#""packages":{}"#));
    }

    #[test]
    fn ids_that_failed_before_the_fetch_do_not_starve_the_rest() {
        // Nine themes, eight of them with no update_url: day 1 checks the first eight and
        // records each (so they have a checked_at), day 2 must reach the ninth.
        let heads: Vec<Head> = (1..=9).map(|i| head(&format!("a/{i}"))).collect();
        let installed: Vec<(&str, &str)> = heads.iter().map(|h| (h.id.as_str(), "1.0.0")).collect();
        let mut prev = Map::new();
        let day1 = oldest_first(&heads, &prev, 8);
        assert_eq!(day1.len(), 8);
        let fresh: Vec<(String, Found)> = day1
            .iter()
            .map(|h| (h.id.clone(), Found::failed("1.0.0", "no_update_url")))
            .collect();
        let body = merge(&prev, &installed, &fresh, 100).unwrap();
        prev = previous(Some(&body));
        assert_eq!(prev["a/1"]["error"], "no_update_url");
        let day2 = oldest_first(&heads, &prev, 8);
        assert_eq!(day2[0].id, "a/9", "the one never checked goes first");
    }

    #[test]
    fn an_entry_for_another_version_is_dropped_and_checked_first() {
        let heads = [head("a/one"), head("a/two")];
        let prev = previous(Some(
            r#"{"packages":{"a/one":{"from":"0.9.0","checked_at":500,"update":{"version":"1.0.0"}},"a/two":{"from":"1.0.0","checked_at":900}}}"#,
        ));
        // `head` installs 1.0.0: a/one's entry was made for 0.9.0 and its update is the very
        // version now installed.
        let first = oldest_first(&heads, &prev, 1);
        assert_eq!(first[0].id, "a/one");
        let installed = [("a/one", "1.0.0"), ("a/two", "1.0.0")];
        let fresh = [("a/two".to_owned(), found("1.0.0", None))];
        let out: Value =
            serde_json::from_str(&merge(&prev, &installed, &fresh, 1000).unwrap()).unwrap();
        assert!(
            out["packages"].get("a/one").is_none(),
            "stale entry dropped"
        );
        // Nothing to write only when every kept entry is current.
        let current = previous(Some(r#"{"packages":{"a/one":{"from":"1.0.0"}}}"#));
        assert_eq!(merge(&current, &[("a/one", "1.0.0")], &[], 1), None);
    }

    #[test]
    fn utc_day_names_the_day() {
        assert_eq!(utc_day(0.0), "1970-01-01");
        assert_eq!(utc_day(1_795_737_600_000.0), "2026-11-27");
        assert_eq!(utc_day(1_795_737_600_000.0 + 86_399_999.0), "2026-11-27");
        assert_eq!(utc_day(1_795_737_600_000.0 + 86_400_000.0), "2026-11-28");
        assert_eq!(utc_day(951_782_400_000.0), "2000-02-29");
        assert_eq!(utc_day(4_107_542_400_000.0), "2100-03-01");
    }
}
