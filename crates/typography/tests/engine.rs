use plumblog_typography::{Declaration, Error, Scope, resolve, set_names, tokens};
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn decl(src: &str) -> Declaration {
    serde_json::from_str(src).expect("declaration")
}

const WRITER: &str = r#"{"engine":1,"font_set":"writer"}"#;

/// What the theme loader does to `faces.css` today: drop comments and line breaks, fill the URL.
fn minified_faces(base: &str) -> String {
    let text =
        std::fs::read_to_string(root().join("themes/spring/assets/fonts/faces.css")).unwrap();
    text.lines()
        .filter(|l| !l.starts_with("/*"))
        .collect::<String>()
        .replace("{{fonts}}", base)
}

#[test]
fn writer_reproduces_springs_font_faces_byte_for_byte() {
    let r = resolve(&decl(WRITER), "en", &[], "BASE", Scope::All).unwrap();
    assert_eq!(r.faces_css, minified_faces("BASE"));
}

#[test]
fn writer_reproduces_springs_preloads_in_order() {
    let manifest: toml::Table = std::fs::read_to_string(root().join("themes/spring/theme.toml"))
        .unwrap()
        .parse()
        .unwrap();
    let fonts = manifest["fonts"].as_table().unwrap();
    let url = |p: &toml::Value| {
        format!(
            "BASE/{}",
            p.as_str().unwrap().trim_start_matches("assets/fonts/")
        )
    };
    let base: Vec<String> = fonts["preload"]
        .as_array()
        .unwrap()
        .iter()
        .map(url)
        .collect();
    let by_lang = fonts["preload_by_lang"].as_table().unwrap();
    for lang in ["en", "vi", "ru", "uk", "bg", "sr", "el"] {
        let mut want = base.clone();
        for p in by_lang
            .get(lang)
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
        {
            want.push(url(p));
        }
        let got = resolve(&decl(WRITER), lang, &[], "BASE", Scope::All)
            .unwrap()
            .preload;
        assert_eq!(got, want, "{lang}");
    }
    // A list that also shows Vietnamese titles preloads Vietnamese once, after the page's own.
    let got = resolve(&decl(WRITER), "en", &["vi", "vi"], "BASE", Scope::All)
        .unwrap()
        .preload;
    assert_eq!(
        got.iter()
            .filter(|u| u.contains("inter-vietnamese"))
            .count(),
        1
    );
}

#[test]
fn writer_variable_block_matches_what_spring_sets_by_hand() {
    let r = resolve(&decl(WRITER), "en", &[], "BASE", Scope::All).unwrap();
    // Only the values that differ from the text sheet: fonts and the three trackings.
    assert_eq!(
        r.vars_css,
        ":root{--ty-font:Inter, Inter-fallback, system-ui, sans-serif;\
         --ty-head-font:\"Inter Display\", Inter, Inter-fallback, system-ui, sans-serif;\
         --ty-mono:\"JetBrains Mono\", ui-monospace, Menlo, Consolas, monospace;\
         --ty-track:-.011em;--ty-h2-track:-.02em;--ty-h3-track:-.012em;}"
    );
    assert!(r.findings.is_empty(), "{:?}", r.findings);
}

#[test]
fn a_scope_by_language_declares_only_the_subsets_it_needs() {
    let vi = resolve(&decl(WRITER), "vi", &[], "B", Scope::Langs(&["vi"]))
        .unwrap()
        .faces_css;
    assert!(vi.contains("inter-vietnamese.woff2") && vi.contains("inter-latin.woff2"));
    assert!(!vi.contains("latin-ext") && !vi.contains("cyrillic") && !vi.contains("greek"));
    assert!(vi.contains("Inter-fallback"));
    let en = resolve(&decl(WRITER), "en", &[], "B", Scope::Langs(&["en"]))
        .unwrap()
        .faces_css;
    assert!(en.contains("inter-latin-ext.woff2") && !en.contains("vietnamese"));
}

