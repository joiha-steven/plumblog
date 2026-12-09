//! The raw cap on the CSS the spring theme inlines (spring.rs and extensions.rs hold it). The
//! base stays here; growth goes in `budgets/<date>-<slug>.txt` as a `theme-css <bytes>` line
//! with its reason, read the same way as `scripts/budget` (which also validates those files).
//! Reader CSS is budgeted at 15 KB compressed; the raw cap only keeps growth visible in review.

use std::path::Path;

const BASE: i64 = 40_000;

/// The theme options measured against the cap, values as stored JSON: the defaults, and each
/// choice or toggle that ships its own stylesheet on every page (all of them together).
pub const CONFIGURATIONS: [&[(&str, &str)]; 3] = [
    &[],
    &[("index_layout", "\"cloud\"")],
    &[
        ("index_layout", "\"cloud\""),
        ("frame", "true"),
        ("date_style", "\"full\""),
    ],
];

/// Base plus every `theme-css` line under `budgets/`.
pub fn css_raw_cap() -> usize {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../budgets");
    let mut cap = BASE;
    for e in std::fs::read_dir(&dir).unwrap() {
        let path = e.unwrap().path();
        if path.extension().is_none_or(|x| x != "txt") {
            continue;
        }
        for line in std::fs::read_to_string(&path).unwrap().lines() {
            let mut words = line.split_whitespace();
            if words.next() == Some("theme-css") {
                let n = words.next().unwrap_or_default();
                cap += n
                    .parse::<i64>()
                    .unwrap_or_else(|_| panic!("{}: '{n}' is not a number", path.display()));
            }
        }
    }
    usize::try_from(cap).unwrap()
}
