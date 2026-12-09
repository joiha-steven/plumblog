//! A plugin as a package install document (docs/decisions/2026-12-07-packages-in-r2.md): the
//! shape of a theme's [`PushedTheme`] plus `"kind": "plugin"`, so one reader tells the two
//! apart and a hash never loads as the other kind. [`Plugin::load`](crate::Plugin::load) takes
//! it as its files.
//!
//! `files` holds what the loader reads: `plugin.toml.json`, `partials/<slot>.html`,
//! `locales/<lang>.toml.json` and the `assets/` files the manifest's `css` and `js` name (the
//! loader inlines the css and checks the js exists). Every `assets/` file, those two kinds
//! included, is also listed in `assets` with its SHA-256 and served as its own file.

use crate::pushed::{ASSETS_DIR, MAX_DOCUMENT, THEME_API, is_hex64, safe_path};
use crate::theme::ThemeFiles;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The document's `kind`.
pub const KIND: &str = "plugin";

/// The install document of a plugin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushedPlugin {
    pub kind: String,
    pub api: u32,
    pub name: String,
    /// `plugin.toml` `version`, for the log and the admin.
    pub version: String,
    /// SHA-256 hex of the content (see [`PushedPlugin::hash_input`]).
    pub hash: String,
    /// Relative path (`/`-separated) to UTF-8 text; TOML files appear as their JSON form under
    /// `<path>.json`.
    pub files: BTreeMap<String, String>,
    /// Path below `assets/` to the SHA-256 hex of its bytes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub assets: BTreeMap<String, String>,
}

