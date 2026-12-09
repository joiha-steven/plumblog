//! Every character Spring's chrome prints in a Latin-script language is covered by the
//! writer set's fallback faces (its own subsets plus the `symbols` blocks). The fallback faces
//! carry a unicode-range so a script's system font is not shadowed by a local Arial; a
//! character outside it, such as the arrow of "Older posts", falls to the system font and
//! changes the look. Generated from the files, not listed by hand.

use plumblog_typography::{Declaration, Prepared, Scope};
use std::path::{Path, PathBuf};

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            files(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// The `(from, to)` code points of the `unicode-range` of the face named `family`.
fn ranges(css: &str, family: &str) -> Vec<(u32, u32)> {
    let face = css
        .split("@font-face{")
        .find(|f| f.starts_with(&format!("font-family:{family};")))
        .unwrap_or_else(|| panic!("no face {family}"));
    let list = face
        .split("unicode-range:")
        .nth(1)
        .unwrap()
        .split('}')
        .next()
        .unwrap();
    list.split(',')
        .map(|r| {
            let r = r.trim().trim_start_matches("U+");
            let (a, b) = r.split_once('-').unwrap_or((r, r));
            (
                u32::from_str_radix(a, 16).unwrap(),
                u32::from_str_radix(b, 16).unwrap(),
            )
        })
        .collect()
}

#[test]
fn spring_chrome_characters_stay_in_the_fallback_ranges() {
    let decl: Declaration = serde_json::from_str(r#"{"engine":1,"font_set":"writer"}"#).unwrap();
    let css = Prepared::new(&decl, "F").unwrap().faces_css(Scope::All);
    let covered = ranges(&css, "Inter-fallback");

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes/spring");
    let mut all = Vec::new();
    files(&root, &mut all);
    let mut missing = std::collections::BTreeMap::<char, String>::new();
    for p in all {
        let rel = p
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let text_file = ["html", "css", "toml"]
            .iter()
            .any(|e| p.extension().is_some_and(|x| x == *e));
        // Other scripts are set in the reader's own fonts for that script, on purpose.
        let latin = !rel.starts_with("locales/")
            || ["en", "vi", "es"]
                .iter()
                .any(|l| rel == format!("locales/{l}.toml"));
        if !text_file || !latin {
            continue;
        }
        for c in std::fs::read_to_string(&p)
            .unwrap()
            .chars()
            .filter(|c| !c.is_ascii())
        {
            let n = c as u32;
            // CJK and Hangul (a language's own name in the switcher) are the system font's.
            if n >= 0x2E80 {
                continue;
            }
            if !covered.iter().any(|(a, b)| (*a..=*b).contains(&n)) {
                missing.entry(c).or_insert_with(|| rel.clone());
            }
        }
    }
    assert!(
        missing.is_empty(),
        "not covered by the set's fallback ranges (add them to `symbols` in typography/sets/writer.toml): {missing:?}"
    );
}
