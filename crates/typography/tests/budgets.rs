//! Size budgets per sheet and per set. The base stays here; growth goes in
//! `budgets/<date>-<slug>.txt` as `typography-sheet-<name> <bytes>` or
//! `typography-set-<name> <bytes>` with its reason (`scripts/budget` reads and validates them; this test calls it).
//! Reader CSS has its own 15 KB budget; these make each part's growth visible in review.

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The effective cap, from the one parser: `scripts/budget <key> <base>` (base plus every
/// `budgets/` line for the key).
fn cap(key: &str, base: i64) -> usize {
    let out = Command::new(root().join("scripts/budget"))
        .args([key, &base.to_string()])
        .output()
        .expect("run scripts/budget");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .unwrap()
        .trim()
        .parse()
        .expect("a number")
}

fn check(key: &str, base: i64, size: usize) {
    // Noted for the growth-against-main table (scripts/budget --growth); a failure to note never fails the test.
    let _ = Command::new(root().join("scripts/budget"))
        .args(["--record", key, &size.to_string()])
        .status();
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
fn the_layout_sheet_is_within_its_budget() {
    // Raw bytes of typography/sheets/layout.css; the reader inlines it minified.
    let size = std::fs::read(root().join("typography/sheets/layout.css"))
        .unwrap()
        .len();
    println!("typography-sheet-layout: {size} B");
    check("typography-sheet-layout", 3_250, size);
}

/// Total woff2 bytes of every file the set lists, in the folder it is installed to.
fn set_size(name: &str) -> usize {
    let json: serde_json::Value =
        serde_json::from_str(plumblog_typography::set_json(name).unwrap()).unwrap();
    let dir = root().join(json["install"].as_str().unwrap());
    json["generated"]["file"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            std::fs::read(Path::new(&dir).join(f["name"].as_str().unwrap()))
                .unwrap()
                .len()
        })
        .sum()
}

#[test]
fn the_writer_set_is_within_its_budget() {
    let size = set_size("writer");
    println!("typography-set-writer: {size} B");
    check("typography-set-writer", 287_000, size);
}

#[test]
fn the_magazine_set_is_within_its_budget() {
    let size = set_size("magazine");
    println!("typography-set-magazine: {size} B");
    check("typography-set-magazine", 287_000, size);
}

#[test]
fn the_book_set_is_within_its_budget() {
    let size = set_size("book");
    println!("typography-set-book: {size} B");
    check("typography-set-book", 246_000, size);
}