#[test]
fn overrides_become_a_variable_block_and_a_profile() {
    let d = decl(r#"{"engine":1,"font_set":"system","size":[16,18],"leading":1.6,"measure":30}"#);
    let r = resolve(&d, "en", &[], "B", Scope::All).unwrap();
    assert!(
        r.vars_css
            .contains("--ty-size:clamp(1rem,calc(0.956rem + 0.1878vw),1.125rem)"),
        "{}",
        r.vars_css
    );
    assert!(
        r.vars_css.contains("--ty-lh:1.6;")
            && r.vars_css
                .contains("--ty-measure:calc(30 * var(--ty-size))")
    );
    assert_eq!(format!("{:?}", r.profile.size_px), "[16.0, 18.0]");
    assert!(r.faces_css.is_empty() && r.preload.is_empty());
}

#[test]
fn the_floor_warns_and_never_refuses() {
    let d = decl(r#"{"engine":1,"font_set":"writer","size":[14,15],"leading":1.2,"measure":50}"#);
    let codes: Vec<_> = resolve(&d, "en", &[], "B", Scope::All)
        .unwrap()
        .findings
        .iter()
        .map(|f| f.code)
        .collect();
    assert_eq!(
        codes,
        [
            "size_out_of_range",
            "leading_out_of_range",
            "measure_out_of_range"
        ]
    );
}

#[test]
fn level_zero_declares_four_values_and_gets_no_css() {
    let d = decl(r#"{"font":"Georgia, serif","size":[18,20],"leading":1.65,"measure":34}"#);
    let r = resolve(&d, "en", &[], "B", Scope::All).unwrap();
    assert_eq!(
        (r.profile.level, r.vars_css.as_str(), r.faces_css.as_str()),
        (0, "", "")
    );
    assert_eq!(r.profile.families.text, "Georgia, serif");
    assert!(r.findings.is_empty(), "{:?}", r.findings);
    let bare = resolve(&Declaration::default(), "en", &[], "B", Scope::All).unwrap();
    assert_eq!(bare.findings.len(), 1);
    assert_eq!(bare.findings[0].code, "level0_incomplete");
    assert!(
        bare.findings[0]
            .detail
            .contains("font, size, leading, measure")
    );
}

#[test]
fn bad_declarations_are_named_not_guessed() {
    let e = |s: &str| resolve(&decl(s), "en", &[], "B", Scope::All).unwrap_err();
    assert_eq!(
        e(r#"{"engine":1,"font_set":"nope"}"#),
        Error::UnknownSet("nope".into())
    );
    assert_eq!(
        e(r#"{"engine":9,"font_set":"writer"}"#),
        Error::UnsupportedEngine(9)
    );
    assert_eq!(e(r#"{"engine":1}"#), Error::NoSet);
    assert!(serde_json::from_str::<Declaration>(r#"{"engine":1,"fontset":"x"}"#).is_err());
}

#[test]
fn every_set_resolves_and_the_profile_lists_its_faces() {
    for name in set_names() {
        let d = decl(&format!(r#"{{"engine":1,"font_set":"{name}"}}"#));
        let r = resolve(&d, "vi", &[], "B", Scope::All).unwrap();
        assert!(r.findings.is_empty(), "{name}: {:?}", r.findings);
    }
    let w = resolve(&decl(WRITER), "en", &[], "B", Scope::All)
        .unwrap()
        .profile;
    assert_eq!(w.faces.len(), 18);
    assert!(w.metrics.is_some());
    assert!(serde_json::to_string(&w).unwrap().contains("\"families\""));
}

#[test]
fn token_schema_is_complete_and_the_admin_map_is_fresh() {
    let sheet = std::fs::read_to_string(root().join("typography/sheets/text.css")).unwrap();
    for t in tokens() {
        assert!(
            sheet.contains(&format!("{}:", t.var)),
            "{} is not in the text sheet",
            t.var
        );
    }
    let want = plumblog_typography::admin_map_ts();
    let path = root().join("web/admin/src/typography-map.generated.ts");
    if std::env::var_os("UPDATE_GENERATED").is_some() {
        std::fs::write(&path, &want).unwrap();
    }
    let have = std::fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(
        have, want,
        "stale: run UPDATE_GENERATED=1 cargo test -p plumblog-typography"
    );
}
