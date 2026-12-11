//! The admin editor's type sheet, rebuilt from what a theme's manifest carries.
//!
//! The admin is privileged: a theme package is somebody else's data, and a manifest is the
//! author's own machine's output, never re-derived here. So nothing of it reaches the admin as
//! CSS text. [`sanitize`] parses the string and writes back only what the engine itself writes:
//! `--ty-*` variables in `:root` or `:lang()` rules, and `@font-face` rules, each declaration
//! checked against its own grammar (a charset for names, a range for numbers, a same-origin
//! path for font URLs). Anything else is dropped, never passed on.

use std::fmt::Write as _;

/// The largest sheet read at all (the engine's own is under 10 KB), and the most selectors in a
/// `:lang()` list.
const MAX_INPUT: usize = 64 * 1024;
const MAX_LANGS: usize = 64;

/// The sheet's allowed content, or an empty string when none of `css` is allowed. `fonts` is
/// the folder (with its trailing `/`) the theme's own font files are served from: a font URL
/// outside it is not used, so a theme cannot make the admin request anything else.
pub(crate) fn sanitize(css: &str, fonts: &str) -> String {
    if css.len() > MAX_INPUT {
        return String::new();
    }
    let mut out = String::new();
    let mut rest = css.trim_start();
    while !rest.is_empty() {
        // A block never nests in what the engine writes: a stray `{` or a missing `}` ends the
        // sheet, keeping what was already accepted.
        let Some((head, after)) = rest.split_once('{') else {
            break;
        };
        let Some((body, tail)) = after.split_once('}') else {
            break;
        };
        if body.contains('{') {
            break;
        }
        let head = head.trim();
        if head == "@font-face" {
            if let Some(rule) = font_face(body, fonts) {
                out.push_str(&rule);
            }
        } else if let Some(sel) = selector(head)
            && let Some(decls) = vars(body)
        {
            let _ = write!(out, "{sel}{{{decls}}}");
        }
        rest = tail.trim_start();
    }
    out
}

/// `:root`, or a comma list of `:lang(tag)`; nothing else (an attribute or class selector
/// could reach the admin's own controls).
fn selector(s: &str) -> Option<String> {
    if s == ":root" {
        return Some(s.to_owned());
    }
    let items: Vec<&str> = s.split(',').map(str::trim).collect();
    let tag = |i: &&str| {
        i.strip_prefix(":lang(")
            .and_then(|r| r.strip_suffix(')'))
            .is_some_and(|t| {
                (1..=16).contains(&t.len())
                    && t.chars().all(|c| c.is_ascii_alphabetic() || c == '-')
            })
    };
    (!items.is_empty() && items.len() <= MAX_LANGS && items.iter().all(tag))
        .then(|| items.join(","))
}

fn decls(body: &str) -> impl Iterator<Item = (&str, &str)> {
    body.split(';')
        .filter_map(|d| d.split_once(':'))
        .map(|(n, v)| (n.trim(), v.trim()))
}

/// The accepted `--ty-*` declarations of a rule body; none when none is valid.
fn vars(body: &str) -> Option<String> {
    let mut out = String::new();
    for (name, value) in decls(body) {
        let ok = match name {
            "--ty-font" | "--ty-head-font" | "--ty-mono" | "--ty-label-font" => stack(value),
            "--ty-h3-font" | "--ty-quote-font" | "--ty-caption-font" => {
                value == "inherit" || stack(value)
            }
            "--ty-size" => length(value, 64.0),
            "--ty-measure" => length(value, 100.0) || times_size(value, MEASURE_EM.0, MEASURE_EM.1),
            "--ty-lg" => times_size(value, 1.0, 3.0),
            "--ty-h3-style" => value == "normal" || value == "italic",
            "--ty-quote-style" | "--ty-caption-style" => {
                ["inherit", "normal", "italic"].contains(&value)
            }
            "--ty-h3-weight" | "--ty-quote-weight" => {
                value == "inherit" || value == "var(--ty-head)" || number(value, 100.0, 900.0)
            }
            "--ty-quote-size" => value == "inherit" || length(value, 64.0),
            "--ty-quote-lh" => value == "inherit" || number(value, 0.8, 3.0),
            "--ty-lh" => number(value, 0.8, 3.0),
            "--ty-track" | "--ty-h2-track" | "--ty-h3-track" => value
                .strip_suffix("em")
                .is_some_and(|n| number(n, -1.0, 1.0)),
            "--ty-strong" | "--ty-head" => number(value, 100.0, 900.0),
            _ => false,
        };
        if ok {
            let _ = write!(out, "{name}:{value};");
        }
    }
    (!out.is_empty()).then_some(out)
}

