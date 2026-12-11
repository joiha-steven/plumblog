//! The comments script ships inside the Worker: its size has a cap, and only a post that takes
//! comments carries it (docs/ARCHITECTURE.md, Themes: Comments).

use plumblog_render::core_js_len;

/// Raw bytes after `build.rs` strips comment lines and indentation. Base cap; growth goes in
/// `budgets/<date>-<slug>.txt` as `core-js-comments` lines (scripts/budget).
const BASE: i64 = 11_112;

/// Base plus every `core-js-comments` line under `budgets/`.
fn cap() -> i64 {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../budgets");
    let mut cap = BASE;
    for e in std::fs::read_dir(&dir).unwrap() {
        let path = e.unwrap().path();
        if path.extension().is_none_or(|x| x != "txt") {
            continue;
        }
        for line in std::fs::read_to_string(&path).unwrap().lines() {
            let mut words = line.split_whitespace();
            if words.next() == Some("core-js-comments") {
                let n = words.next().unwrap_or_default();
                cap += n
                    .parse::<i64>()
                    .unwrap_or_else(|_| panic!("{}: '{n}'", path.display()));
            }
        }
    }
    cap
}

#[test]
fn the_comments_script_fits_its_cap() {
    let len = i64::try_from(core_js_len("comments").expect("the comments script ships")).unwrap();
    // Noted for the growth-against-main table (scripts/budget --growth); a failure to note never fails the test.
    let _ = std::process::Command::new(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/budget"),
    )
    .args(["--record", "core-js-comments", &len.to_string()])
    .status();
    let cap = cap();
    println!("comments.js: {len} bytes (cap {cap})");
    assert!(
        len < cap,
        "comments.js grew to {len} bytes (cap {cap}); add 'core-js-comments {}' to this PR's \
         budgets/<date>-<slug>.txt with a why line (scripts/budget --over)",
        len + 4 - cap
    );
}
