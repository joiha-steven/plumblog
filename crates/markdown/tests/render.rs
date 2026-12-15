//! What `render` returns besides HTML: TOC, excerpt, reading time, feature flags, warnings.

use plumblog_markdown::{Options, TocEntry, render};

#[test]
fn toc_lists_headings_with_their_ids_but_not_footnote_headings() {
    let r = render(
        "# A\n\n## B *b*\n\n## B b\n\nText[^n].\n\n[^n]: # Not in toc\n",
        Options::default(),
    );
    let toc: Vec<_> = r
        .toc
        .iter()
        .map(|t| (t.level, t.id.as_str(), t.text.as_str()))
        .collect();
    assert_eq!(toc, [(1, "a", "A"), (2, "b-b", "B b"), (2, "b-b-2", "B b")]);
    assert_eq!(
        r.toc[0],
        TocEntry {
            level: 1,
            id: "a".into(),
            text: "A".into()
        }
    );
}

#[test]
fn headings_never_take_the_pages_own_anchors() {
    let r = render(
        "## Comments\n\n## C12\n\n## Comments\n\n## C\n\n## C12x\n",
        Options::default(),
    );
    let ids: Vec<_> = r.toc.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["comments-1", "c12-1", "comments-2", "c", "c12x"]);
}

#[test]
fn excerpt_reads_a_simple_formula_as_text() {
    // Cards and feeds printed the TeX source ("90\,\mathrm{g/m^2}").
    let r = render(
        "On $90\\,\\mathrm{g/m^2}$ paper, $96 \\times 0.115 + s$ and $E = mc^2$, \
         $-x < y$, $0{,}5\\%$, $f(x) \\le 2$. And $\\text{e\u{301}}$ too.\n\n## H $y$\n",
        Options::default(),
    );
    // Decomposed input is composed, as for prose.
    assert_eq!(
        r.excerpt,
        "On 90 g/m\u{b2} paper, 96 \u{d7} 0.115 + s and E = mc\u{b2}, \
         \u{2212}x < y, 0,5%, f(x) \u{2264} 2. And \u{e9} too."
    );
}

#[test]
fn excerpt_writes_an_ellipsis_for_a_formula_text_cannot_hold() {
    // Flattened, a fraction or an index would say something else ("ab", "ai").
    let r = render(
        "Take $\\frac{a}{b}$ and $a_i$ or $10^{-3}$, then $\\sqrt{x}$ and $\\notacommand$.\n",
        Options::default(),
    );
    assert_eq!(
        r.excerpt,
        "Take \u{2026} and \u{2026} or \u{2026}, then \u{2026} and \u{2026}."
    );
}

#[test]
fn excerpt_decodes_what_the_sanitiser_escapes_and_leaves_prices_alone() {
    let r = render(
        "Say $\\text{\"x\" & <y>}$. It costs $5 and $10 today.\n",
        Options::default(),
    );
    assert_eq!(r.excerpt, "Say \"x\" & <y>. It costs $5 and $10 today.");
}

#[test]
fn excerpt_leaves_display_math_out() {
    // A post opening with an aligned block: no `\\` or `&` in descriptions and feeds.
    let r = render(
        "$$\n\\begin{aligned} a &= b \\\\ c &= d \\end{aligned}\n$$\n\nThen $$x$$ prose.\n",
        Options::default(),
    );
    assert_eq!(r.excerpt, "Then prose.");
}

#[test]
fn excerpt_takes_paragraph_text_only() {
    let src = "## Heading words\n\nFirst *para* with `code`.\n\n```\nnot this\n```\n\n\
               Second para[^1] here.\n\n[^1]: Footnote text.\n";
    let r = render(
        src,
        Options {
            excerpt_words: 5,
            ..Options::default()
        },
    );
    assert_eq!(r.excerpt, "First para with code. Second\u{2026}");
    let all = render(
        src,
        Options {
            excerpt_words: 100,
            ..Options::default()
        },
    );
    assert_eq!(all.excerpt, "First para with code. Second para here.");
}

#[test]
fn flags_and_reading_time() {
    let empty = render("", Options::default());
    assert_eq!(empty.reading_minutes, 0);
    assert!(!empty.has_code && !empty.has_math && !empty.has_embed);
    assert!(empty.html.is_empty() && empty.excerpt.is_empty() && empty.toc.is_empty());

    let r = render(
        "```rs\nx\n```\n\n$x$\n\nhttps://youtu.be/dQw4w9WgXcQ\n",
        Options::default(),
    );
    assert!(r.has_code && r.has_math && r.has_embed);
    assert_eq!(r.reading_minutes, 1);

    let long = render(&"word ".repeat(1000), Options::default());
    assert_eq!(long.reading_minutes, 5);
}

