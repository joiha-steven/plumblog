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

/// Lists (numbered from 5, nested, task), a table and headings: what a post body holds.
const RICH: &str = "<h2 id=\"h0\">One</h2><ol start=\"5\"><li>Five</li><li>Six<ul><li>Nested</li></ul></li></ol>\
<ul class=\"contains-task-list\"><li><label><input type=\"checkbox\" disabled> Task</label></li><li><label><input type=\"checkbox\" checked disabled> Done</label></li></ul>\
<h2 id=\"h1\">Two</h2><table><thead><tr><th>Name</th><th>Value</th></tr></thead><tbody><tr><td>One</td><td>1</td></tr></tbody></table>\
<h2 id=\"h2\">Three</h2><p>Last paragraph.</p>";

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
        let mut a = rtl_post(lang, title, excerpt, &format!("{body}{RICH}"));
        a.body.toc = ["One", "Two", "Three"]
            .iter()
            .enumerate()
            .map(|(i, n)| plumblog_markdown::TocEntry {
                level: 2,
                id: format!("h{i}"),
                text: (*n).into(),
            })
            .collect();
        let mut english = rtl_post("en", "An English article", "Written in English.", RICH);
        english.body.toc = a.body.toc.clone();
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
            // An English article on this right-to-left site: it must not take the RTL rules.
            let en_post = theme
                .render(
                    &site(),
                    &page(lang),
                    &Body::Post {
                        post: &english,
                        prev: None,
                        next: None,
                        comments: None,
                    },
                )
                .unwrap();
            std::fs::write(format!("{dir}/en-on-{lang}-{style}-post.html"), en_post).unwrap();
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
    assert!(
        html.contains(
            ".prose :is(p,h2,h3,h4,h5,h6,figcaption,dt,dd,th,td){unicode-bidi:plaintext}"
        ),
        "prose blocks"
    );
    // Owner-written text outside the body (description, menus, footer) reads in its own direction:
    // a Latin tagline on an Arabic page must keep its full stop at its own end.
    assert!(
        html.contains(".standing,.site-nav a,.sections a,.foot-links a,.menu-browse a"),
        "owner text outside the body"
    );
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

#[test]
fn lists_keep_native_markers_and_the_rtl_leading_follows_the_articles_own_language() {
    let html = render_post("ar");
    // A list item set to `display: block` loses its list-item counter (an <ol> printed 0. 0.)
    // and padding: 0 flattens nested lists: lists stay native, whatever the page's direction.
    assert!(!html.contains("li{display:block"), "li display");
    assert!(!html.contains("li::before"), "drawn markers");
    // The generous Arabic leading is on the article's own language, not an ancestor's: an
    // English article on an Arabic site has lang="en" on its <article> and keeps the base.
    assert!(
        html.contains(".prose:is(:lang(ar),"),
        "own-language selector"
    );
    assert!(!html.contains(":lang(yi)) .prose"), "ancestor selector");
}

#[test]
fn the_width_sheets_reset_of_the_hanging_date_is_logical_too() {
    // A narrow column keeps the dates inside it; the reset must undo the logical margin, or an
    // RTL row keeps hanging out of the column.
    let files = theme_files();
    let sheet = &files
        .iter()
        .find(|(p, _)| p == "styles/width.css")
        .unwrap()
        .1;
    assert!(
        sheet.contains(".entry { margin-inline-start: 0; }"),
        "{sheet}"
    );
    assert!(!sheet.contains("margin-left"), "{sheet}");
}

#[test]
fn the_sheets_use_no_physical_sides() {
    // Magazine's contents list reset its left border and the core quote rule drew its rule on
    // the left: wrong side on an RTL page. Every sheet speaks in start/end. Allowed: a rule that
    // sets both sides (symmetric), an author's explicit table alignment, math (always LTR) and
    // code chrome (code is always LTR).
    let core = [
        (
            "typography/sheets/text.css",
            include_str!("../../../../typography/sheets/text.css"),
        ),
        (
            "typography/sheets/layout.css",
            include_str!("../../../../typography/sheets/layout.css"),
        ),
    ];
    let mut sheets: Vec<(String, String)> = theme_files()
        .into_iter()
        .filter(|(p, _)| {
            std::path::Path::new(p)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("css"))
        })
        .collect();
    sheets.extend(core.iter().map(|(p, c)| (p.to_string(), c.to_string())));
    let physical = [
        "margin-left",
        "margin-right",
        "padding-left",
        "padding-right",
        "border-left",
        "border-right",
        "float: left",
        "float: right",
        "float:left",
        "float:right",
        "text-align: left",
        "text-align: right",
        "text-align:left",
        "text-align:right",
        "-left-radius",
        "-right-radius",
    ];
    let offset = |rule: &str, side: &str| {
        rule.split([';', '{']).any(|d| {
            let d = d.trim_start();
            d.starts_with(&format!("{side}:")) || d.starts_with(&format!("{side} :"))
        })
    };
    for (path, css) in &sheets {
        for rule in css.split('}') {
            let both = offset(rule, "left") && offset(rule, "right");
            let exempt = rule.contains("data-align")
                || rule.contains("menv")
                || rule.contains("code")
                || rule.contains("key-room")
                || rule.contains("lay-column");
            if exempt {
                continue;
            }
            for p in physical {
                assert!(!rule.contains(p), "{path} uses {p}: {}", rule.trim());
            }
            if !both {
                assert!(
                    !offset(rule, "left") && !offset(rule, "right"),
                    "{path} has a one-sided physical offset: {}",
                    rule.trim()
                );
            }
        }
    }
}