/// A decimal number in `lo..=hi`, written plainly (no exponent, no unit).
fn number(s: &str, lo: f64, hi: f64) -> bool {
    let plain = s.len() <= 8
        && s.chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == '-')
        && s.chars().any(|c| c.is_ascii_digit());
    plain && s.parse::<f64>().is_ok_and(|n| (lo..=hi).contains(&n))
}

/// A font stack: family names, quoted or not, and the engine's own `var(--ty-font)`, `var(--ty-head-font)` and `var(--ty-label-font)`.
fn stack(s: &str) -> bool {
    // A whole item is one allowed variable or plain family characters, so a variable name
    // can never be spliced out of another (`var(--ty-hvar(--ty-font)ead-font)`).
    const VARS: [&str; 3] = [
        "var(--ty-font)",
        "var(--ty-head-font)",
        "var(--ty-label-font)",
    ];
    let plain = |i: &str| {
        i.chars()
            .all(|c| c.is_ascii_alphanumeric() || " \"._-".contains(c))
    };
    s.len() <= 300
        && s.split(',')
            .map(str::trim)
            .all(|i| VARS.contains(&i) || plain(i))
        && s.matches('"').count().is_multiple_of(2)
}

/// The type the admin editor takes from a theme: the declared values as variables (`vars`, the
/// engine's `editor_css`) and the font rules (`faces`, unless the admin already has the set's
/// files: `baked`), rebuilt by [`sanitize`] so that nothing of the manifest reaches the admin as
/// CSS. Only the manifest's own inline engine output is read, never a file of the theme. Empty
/// for a theme with no `[typography]` or one converted by an older `blog`: the editor keeps the
/// admin's own type.
pub(crate) fn for_theme(
    vars: Option<&str>,
    faces: Option<&str>,
    baked: bool,
    fonts_url: &str,
) -> String {
    let Some(vars) = vars else {
        return String::new();
    };
    let faces = match (faces, baked) {
        (Some(css), false) => css.replace("{{fonts}}", fonts_url),
        _ => String::new(),
    };
    sanitize(&format!("{faces}{vars}"), &format!("{fonts_url}/"))
}

/// The column widths (in body sizes) the editor's sheet takes: `plumblog_typography::EDITOR_MEASURE_EM`
/// (a test keeps the two equal; the Worker does not link the engine).
const MEASURE_EM: (f64, f64) = (10.0, 100.0);

/// A product with the body size, `calc(var(--ty-size) * N)` or `calc(N * var(--ty-size))`: the
/// one place a product is allowed (the column width and the h2 size), with a plain factor in `lo..=hi`.
fn times_size(s: &str, lo: f64, hi: f64) -> bool {
    let inner = s.strip_prefix("calc(").and_then(|r| r.strip_suffix(')'));
    inner.is_some_and(|i| {
        i.strip_suffix(" * var(--ty-size)")
            .or_else(|| i.strip_prefix("var(--ty-size) * "))
            .is_some_and(|n| number(n, lo, hi))
    })
}

/// A length or a function of lengths (`clamp`, `calc`, `min`, `max`), each number up to `max`.
fn length(s: &str, max: f64) -> bool {
    const WORDS: [&str; 10] = [
        "rem", "em", "px", "vw", "vh", "ch", "clamp", "calc", "min", "max",
    ];
    let s = s.replace("var(--ty-size)", "1");
    if s.is_empty()
        || s.len() > 120
        || !s
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " .+(),-".contains(c))
    {
        return false;
    }
    // A sum of a few terms: each is capped, so the total is.
    if s.matches(['+', '-']).count() > 3 {
        return false;
    }
    let mut depth = 0_i32;
    for c in s.chars() {
        depth += i32::from(c == '(') - i32::from(c == ')');
        if depth < 0 {
            return false;
        }
    }
    let mut run = String::new();
    let mut kind = None; // the class of the run being read: true digits, false letters
    let flush = |run: &mut String, kind: &mut Option<bool>| {
        let ok = match kind {
            Some(true) => run.len() <= 8 && run.parse::<f64>().is_ok_and(|n| n <= max),
            Some(false) => WORDS.contains(&run.as_str()),
            None => true,
        };
        run.clear();
        *kind = None;
        ok
    };
    for c in s.chars() {
        let class = if c.is_ascii_digit() || c == '.' {
            Some(true)
        } else if c.is_ascii_alphabetic() {
            Some(false)
        } else {
            None
        };
        if class != kind && !flush(&mut run, &mut kind) {
            return false;
        }
        if class.is_some() {
            kind = class;
            run.push(c);
        }
    }
    depth == 0 && flush(&mut run, &mut kind)
}

