use plumblog_typography::{
    Declaration, Error, FindingCode, Scope, core_profile, resolve, set_names, tokens,
};
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn decl(src: &str) -> Declaration {
    serde_json::from_str(src).expect("declaration")
}

const WRITER: &str = r#"{"engine":1,"font_set":"writer"}"#;

fn go(d: &str, lang: &str) -> plumblog_typography::Resolved {
    resolve(&decl(d), lang, &[], "B", Scope::All).unwrap()
}

/// What the theme loader does to `faces.css` today: drop comments and line breaks, fill the URL.
fn minified_faces(base: &str) -> String {
    let text =
        std::fs::read_to_string(root().join("themes/spring/assets/fonts/faces.css")).unwrap();
    text.lines()
        .filter(|l| !l.starts_with("/*"))
        .collect::<String>()
        .replace("{{fonts}}", base)
}

/// The body size in px at a viewport width, read from a CSS value the way a browser would:
/// `Nrem` or `clamp(Arem, calc(Brem + Cvw), Drem)`, with or without `calc` and spaces.
fn css_px(css: &str, width: f64) -> f64 {
    let rem = |v: &str| {
        v.trim()
            .trim_end_matches("rem")
            .trim()
            .parse::<f64>()
            .unwrap()
            * 16.0
    };
    let Some(inner) = css
        .trim()
        .strip_prefix("clamp(")
        .and_then(|s| s.strip_suffix(')'))
    else {
        return rem(css);
    };
    let parts: Vec<&str> = inner.split(',').collect();
    let mid = parts[1]
        .trim()
        .trim_start_matches("calc(")
        .trim_end_matches(')');
    let (base, slope) = mid.split_once('+').unwrap();
    let slope: f64 = slope.trim().trim_end_matches("vw").trim().parse().unwrap();
    (rem(base) + slope * width / 100.0).clamp(rem(parts[0]), rem(parts[2]))
}

fn emitted(vars: &str, name: &str) -> Option<String> {
    vars.trim_start_matches(":root{")
        .trim_end_matches('}')
        .split(';')
        .find_map(|d| d.strip_prefix(&format!("{name}:")).map(str::to_owned))
}

#[test]
fn writer_reproduces_springs_font_faces_byte_for_byte() {
    let ours = go(WRITER, "en").faces_css;
    let theirs = minified_faces("B");
    // Spring's hand file ends with the one fallback face; the engine now also writes the mono one.
    let (real, fallback) = theirs
        .split_once("@font-face{font-family:Inter-fallback")
        .unwrap();
    assert!(ours.starts_with(real), "the real faces differ");
    assert!(ours.contains(&format!("@font-face{{font-family:Inter-fallback{fallback}")));
    assert!(ours.contains("@font-face{font-family:JetBrains-Mono-fallback;src:local(\"Courier New\"),local(\"Liberation Mono\")"));
}

#[test]
fn preloads_follow_the_rule_and_match_what_spring_lists() {
    // The rule: the preloaded latin faces; then, per language, the preloaded faces of the subsets
    // it needs. Latin-ext and the italics are never preloaded.
    let base = [
        "B/inter-latin.woff2",
        "B/inter-display-latin.woff2",
        "B/mono-latin.woff2",
    ];
    let vi = [
        "B/inter-vietnamese.woff2",
        "B/inter-display-vietnamese.woff2",
        "B/mono-vietnamese.woff2",
    ];
    for (lang, extra) in [
        ("en", &[][..]),
        ("es", &[]),
        ("ja", &[]),
        ("vi", &vi[..]),
        ("ru", &["B/inter-cyrillic.woff2"][..]),
        ("uk", &["B/inter-cyrillic.woff2"][..]),
        ("el", &["B/inter-greek.woff2"][..]),
    ] {
        let want: Vec<&str> = base.iter().chain(extra).copied().collect();
        assert_eq!(go(WRITER, lang).preload, want, "{lang}");
    }
    // A list that also shows Vietnamese titles preloads Vietnamese once, after the page's own.
    let r = resolve(&decl(WRITER), "ru", &["vi", "vi-VN"], "B", Scope::All).unwrap();
    assert_eq!(r.preload.len(), 3 + 1 + 3);
    assert_eq!(r.preload[3], "B/inter-cyrillic.woff2");
}