#[test]
fn invalid_math_is_a_warning_not_a_failure() {
    let r = render("Bad $\\notacommand$ here.", Options::default());
    assert_eq!(r.warnings.len(), 1);
    assert_eq!(r.warnings[0].code, "markdown.math_invalid");
    assert!(
        r.html
            .contains("<code class=\"math-error\">\\notacommand</code>")
    );
    assert!(
        render("Fine $x^2$.", Options::default())
            .warnings
            .is_empty()
    );
}

/// #746: on a right-to-left page a list item or cell in another script (an English line in an
/// Arabic post) takes its own direction, and a list marker follows it; CSS cannot do that.
#[test]
fn list_items_and_cells_carry_dir_auto() {
    let r = render(
        "- Everything gets in between.\n\n5. Five\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\nText[^1]\n\n[^1]: Note.\n",
        Options::default(),
    );
    let html = r.html;
    assert_eq!(html.matches("<li dir=\"auto\">").count(), 2, "{html}");
    assert!(html.contains("<li id=\"fn-1\" dir=\"auto\">"), "{html}");
    assert!(html.contains("<th scope=\"col\" dir=\"auto\">"), "{html}");
    assert!(html.contains("<td dir=\"auto\">"), "{html}");
    assert!(!html.contains("<li>"), "{html}");
}

#[test]
fn pictures_on_consecutive_lines_become_one_gallery() {
    let r = render(
        "![a](/media/1/a.jpg)\n![b *x*](/media/2/b.jpg \"Bee\")\n![c](/media/3/c.jpg)\n",
        Options::default(),
    );
    assert_eq!(
        r.html,
        "<ul class=\"gallery\">\n\
<li><a href=\"/media/1/a.jpg\"><img src=\"/media/1/a.jpg\" alt=\"a\" loading=\"lazy\" decoding=\"async\"></a></li>\n\
<li><a href=\"/media/2/b.jpg\" title=\"Bee\"><img src=\"/media/2/b.jpg\" alt=\"b x\" loading=\"lazy\" decoding=\"async\"></a></li>\n\
<li><a href=\"/media/3/c.jpg\"><img src=\"/media/3/c.jpg\" alt=\"c\" loading=\"lazy\" decoding=\"async\"></a></li>\n\
</ul>\n"
    );
}

#[test]
fn blank_lines_keep_pictures_stacked_and_text_breaks_the_group() {
    let stacked = render(
        "![a](/media/1/a.jpg)\n\n![b](/media/2/b.jpg)\n",
        Options::default(),
    );
    assert_eq!(stacked.html.matches("<figure>").count(), 2);
    assert!(!stacked.html.contains("gallery"));
    let mixed = render(
        "![a](/media/1/a.jpg) with words\n![b](/media/2/b.jpg)\n",
        Options::default(),
    );
    assert!(!mixed.html.contains("gallery") && mixed.html.starts_with("<p>"));
}

#[test]
fn an_unsafe_picture_keeps_the_group_a_plain_paragraph() {
    let r = render(
        "![a](/media/1/a.jpg)\n![b](javascript:alert(1))\n",
        Options::default(),
    );
    assert!(
        !r.html.contains("gallery") && !r.html.contains("javascript"),
        "{}",
        r.html
    );
}

#[test]
fn two_pictures_without_titles_are_a_gallery() {
    let r = render(
        "![a](/media/5/a.jpg)\n![b](/media/6/b.jpg)\n",
        Options::default(),
    );
    assert!(r.html.starts_with("<ul class=\"gallery\">"), "{}", r.html);
}

#[test]
fn a_video_a_space_between_pictures_or_unsafe_address_keeps_the_paragraph_plain() {
    for md in [
        "![a](/media/5/a.jpg)\n![clip](/media/9/clip.mp4)\n",
        "![a](/media/5/a.jpg)\n![clip](/media/9/CLIP.WEBM#wide)\n",
        "![a](/media/5/a.jpg) ![b](/media/6/b.jpg)\n",
        "![a](/media/5/a.jpg)![b](/media/6/b.jpg)\n",
    ] {
        let html = render(md, Options::default()).html;
        assert!(
            !html.contains("gallery") && !html.contains("<a "),
            "{md}: {html}"
        );
    }
}

#[test]
fn a_tile_without_a_description_is_named_by_its_file_and_size_hints_are_dropped() {
    let r = render(
        "![](/media/5/Sunset%20Beach.jpg#wide)\n![ ](/media/6/b.jpg \"Bee\")\n![d](/media/7/c.jpg)\n",
        Options::default(),
    );
    assert!(
        r.html.contains(
            "<a href=\"/media/5/Sunset%20Beach.jpg\" aria-label=\"Sunset Beach.jpg\"><img src=\"/media/5/Sunset%20Beach.jpg\" alt=\"\""
        ),
        "{}",
        r.html
    );
    assert!(
        r.html.contains("aria-label=\"b.jpg\" title=\"Bee\""),
        "{}",
        r.html
    );
    assert!(
        !r.html.contains("aria-label=\"c.jpg\"") && !r.html.contains("#wide"),
        "{}",
        r.html
    );
}
