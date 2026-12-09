//! Safety invariants over every output the renderer can produce: whatever the input, the
//! HTML holds only allowlisted elements and attributes, no event handlers, no script URLs,
//! and every `<` and `&` in text is escaped. Byte-exact fixtures cannot catch a new hole;
//! this test re-parses the output and checks each token.

use plumblog_markdown::{COMMENT_LINK_REL, Options, render, render_comment};
use std::fs;
use std::path::Path;

#[path = "common/safe_html.rs"]
mod safe_html;
use safe_html::{check_attributes, decode_entities, violations};

#[test]
fn checker_sees_through_obfuscated_schemes() {
    for href in [
        "&#106;avascript:alert(1)",
        "&#x6A;avascript&colon;alert(1)",
        "java&#9;script:alert(1)",
        "\u{1}javascript:alert(1)",
        " JaVaScRiPt:alert(1)",
        "data:text/html,x",
    ] {
        let attrs = format!(" href=\"{href}\"");
        assert!(
            check_attributes(&attrs, false).is_err(),
            "checker missed {href:?}"
        );
    }
    assert!(check_attributes(" width=\"1em\" /", true).is_ok());
    assert!(check_attributes(" style=\"color:red\"", true).is_err());
}

#[test]
fn every_fixture_output_is_safe() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for entry in fs::read_dir(dir).expect("fixtures dir") {
        let path = entry.expect("dir entry").path();
        if path.extension().is_some_and(|x| x == "md") {
            let src = fs::read_to_string(&path).expect("UTF-8 fixture");
            let html = render(&src, Options::default()).html;
            if let Err(e) = violations(&html) {
                panic!("{}: {e}", path.display());
            }
        }
    }
}

const PAYLOADS: &[&str] = &[
    "<img src=x onerror=alert(1)>",
    "<svg onload=alert(1)>",
    "<script>alert(1)</script>",
    "\"><img src=x onerror=alert(1)>",
    "javascript:alert(1)",
    "a < b & c > d",
    "</math><img src=x onerror=alert(1)>",
    "&#60;script&#62;",
    "<mtext style=\"position:fixed;inset:0;font-size:500px\">PHISH</mtext>",
    "</mi></math><math><mi>",
    "<mspace width=\"999em\" />",
];

/// Every payload in every context the renderer treats specially.
fn hostile_inputs() -> Vec<String> {
    let contexts: &[fn(&str) -> String] = &[
        |p| p.to_owned(),
        |p| format!("*{p}*"),
        |p| format!("[{p}]({p})"),
        |p| format!("[x](https://a.com \"{p}\")"),
        |p| format!("![{p}]({p} \"{p}\")"),
        |p| format!("![{p}](/i.png \"{p}\")"),
        |p| format!("## {p}"),
        |p| format!("`{p}`"),
        |p| format!("```{p}\n{p}\n```"),
        |p| format!("```math\n{p}\n```"),
        |p| format!("${p}$"),
        |p| format!("$$\n{p}\n$$"),
        |p| format!("$\\operatorname{{{p}}}$"),
        |p| format!("$\\mathop{{{p}}}$"),
        |p| format!("$\\mathrm{{{p}}}$"),
        |p| format!("$\\text{{{p}}}$"),
        |p| format!("$$\\operatorname{{{p}}}$$"),
        |p| format!("```math\n\\mathop{{{p}}}\n```"),
        |p| format!("| {p} |\n|---|\n| {p} |"),
        |p| format!("> [!NOTE]\n> {p}"),
        |p| format!("x[^a]\n\n[^a]: {p}"),
        |p| format!("- [ ] {p}"),
        |p| format!("<{p}>"),
        |p| format!("https://a.com/{p}"),
        |p| format!("![a ${p}$ b](https://x/i.png)"),
        |p| format!("=={{{p}}}{p}== ++{p}++"),
    ];
    let mut out = Vec::new();
    for p in PAYLOADS {
        for c in contexts {
            out.push(c(p));
        }
    }
    out
}

