//! The shared package zip fixtures (`crates/cli/tests/package-fixtures/`, decision
//! 2026-12-08-package-zip): every case's zip and expected answer. This file generates them
//! (deterministic: Ed25519 signs deterministically) and runs every case through the Rust rules;
//! tools/package-test/zip.test.mjs runs the same cases through crates/worker/js/packages-zip.mjs.
//! `PLUMBLOG_WRITE_FIXTURES=1` rewrites the files; review the diff, it is the contract.

mod package_fixtures {
    pub mod cases;
    pub mod raw;
}

use package_fixtures::cases::cases;
use plumblog_cli::package;
use serde_json::{Value, json};
use std::path::PathBuf;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/package-fixtures")
}

fn answer(r: Result<package::Package, package::Reason>) -> Value {
    match r {
        Ok(p) => json!({"ok": {
            "id": p.id, "version": p.version, "files": p.files.len(),
            "signer": p.signer.map(|s| s.key_id), "kind": p.kind.as_str(),
        }}),
        Err(r) => json!({"error": r.as_str()}),
    }
}

#[test]
fn fixtures_are_generated_and_every_case_holds() {
    let cases = cases();
    let write = std::env::var("PLUMBLOG_WRITE_FIXTURES").is_ok_and(|v| v == "1");
    let mut manifest = Vec::new();
    for (name, bytes, expect) in &cases {
        let file = format!("{name}.zip");
        let at = dir().join(&file);
        if write {
            std::fs::create_dir_all(dir()).unwrap();
            std::fs::write(&at, bytes).unwrap();
        } else {
            let disk = std::fs::read(&at)
                .unwrap_or_else(|e| panic!("{file}: {e} (PLUMBLOG_WRITE_FIXTURES=1 writes it)"));
            assert!(
                disk == *bytes,
                "{file} differs from the generator (PLUMBLOG_WRITE_FIXTURES=1 rewrites it)"
            );
        }
        assert_eq!(answer(package::read(bytes)), *expect, "case {name}");
        manifest.push(json!({"name": name, "file": file, "expect": expect}));
    }
    let text = serde_json::to_string_pretty(&json!({"cases": manifest})).unwrap() + "\n";
    let path = dir().join("manifest.json");
    if write {
        std::fs::write(&path, &text).unwrap();
    } else {
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            text,
            "manifest.json is stale (PLUMBLOG_WRITE_FIXTURES=1)"
        );
    }
    let mut on_disk: Vec<String> = std::fs::read_dir(dir())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    on_disk.sort();
    let mut want: Vec<String> = cases
        .iter()
        .map(|(n, _, _)| format!("{n}.zip"))
        .chain(["manifest.json".to_owned()])
        .collect();
    want.sort();
    assert_eq!(on_disk, want, "a fixture file no case makes");
}
