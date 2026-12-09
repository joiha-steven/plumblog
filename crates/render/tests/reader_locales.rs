//! The Worker's build script and scripts/assemble-assets split reader text between the wasm
//! (`en`, `vi`) and `/_i18n/reader.json` with one shared module (`crates/locales_embed.rs`); this
//! drives that module on a small fake repo, with a language the repo does not ship.

#[path = "../../locales_embed.rs"]
mod locales_embed;

use locales_embed::{EMBEDDED_LANGS, asset_json, core_json, is_extra, without_admin_client_text};
use std::fs;
use std::path::PathBuf;

/// A repo root with core, theme and plugin locale files for `en` and `ja`.
fn fake_repo(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("plumblog-reader-locales-{name}"));
    let _ = fs::remove_dir_all(&root);
    let write = |rel: &str, text: &str| {
        let p = root.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    for lang in ["en", "ja"] {
        write(
            &format!("locales/{lang}.toml"),
            &format!(
                "[post]\nnext = \"{lang} next\"\n[admin.editor]\ntitle = \"{lang} admin\"\n[cli]\nx = \"y\"\n"
            ),
        );
        write(
            &format!("themes/spring/locales/{lang}.toml"),
            &format!("[nav]\nhome = \"{lang} home\"\n"),
        );
        write(
            &format!("plugins/stats/locales/{lang}.toml"),
            &format!("[stats]\nviews = \"{lang} views\"\n"),
        );
    }
    write("themes/spring/theme.toml", "name = \"spring\"\n");
    write("plugins/stats/plugin.toml", "name = \"stats\"\n");
    root
}

#[test]
fn only_languages_beyond_the_embedded_ones_are_in_the_asset() {
    let root = fake_repo("asset");
    let json = asset_json(&root, EMBEDDED_LANGS).unwrap();
    let doc: std::collections::BTreeMap<String, String> = serde_json::from_str(&json).unwrap();
    let keys: Vec<&str> = doc.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "core/ja",
            "plugin/stats/locales/ja.toml.json",
            "theme/locales/ja.toml.json"
        ],
        "en is embedded; ja is not; only locale files"
    );
    // Same bytes the build script embeds for an embedded language: admin and CLI sections gone.
    let core = &doc["core/ja"];
    let src = fs::read_to_string(root.join("locales/ja.toml")).unwrap();
    assert_eq!(core, &core_json("ja", &src).unwrap());
    assert!(core.contains("ja next") && !core.contains("admin") && !core.contains("\"x\""));
    assert!(doc["theme/locales/ja.toml.json"].contains("ja home"));
    assert!(doc["plugin/stats/locales/ja.toml.json"].contains("ja views"));
    // Embedding `ja` too leaves nothing for the asset.
    assert_eq!(asset_json(&root, &["en", "ja"]).unwrap(), "{}");
}

#[test]
fn the_build_script_leaves_those_files_out_of_the_wasm() {
    for rel in ["locales/ja.toml", "locales/zh-hant.toml"] {
        assert!(is_extra(rel, EMBEDDED_LANGS), "{rel}");
    }
    for rel in [
        "locales/en.toml",
        "locales/vi.toml",
        "theme.toml",
        "partials/locales/x.html",
        "locales/ja.txt",
    ] {
        assert!(!is_extra(rel, EMBEDDED_LANGS), "{rel}");
    }
}

#[test]
fn admin_cli_and_typography_sections_are_stripped_but_the_shell_text_stays() {
    let out = without_admin_client_text(
        "[admin]\ntitle = \"t\"\n[admin.editor]\na = \"b\"\n[cli.x]\nc = \"d\"\n[typography.error]\ng = \"h\"\n[post]\ne = \"f\"\n",
    );
    assert!(out.contains("title") && out.contains("[post]"));
    assert!(!out.contains("editor") && !out.contains("cli") && !out.contains("typography"));
}
