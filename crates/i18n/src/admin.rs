//! The admin client's UI text, built into its bundle rather than the Worker
//! (docs/ARCHITECTURE.md, Admin and editor): one ES module per language, written by
//! `scripts/admin-build` through `examples/admin_locales.rs`. Building from the TOML locale
//! files needs the `toml` feature; the Worker only escapes strings.

use std::fmt::Write;

#[cfg(feature = "toml")]
pub use build::{
    ADMIN_AREAS, ADMIN_SECTIONS, AREA_KEYS, AREA_PREFIXES, AdminFile, CORE_KEYS, admin_files,
    admin_module, admin_text, area_of,
};

#[cfg(feature = "toml")]
mod build {
    use super::json_string;
    use crate::parse_toml;
    use plumblog_model::Result;
    use std::collections::{BTreeMap, HashMap};

    /// Locale sections the admin client takes whole: its own text. It words API errors itself, so
    /// of `[error]` it ships only the keys [`AREA_KEYS`] names: the rest would be dead weight in
    /// the core file, on every page's first load (#506).
    pub const ADMIN_SECTIONS: &[&str] = &["admin."];

    /// Key prefix -> area file. The admin loads the text of a lazy part (editor, Settings
    /// sections...) with that part instead of with every page, so the shell carries only the core
    /// file. The area is the key's second segment, `admin.<area>.*`; `account` and `tokens` share
    /// one file because they share one chunk. `tags` (the tag picker) is its own area: the editor and the
    /// Tags screen both load it. Anything not listed (nav, lists, state,
    /// and every prefix added later) is core, so a new key never goes missing.
    pub const AREA_PREFIXES: &[(&str, &str)] = &[
        ("admin.editor.", "editor"),
        ("admin.tags.", "tags"),
        ("admin.langs.", "langs"),
        ("admin.syslog.", "syslog"),
        ("admin.stats.", "stats"),
        ("admin.webhooks.", "webhooks"),
        ("admin.media.", "media"),
        ("admin.users.", "users"),
        ("admin.auth.", "auth"),
        ("admin.account.", "account"),
        ("admin.tokens.", "account"),
        ("admin.options.", "options"),
        // Appearance's uploaded themes, loaded with their chunk after the first paint.
        ("admin.packages.", "packages"),
        // Settings > General: the big form; every other section loads `settings`, the small core list below.
        // Settings > General's second chunk (plan, anonymity, languages, uploads, previews): loaded beside it, so the
        // first paint reads a smaller file. Listed before the catch-all below.
        ("admin.settings.plan", "genmore"),
        ("admin.settings.anonymity", "genmore"),
        ("admin.settings.err_anonymity", "genmore"),
        ("admin.settings.multilang", "genmore"),
        ("admin.settings.upload", "genmore"),
        ("admin.settings.file_max", "genmore"),
        ("admin.settings.err_file_max", "genmore"),
        ("admin.settings.err_per_page", "genmore"),
        ("admin.settings.err_upload_limit", "genmore"),
        ("admin.settings.help_anonymity", "genmore"),
        ("admin.settings.help_cloudflare_plan", "genmore"),
        ("admin.settings.help_file_max_bytes", "genmore"),
        ("admin.settings.help_multilang", "genmore"),
        ("admin.settings.help_site_languages", "genmore"),
        ("admin.settings.help_upload_daily_bytes", "genmore"),
        ("admin.settings.preview_", "genmore"),
        ("admin.settings.other_langs", "genmore"),
        ("admin.settings.tile_", "genmore"),
        ("admin.settings.choose", "genmore"),
        ("admin.settings.", "general"),
        ("admin.comments.", "comments"),
        ("admin.install.", "install"),
        // One chunk draws tags and series.
        ("admin.taxa.", "taxonomy"),
        ("admin.taxa_tags.", "taxonomy"),
        ("admin.taxa_series.", "taxonomy"),
        ("admin.redirects.", "redirects"),
        // Settings > Import, loaded with its chunk.
        ("admin.import.", "import"),
        // Settings > Update (one-click self-update).
        ("admin.update.", "update"),
        // The Posts and Pages search, loaded when the search field is first used.
        ("admin.find.", "find"),
        // The first-run checklist on Posts, loaded with its chunk.
        ("admin.onboarding.", "onboarding"),
        // The weekly backup's status (Posts warning, Plugins row), loaded with its chunk.
        ("admin.backup.", "backup"),
    ];

