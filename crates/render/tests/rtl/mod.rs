//! Spring on right-to-left pages (Arabic, Hebrew): the date / reading-time separator, and text
//! whose direction differs from the page's (Latin in an Arabic page) taking its own direction.

use super::*;

fn rtl_post(lang: &str, title: &str, excerpt: &str, body: &str) -> Post {
    let mut p = post("rtl", title, 1_772_668_800, false);
    p.lang = lang.into();
    p.excerpt = Some(excerpt.into());
    p.body.html = body.into();
    p
}

/// Dumps the pages the shots are taken from when `PLUMBLOG_RTL_DUMP` names a directory.
#[test]
fn dump_rtl_pages() {
    let Ok(dir) = std::env::var("PLUMBLOG_RTL_DUMP") else {
        return;
    };
    for (lang, title, excerpt, body) in [
        (
            "ar",
            "\u{645}\u{631}\u{62d}\u{628}\u{627} \u{628}\u{643}\u{645} \u{641}\u{64a} \u{627}\u{644}\u{645}\u{62f}\u{648}\u{646}\u{629}",
            "Notes are free to quote with a link back.",
            "<p>\u{647}\u{630}\u{627} \u{646}\u{635} \u{639}\u{631}\u{628}\u{64a} \u{637}\u{648}\u{64a}\u{644} \u{64a}\u{634}\u{631}\u{62d} \u{643}\u{64a}\u{641} \u{64a}\u{639}\u{645}\u{644} \u{627}\u{644}\u{645}\u{648}\u{642}\u{639} \u{628}\u{633}\u{631}\u{639}\u{629}.</p><p>It starts in under a second.</p><ul><li>Everything gets in between.</li></ul>",
        ),
        (
            "he",
            "\u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{5dc}\u{5d1}\u{5dc}\u{5d5}\u{5d2}",
            "Notes are free to quote with a link back.",
            "<p>\u{5d6}\u{5d4}\u{5d5} \u{5d8}\u{5e7}\u{5e1}\u{5d8} \u{5d0}\u{5e8}\u{5d5}\u{5da} \u{5e9}\u{5de}\u{5e1}\u{5d1}\u{5d9}\u{5e8} \u{5d0}\u{5d9}\u{5da} \u{5d4}\u{5d0}\u{5ea}\u{5e8} \u{5e2}\u{5d5}\u{5d1}\u{5d3}.</p><p>It starts in under a second.</p>",
        ),
    ] {
        let a = rtl_post(lang, title, excerpt, body);
        for style in ["writer", "book", "magazine"] {
            let files: Vec<(String, String)> = theme_files()
                .into_iter()
                .map(|(p, t)| {
                    let t = if p == "theme.toml" {
                        t.replace(
                            "css = \"styles/magazine.css\", draft = true",
                            "css = \"styles/magazine.css\"",
                        )
                    } else {
                        t
                    };
                    (p, t)
                })
                .collect();
            let chosen = BTreeMap::from([("style".to_owned(), serde_json::json!(style))]);
            let theme = load(&files, &chosen);
            let post_html = theme
                .render(
                    &site(),
                    &page(lang),
                    &Body::Post {
                        post: &a,
                        prev: None,
                        next: None,
                        comments: None,
                    },
                )
                .unwrap();
            std::fs::write(format!("{dir}/{lang}-{style}-post.html"), post_html).unwrap();
            let posts = [&a];
            let home = theme
                .render(
                    &site(),
                    &page(lang),
                    &Body::Home {
                        posts: &posts,
                        older_url: None,
                        newer_url: None,
                    },
                )
                .unwrap();
            std::fs::write(format!("{dir}/{lang}-{style}-home.html"), home).unwrap();
            // The reverse: a right-to-left post listed on a left-to-right (English) site.
            let on_en = theme
                .render(
                    &site(),
                    &page("en"),
                    &Body::Home {
                        posts: &posts,
                        older_url: None,
                        newer_url: None,
                    },
                )
                .unwrap();
            std::fs::write(format!("{dir}/{lang}-on-en-{style}-home.html"), on_en).unwrap();
        }
    }
}

fn render_post(lang: &str) -> String {
    let theme = load(&theme_files(), &BTreeMap::new());
    let a = rtl_post(lang, "Title", "An excerpt.", "<p>Body.</p>");
    theme
        .render(
            &site(),
            &page(lang),
            &Body::Post {
                post: &a,
                prev: None,
                next: None,
                comments: None,
            },
        )
        .unwrap()
}

#[test]
fn author_text_takes_its_own_direction_on_a_right_to_left_page() {
    for lang in ["ar", "he"] {
        let html = render_post(lang);
        assert!(
            html.contains(&format!("<html lang=\"{lang}\" dir=\"rtl\"")),
            "{lang}"
        );
        // Titles, excerpts and the footer note come from the author: each decides its own
        // direction, so a Latin line in an Arabic page keeps its punctuation at the right end.
        let rule = html
            .split('}')
            .find(|r| r.contains("h1,.entry-title,.excerpt"))
            .unwrap_or_else(|| panic!("{lang}: no plaintext rule"));
        assert!(rule.ends_with("{unicode-bidi:plaintext"), "{lang}: {rule}");
        for sel in [".standfirst", ".foot-note", ".site-name", ".tags a"] {
            assert!(rule.contains(sel), "{lang}: {sel}");
        }
    }
}

#[test]
fn the_sheet_isolates_meta_items_and_prose_blocks() {
    let html = render_post("ar");
    // Meta items are separate bidi runs: a Latin date beside an Arabic label must not merge
    // with it and put the separator on the wrong side (#636).
    assert!(
        html.contains(".meta > *{position:relative;unicode-bidi:plaintext}"),
        "meta items"
    );
    assert!(html.contains("unicode-bidi:plaintext"), "prose blocks");
    assert!(html.contains("size-adjust:125%"), "arabic size");
}

#[test]
fn the_hanging_date_column_follows_the_page_direction() {
    // Writer hangs the list dates into the margin; a physical `margin-left` pushed the whole row
    // out of the column on an RTL page (the excerpt started 159 px outside it). The margin is
    // logical, so the date hangs on the side the page starts from.
    let html = render_post("ar");
    assert!(
        html.contains(".entry{margin-inline-start:calc(-1 * (var(--date-w) + 1.25rem))}")
            || html.contains("margin-inline-start:calc(-1 * (var(--date-w) + 1.25rem))"),
        "hanging date margin"
    );
    assert!(
        !html.contains(".entry{margin-left"),
        "no physical margin on the row"
    );
}
