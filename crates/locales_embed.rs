//! Which reader text the Worker embeds, shared by its build script (embeds it) and the
//! `reader_locales` example (writes the rest as a static asset): both include this file with
//! `#[path]`, so the two halves cannot disagree about who is in which (docs/ARCHITECTURE.md,
//! Budgets). `en` and `vi` are embedded; every other language's reader text (core minus the
//! admin and CLI sections, the default theme's locale file, each bundled plugin's) goes into
//! `/_i18n/reader.json`, loaded once per isolate.
// Each includer uses a different half.
#![allow(dead_code)]
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Languages whose reader text is embedded in the wasm.
pub const EMBEDDED_LANGS: &[&str] = &["en", "vi"];

/// `ja` for `locales/ja.toml` (a path inside the core folder, a theme or a plugin).
pub fn locale_lang(rel: &str) -> Option<&str> {
    rel.strip_prefix("locales/")?.strip_suffix(".toml")
}

/// Whether `rel` is the locale file of a language that is not embedded.
pub fn is_extra(rel: &str, embedded: &[&str]) -> bool {
    locale_lang(rel).is_some_and(|l| !embedded.contains(&l))
}

/// A locale file without its `[admin.<name>]` sections (each runs to the next `[` header).
/// The bare `[admin]` section stays: the Worker's shell uses its title and noscript text.
/// The `blog` CLI's `[cli]` tables are left out too: the CLI embeds its own copy. So are the
/// `[typography.*]` messages (refused declarations and readability warnings): only `blog theme
/// check` prints them, and the Worker only logs the key (+552 B gzip of wasm when they were in). The admin
/// client's text is built into its bundle by scripts/admin-build.
pub fn without_admin_client_text(src: &str) -> String {
    let mut keep = true;
    let mut out = String::with_capacity(src.len());
    for line in src.lines() {
        if line.starts_with('[') {
            keep = !(line.starts_with("[admin.")
                || line.starts_with("[cli]")
                || line.starts_with("[cli.")
                || line.starts_with("[typography."));
        }
        if keep {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// The core JSON the Worker holds for `locales/<lang>.toml`.
pub fn core_json(lang: &str, src: &str) -> Result<String, String> {
    plumblog_render::convert::file(
        &format!("locales/{lang}.toml"),
        &without_admin_client_text(src),
    )
}

/// Every file under `dir`, sorted.
pub fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out.sort();
    out
}

/// The languages of `dir/*.toml` (file stems), sorted.
pub fn langs_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .map(|d| {
            d.map(|e| e.unwrap().path())
                .filter(|p| p.extension().is_some_and(|x| x == "toml"))
                .filter_map(|p| Some(p.file_stem()?.to_string_lossy().into_owned()))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// One flat object, `{ "<key>": "<json text>" }`, for every language not in `embedded`, converted
/// as the build script converts what it embeds. Keys: `core/<lang>`; `theme/<path>` for the
/// default theme's locale files; `plugin/<name>/<path>` for a bundled plugin's. Each path is
/// what `THEME_FILES` or `PLUGIN_FILES` would have held (`locales/ja.toml.json`). `root` is
/// the repository root. Flat so the Worker parses it with code it already has.
pub fn asset_json(root: &Path, embedded: &[&str]) -> Result<String, String> {
    let mut files: BTreeMap<String, String> = BTreeMap::new();
    for lang in langs_in(&root.join("locales")) {
        if embedded.contains(&lang.as_str()) {
            continue;
        }
        let p = root.join(format!("locales/{lang}.toml"));
        let src = fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        let json = core_json(&lang, &src).map_err(|e| format!("{}: {e}", p.display()))?;
        files.insert(format!("core/{lang}"), json);
    }
    let mut dirs: Vec<(String, PathBuf)> = vec![("theme/".to_owned(), root.join("themes/spring"))];
    if let Ok(d) = fs::read_dir(root.join("plugins")) {
        let mut names: Vec<PathBuf> = d.map(|e| e.unwrap().path()).collect();
        names.sort();
        for p in names.into_iter().filter(|p| p.is_dir()) {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            dirs.push((format!("plugin/{name}/"), p));
        }
    }
    for (prefix, dir) in dirs {
        for p in walk(&dir) {
            let rel = p
                .strip_prefix(&dir)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if !is_extra(&rel, embedded) {
                continue;
            }
            let src = fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            let json = plumblog_render::convert::file(&rel, &src)
                .map_err(|e| format!("{}: {e}", p.display()))?;
            let name = plumblog_render::convert::json_name(&rel).expect("a .toml file");
            files.insert(format!("{prefix}{name}"), json);
        }
    }
    serde_json::to_string(&files).map_err(|e| e.to_string())
}
