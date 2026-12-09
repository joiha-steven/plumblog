//! The asset paths a `theme.toml` names.

use super::motion::line_at;

/// Paths under `assets/` named in `theme.toml` (`[fonts] preload`, `preload_by_lang`,
/// `[js] files`, the font files of the `[typography]` set), as `(line, path)`.
pub(super) fn manifest_assets(src: &str, manifest: &toml::Table) -> Vec<(Option<usize>, String)> {
    let strings = |v: Option<&toml::Value>| -> Vec<String> {
        v.and_then(toml::Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let fonts = manifest.get("fonts");
    let mut paths = strings(fonts.and_then(|f| f.get("preload")));
    if let Some(by) = fonts
        .and_then(|f| f.get("preload_by_lang"))
        .and_then(toml::Value::as_table)
    {
        for v in by.values() {
            paths.extend(strings(Some(v)));
        }
    }
    paths.extend(strings(manifest.get("js").and_then(|j| j.get("files"))));
    // A theme on the typography engine ships the files of its font set in assets/fonts.
    // So does each style that brings its own set (`[typography.styles.<option>.<value>]`).
    let typography = manifest.get("typography");
    let mut sets: Vec<&str> = typography
        .and_then(|t| t.get("font_set"))
        .and_then(toml::Value::as_str)
        .into_iter()
        .collect();
    for table in typography
        .and_then(|t| t.get("styles"))
        .and_then(toml::Value::as_table)
        .into_iter()
        .flat_map(|by_option| by_option.values())
        .filter_map(toml::Value::as_table)
        .flat_map(toml::Table::values)
    {
        sets.extend(table.get("font_set").and_then(toml::Value::as_str));
    }
    for set in sets {
        paths.extend(
            plumblog_typography::set_files(set)
                .unwrap_or_default()
                .into_iter()
                .map(|f| format!("assets/fonts/{f}")),
        );
    }
    paths
        .into_iter()
        .filter(|p| p.starts_with("assets/"))
        .map(|p| {
            let line = src.find(&format!("\"{p}\"")).map(|at| line_at(src, at));
            (line, p)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::manifest_assets;

    #[test]
    fn a_styles_own_font_set_files_are_asked_for_too() {
        let src = "[typography]\nengine = 1\nfont_set = \"system\"\n\n[typography.styles.style.x]\nfont_set = \"writer\"\n";
        let manifest: toml::Table = toml::from_str(src).unwrap();
        let paths = manifest_assets(src, &manifest);
        assert!(
            paths
                .iter()
                .any(|(_, p)| p.starts_with("assets/fonts/inter")),
            "{paths:?}"
        );
    }
}
