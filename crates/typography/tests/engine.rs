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
fn faces_are_the_files_of_the_set_then_each_families_fallback() {
    let css = go(WRITER, "en").faces_css;
    let rules: Vec<&str> = css.split("@font-face{").skip(1).collect();
    // 18 files (inter 5 subsets, italic 5, display 3, mono 5), then three fallbacks.
    assert_eq!(rules.len(), 18 + 3);
    for r in &rules[..18] {
        assert!(
            r.contains("src:url(\"B/") && r.contains("format(\"woff2\")"),
            "{r}"
        );
    }
    assert!(
        rules[18].starts_with(
            "font-family:Inter-fallback;src:local(\"Arial\"),local(\"Liberation Sans\")"
        )
    );
    assert!(rules[19].starts_with("font-family:Inter-Display-fallback;"));
    assert!(rules[20].starts_with(
        "font-family:JetBrains-Mono-fallback;src:local(\"Courier New\"),local(\"Liberation Mono\")"
    ));
    // The preloaded faces swap; the rest are optional.
    assert!(rules[0].contains("inter-latin.woff2") && rules[0].contains("font-display:swap"));
    assert!(
        css.contains("inter-latin-ext.woff2\") format(\"woff2\");")
            || rules
                .iter()
                .any(|r| r.contains("inter-latin-ext") && r.contains("font-display:optional"))
    );
}

/// The rule, written a second way from the set's own data: the preloaded latin faces, then the
/// preloaded faces of the subsets the language needs.
fn expected_preload(lang: &str) -> Vec<String> {
    let json: serde_json::Value =
        serde_json::from_str(plumblog_typography::set_json("writer").unwrap()).unwrap();
    let files = json["generated"]["file"].as_array().unwrap();
    let wanted: Vec<String> = json["scripts"]["by_lang"][lang]
        .as_array()
        .map(|a| a.iter().map(|v| v.as_str().unwrap().to_owned()).collect())
        .unwrap_or_default();
    let pick = |keep: &dyn Fn(&str) -> bool| -> Vec<String> {
        files
            .iter()
            .filter(|f| f["preload"] == true && keep(f["subset"].as_str().unwrap()))
            .map(|f| format!("B/{}", f["name"].as_str().unwrap()))
            .collect()
    };
    let mut out = pick(&|s| s == "latin");
    out.extend(pick(&|s| wanted.iter().any(|w| w == s)));
    out
}

#[test]
fn preloads_follow_the_rule_for_every_language() {
    for lang in [
        "en", "es", "ja", "ar", "vi", "vi-VN", "ru", "uk", "bg", "sr", "el",
    ] {
        let key = plumblog_typography::normalize_lang(lang);
        assert_eq!(go(WRITER, lang).preload, expected_preload(&key), "{lang}");
    }
    // What a theme preloads today, spelled out: three latin faces, plus the language's own.
    assert_eq!(go(WRITER, "en").preload.len(), 3);
    assert_eq!(go(WRITER, "vi").preload.len(), 6);
    assert_eq!(
        go(WRITER, "ru").preload,
        [
            "B/inter-latin.woff2",
            "B/inter-display-latin.woff2",
            "B/mono-latin.woff2",
            "B/inter-cyrillic.woff2"
        ]
    );
    // A list that also shows Vietnamese titles preloads Vietnamese once, after the page's own.
    let r = resolve(&decl(WRITER), "ru", &["vi", "vi-VN"], "B", Scope::All).unwrap();
    assert_eq!(r.preload.len(), 3 + 1 + 3);
    assert_eq!(r.preload[3], "B/inter-cyrillic.woff2");
}

#[test]
fn writer_variable_block_holds_only_what_the_set_changes() {
    let r = go(WRITER, "en");
    let root_block = ":root{--ty-font:Inter, Inter-fallback, system-ui, sans-serif;\
         --ty-head-font:\"Inter Display\", Inter-Display-fallback, Inter, Inter-fallback, system-ui, sans-serif;\
         --ty-mono:\"JetBrains Mono\", JetBrains-Mono-fallback, ui-monospace, Menlo, Consolas, monospace;\
         --ty-track:-.011em;--ty-h2-track:-.02em;--ty-h3-track:-.012em;}";
    assert!(r.vars_css.starts_with(root_block), "{}", r.vars_css);
    assert!(r.findings.is_empty(), "{:?}", r.findings);
}

/// The stack a rule gives a language for a variable (`--ty-font` or `--ty-head-font`): the value
/// in the rule whose selector list has `:lang(<lang>)`.
fn lang_stack(vars: &str, lang: &str, var: &str) -> String {
    let rule = vars
        .split('}')
        .find(|r| r.contains(&format!(":lang({lang})")))
        .unwrap_or_else(|| panic!("no rule for {lang}: {vars}"));
    let after = rule
        .split(&format!("{var}:"))
        .nth(1)
        .unwrap_or_else(|| panic!("no {var} for {lang}"));
    after.split(';').next().unwrap().to_owned()
}

