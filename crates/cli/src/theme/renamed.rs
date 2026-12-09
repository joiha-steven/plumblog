//! `theme.renamed_key`: a locale key the default theme renamed. A pushed theme that still sets
//! the old name is not broken (the default theme's text fills the new one), but its own words
//! there are silently no longer read, so the check names the key to rename.

use super::finding::{Finding, Kind, Level};

/// `(section, old, new)`: `[date] short` held the medium date pattern until the `date_style`
/// option (docs/decisions/2026-12-09-date-style.md) named it `medium`.
const RENAMED: [(&str, &str, &str); 1] = [("date", "short", "medium")];

/// One warning per renamed key a file under `locales/` still sets, at its line; `files` is
/// `(path, text)` pairs.
pub(super) fn check<'a>(files: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<Finding> {
    let mut out = Vec::new();
    for (path, text) in files {
        let toml = std::path::Path::new(path)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("toml"));
        if !(path.starts_with("locales/") && toml) {
            continue;
        }
        let Ok(table) = toml::from_str::<toml::Table>(text) else {
            continue; // the loader's own finding names a file that does not parse
        };
        for (section, old, new) in RENAMED {
            let set = table
                .get(section)
                .and_then(toml::Value::as_table)
                .is_some_and(|t| t.contains_key(old));
            if set {
                let finding = Finding::new(
                    Level::Warning,
                    Kind::ThemeRenamedKey,
                    path,
                    line(text, section, old),
                );
                out.push(
                    finding
                        .arg("old", format!("{section}.{old}"))
                        .arg("new", format!("{section}.{new}")),
                );
            }
        }
    }
    out
}

/// The 1-based line of `key = ...` inside `[section]`, when it is written that plainly.
fn line(text: &str, section: &str, key: &str) -> Option<usize> {
    let mut inside = false;
    for (i, l) in text.lines().enumerate() {
        let l = l.trim();
        if l.starts_with('[') {
            inside = l == format!("[{section}]");
        } else if inside && l.split('=').next().is_some_and(|k| k.trim() == key) {
            return Some(i + 1);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_date_short_is_named_with_its_new_key() {
        let out = check([
            (
                "locales/en.toml",
                "[date]\nmonth_1 = \"Jan\"\nshort = \"{day} {month}\"\n",
            ),
            ("locales/vi.toml", "[date]\nmedium = \"{day} {month}\"\n"),
            ("templates/home.html", "[date]\nshort = 1\n"),
        ]);
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0].file, "locales/en.toml");
        assert_eq!(out[0].line, Some(3));
        assert_eq!(out[0].level, Level::Warning);
        assert_eq!(
            out[0].args,
            vec![
                ("old", "date.short".to_owned()),
                ("new", "date.medium".to_owned())
            ]
        );
    }

    #[test]
    fn a_short_key_in_another_section_is_fine() {
        let theme = "[lang_short]\nshort = \"x\"\n[date]\nmedium = \"m\"\n";
        assert!(check([("locales/en.toml", theme)]).is_empty());
    }
}