/// A woff2 file in the theme's own font folder `fonts`: no scheme, no host, no `..`.
fn font_path(p: &str, fonts: &str) -> bool {
    p.starts_with(fonts)
        && !p.contains("..")
        && p.rsplit('.').next() == Some("woff2")
        && p.len() <= 200
        && p.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-".contains(c))
}

fn name(v: &str) -> bool {
    let n = v
        .strip_prefix('"')
        .and_then(|r| r.strip_suffix('"'))
        .unwrap_or(v);
    (1..=64).contains(&n.len())
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || " ._-".contains(c))
}

/// `url("/path.woff2") format("woff2")` and `local("Name")`, comma separated.
fn src(v: &str, fonts: &str) -> bool {
    v.split(',').map(str::trim).all(|item| {
        if let Some(r) = item.strip_prefix("url(\"")
            && let Some((path, tail)) = r.split_once("\")")
        {
            return font_path(path, fonts) && matches!(tail.trim(), "" | "format(\"woff2\")");
        }
        item.strip_prefix("local(")
            .and_then(|r| r.strip_suffix(')'))
            .is_some_and(name)
    })
}

fn unicode_range(v: &str) -> bool {
    let hex = |h: &str, q: bool| {
        (1..=6).contains(&h.len()) && h.chars().all(|c| c.is_ascii_hexdigit() || (q && c == '?'))
    };
    v.split(',').map(str::trim).all(|r| {
        r.strip_prefix("U+")
            .is_some_and(|r| match r.split_once('-') {
                Some((a, b)) => hex(a, false) && hex(b, false),
                None => hex(r, true),
            })
    })
}

fn percent(v: &str) -> bool {
    v.strip_suffix('%').is_some_and(|n| number(n, 0.0, 500.0))
}

fn weight(v: &str) -> bool {
    matches!(v, "normal" | "bold")
        || v.split(' ')
            .all(|n| number(n, 1.0, 1000.0) && !n.contains('.'))
}

/// One `@font-face` rule with only the checked descriptors; `font-display` is always `optional`
/// in the editor (a late face is skipped, never swapped in under the writer's cursor).
fn font_face(body: &str, fonts: &str) -> Option<String> {
    let (mut family, mut source) = (false, false);
    let mut out = String::from("@font-face{");
    for (n, v) in decls(body) {
        let ok = match n {
            "font-family" => name(v),
            "src" => src(v, fonts),
            "font-style" => matches!(v, "normal" | "italic" | "oblique"),
            "font-weight" => weight(v),
            "unicode-range" => unicode_range(v),
            "size-adjust" | "ascent-override" | "descent-override" | "line-gap-override" => {
                percent(v)
            }
            _ => false,
        };
        if ok {
            family |= n == "font-family";
            source |= n == "src";
            let _ = write!(out, "{n}:{v};");
        }
    }
    (family && source).then(|| {
        out.push_str("font-display:optional}");
        out
    })
}

#[cfg(test)]
mod tests {
    use super::{MAX_LANGS, sanitize as clean};

    const FONTS: &str = "/assets/f/";
    fn sanitize(css: &str) -> String {
        clean(css, FONTS)
    }

