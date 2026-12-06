//! Every option a shipped theme or plugin declares carries a help text in both languages: the
//! admin shows it behind the "?" beside the option, so an option without one is a gap.
//! A new option ships its help in the same change.

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn manifests() -> Vec<(PathBuf, &'static str)> {
    let mut found = Vec::new();
    for (dir, file) in [("plugins", "plugin.toml"), ("themes", "theme.toml")] {
        for entry in std::fs::read_dir(root().join(dir)).expect("folder exists") {
            let path = entry.expect("entry").path();
            if path.join(file).is_file() {
                found.push((path, file));
            }
        }
    }
    assert!(!found.is_empty(), "no shipped theme or plugin found");
    found
}

fn text(path: &Path) -> toml::Table {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .parse()
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn every_shipped_option_has_help_in_en_and_vi() {
    let mut problems = Vec::new();
    for (dir, file) in manifests() {
        let manifest = text(&dir.join(file));
        let Some(options) = manifest.get("options").and_then(toml::Value::as_table) else {
            continue;
        };
        let en = text(&dir.join("locales/en.toml"));
        let vi = text(&dir.join("locales/vi.toml"));
        for (name, option) in options {
            let Some(help) = option.get("help").and_then(toml::Value::as_str) else {
                problems.push(format!("{}: option `{name}` has no help", dir.display()));
                continue;
            };
            // `options.x_help` is the key `x_help` in the table `options`.
            let (table, key) = help.split_once('.').expect("a dotted help key");
            for (lang, locale) in [("en", &en), ("vi", &vi)] {
                let has = locale
                    .get(table)
                    .and_then(|t| t.get(key))
                    .and_then(toml::Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty());
                if !has {
                    problems.push(format!(
                        "{}: help `{help}` is missing in {lang}",
                        dir.display()
                    ));
                }
            }
        }
    }
    assert!(
        problems.is_empty(),
        "options without help:\n{}",
        problems.join("\n")
    );
}
