//! Highlight `==text==` / `=={green}text==` and underline `++text++` (docs/ARCHITECTURE.md,
//! Content > Markdown): pairing, colors and the cases that must stay plain text.

use plumblog_markdown::{Options, render};

fn html(src: &str) -> String {
    render(src, Options::default()).html.trim_end().to_owned()
}

fn p(inner: &str) -> String {
    format!("<p>{inner}</p>")
}

#[test]
fn highlight_defaults_to_yellow_and_takes_a_color_tag() {
    assert_eq!(
        html("a ==b c== d"),
        p("a <mark data-color=\"yellow\">b c</mark> d")
    );
    assert_eq!(
        html("=={green}b=="),
        p("<mark data-color=\"green\">b</mark>")
    );
    assert_eq!(html("=={pink}b=="), p("<mark data-color=\"pink\">b</mark>"));
    assert_eq!(
        html("=={yellow}b=="),
        p("<mark data-color=\"yellow\">b</mark>")
    );
    // An unknown name falls back to the default and is not shown.
    assert_eq!(
        html("=={blue}b=="),
        p("<mark data-color=\"yellow\">b</mark>")
    );
}

#[test]
fn color_names_ignore_case() {
    assert_eq!(
        html("=={Green}b=="),
        p("<mark data-color=\"green\">b</mark>")
    );
    assert_eq!(html("=={PINK}b=="), p("<mark data-color=\"pink\">b</mark>"));
    assert_eq!(
        html("=={Blue}b=="),
        p("<mark data-color=\"yellow\">b</mark>")
    );
}

#[test]
fn an_empty_highlight_shows_nothing() {
    assert_eq!(html("a =={green}== b"), p("a  b"));
    assert_eq!(html("a =={Pink}== b"), p("a  b"));
}

#[test]
fn braces_that_are_not_a_color_tag_stay_text() {
    assert_eq!(
        html("=={} b=="),
        p("<mark data-color=\"yellow\">{} b</mark>")
    );
    assert_eq!(
        html("==\\{green}b=="),
        p("<mark data-color=\"yellow\">{green}b</mark>")
    );
    assert_eq!(
        html("=={averyveryverylongname}b=="),
        p("<mark data-color=\"yellow\">{averyveryverylongname}b</mark>")
    );
    // A tag only counts on a highlight, never on text that happens to follow `==`.
    assert_eq!(html("a=={green}"), p("a=={green}"));
}

#[test]
fn underline() {
    assert_eq!(html("a ++b c++ d"), p("a <u>b c</u> d"));
    assert_eq!(
        html("++=={pink}x==++"),
        p("<u><mark data-color=\"pink\">x</mark></u>")
    );
}

#[test]
fn nests_with_emphasis_links_and_code() {
    assert_eq!(
        html("**==b==** ==**b**== ==*a* b=="),
        p("<strong><mark data-color=\"yellow\">b</mark></strong> \
           <mark data-color=\"yellow\"><strong>b</strong></mark> \
           <mark data-color=\"yellow\"><em>a</em> b</mark>")
    );
    assert_eq!(
        html("==[a](/x)== [==a==](/x)"),
        p("<mark data-color=\"yellow\"><a href=\"/x\">a</a></mark> \
           <a href=\"/x\"><mark data-color=\"yellow\">a</mark></a>")
    );
    assert_eq!(
        html("==`code`== `==x==`"),
        p("<mark data-color=\"yellow\"><code>code</code></mark> <code>==x==</code>")
    );
}

#[test]
fn adjacent_marks() {
    assert_eq!(
        html("==a== ==b== =={green}c=={pink}d== ++e++"),
        p(
            "<mark data-color=\"yellow\">a</mark> <mark data-color=\"yellow\">b</mark> \
           <mark data-color=\"green\">c</mark>{pink}d== <u>e</u>"
        )
    );
    // Two colors touching: the `==` after a letter closes, so the second needs a space.
    assert_eq!(
        html("=={green}c== =={pink}d=="),
        p("<mark data-color=\"green\">c</mark> <mark data-color=\"pink\">d</mark>")
    );
    assert_eq!(
        html("==a==++b++"),
        p("<mark data-color=\"yellow\">a</mark><u>b</u>")
    );
    // Four in a row is text, not a close and an open: two marks need a gap.
    assert_eq!(
        html("==a====b=="),
        p("<mark data-color=\"yellow\">a====b</mark>")
    );
}