    #[test]
    fn what_the_engine_writes_passes() {
        let css = "@font-face{font-family:\"Inter\";font-style:normal;font-weight:400;font-display:swap;src:url(\"/assets/f/inter.woff2\") format(\"woff2\");unicode-range:U+0000-00FF,U+0131}\
@font-face{font-family:Inter-fallback;src:local(\"Arial\");size-adjust:107%;ascent-override:90%;unicode-range:U+0020-007E}\
:root{--ty-font:Inter, Inter-fallback, system-ui, sans-serif;--ty-size:clamp(1.0625rem, .95rem + .45vw, 1.1875rem);--ty-lh:1.7;--ty-measure:calc(32 * var(--ty-size));--ty-track:-.011em;--ty-strong:600;--ty-head:650;--ty-head-font:var(--ty-font);}\
:lang(ja),:lang(zh-Hant){--ty-font:Inter, \"Hiragino Sans\", sans-serif;}";
        let got = sanitize(css);
        assert!(got.contains("url(\"/assets/f/inter.woff2\")"), "{got}");
        assert!(got.contains("--ty-size:clamp(1.0625rem, .95rem + .45vw, 1.1875rem)"));
        assert!(
            got.contains(
                ":lang(ja),:lang(zh-Hant){--ty-font:Inter, \"Hiragino Sans\", sans-serif;}"
            )
        );
        assert!(got.contains("--ty-measure:calc(32 * var(--ty-size))"));
        assert!(!got.contains("swap"), "the editor never swaps a face in");
    }

    #[test]
    fn the_element_tokens_pass_and_odd_values_do_not() {
        let good = ":root{--ty-lg:calc(var(--ty-size) * 1.45);--ty-h3-style:italic;--ty-quote-style:italic;--ty-caption-style:italic;--ty-h3-weight:500;--ty-h3-font:var(--ty-head-font);--ty-quote-font:var(--ty-head-font);--ty-quote-weight:700;--ty-quote-size:clamp(1.5rem,calc(1.2rem + 1.4vw),2.05rem);--ty-quote-lh:1.2;--ty-caption-font:var(--ty-label-font);--ty-label-font:Inter, Inter-fallback, system-ui, sans-serif;--ty-h3-weight:var(--ty-head);--ty-quote-size:inherit;}";
        let got = sanitize(good);
        for part in [
            "--ty-lg:calc(var(--ty-size) * 1.45)",
            "--ty-h3-style:italic",
            "--ty-quote-style:italic",
            "--ty-caption-style:italic",
            "--ty-h3-font:var(--ty-head-font)",
            "--ty-quote-size:clamp(1.5rem,calc(1.2rem + 1.4vw),2.05rem)",
            "--ty-caption-font:var(--ty-label-font)",
            "--ty-label-font:Inter, Inter-fallback, system-ui, sans-serif",
            "--ty-h3-weight:var(--ty-head)",
        ] {
            assert!(got.contains(part), "{part} not in {got}");
        }
        for bad in [
            "--ty-lg:calc(var(--ty-size) * 9)",
            "--ty-lg:40px",
            "--ty-h3-style:oblique 10deg",
            "--ty-quote-style:oblique",
            "--ty-h3-weight:var(--x)",
            "--ty-quote-font:url(https://x.test/f)",
            "--ty-quote-size:expression(1)",
            "--ty-quote-lh:99",
        ] {
            assert_eq!(sanitize(&format!(":root{{{bad};}}")), "", "{bad}");
        }
    }

    #[test]
    fn hostile_css_does_not_get_through() {
        for bad in [
            "body{display:none}",
            ":root{--ty-font:var(--ty-hvar(--ty-font)ead-font)}",
            ".cm-content{visibility:hidden}",
            ":root{--ty-font:x}body{background:red}",
            ":root{--ty-font:Inter;}a[href]{content:\"re-enter your token\"}",
            "@import url(//evil.test/x.css);:root{--ty-size:1rem}",
            ":root{--ty-font:\"a\";}}body{display:none}",
            "@media all{body{display:none}}",
            ":where([lang]){font-family:x}",
            ":root{background:url(//evil.test/x)}",
            "@font-face{font-family:a;src:url(\"//evil.test/x.woff2\")}",
            "@font-face{font-family:a;src:url(\"https://evil.test/x.woff2\")}",
            "@font-face{font-family:a;src:url(\"/../x.woff2\")}",
            "@font-face{font-family:a;src:url(\"/x.svg\")}",
            "@font-face{font-family:a;src:url(\"/api/v1/x.woff2\")}",
            "@font-face{font-family:a;src:url(\"/assets/other/x.woff2\")}",
            "@font-face{font-family:a;src:url(\"/assets/f/../../api/x.woff2\")}",
            ":root{--ty-size:1rem/*;--ty-strong:700}body{display:none}:root{--ty-lh:2;--ty-head:700 */}",
            ":root{--ty-size:calc(1rem /* x */);--ty-strong:700}",
            ":root{--ty-size:calc(64rem*64*64*64);--ty-measure:calc(1rem*64*64*64);--ty-strong:700}",
        ] {
            let got = sanitize(bad);
            for s in [
                "display",
                "background",
                "visibility",
                "evil",
                "token",
                "@import",
                "@media",
                "content",
                "[lang]",
                "x.svg",
                "../",
            ] {
                assert!(!got.contains(s), "{bad} -> {got}");
            }
        }
    }