#[test]
fn hostile_inputs_render_safely() {
    for src in hostile_inputs() {
        let html = render(&src, Options::default()).html;
        if let Err(e) = violations(&html) {
            panic!("input {src:?}\noutput {html:?}\n{e}");
        }
        // Author-typed tags must never reach the MathML at all, not even as escaped text
        // (that would mean they only failed to parse). Inside `\text{}`, `\operatorname{}`
        // and `\mathop{}` a `<` is a literal character and correctly shown as one, so those
        // are exempt.
        if !["\\text", "\\operatorname", "\\mathop"]
            .iter()
            .any(|c| src.contains(c))
        {
            for part in html.split("<math").skip(1) {
                let math = part.split("</math>").next().unwrap_or_default();
                assert!(
                    !math.contains("&lt;m") && !math.contains("&lt;/m"),
                    "author tag text inside <math>\ninput {src:?}\noutput {html:?}"
                );
            }
        }
    }
}

/// Comment-only payloads on top of [`PAYLOADS`]: scheme obfuscation, reference links and
/// autolinks, entities, invisible and bidi characters.
const COMMENT_PAYLOADS: &[&str] = &[
    "[x](jav&#x09;ascript:alert(1))",
    "[x](JaVaScRiPt:alert(1))",
    "[x](   javascript:alert(1))",
    "[x](&#106;avascript:alert(1))",
    "[x](data:text/html;base64,PHNjcmlwdD4=)",
    "[x](vbscript:msgbox(1))",
    "[x][r]\n\n[r]: javascript:alert(1)",
    "[x][r]\n\n[r]: https://ok.example/",
    "<javascript:alert(1)>",
    "<https://a.example/\"onmouseover=\"alert(1)>",
    "![x\" onerror=\"alert(1)](https://i.example/x.png)",
    "![<img src=x onerror=alert(1)>](javascript:alert(1))",
    "<style>body{display:none}</style>",
    "<iframe src=https://evil.example></iframe>",
    "&lt;script&gt;alert(1)&lt;/script&gt;",
    "&#x3C;script&#x3E;",
    "\u{202e}gnp.exe\u{200b}\u{2066}x\u{2069}",
    "$$x$$ \\(y\\)",
];

fn comment_inputs() -> Vec<String> {
    let contexts: &[fn(&str) -> String] = &[
        |p| p.to_owned(),
        |p| format!("*{p}*"),
        |p| format!("[{p}]({p})"),
        |p| format!("[x](https://a.com \"{p}\")"),
        |p| format!("![{p}]({p} \"{p}\")"),
        |p| format!("## {p}"),
        |p| format!("`{p}`"),
        |p| format!("```{p}\n{p}\n```"),
        |p| format!("> {p}"),
        |p| format!("- {p}"),
        |p| format!("<{p}>"),
        |p| format!("https://a.com/{p}"),
    ];
    let mut out = Vec::new();
    for p in PAYLOADS.iter().chain(COMMENT_PAYLOADS) {
        for c in contexts {
            out.push(c(p));
        }
    }
    out.push(format!("{}x{}", "*_".repeat(2500), "_*".repeat(2500)));
    out.push("[".repeat(5000));
    out.push("> ".repeat(2500));
    out.push(format!("{}{}", "<script>".repeat(600), "x"));
    out
}

/// What a browser would see as a scheme: entities decoded, spaces and controls gone.
fn seen(html: &str) -> String {
    decode_entities(html)
        .chars()
        .filter(|c| !c.is_whitespace() && !c.is_control())
        .collect::<String>()
        .to_ascii_lowercase()
}

#[test]
fn hostile_comments_render_safely() {
    for src in comment_inputs() {
        let html = render_comment(&src).html;
        if let Err(e) = violations(&html) {
            panic!("input {src:?}\noutput {html:?}\n{e}");
        }
        for banned in [
            "<script", "<style", "<iframe", "<img", "<math", "<input", "<table", " id=",
        ] {
            assert!(!html.contains(banned), "{banned} in {html:?} from {src:?}");
        }
        for href in html.split("href=\"").skip(1) {
            let value = href.split('"').next().unwrap_or_default();
            let v = seen(value);
            assert!(
                v.starts_with("http://") || v.starts_with("https://"),
                "comment link {value:?} from {src:?}"
            );
        }
        assert_eq!(
            html.matches("<a ").count(),
            html.matches(&format!("rel=\"{COMMENT_LINK_REL}\"")).count(),
            "every comment link carries rel: {html:?}"
        );
    }
}

#[test]
fn comment_body_at_the_limit_renders() {
    let body = "word *em* [l](https://a.example) ".repeat(150);
    let body: String = body.chars().take(5000).collect();
    let r = render_comment(&body);
    assert!(violations(&r.html).is_ok());
    assert!(r.links >= 140, "{} links", r.links);
}