#[test]
fn delimiters_never_cross_element_edges() {
    // The closer is inside the emphasis, the opener outside: no pair, both stay text.
    assert_eq!(html("==a *b== c*"), p("==a <em>b== c</em>"));
    assert_eq!(html("[==a](/x)=="), p("<a href=\"/x\">==a</a>=="));
    // Crossing kinds: the closer drops the open underline above it.
    assert_eq!(
        html("==a ++b== c++"),
        p("<mark data-color=\"yellow\">a ++b</mark> c++")
    );
}

#[test]
fn plain_uses_stay_text() {
    for src in [
        "if a==b then",
        "x == y",
        "C++ and C++",
        "a++b++",
        "i++ and j++",
        "==unclosed",
        "unopened==",
        "=== three ===",
        "+++ three +++",
        "== spaced ==",
        "\\==escaped==",
        "==escaped\\==",
    ] {
        assert!(!html(src).contains("<mark"), "{src} -> {}", html(src));
        assert!(!html(src).contains("<u>"), "{src} -> {}", html(src));
    }
}

#[test]
fn nothing_pairs_in_code_math_alt_text_or_across_paragraphs() {
    assert_eq!(
        html("```\n==a==\n```"),
        "<div class=\"code\"><pre><code>==a==\n</code></pre></div>"
    );
    assert!(!html("$a==b$").contains("<mark"));
    assert!(html("![==a==](/i.png)").contains("alt=\"==a==\""));
    assert_eq!(html("==a\n\nb=="), "<p>==a</p>\n<p>b==</p>");
    // A soft line break inside one paragraph is fine.
    assert_eq!(
        html("==a\nb=="),
        p("<mark data-color=\"yellow\">a\nb</mark>")
    );
}

#[test]
fn vietnamese_text() {
    assert_eq!(
        html(
            "\u{0110}\u{00e2}y l\u{00e0} =={pink}\u{0111}i\u{1ec1}u quan tr\u{1ecd}ng== v\u{00e0} ++g\u{1ea1}ch ch\u{00e2}n++."
        ),
        p(
            "\u{0110}\u{00e2}y l\u{00e0} <mark data-color=\"pink\">\u{0111}i\u{1ec1}u quan tr\u{1ecd}ng</mark> v\u{00e0} <u>g\u{1ea1}ch ch\u{00e2}n</u>."
        )
    );
    // Decomposed diacritics (macOS) count as letters: no pair inside a word.
    assert!(!html("tu\u{0300}==a==b").contains("<mark"));
}

#[test]
fn headings_toc_and_excerpt_see_plain_text() {
    let r = render(
        "## A ==b== ++c++\n\n=={green}Words== here.",
        Options::default(),
    );
    assert_eq!(r.toc[0].id, "a-b-c");
    assert_eq!(r.toc[0].text, "A b c");
    assert_eq!(r.excerpt, "Words here.");
    assert!(
        r.html
            .contains("<h2 id=\"a-b-c\">A <mark data-color=\"yellow\">b</mark> <u>c</u></h2>")
    );
}

#[test]
fn raw_html_cannot_fake_a_mark() {
    let out = html("a <mark>b</mark> <u>c</u> \u{0}<script>");
    assert!(!out.contains("<mark"), "{out}");
    assert!(!out.contains("<u>"), "{out}");
    assert!(!out.contains("<script"), "{out}");
}

#[test]
fn comments_do_not_highlight() {
    let c = plumblog_markdown::render_comment("==a== ++b++");
    assert_eq!(c.html.trim_end(), "<p>==a== ++b++</p>");
}
