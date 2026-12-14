//! Source line marks: the editor preview's scroll sync reads them, and no reader page has them.

use plumblog_markdown::{Options, render};

const SRC: &str = "# Title\n\nFirst paragraph\nstill first.\n\n![A boat](/media/boat.jpg)\n\n## Head\n\n- one\n- two\n\n> quoted\n\n```js\nlet a;\n```\n\n| a | b |\n| - | - |\n| 1 | 2 |\n\n---\n\nPrice 5$ and ==marked== text.[^n]\n\n[^n]: note\n\nLast.\n";

fn marked(src: &str) -> String {
    let options = Options {
        source_lines: true,
        ..Options::default()
    };
    render(src, options).html
}

#[test]
fn every_block_names_its_source_line() {
    let html = marked(SRC);
    for want in [
        "<h1 data-src-line=\"1\" id=",
        "<p data-src-line=\"3\">First",
        "<figure data-src-line=\"6\"",
        "<h2 data-src-line=\"8\"",
        "<li data-src-line=\"10\" dir=",
        "<li data-src-line=\"11\" dir=",
        "<blockquote data-src-line=\"13\">",
        "<p data-src-line=\"13\">quoted",
        "data-src-line=\"15\"",
        "<div data-src-line=\"19\" class=\"table\"",
        "<tbody data-src-line=\"21\">",
        "<hr data-src-line=\"23\">",
        "<p data-src-line=\"25\">Price",
        "<p data-src-line=\"29\">Last.",
    ] {
        assert!(html.contains(want), "no {want} in:\n{html}");
    }
    let footnotes = &html[html.find("<section").expect("footnotes")..];
    assert!(!footnotes.contains("data-src-line"), "{footnotes}");
}

#[test]
fn marks_are_the_only_difference_and_off_by_default() {
    let reader = render(SRC, Options::default()).html;
    assert!(!reader.contains("data-src-line"));
    let mut stripped = marked(SRC);
    while let Some(at) = stripped.find(" data-src-line=\"") {
        let end = at + 16 + stripped[at + 16..].find('"').expect("closed") + 1;
        stripped.replace_range(at..end, "");
    }
    assert_eq!(stripped, reader);
}

#[test]
fn an_embed_and_a_price_keep_the_lines_after_them_right() {
    let html = marked("https://youtu.be/dQw4w9WgXcQ\n\n300$ or **$5**\n\nafter\n");
    assert!(
        html.contains("<div data-src-line=\"1\" class=\"embed\""),
        "{html}"
    );
    assert!(html.contains("<p data-src-line=\"3\">"), "{html}");
    assert!(html.contains("<p data-src-line=\"5\">after"), "{html}");
}
