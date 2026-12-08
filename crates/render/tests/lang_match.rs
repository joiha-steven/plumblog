//! A page's language finds the nearest catalog: `zh-TW` and `ZH-HANT` read `zh-hant`, `es-419`
//! reads `es`, and a language with no catalog reads English (no cross fallback between the two
//! Chinese scripts).

mod common;

use common::runtime;
use plumblog_render::Theme;
use std::path::Path;

fn theme(extra: &[(&str, &str)]) -> Theme {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes/spring");
    let mut files = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(text) = std::fs::read_to_string(&p) {
                let rel = p
                    .strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                // Only English from disk: the test brings its own catalogs, and the shipped
                // ones would answer for them.
                if rel.starts_with("locales/") && rel != "locales/en.toml" {
                    continue;
                }
                files.push((rel, text));
            }
        }
    }
    files.extend(
        extra
            .iter()
            .map(|(p, t)| ((*p).to_owned(), (*t).to_owned())),
    );
    Theme::load(
        &runtime(files.iter().map(|(a, b)| (a, b))),
        None,
        Vec::new(),
        "/a",
    )
    .unwrap()
}

const HANT: (&str, &str) = (
    "locales/zh-hant.toml",
    "[meta]\ndescription = \"traditional\"\n",
);
const HANS: (&str, &str) = (
    "locales/zh-hans.toml",
    "[meta]\ndescription = \"simplified\"\n",
);
const ES: (&str, &str) = ("locales/es.toml", "[meta]\ndescription = \"spanish\"\n");

#[test]
fn page_language_finds_the_nearest_catalog() {
    let t = theme(&[HANT, HANS, ES]);
    for lang in ["zh-hant", "zh-TW", "ZH-HANT", "zh_HK", "zh-Hant-TW"] {
        assert_eq!(
            t.description(lang).as_deref(),
            Some("traditional"),
            "{lang}"
        );
    }
    for lang in ["zh-hans", "zh", "zh-CN", "zh-SG"] {
        assert_eq!(t.description(lang).as_deref(), Some("simplified"), "{lang}");
    }
    assert_eq!(t.description("es-419").as_deref(), Some("spanish"));
}

#[test]
fn a_missing_chinese_script_reads_english_not_the_other_one() {
    let t = theme(&[HANS]);
    let english = t.description("en");
    assert!(english.is_some());
    assert_eq!(t.description("zh-TW"), english);
    assert_eq!(t.description("zh-CN").as_deref(), Some("simplified"));
}