    /// The area files, each written for every language (empty ones too: an import never 404s).
    pub const ADMIN_AREAS: &[&str] = &[
        "editor",
        "frame",
        "langs",
        "syslog",
        "stats",
        "webhooks",
        "media",
        "users",
        "auth",
        "account",
        "options",
        "settings",
        "general",
        "genmore",
        "comments",
        "install",
        "taxonomy",
        "redirects",
        "import",
        "update",
        "tags",
        "find",
        "onboarding",
        "packages",
        "backup",
    ];

    /// Keys under an area prefix that the shell itself shows (before, or without, loading the
    /// area), so they stay in core. `tools/admin-test/locale-areas.test.mjs` fails when a shell
    /// module uses a lazy key not listed here, and when a listed key is no longer used by the shell.
    pub const CORE_KEYS: &[&str] = &[
        "admin.account.err_signout",
        "admin.account.signout",
        "admin.account.title",
        "admin.comments.no_permission_hint",
        "admin.comments.no_permission_title",
        "admin.editor.pub.failed",
        "admin.editor.pub.restored",
        "admin.settings.help_for",
        "admin.settings.help_more",
        "admin.tags.find",
        "admin.tags.find_ph",
    ];

    /// Keys that live in another area than their prefix says: Settings draws them before the
    /// section they name has loaded (the nav's labels, the Appearance and Plugins intro), and
    /// every section loads the `settings` area. Also the `error.*` keys the admin draws, each in
    /// the area of the screen that draws it; `locale-areas.test.mjs` fails on one not listed.
    pub const AREA_KEYS: &[(&str, &str)] = &[
        // The editor frame's text (editor/frame.ts): its own small file, so the frame's first paint reads one TCP window
        // while the rest of `editor` loads with the editor chunk (#229).
        ("admin.editor.back", "frame"),
        ("admin.editor.body_placeholder", "frame"),
        ("admin.editor.loading", "frame"),
        ("admin.editor.mode.preview", "frame"),
        ("admin.editor.mode.split", "frame"),
        ("admin.editor.mode.write", "frame"),
        ("admin.editor.modes", "frame"),
        ("admin.editor.picture_no_alt", "frame"),
        ("admin.editor.pub.publish", "frame"),
        ("admin.editor.pub.restore", "frame"),
        ("admin.editor.pub.schedule", "frame"),
        ("admin.editor.pub.settings", "frame"),
        ("admin.editor.pub.trashed_banner", "frame"),
        ("admin.editor.pub.update", "frame"),
        ("admin.editor.title_label", "frame"),
        ("admin.editor.title_placeholder", "frame"),
        ("admin.editor.words.one", "frame"),
        ("admin.editor.words.other", "frame"),
        ("admin.editor.words_none", "frame"),
        ("admin.settings.general", "settings"),
        ("admin.settings.users", "settings"),
        ("admin.settings.comments", "settings"),
        ("admin.settings.comments_intro", "settings"),
        ("admin.settings.comments_new_name", "settings"),
        ("admin.settings.comments_trusted_name", "settings"),
        ("admin.settings.comments_replies_name", "settings"),
        ("admin.settings.comments_new", "settings"),
        ("admin.settings.comments_trusted", "settings"),
        ("admin.settings.comments_replies", "settings"),
        ("admin.settings.comments_rules", "settings"),
        ("admin.settings.appearance", "settings"),
        ("admin.settings.plugins", "settings"),
        ("admin.settings.sections", "settings"),
        ("admin.settings.icons_cross_origin", "settings"),
        ("admin.settings.icons_failed", "settings"),
        ("admin.settings.save", "settings"),
        ("admin.settings.saving", "settings"),
        ("admin.settings.saved", "settings"),
        // The option forms (Appearance, Plugins) share General's Save bar.
        ("admin.settings.discard", "settings"),
        ("admin.settings.not_saved", "settings"),
        ("admin.settings.offline", "settings"),
        ("admin.settings.err_forbidden", "settings"),
        ("admin.settings.err_invalid", "settings"),
        ("admin.settings.err_network", "settings"),
        ("admin.settings.err_other", "settings"),
        ("admin.settings.leave_stay", "settings"),
        ("admin.settings.leave_go", "settings"),
        ("admin.settings.leave_body", "settings"),
        ("admin.settings.leave_title", "settings"),
        // General's jump list is drawn with the section list, before General's own text is in (no shift).
        ("admin.settings.jump_label", "settings"),
        ("admin.settings.jump_site", "settings"),
        ("admin.settings.section_lang", "settings"),
        ("admin.settings.section_cf", "settings"),
        ("admin.settings.section_privacy", "settings"),
        ("admin.webhooks.title", "settings"),
        ("admin.redirects.title", "settings"),
        ("admin.update.title", "settings"),
        ("admin.redirects.intro", "settings"),
        ("admin.import.nav", "settings"),
        ("admin.import.title", "settings"),
        ("admin.import.intro", "settings"),
        ("admin.syslog.title", "settings"),
        ("admin.options.appearance_hint", "settings"),
        ("admin.options.plugins_hint", "settings"),
        ("error.plugin.marker_failed", "options"),
        ("error.plugin.cleanup_pending", "options"),
        ("error.plugin.needs_paid", "options"),
        ("error.plugin.uninstall_unanswered", "packages"),
        ("error.plugin.removal_interrupted", "packages"),
        ("error.post.multilang_off", "editor"),
    ];