#[test]
fn writer_variable_block_holds_only_what_the_set_changes() {
    let r = go(WRITER, "en");
    assert_eq!(
        r.vars_css,
        ":root{--ty-font:Inter, Inter-fallback, system-ui, sans-serif;\
         --ty-head-font:\"Inter Display\", Inter, Inter-fallback, system-ui, sans-serif;\
         --ty-mono:\"JetBrains Mono\", JetBrains-Mono-fallback, ui-monospace, Menlo, Consolas, monospace;\
         --ty-track:-.011em;--ty-h2-track:-.02em;--ty-h3-track:-.012em;}"
    );
    assert!(r.findings.is_empty(), "{:?}", r.findings);
}

#[test]
fn a_scope_by_language_declares_only_the_subsets_it_needs() {
    let vi = resolve(&decl(WRITER), "vi", &[], "B", Scope::Langs(&["vi-VN"]))
        .unwrap()
        .faces_css;
    assert!(vi.contains("inter-vietnamese.woff2") && vi.contains("inter-latin.woff2"));
    assert!(!vi.contains("latin-ext") && !vi.contains("cyrillic") && !vi.contains("greek"));
    assert!(vi.contains("Inter-fallback"));
    let en = resolve(&decl(WRITER), "en", &[], "B", Scope::Langs(&["en"]))
        .unwrap()
        .faces_css;
    assert!(en.contains("inter-latin-ext.woff2") && !en.contains("vietnamese"));
    let ja = resolve(&decl(WRITER), "ja", &[], "B", Scope::Langs(&["ja"]))
        .unwrap()
        .faces_css;
    assert!(ja.contains("inter-latin.woff2") && !ja.contains("latin-ext"));
}

#[test]
fn the_profile_size_is_what_the_reader_gets_at_every_width() {
    // The core: the text sheet's own clamp against the profile built from it.
    let sheet = std::fs::read_to_string(root().join("typography/sheets/text.css")).unwrap();
    let core_css = sheet
        .lines()
        .find_map(|l| l.trim().strip_prefix("--ty-size:"))
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let core = core_profile();
    for w in [
        320.0, 375.0, 400.0, 600.0, 768.0, 844.0, 1000.0, 1440.0, 2560.0,
    ] {
        assert!(
            (core.size.px_at(w) - css_px(&core_css, w)).abs() < 1e-6,
            "core at {w}"
        );
    }
    // An override: the emitted clamp against the profile built from the declaration.
    for d in [
        r#"{"engine":1,"font_set":"system","size":[16,18]}"#,
        r#"{"engine":1,"font_set":"system","size":[18,22],"size_ramp":[375,1440]}"#,
        r#"{"engine":1,"font_set":"writer","size":[17,19],"size_ramp":[375,1440]}"#,
    ] {
        let r = go(d, "en");
        let css = emitted(&r.vars_css, "--ty-size").unwrap();
        for w in [375.0, 768.0, 1440.0] {
            assert!(
                (r.profile.size.px_at(w) - css_px(&css, w)).abs() < 1e-3,
                "{d} at {w}: {css}"
            );
        }
    }
    // The core reaches 19 px near 844 px, not at 1440: 768 is between the ends.
    assert!((core.size.px_at(768.0) - 18.66).abs() < 0.01);
}

