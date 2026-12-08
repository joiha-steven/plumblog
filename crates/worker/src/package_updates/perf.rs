//! CPU of one daily check at its worst case, natively (`scripts/perf`): `MAX_IDS` indexes, each
//! as big as `INDEX_CAP` lets it be, parsed and picked from, then the cache merged and written.
//! The fetches are I/O (not CPU) and are left out.

use std::collections::BTreeMap;

use plumblog_model::package::Version;
use plumblog_model::package_index::pick;
use plumblog_render::THEME_API;
use serde_json::{Value, json};

use super::plan::{self, Found};
use super::{INDEX_CAP, MAX_IDS, index};

/// An index for `id` just under the cap: as many newer, compatible offers as fit.
fn full_index(id: &str) -> Vec<u8> {
    let offer = |n: usize| {
        json!({
            "version": format!("1.{n}.0"),
            "url": format!("https://themes.example.com/{id}/1.{n}.0.zip"),
            "sha256": "b".repeat(64),
            "size": 4096 + n,
            "api": { "min": 1, "max": 9 },
            "min_from": "0.1.0",
            "changelog": "Fixes a layout bug in the footer and adds a dark variant. ".repeat(8),
        })
    };
    let mut versions: Vec<Value> = Vec::new();
    loop {
        versions.push(offer(versions.len() + 1));
        let doc = json!({ "id": id, "versions": versions }).to_string();
        if doc.len() > INDEX_CAP || versions.len() > 100 {
            versions.pop();
            return json!({ "id": id, "versions": versions })
                .to_string()
                .into_bytes();
        }
    }
}

fn one_run(docs: &[(String, Vec<u8>)], prev: &BTreeMap<String, Value>) -> Option<String> {
    let active = Version::parse("1.0.0").expect("version");
    let mut fresh = BTreeMap::new();
    for (id, bytes) in docs {
        let parsed = index::parse(bytes, id).expect("index");
        let choice = pick(&parsed.offers, &active, THEME_API);
        fresh.insert(
            id.clone(),
            Found {
                from: "1.0.0".to_owned(),
                update: choice.update,
                error: None,
            },
        );
    }
    let installed: BTreeMap<&str, &str> =
        docs.iter().map(|(id, _)| (id.as_str(), "1.0.0")).collect();
    plan::merge(prev, &installed, &fresh, 1_700_000_000_000)
}

#[test]
fn package_updates_perf_daily_check() {
    let docs: Vec<(String, Vec<u8>)> = (0..MAX_IDS)
        .map(|i| {
            let id = format!("vendor/theme-{i}");
            let doc = full_index(&id);
            (id, doc)
        })
        .collect();
    assert!(
        docs.iter()
            .all(|(_, d)| d.len() > INDEX_CAP * 9 / 10 && d.len() <= INDEX_CAP)
    );
    let prev = plan::previous(one_run(&docs, &BTreeMap::new()).as_deref());
    assert_eq!(prev.len(), MAX_IDS);
    let best = (0..30)
        .map(|_| {
            let t = std::time::Instant::now();
            std::hint::black_box(one_run(&docs, &prev));
            t.elapsed()
        })
        .min()
        .unwrap();
    eprintln!("perf package update check, {MAX_IDS} full indexes: {best:?} (budget 5ms natively)");
    if std::env::var_os("PLUMBLOG_PERF_STRICT").is_some() {
        assert!(
            best.as_micros() < 5_000,
            "the daily check took {best:?} natively"
        );
    }
}