    /// The area file a key lives in; `None` is core. A plural key (`a.n.one`) follows its prefix.
    #[must_use]
    pub fn area_of(key: &str) -> Option<&'static str> {
        if CORE_KEYS.contains(&key) {
            return None;
        }
        if let Some((_, a)) = AREA_KEYS.iter().find(|(k, _)| *k == key) {
            return Some(a);
        }
        AREA_PREFIXES
            .iter()
            .find(|(p, _)| key.starts_with(p))
            .map(|(_, a)| *a)
    }

    /// One file of the admin text: `area` is `None` for core.
    pub struct AdminFile {
        pub area: Option<&'static str>,
        pub module: String,
    }

    /// [`admin_module`] split by [`area_of`]: core first, then every area of [`ADMIN_AREAS`].
    /// Same module shape and the same fallback rules, per file.
    ///
    /// # Errors
    ///
    /// A locale file that does not parse.
    pub fn admin_files(own_src: &str, en_src: &str, is_en: bool) -> Result<Vec<AdminFile>> {
        let (own, fallback) = admin_text(own_src, en_src, is_en)?;
        let part = |area: Option<&str>| {
            let pick = |m: &BTreeMap<String, String>| {
                m.iter()
                    .filter(|(k, _)| area_of(k) == area)
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect::<BTreeMap<_, _>>()
            };
            module(&pick(&own), &pick(&fallback))
        };
        let mut files = vec![AdminFile {
            area: None,
            module: part(None),
        }];
        files.extend(ADMIN_AREAS.iter().map(|a| AdminFile {
            area: Some(a),
            module: part(Some(a)),
        }));
        Ok(files)
    }

    fn module(own: &BTreeMap<String, String>, fallback: &BTreeMap<String, String>) -> String {
        let map = |m: &BTreeMap<String, String>| {
            let items: Vec<String> = m
                .iter()
                .map(|(k, v)| format!("{}:{}", json_string(k), json_string(v)))
                .collect();
            format!("{{{}}}", items.join(","))
        };
        format!(
            "export default {{\"messages\":{},\"fallback\":{}}};\n",
            map(own),
            map(fallback)
        )
    }

    /// One language's admin text with English behind it, as a module:
    /// `export default {"messages":{...},"fallback":{...}};`. `fallback` holds the English keys
    /// the language lacks; a plural message the language has in any form takes no English forms.
    ///
    /// # Errors
    ///
    /// A locale file that does not parse.
    pub fn admin_module(own_src: &str, en_src: &str, is_en: bool) -> Result<String> {
        let (own, fallback) = admin_text(own_src, en_src, is_en)?;
        Ok(module(&own, &fallback))
    }

    /// The messages and English fallback [`admin_module`] writes.
    ///
    /// # Errors
    ///
    /// A locale file that does not parse.
    pub fn admin_text(
        own_src: &str,
        en_src: &str,
        is_en: bool,
    ) -> Result<(BTreeMap<String, String>, BTreeMap<String, String>)> {
        let own = sections(parse_toml(own_src)?);
        let fallback = if is_en {
            BTreeMap::new()
        } else {
            sections(parse_toml(en_src)?)
                .into_iter()
                .filter(|(k, _)| !has_base(&own, k))
                .collect()
        };
        Ok((own, fallback))
    }

    fn sections(all: HashMap<String, String>) -> BTreeMap<String, String> {
        all.into_iter()
            .filter(|(k, _)| {
                ADMIN_SECTIONS.iter().any(|s| k.starts_with(s))
                    || AREA_KEYS.iter().any(|(own, _)| own == k)
            })
            .collect()
    }

    /// Whether `own` has `key`, counting a plural message in any of its forms (`a.n.one` vs
    /// `a.n.other`), so a language with fewer forms does not get English forms mixed in.
    fn has_base(own: &BTreeMap<String, String>, key: &str) -> bool {
        if own.contains_key(key) {
            return true;
        }
        match key.rsplit_once('.') {
            Some((base, form)) if is_plural_form(form) => own.keys().any(|k| {
                k.strip_prefix(base)
                    .and_then(|r| r.strip_prefix('.'))
                    .is_some_and(is_plural_form)
            }),
            _ => false,
        }
    }

    fn is_plural_form(s: &str) -> bool {
        matches!(s, "zero" | "one" | "two" | "few" | "many" | "other")
    }
}