/// Files below `assets/` the loader reads (css, inlined) or checks for (js), straight from the
/// manifest (`plugin.toml.json`): the plugin's `files` must carry them, as full paths.
#[must_use]
pub fn document_assets(manifest: &str) -> Vec<String> {
    let list = |m: &serde_json::Value, key: &str| -> Vec<String> {
        m.get(key)
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|p| p.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let Ok(m) = serde_json::from_str::<serde_json::Value>(manifest) else {
        return Vec::new();
    };
    let mut out: Vec<String> = list(&m, "css")
        .into_iter()
        .chain(list(&m, "js"))
        .filter(|p| p.starts_with(ASSETS_DIR))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The two fields of an install document read before its kind is known: `id` (the package id)
/// and `kind` (absent for a theme). The rest of the document is skipped unparsed, so the install
/// check then parses it once, as its kind.
#[derive(Debug, Default, Deserialize)]
pub struct DocumentHead {
    pub id: Option<String>,
    pub kind: Option<String>,
}

impl DocumentHead {
    /// Reads `id` and `kind` of an install document.
    ///
    /// # Errors
    /// Not a JSON object, or either field not a string.
    pub fn parse(json: &str) -> Result<Self, String> {
        serde_json::from_str(json).map_err(|e| format!("document: {e}"))
    }
}

impl PushedPlugin {
    /// What `hash` is the SHA-256 of: the encoding of [`crate::PushedTheme::hash_input`] under
    /// its own version line, so no hash names the same content as a theme and as a plugin.
    #[must_use]
    pub fn hash_input(&self) -> Vec<u8> {
        let mut out = b"plumblog-plugin 1\n".to_vec();
        for (p, t) in &self.files {
            out.extend_from_slice(format!("f {} {p} {}\n", p.len(), t.len()).as_bytes());
            out.extend_from_slice(t.as_bytes());
            out.push(b'\n');
        }
        for (p, h) in &self.assets {
            out.extend_from_slice(format!("a {} {p} {h}\n", p.len()).as_bytes());
        }
        out
    }

    /// The document as written to R2.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Parses a plugin document for the plugin the Worker was told to load.
    ///
    /// # Errors
    /// Not JSON of this shape, a `kind` other than `plugin`, another `api` or `name`, a hash
    /// that is not 64 lowercase hex digits, an unsafe path, or an asset without a SHA-256.
    pub fn parse(json: &str, expected_name: &str) -> Result<Self, String> {
        if json.len() > MAX_DOCUMENT {
            return Err(format!("plugin document: over {MAX_DOCUMENT} bytes"));
        }
        let p: Self = serde_json::from_str(json).map_err(|e| format!("plugin document: {e}"))?;
        if p.kind != KIND {
            return Err(format!(
                "plugin document: kind {:?} is not a plugin",
                p.kind
            ));
        }
        if p.api != THEME_API {
            return Err(format!(
                "plugin document: api {} is not {THEME_API}; install the plugin again",
                p.api
            ));
        }
        if p.name != expected_name {
            return Err(format!(
                "plugin document: name {:?} is not the plugin {expected_name:?}",
                p.name
            ));
        }
        if !is_hex64(&p.hash) {
            return Err("plugin document: hash is not 64 lowercase hex digits".to_owned());
        }
        if let Some(path) = p
            .files
            .keys()
            .chain(p.assets.keys())
            .find(|x| !safe_path(x))
        {
            return Err(format!(
                "plugin document: file path {path:?} is not a plain relative path"
            ));
        }
        if let Some(path) = p.assets.iter().find(|(_, h)| !is_hex64(h)).map(|(k, _)| k) {
            return Err(format!("plugin document: asset {path:?} has no SHA-256"));
        }
        Ok(p)
    }
}

impl ThemeFiles for PushedPlugin {
    fn read(&self, path: &str) -> Option<&str> {
        self.files.get(path).map(String::as_str)
    }
    fn paths(&self) -> Vec<&str> {
        self.files.keys().map(String::as_str).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{DocumentHead, PushedPlugin, document_assets};
    use crate::{Plugin, PushedTheme, THEME_API};
    use serde_json::{Value, json};

    const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn doc() -> Value {
        json!({
            "kind": "plugin", "api": THEME_API, "name": "badge", "version": "1.0.0", "hash": HASH,
            "files": {
                "plugin.toml.json": json!({
                    "name": "badge", "version": "1.0.0", "slots": ["footer"],
                    "css": ["assets/badge.css"], "js": ["assets/badge.js"]
                }).to_string(),
                "partials/footer.html": "<p>hi</p>",
                "assets/badge.css": "p{color:red}",
                "assets/badge.js": "1",
            },
            "assets": {"badge.css": HASH, "badge.js": HASH}
        })
    }

    fn with(edit: impl Fn(&mut Value)) -> String {
        let mut d = doc();
        edit(&mut d);
        d.to_string()
    }

    #[test]
    fn parses_the_contract_and_refuses_anything_else() {
        assert!(PushedPlugin::parse(&doc().to_string(), "badge").is_ok());
        let bad: [(String, &str); 10] = [
            (with(|d| d["kind"] = json!("theme")), "kind"),
            (with(|d| d["kind"] = json!("widget")), "kind"),
            (with(|d| d["api"] = json!(THEME_API + 1)), "api"),
            (with(|d| d["name"] = json!("other")), "name"),
            (with(|d| d["hash"] = json!("ABC")), "hash"),
            (with(|d| d["files"]["../x"] = json!("x")), "path"),
            (with(|d| d["assets"]["/x"] = json!(HASH)), "path"),
            (with(|d| d["assets"]["a.png"] = json!("x")), "SHA-256"),
            (
                with(|d| {
                    d.as_object_mut().unwrap().remove("kind");
                }),
                "kind",
            ),
            ("{".into(), "plugin document"),
        ];
        for (json, why) in bad {
            let e = PushedPlugin::parse(&json, "badge").unwrap_err();
            assert!(e.contains(why), "{json}: {e}");
        }
    }

    #[test]
    fn a_theme_document_is_not_a_plugin_and_back() {
        let theme = json!({
            "api": THEME_API, "name": "badge", "version": "1", "hash": HASH, "files": {}
        });
        assert!(PushedPlugin::parse(&theme.to_string(), "badge").is_err());
        assert!(PushedTheme::parse(&doc().to_string(), "badge").is_err());
    }

    #[test]
    fn plugin_load_reads_the_document_as_its_files() {
        let p = PushedPlugin::parse(&doc().to_string(), "badge").unwrap();
        let plugin = Plugin::load(
            "badge",
            &p,
            "/_pkg/plugin/a/badge/1.0.0-0123456789abcdef/assets",
        )
        .unwrap();
        assert_eq!(plugin.name(), "badge");
        assert!(plugin.css_len() > 0);
        // A manifest css or js file the document does not carry is a load error.
        let mut missing = p.clone();
        missing.files.remove("assets/badge.css");
        assert!(Plugin::load("badge", &missing, "/x").is_err());
        let mut no_js = p.clone();
        no_js.files.remove("assets/badge.js");
        assert!(Plugin::load("badge", &no_js, "/x").is_err());
    }

    #[test]
    fn document_assets_are_what_the_loader_reads() {
        let m = json!({"css": ["assets/b.css", "assets/a.css", "other.css"], "js": ["assets/b.css", "assets/x.js"]});
        assert_eq!(
            document_assets(&m.to_string()),
            ["assets/a.css", "assets/b.css", "assets/x.js"]
        );
        assert!(document_assets("{").is_empty());
        assert!(document_assets("{}").is_empty());
    }

    #[test]
    fn hash_input_never_equals_a_themes() {
        let p = PushedPlugin::parse(&doc().to_string(), "badge").unwrap();
        assert!(p.hash_input().starts_with(b"plumblog-plugin 1\n"));
        let t = PushedTheme {
            kind: None,
            api: THEME_API,
            name: "badge".into(),
            version: "1".into(),
            hash: HASH.into(),
            files: p.files.clone(),
            assets: p.assets.clone(),
        };
        assert_ne!(p.hash_input(), t.hash_input());
        // The bytes after the version line agree: one encoding, two namespaces.
        assert_eq!(p.hash_input()[18..], t.hash_input()[17..]);
    }

    #[test]
    fn document_head_reads_id_and_kind_only() {
        let h = DocumentHead::parse(r#"{"id":"a/b","kind":"plugin","files":{"x":"y"}}"#).unwrap();
        assert_eq!(
            (h.id.as_deref(), h.kind.as_deref()),
            (Some("a/b"), Some("plugin"))
        );
        let theme = DocumentHead::parse(r#"{"name":"b"}"#).unwrap();
        assert_eq!((theme.id, theme.kind), (None, None));
        assert!(DocumentHead::parse("[1]").is_err());
        assert!(DocumentHead::parse(r#"{"id":7}"#).is_err());
    }
}
