//! The shared update fixtures (`crates/release/fixtures/`, decision 2026-12-07-update-js): the
//! Rust rules must give every case's `expect`; tools/update-test/fixtures.test.mjs holds the JS
//! twin (crates/worker/js/update-*.mjs) to the same manifest, so the two cannot drift apart.
//!
//! `PLUMBLOG_WRITE_FIXTURES=1` rewrites the generated files; `PLUMBLOG_BLESS_FIXTURES=1` writes
//! every case's `expect` from the Rust result (review the diff: it is the contract).

mod release_fixtures {
    pub mod generate;
    pub mod hostile;
    pub mod run;
}

use release_fixtures::{generate, run};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixtures() -> PathBuf {
    root().join("crates/release/fixtures")
}

fn env_on(name: &str) -> bool {
    std::env::var(name).is_ok_and(|v| v == "1")
}

#[test]
fn fixture_files_are_the_generated_ones() {
    let dir = fixtures();
    let files = generate::files();
    let mut names = BTreeSet::new();
    for (path, bytes) in &files {
        assert!(names.insert(path.clone()), "{path} generated twice");
        let at = dir.join(path);
        if env_on("PLUMBLOG_WRITE_FIXTURES") {
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(&at, bytes).unwrap();
        } else {
            let disk = std::fs::read(&at)
                .unwrap_or_else(|e| panic!("{path}: {e} (run with PLUMBLOG_WRITE_FIXTURES=1)"));
            assert!(
                disk == *bytes,
                "{path} differs from the generator (PLUMBLOG_WRITE_FIXTURES=1 rewrites it)"
            );
        }
    }
    let mut on_disk = Vec::new();
    run::walk(&dir, &dir, &mut on_disk);
    for p in on_disk {
        assert!(
            p == "manifest.json" || names.contains(&p),
            "{p} is in the fixture folder but not generated"
        );
    }
}

fn set(v: impl IntoIterator<Item = String>) -> BTreeSet<String> {
    v.into_iter().collect()
}

#[test]
fn rust_rules_pass_every_fixture_case() {
    let dir = fixtures();
    let path = dir.join("manifest.json");
    let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let ctx = run::Ctx {
        dir: dir.clone(),
        migrations: root().join("migrations"),
    };
    let bless = env_on("PLUMBLOG_BLESS_FIXTURES");

    let kinds = set(run::KINDS.iter().map(ToString::to_string));
    let declared: Vec<String> = serde_json::from_value(manifest["kinds"].clone()).unwrap();
    assert_eq!(
        set(declared),
        kinds,
        "manifest.kinds differs from the Rust runner's KINDS"
    );

    let mut names = BTreeSet::new();
    let mut used_kinds = BTreeSet::new();
    let mut files = BTreeSet::new();
    let mut migrations = BTreeSet::new();
    let mut failures = Vec::new();
    for case in manifest["cases"].as_array_mut().unwrap() {
        let name = case["name"].as_str().expect("case name").to_string();
        assert!(names.insert(name.clone()), "case {name} twice");
        let kind = case["kind"].as_str().expect("case kind").to_string();
        assert!(kinds.contains(&kind), "{name}: unknown kind {kind}");
        used_kinds.insert(kind.clone());
        let input = case["input"].clone();
        assert!(input.is_object(), "{name}: input is not an object");
        for k in run::FILE_KEYS {
            if let Some(p) = input.get(k).and_then(Value::as_str) {
                files.insert(p.to_string());
            }
        }
        if let Some(m) = input.get("migration").and_then(Value::as_str) {
            migrations.insert(m.to_string());
        }
        let got = run::run(&ctx, &kind, &input);
        if bless {
            case["expect"] = got;
        } else if case.get("expect").is_none() {
            failures.push(format!("{name}: no expect"));
        } else if case["expect"] != got {
            failures.push(format!("{name}: expected {}\n  got {got}", case["expect"]));
        }
    }
    assert_eq!(used_kinds, kinds, "a kind has no case");
    let mut on_disk = Vec::new();
    run::walk(&dir, &dir, &mut on_disk);
    let on_disk = set(on_disk.into_iter().filter(|p| p != "manifest.json"));
    assert_eq!(
        files, on_disk,
        "fixture files and the files the cases read differ"
    );
    let real = set(std::fs::read_dir(root().join("migrations"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| Path::new(n).extension().is_some_and(|e| e == "sql")));
    assert_eq!(
        migrations, real,
        "every file in migrations/ needs a sql case, and only those"
    );
    if bless {
        let text = serde_json::to_string_pretty(&manifest).unwrap() + "\n";
        std::fs::write(&path, text).unwrap();
    }
    assert!(
        failures.is_empty(),
        "{} case(s) differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