#[test]
fn scripts_without_a_subset_get_their_system_fonts_in_both_stacks() {
    // An element that carries its own `lang` re-reads the variables (inheritance alone would
    // leave it the body's stack); inside a heading it takes the heading stack.
    let vars = go(WRITER, "en").vars_css;
    assert!(vars.contains("[lang]:lang(ja)"), "{vars}");
    assert!(vars.contains("{font-family:var(--ty-head-font)}"), "{vars}");
    for set in ["writer", "system"] {
        let r = go(&format!(r#"{{"engine":1,"font_set":"{set}"}}"#), "en");
        for (lang, first) in [
            ("ja", "\"Hiragino Sans\""),
            ("ko", "\"Apple SD Gothic Neo\""),
            ("ar", "\"Geeza Pro\""),
            ("he", "\"Arial Hebrew\""),
            ("hi", "\"Kohinoor Devanagari\""),
            ("th", "\"Thonburi\""),
            ("zh-TW", "\"PingFang TC\""),
            ("zh-CN", "\"PingFang SC\""),
        ] {
            for var in ["--ty-font", "--ty-head-font"] {
                let stack = lang_stack(&r.vars_css, lang, var);
                let items: Vec<&str> = stack.split(',').map(str::trim).collect();
                let sys = items
                    .iter()
                    .position(|i| *i == first)
                    .unwrap_or_else(|| panic!("{set} {lang} {var}: {stack}"));
                // Before every generic family; the fallback faces come first and are limited
                // to the set's own characters, so they cannot shadow the script's font.
                for later in ["system-ui", "sans-serif"] {
                    if let Some(at) = items.iter().position(|i| *i == later) {
                        assert!(
                            sys < at,
                            "{set} {lang} {var}: {later} comes first in {stack}"
                        );
                    }
                }
                if set == "writer" {
                    // After the web font and its fallback, so Latin letters stay in them.
                    let web = if var == "--ty-font" {
                        "Inter, Inter-fallback, "
                    } else {
                        "\"Inter Display\", Inter-Display-fallback, Inter, Inter-fallback, "
                    };
                    assert!(
                        stack.starts_with(&format!("{web}{first}")),
                        "{lang} {var}: {stack}"
                    );
                } else {
                    // No web font: the script's fonts start the stack.
                    assert!(stack.starts_with(first), "{set} {lang} {var}: {stack}");
                }
            }
        }
        // Traditional comes after Simplified: `zh-TW` matches both `:lang(zh)` and its own rule.
        let v = &r.vars_css;
        assert!(v.find(":lang(zh-Hans)").unwrap() < v.find(":lang(zh-Hant)").unwrap());
    }
    // Latin languages add nothing: no rule for English.
    assert!(!go(WRITER, "en").vars_css.contains(":lang(en)"));
}

/// Whether a `unicode-range` value (`U+0000-00FF,U+0131,...`) covers a code point.
fn covers(ranges: &str, cp: u32) -> bool {
    ranges.split(',').any(|r| {
        let r = r.trim().trim_start_matches("U+");
        let (lo, hi) = r.split_once('-').unwrap_or((r, r));
        u32::from_str_radix(lo, 16).unwrap() <= cp && cp <= u32::from_str_radix(hi, 16).unwrap()
    })
}

#[test]
fn fallback_faces_are_limited_to_what_the_set_carries() {
    // A local Arial has Arabic, Hebrew and more: unrestricted it would shadow the script's own
    // system font (and let Latin letters shift to a CJK font while Inter loads).
    let css = go(WRITER, "en").faces_css;
    let fallbacks: Vec<&str> = css
        .split("@font-face{")
        .filter(|r| r.contains("-fallback"))
        .collect();
    assert_eq!(fallbacks.len(), 3);
    for f in fallbacks {
        let ranges = f
            .split("unicode-range:")
            .nth(1)
            .unwrap()
            .trim_end_matches('}');
        assert!(covers(ranges, 'a' as u32) && covers(ranges, 0x1EA0), "{f}");
        for outside in [0x0600, 0x0590, 0x3042, 0x4E00, 0xAC00, 0x0E01] {
            assert!(!covers(ranges, outside), "{f} covers U+{outside:04X}");
        }
    }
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
    // Nothing declared: one finding. Some declared: one for each value left out.
    let bare = go("{}", "en");
    assert_eq!(bare.findings.len(), 1);
    assert_eq!(bare.findings[0].code, FindingCode::Level0Undeclared);
    assert!(bare.findings[0].params.is_empty());
    // `level0` alone: the theme did write `[typography]`, so each missing value is named, not
    // "undeclared".
    let alone = go(r#"{"level0":1}"#, "en");
    let fields: Vec<_> = alone
        .findings
        .iter()
        .map(|f| f.params["field"].as_str())
        .collect();
    assert_eq!(fields, ["font", "size", "leading", "measure"]);
    assert!(
        alone
            .findings
            .iter()
            .all(|f| f.code == FindingCode::Level0Incomplete)
    );
    let some = go(r#"{"level0":1,"size":[18,20]}"#, "en");
    let fields: Vec<_> = some
        .findings
        .iter()
        .map(|f| f.params["field"].as_str())
        .collect();
    assert_eq!(fields, ["font", "leading", "measure"]);
    assert!(
        some.findings
            .iter()
            .all(|f| f.code == FindingCode::Level0Incomplete)
    );
    // Declaring any value states the contract version.
    let e = |s: &str| resolve(&decl(s), "en", &[], "B", Scope::All).unwrap_err();
    assert_eq!(e(r#"{"size":[18,20]}"#), Error::Level0Unversioned);
    assert_eq!(e(r#"{"font":"Georgia"}"#), Error::Level0Unversioned);
    assert!(
        resolve(
            &decl(r#"{"level0":1,"size":[18,20]}"#),
            "en",
            &[],
            "B",
            Scope::All
        )
        .is_ok()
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
fn token_schema_is_complete() {
    let sheet = std::fs::read_to_string(root().join("typography/sheets/text.css")).unwrap();
    for t in tokens() {
        assert!(
            sheet.contains(&format!("{}:", t.var)),
            "{} is not in the text sheet",
            t.var
        );
    }
}

/// The admin's writing column takes the writer set's `@font-face` rules from a generated copy
/// (`scripts/admin-build` reads it): the engine stays the one source, and a stale copy fails
/// here.
#[test]
fn the_admin_font_rules_are_the_engines_output() {
    let want = resolve(&decl(WRITER), "en", &[], "{{fonts}}", Scope::All)
        .unwrap()
        .faces_css;
    let want = format!(
        "/* GENERATED by crates/typography (UPDATE_GENERATED=1 cargo test -p plumblog-typography). */\n{want}\n"
    );
    let path = root().join("typography/generated/writer-faces.css");
    if std::env::var_os("UPDATE_GENERATED").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &want).unwrap();
    }
    let have = std::fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(
        have, want,
        "stale: run UPDATE_GENERATED=1 cargo test -p plumblog-typography"
    );
}

#[test]
fn the_editor_never_gets_a_level0_font_that_could_end_the_rule() {
    let level0 = |font: &str| {
        let d = serde_json::json!({"level0": 1, "font": font, "size": [18, 20], "leading": 1.6, "measure": 30});
        plumblog_typography::Prepared::new(&decl(&d.to_string()), "{{fonts}}")
            .unwrap()
            .editor_vars()
    };
    let css = level0("a;}body{display:none");
    assert!(!css.contains("display:none"), "{css}");
    assert!(css.contains("--ty-lh:1.6"), "{css}");
    let css = level0("Georgia, 'Source Serif 4', serif");
    assert!(
        css.contains("--ty-font:Georgia, 'Source Serif 4', serif"),
        "{css}"
    );
}

/// The core's `:root` defaults as the admin's stylesheet carries them: the editor reads
/// `--ty-*`, and a theme with nothing to say about a value leaves the core's. Generated from
/// the text sheet, like the writer faces above.
#[test]
fn the_admin_core_defaults_are_the_text_sheets_root_block() {
    let sheet = std::fs::read_to_string(root().join("typography/sheets/text.css")).unwrap();
    let start = sheet.find(":root {").unwrap();
    let end = start + sheet[start..].find("\n}").unwrap();
    let mut block = String::new();
    let mut rest = &sheet[start..end];
    while let Some(i) = rest.find("/*") {
        block.push_str(&rest[..i]);
        rest = &rest[i + rest[i..].find("*/").unwrap() + 2..];
    }
    block.push_str(rest);
    // Only the schema's tokens: the sheet's derived spacing values are the reader's.
    let names: Vec<String> = tokens().into_iter().map(|t| t.var).collect();
    let decls: Vec<String> = block
        .trim_start_matches(":root {")
        .split(';')
        .map(|d| {
            d.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .replace(": ", ":")
        })
        .filter(|d| names.iter().any(|n| d.starts_with(&format!("{n}:"))))
        .collect();
    let want = format!(
        "/* GENERATED by crates/typography (UPDATE_GENERATED=1 cargo test -p plumblog-typography). */\n:root{{{}}}\n",
        decls.join(";")
    );
    let path = root().join("typography/generated/core-root.css");
    if std::env::var_os("UPDATE_GENERATED").is_some() {
        std::fs::write(&path, &want).unwrap();
    }
    let have = std::fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(
        have, want,
        "stale: run UPDATE_GENERATED=1 cargo test -p plumblog-typography"
    );
}
