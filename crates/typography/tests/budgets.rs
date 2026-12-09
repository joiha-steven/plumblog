//! Size budgets per sheet and per set. The base stays here; growth goes in
//! `budgets/<date>-<slug>.txt` as `typography-sheet-<name> <bytes>` or
//! `typography-set-<name> <bytes>` with its reason (`scripts/budget` validates those files).
//! Reader CSS has its own 15 KB budget; these make each part's growth visible in review.

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Base plus every `<key>` line under `budgets/`, read as `scripts/budget` reads them.
fn cap(key: &str, base: i64) -> usize {
    let mut cap = base;
    for e in std::fs::read_dir(root().join("budgets")).unwrap() {
        let path = e.unwrap().path();
        if path.extension().is_none_or(|x| x != "txt") {
            continue;
        }
        for line in std::fs::read_to_string(&path).unwrap().lines() {
            let mut words = line.split_whitespace();
            if words.next() == Some(key) {
                let n = words.next().unwrap_or_default();
                cap += n
                    .parse::<i64>()
                    .unwrap_or_else(|_| panic!("{}: '{n}' is not a number", path.display()));
            }
        }
    }
    usize::try_from(cap).unwrap()
}

fn check(key: &str, base: i64, size: usize) {
    let cap = cap(key, base);
    assert!(
        size <= cap,
        "{key}: measured {size} B > cap {cap} B. If intended, add `{key} {}` (growth + 3) to this PR's budgets/<date>-<slug>.txt (scripts/budget --over {key} {size} {cap})",
        size + 3 - cap
    );
}

#[test]
fn the_text_sheet_is_within_its_budget() {
    // Raw bytes of typography/sheets/text.css; the reader inlines it minified.
    let size = std::fs::read(root().join("typography/sheets/text.css"))
        .unwrap()
        .len();
    println!("typography-sheet-text: {size} B");
    check("typography-sheet-text", 7_900, size);
}

#[test]
fn the_writer_set_is_within_its_budget() {
    // Total woff2 bytes of every file the set lists, in the folder it is installed to.
    let json: serde_json::Value =
        serde_json::from_str(plumblog_typography::set_json("writer").unwrap()).unwrap();
    let dir = root().join(json["install"].as_str().unwrap());
    let size: usize = json["generated"]["file"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            std::fs::read(Path::new(&dir).join(f["name"].as_str().unwrap()))
                .unwrap()
                .len()
        })
        .sum();
    println!("typography-set-writer: {size} B");
    check("typography-set-writer", 287_000, size);
}
