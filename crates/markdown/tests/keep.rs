//! Chinese, Japanese and Korean have no space around a mark, and punctuation must stay on the
//! line of the formula it touches (docs/ARCHITECTURE.md, Content > Markdown).

use plumblog_markdown::{Options, render};

/// The pen is checked in its own tests; everywhere else it is cut out so cases read plainly.
fn html(src: &str) -> String {
    let out = raw(src);
    let mut rest = out.as_str();
    let mut plain = String::new();
    while let Some(i) = rest.find(" data-pen=\"") {
        plain.push_str(&rest[..i]);
        let tail = &rest[i + 11..];
        rest = &tail[tail.find('"').map_or(0, |q| q + 1)..];
    }
    plain.push_str(rest);
    plain
}

fn raw(src: &str) -> String {
    render(src, Options::default()).html.trim_end().to_owned()
}

fn p(inner: &str) -> String {
    format!("<p>{inner}</p>")
}

#[test]
fn marks_pair_inside_unspaced_cjk_text() {
    let mark = |c: &str, t: &str| format!("<mark data-color=\"{c}\">{t}</mark>");
    assert_eq!(
        html(
            "\u{3053}\u{308c}\u{306f}==\u{9577}\u{3044}\u{9ec4}\u{8272}==\u{3002}\u{6b21}\u{306b}=={green}\u{7dd1}==\u{3068}"
        ),
        p(&format!(
            "\u{3053}\u{308c}\u{306f}{}\u{3002}\u{6b21}\u{306b}{}\u{3068}",
            mark("yellow", "\u{9577}\u{3044}\u{9ec4}\u{8272}"),
            mark("green", "\u{7dd1}")
        ))
    );
    assert_eq!(
        html(
            "\u{9019}\u{662f}==\u{4e00}\u{6bb5}\u{6a19}\u{8a18}==\u{ff0c}\u{9084}\u{6709}++\u{5e95}\u{7dda}++\u{8207}"
        ),
        p(&format!(
            "\u{9019}\u{662f}{}\u{ff0c}\u{9084}\u{6709}<u>\u{5e95}\u{7dda}</u>\u{8207}",
            mark("yellow", "\u{4e00}\u{6bb5}\u{6a19}\u{8a18}")
        ))
    );
    // Korean particles attach to the marked word.
    assert_eq!(
        html("\u{c774} ==\u{b2e8}\u{c5b4}==\u{b97c}"),
        p(&format!(
            "\u{c774} {}\u{b97c}",
            mark("yellow", "\u{b2e8}\u{c5b4}")
        ))
    );
    // Decomposed kana keeps its voicing mark with its letter.
    assert_eq!(
        html("\u{304b}\u{3099}==\u{91cd}\u{8981}==\u{3067}\u{3059}"),
        p(&format!(
            "\u{304b}\u{3099}{}\u{3067}\u{3059}",
            mark("yellow", "\u{91cd}\u{8981}")
        ))
    );
    // A CJK sentence may mark a Latin word.
    assert_eq!(
        html("\u{4f7f}\u{3046}++Rust++\u{3002}"),
        p("\u{4f7f}\u{3046}<u>Rust</u>\u{3002}")
    );
}

#[test]
fn latin_neighbours_keep_code_like_text_as_typed() {
    for src in [
        "a==b and c==d",
        "C++ and C++",
        "x++y++",
        "\u{4f7f}\u{7528}C++\u{548c}C++\u{5f00}\u{53d1}",
        "\u{5f0f}a==b\u{548c}c==d",
        "https://example.com/a==b==c",
        "https://example.com/?t=YWI==\u{3002}https://example.com/?u=Y2Q==\u{3002}",
        "https://example.com/c++/\u{548c}https://example.com/c++/",
    ] {
        let out = html(src);
        assert!(
            !out.contains("<mark") && !out.contains("<u>"),
            "{src}: {out}"
        );
    }
}

#[test]
fn punctuation_stays_with_inline_math() {
    let wrapped = |src: &str, before: &str, after: &str| {
        let out = html(src);
        let start = format!("<span class=\"nowrap\">{before}<math display=\"inline\">");
        let end = format!("</math>{after}</span>");
        assert!(out.contains(&start) && out.contains(&end), "{src}: {out}");
    };
    wrapped("a $x$, b", "", ",");
    wrapped("see ($x$) now", "(", ")");
    wrapped("$x$?!", "", "?!");
    wrapped(
        "\u{5f0f}\u{300c}$x$\u{300d}\u{3002}\u{6b21}",
        "\u{300c}",
        "\u{300d}\u{3002}",
    );
    wrapped("| a |\n|---|\n| $x$. |", "", ".");
    wrapped("# T $x$: more", "", ":");
}

#[test]
fn math_without_touching_punctuation_is_not_wrapped() {
    for src in ["a $x$ b", "$$x$$.", "`$x$,`", "a $x$ , b"] {
        let out = html(src);
        assert!(!out.contains("nowrap"), "{src}: {out}");
    }
    assert_eq!(html("(x)."), p("(x)."));
}