/// A JSON string literal, also safe as a JS string (line and paragraph separators escaped).
#[must_use]
pub fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            // Line and paragraph separators end a JS line in older engines.
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(all(test, feature = "toml"))]
mod tests {
    use super::{
        ADMIN_AREAS, AREA_PREFIXES, admin_files, admin_module, admin_text, area_of, json_string,
    };
    use std::collections::BTreeMap;

    const REAL_EN: &str = include_str!("../../../locales/en.toml");
    const REAL_VI: &str = include_str!("../../../locales/vi.toml");

    /// Reads `{"messages":{..},"fallback":{..}}` back out of a module.
    fn read(module: &str) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
        let json = module
            .strip_prefix("export default ")
            .and_then(|m| m.strip_suffix(";\n"))
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(json).unwrap();
        let get = |k: &str| {
            v[k].as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned()))
                .collect()
        };
        (get("messages"), get("fallback"))
    }

    const EN: &str = "[site]\nname = \"S\"\n[admin]\ntitle = \"T\"\n[admin.nav]\nposts = \"Posts\"\npages = \"Pages\"\n[admin.ed]\nwords = { one = \"{count} word\", other = \"{count} words\" }\n[error]\nnot_found = \"Gone\"\n[error.post]\nmultilang_off = \"Off\"\n";
    const VI: &str = "[admin.nav]\nposts = \"B\u{e0}i\"\n[admin.ed]\nwords = { other = \"{count} ch\u{1eef}\" }\n";

    #[test]
    fn a_language_gets_english_only_for_what_it_lacks() {
        let (own, fb) = admin_text(VI, EN, false).unwrap();
        assert_eq!(
            own.keys().collect::<Vec<_>>(),
            ["admin.ed.words.other", "admin.nav.posts"]
        );
        // `admin.ed.words` exists in Vietnamese (one form): no English `one` mixed in. Other
        // sections (`site`) are not the admin's, nor is an `error.*` key it never draws.
        assert_eq!(
            fb.keys().collect::<Vec<_>>(),
            ["admin.nav.pages", "admin.title", "error.post.multilang_off"]
        );
        let (_, none) = admin_text(EN, EN, true).unwrap();
        assert!(none.is_empty());
    }

    #[test]
    fn the_module_is_one_default_export() {
        let m = admin_module(VI, EN, false).unwrap();
        assert!(m.starts_with("export default {\"messages\":{"), "{m}");
        assert!(m.contains("\"admin.nav.pages\":\"Pages\""), "{m}");
        assert!(m.ends_with("};\n"));
        assert!(admin_module("[x", EN, false).is_err());
    }

    #[test]
    fn json_strings_escape_controls_and_separators() {
        assert_eq!(
            json_string("a\"b\\c\n\u{1}\u{2028}"),
            "\"a\\\"b\\\\c\\n\\u0001\\u2028\""
        );
    }

    #[test]
    fn unmapped_prefixes_go_to_core_and_account_shares_tokens() {
        assert_eq!(area_of("error.not_found"), None);
        assert_eq!(area_of("admin.nav.posts"), None);
        assert_eq!(area_of("admin.title"), None);
        assert_eq!(area_of("admin.brand_new.x"), None);
        assert_eq!(area_of("admin.editor.words.one"), Some("frame"));
        assert_eq!(area_of("admin.editor.save"), Some("editor"));
        assert_eq!(area_of("admin.account.name"), Some("account"));
        assert_eq!(area_of("admin.tokens.name"), Some("account"));
        for (_, a) in AREA_PREFIXES {
            assert!(ADMIN_AREAS.contains(a), "{a} has no file");
        }
        for a in ADMIN_AREAS {
            assert!(
                AREA_PREFIXES.iter().any(|(_, x)| x == a)
                    || super::AREA_KEYS.iter().any(|(_, x)| x == a),
                "{a} unused"
            );
        }
    }

    #[test]
    fn area_keys_override_their_prefix() {
        for (k, a) in super::AREA_KEYS {
            assert!(ADMIN_AREAS.contains(a), "{a} has no file");
            assert_ne!(area_of(k), None, "{k}");
            assert!(
                admin_text(REAL_EN, REAL_EN, true)
                    .unwrap()
                    .0
                    .contains_key(*k),
                "{k} is not in en.toml"
            );
        }
        assert_eq!(area_of("admin.webhooks.title"), Some("settings"));
        assert_eq!(area_of("admin.webhooks.name"), Some("webhooks"));
    }

    #[test]
    fn core_keys_override_their_prefix() {
        for k in super::CORE_KEYS {
            assert_eq!(area_of(k), None, "{k}");
            assert!(
                AREA_PREFIXES.iter().any(|(p, _)| k.starts_with(p)),
                "{k} is not under an area"
            );
            // A key that is not in en.toml is a typo, and would never match a shell use.
            assert!(
                admin_text(REAL_EN, REAL_EN, true)
                    .unwrap()
                    .0
                    .contains_key(*k),
                "{k} is not in en.toml"
            );
        }
    }

    #[test]
    fn each_area_file_holds_only_its_keys_and_its_own_fallback() {
        let files = admin_files(VI, EN, false).unwrap();
        assert_eq!(files.len(), 1 + ADMIN_AREAS.len());
        let (core, core_fb) = read(&files[0].module);
        assert_eq!(
            core.keys().collect::<Vec<_>>(),
            ["admin.ed.words.other", "admin.nav.posts"]
        );
        assert_eq!(
            core_fb.keys().collect::<Vec<_>>(),
            ["admin.nav.pages", "admin.title"]
        );
        // `ed` is unmapped, so it stays in core; mapped areas get exactly their keys.
        let en = "[admin.editor]\nsave = \"Save\"\nwords = { one = \"w\", other = \"ws\" }\n[admin.tokens]\nname = \"N\"\n";
        let vi = "[admin.editor]\nwords = { other = \"c\" }\n";
        let files = admin_files(vi, en, false).unwrap();
        let area = |n: &str| {
            let f = files.iter().find(|f| f.area == Some(n)).unwrap();
            read(&f.module)
        };
        let (m, fb) = area("frame");
        assert_eq!(m.keys().collect::<Vec<_>>(), ["admin.editor.words.other"]);
        assert!(
            fb.is_empty(),
            "the language has the plural: no English forms"
        );
        let (m, fb) = area("editor");
        assert!(m.is_empty());
        assert_eq!(fb.keys().collect::<Vec<_>>(), ["admin.editor.save"]);
        let (m, fb) = area("account");
        assert!(m.is_empty());
        assert_eq!(fb.keys().collect::<Vec<_>>(), ["admin.tokens.name"]);
        assert!(area("syslog").0.is_empty() && area("syslog").1.is_empty());
    }

    #[test]
    fn core_and_areas_together_are_exactly_the_single_module() {
        for (own, is_en) in [(REAL_EN, true), (REAL_VI, false)] {
            let whole = read(&admin_module(own, REAL_EN, is_en).unwrap());
            let (mut msgs, mut fb) = (BTreeMap::new(), BTreeMap::new());
            for f in admin_files(own, REAL_EN, is_en).unwrap() {
                let (m, b) = read(&f.module);
                // Every key goes to exactly one file: none seen before, and it is in the right one.
                for k in m.keys().chain(b.keys()) {
                    assert_eq!(area_of(k), f.area, "{k}");
                }
                for (k, v) in m {
                    assert!(msgs.insert(k.clone(), v).is_none(), "{k} twice");
                }
                for (k, v) in b {
                    assert!(fb.insert(k.clone(), v).is_none(), "{k} twice");
                }
            }
            assert_eq!(msgs, whole.0);
            assert_eq!(fb, whole.1);
        }
    }
}