    #[test]
    fn a_value_outside_its_grammar_is_dropped_alone() {
        let got = sanitize(
            ":root{--ty-font:Inter!x;--ty-size:999rem;--ty-lh:9;--ty-strong:600;--ty-track:2em;--ty-mono:\"a;--ty-head:650;}",
        );
        assert_eq!(got, ":root{--ty-strong:600;--ty-head:650;}", "{got}");
        let got = sanitize(
            ":root{--ty-size:calc(1rem + url(x));--ty-measure:expression(1);--ty-font:Inter\\22;--ty-strong:700;}",
        );
        assert_eq!(got, ":root{--ty-strong:700;}", "{got}");
        // A value that would end the rule early leaves nothing after it to read.
        let got = sanitize(":root{--ty-font:\"Inter\" , \"a\\\"};--ty-strong:700;}");
        assert_eq!(got, "", "{got}");
    }

    #[test]
    fn a_comment_cannot_open_or_close_in_a_value() {
        for v in ["1rem/*", "*/1rem", "calc(1rem/2)", "1rem /* x */"] {
            let got = sanitize(&format!(":root{{--ty-size:{v};--ty-strong:700;}}"));
            assert_eq!(got, ":root{--ty-strong:700;}", "{v} -> {got}");
        }
    }

    #[test]
    fn a_product_only_where_the_engine_writes_one_and_numbers_stay_short() {
        let got = sanitize(
            ":root{--ty-size:calc(64rem*64*64*64);--ty-measure:calc(32 * var(--ty-size));--ty-lh:1.0000000000007;--ty-strong:700;}",
        );
        assert_eq!(
            got, ":root{--ty-measure:calc(32 * var(--ty-size));--ty-strong:700;}",
            "{got}"
        );
        for bad in [
            "calc(5 * var(--ty-size))",
            "calc(1000 * var(--ty-size))",
            "calc(32 * var(--ty-size) * 9)",
        ] {
            assert_eq!(
                sanitize(&format!(":root{{--ty-measure:{bad};}}")),
                "",
                "{bad}"
            );
        }
        assert_eq!(sanitize(":root{--ty-size:0.00000000000000000001rem;}"), "");
    }

    #[test]
    fn a_sum_has_four_terms_at_most() {
        let sum = |n: usize| format!(":root{{--ty-size:calc({});}}", vec!["60rem"; n].join(" + "));
        assert_ne!(sanitize(&sum(4)), "", "four terms is the most");
        assert_eq!(sanitize(&sum(5)), "");
        assert_eq!(sanitize(&sum(8)), "");
    }

    /// The Worker does not link the engine, so its copy of the editor's measure range is held to
    /// the engine's here (the engine clamps a declared measure to it).
    #[cfg(feature = "toml")]
    #[test]
    fn the_measure_range_is_the_engines() {
        assert_eq!(super::MEASURE_EM, plumblog_typography::EDITOR_MEASURE_EM);
    }

    #[test]
    fn a_lang_list_has_a_length_limit() {
        let list = |n: usize| {
            (0..n)
                .map(|i| format!(":lang(a{})", "b".repeat(i % 3)))
                .collect::<Vec<_>>()
                .join(",")
        };
        assert!(!sanitize(&format!("{}{{--ty-font:Inter;}}", list(MAX_LANGS))).is_empty());
        assert_eq!(
            sanitize(&format!("{}{{--ty-font:Inter;}}", list(MAX_LANGS + 1))),
            ""
        );
        assert_eq!(sanitize(&" ".repeat(70_000)), "");
        let big = format!(":root{{--ty-font:Inter;}}{}", " ".repeat(70_000));
        assert_eq!(sanitize(&big), "");
    }

    #[test]
    fn a_face_with_nothing_to_load_is_dropped() {
        assert_eq!(sanitize("@font-face{font-family:a}"), "");
        assert_eq!(sanitize("@font-face{src:local(\"A\")}"), "");
        assert_eq!(sanitize(""), "");
    }
}