#[test]
fn a_size_equal_to_the_cores_emits_nothing() {
    let r = go(r#"{"engine":1,"font_set":"system","size":[17,19]}"#, "en");
    assert_eq!(emitted(&r.vars_css, "--ty-size"), None);
}

#[test]
fn overrides_become_variables_and_a_profile() {
    let r = go(
        r#"{"engine":1,"font_set":"system","leading":1.6,"measure":30}"#,
        "en",
    );
    assert_eq!(emitted(&r.vars_css, "--ty-lh").as_deref(), Some("1.6"));
    assert_eq!(
        emitted(&r.vars_css, "--ty-measure").as_deref(),
        Some("calc(30 * var(--ty-size))")
    );
    assert!(r.faces_css.is_empty() && r.preload.is_empty());
}

#[test]
fn the_floor_warns_and_never_refuses() {
    let r = go(
        r#"{"engine":1,"font_set":"writer","size":[14,15],"leading":1.2,"measure":50}"#,
        "en",
    );
    let codes: Vec<_> = r.findings.iter().map(|f| f.code).collect();
    assert_eq!(
        codes,
        [
            FindingCode::SizeOutOfRange,
            FindingCode::LeadingOutOfRange,
            FindingCode::MeasureOutOfRange
        ]
    );
    assert_eq!(r.findings[0].params["min"], "14");
    assert_eq!(r.findings[0].params["floor"], "16");
}

#[test]
fn scripts_the_set_has_no_subset_for_are_known() {
    let r = go(WRITER, "ja-JP");
    assert!(r.findings.is_empty());
    assert!(r.profile.script_fonts["ja"].contains("Hiragino"));
    assert!(
        r.profile.script_fonts.contains_key("zh-hant")
            && r.profile.script_fonts.contains_key("zh-hans")
    );
}

#[test]
fn language_tags_are_normalised_before_lookup() {
    assert_eq!(go(WRITER, "vi-VN").preload, go(WRITER, "vi").preload);
    assert_eq!(go(WRITER, "VI").preload, go(WRITER, "vi").preload);
    let hant = resolve(
        &decl(WRITER),
        "zh-Hant",
        &[],
        "B",
        Scope::Langs(&["zh-Hant"]),
    )
    .unwrap();
    assert_eq!(
        hant.faces_css,
        resolve(&decl(WRITER), "zh-TW", &[], "B", Scope::Langs(&["zh"]))
            .unwrap()
            .faces_css
    );
}

#[test]
fn level_zero_declares_four_values_and_gets_no_css() {
    let d = r#"{"level0":1,"font":"Georgia, serif","size":[18,20],"leading":1.65,"measure":34}"#;
    let r = go(d, "en");
    assert_eq!(
        (r.profile.level, r.vars_css.as_str(), r.faces_css.as_str()),
        (0, "", "")
    );
    assert_eq!(r.profile.families.text, "Georgia, serif");
    assert!(r.findings.is_empty(), "{:?}", r.findings);
    let bare = go("{}", "en");
    assert_eq!(bare.findings.len(), 1);
    assert_eq!(bare.findings[0].code, FindingCode::Level0Incomplete);
    assert_eq!(
        bare.findings[0].params["missing"],
        "font, size, leading, measure"
    );
}

#[test]
fn bad_declarations_are_refused_with_keyed_errors() {
    let e = |s: &str| resolve(&decl(s), "en", &[], "B", Scope::All).unwrap_err();
    assert_eq!(
        e(r#"{"engine":1,"font_set":"nope"}"#),
        Error::UnknownSet("nope".into())
    );
    assert_eq!(
        e(r#"{"engine":9,"font_set":"writer"}"#),
        Error::UnsupportedEngine(9)
    );
    assert_eq!(e(r#"{"engine":0,"font_set":"writer"}"#), Error::BadEngine);
    assert_eq!(e(r#"{"level0":2}"#), Error::UnsupportedLevel0(2));
    assert_eq!(e(r#"{"engine":1}"#), Error::NoSet);
    assert_eq!(e(r#"{"font_set":"writer"}"#), Error::SetWithoutEngine);
    assert_eq!(
        e(r#"{"engine":1,"level0":1,"font_set":"writer"}"#),
        Error::BothLevels
    );
    assert_eq!(
        e(r#"{"engine":1,"font_set":"writer","font":"Georgia"}"#),
        Error::FontAtLevel1
    );
    assert_eq!(
        e(r#"{"level0":1,"track":"1em"}"#),
        Error::Level0Field("track")
    );
    assert_eq!(
        e(r#"{"engine":1,"font_set":"writer","size":[20,18]}"#),
        Error::BadSize
    );
    assert_eq!(
        e(r#"{"engine":1,"font_set":"writer","size":[17,19],"size_ramp":[800,400]}"#),
        Error::BadSize
    );
    // Errors are keys, not sentences.
    assert_eq!(
        Error::UnknownSet("nope".into()).key().as_str(),
        "typography.error.unknown_set"
    );
    assert_eq!(
        Error::UnknownSet("nope".into()).to_string(),
        "typography.error.unknown_set set=nope"
    );
    // A typo'd key is refused when the declaration is read.
    assert!(serde_json::from_str::<Declaration>(r#"{"engine":1,"fontset":"x"}"#).is_err());
}

#[test]
fn every_set_resolves_and_the_profile_lists_its_faces() {
    for name in set_names() {
        let d = format!(r#"{{"engine":1,"font_set":"{name}"}}"#);
        for lang in ["vi", "en", "ja"] {
            let r = go(&d, lang);
            assert!(r.findings.is_empty(), "{name} {lang}: {:?}", r.findings);
        }
    }
    let w = go(WRITER, "en").profile;
    assert_eq!(w.faces.len(), 18);
    assert!(w.metrics.contains_key("Inter") && w.metrics.contains_key("JetBrains Mono"));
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
