//! Pages with no post body inline `theme.list_css`: the whole sheet without the rules marked
//! post-only. Held here: which pages get it, and that no rule it leaves out could match them.

use super::*;
use std::collections::BTreeSet;

/// The style rules of a minified sheet, `@media` and `@container` blocks opened up.
fn rules(css: &str) -> Vec<String> {
    let (mut out, mut depth, mut start, mut quote) = (Vec::new(), 0, 0, None);
    for (i, c) in css.char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => depth += 1,
            (None, '}') => {
                depth -= 1;
                if depth == 0 {
                    let rule = &css[start..=i];
                    match rule.split_once('{') {
                        Some((head, body))
                            if head.starts_with("@media") || head.starts_with("@container") =>
                        {
                            out.extend(rules(&body[..body.len() - 1]));
                        }
                        _ => out.push(rule.to_owned()),
                    }
                    start = i + 1;
                }
            }
            _ => {}
        }
    }
    out
}

fn split_top(s: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0, 0);
    for (i, c) in s.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

/// Whether `selector` cannot match a page that has only `present` classes: it names an absent
/// class outside any `(...)`, or one of its `:is()`, `:where()` or `:has()` lists has no
/// argument that could match. `:not()` proves nothing.
fn cannot_match(selector: &str, present: &BTreeSet<String>) -> bool {
    let (mut outer, mut groups) = (String::new(), Vec::new());
    let (mut depth, mut start, mut negated) = (0, 0, false);
    for (i, c) in selector.char_indices() {
        match c {
            '(' => {
                if depth == 0 {
                    start = i + 1;
                    negated = selector[..i].ends_with(":not");
                }
                depth += 1;
            }
            ')' => {
                depth -= 1;
                if depth == 0 && !negated && !selector[start..i].starts_with(char::is_numeric) {
                    groups.push(&selector[start..i]);
                }
            }
            _ if depth == 0 => outer.push(c),
            _ => {}
        }
    }
    let absent = outer.split('.').skip(1).any(|rest| {
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        name.starts_with(char::is_alphabetic) && !present.contains(&name)
    });
    absent
        || groups.iter().any(|g| {
            split_top(g)
                .iter()
                .all(|arg| cannot_match(arg.trim(), present))
        })
}

fn classes(html: &str) -> impl Iterator<Item = String> {
    html.split("class=\"")
        .skip(1)
        .filter_map(|rest| rest.split_once('"'))
        .flat_map(|(list, _)| list.split_whitespace().map(str::to_owned))
        .collect::<Vec<_>>()
        .into_iter()
}

/// Every kind of page with no post body, with the parts a list page can show.
fn list_pages(theme: &Theme) -> Vec<String> {
    let mut site = site();
    site.search_url = Some("/search".into());
    site.languages = vec![];
    site.indexes = plumblog_render::SiteIndexes {
        tags_url: Some("/tag".into()),
        series_url: Some("/series".into()),
        archive_url: Some("/archive".into()),
    };
    let a = post("first", "First", 1_772_668_800, false);
    let mut b = post("second", "Second", 1_740_000_000, true);
    b.lang = "vi".into();
    let posts = [&a, &b];
    let link = Link {
        name: "rust".into(),
        url: "/tag/rust".into(),
    };
    let items = [item("Rust", "/tag/rust", "About it", 2)];
    let years = [plumblog_render::YearItem {
        year: 2026,
        url: "/archive/2026".into(),
        count: 2,
    }];
    let (older, newer) = (Some("/page/3".to_owned()), Some("/".to_owned()));
    let paging = Some(plumblog_render::Paging {
        number: 2,
        count: 3,
    });
    let bodies = [
        Body::Home {
            posts: &posts,
            older_url: older.clone(),
            newer_url: newer.clone(),
            paging,
        },
        Body::Tag {
            tag: &link,
            posts: &posts,
            older_url: older.clone(),
            newer_url: newer.clone(),
            paging,
        },
        Body::Author {
            author: &link,
            posts: &posts,
            older_url: older.clone(),
            newer_url: newer.clone(),
            paging,
        },
        Body::Series {
            series: &link,
            description: "About it",
            posts: &posts,
            prev_url: newer.clone(),
            next_url: older.clone(),
            parts: Some(2),
        },
        Body::Archive {
            year: 2026,
            posts: &posts,
            years: vec![link.clone()],
            older_url: older,
            newer_url: newer,
            paging,
        },
        Body::TagIndex { items: &items },
        Body::SeriesIndex { items: &items },
        Body::ArchiveIndex { years: &years },
        Body::NotFound { recent: &posts },
        Body::Search {
            query: "rust",
            posts: &posts,
            more: true,
        },
    ];
    bodies
        .iter()
        .map(|body| theme.render(&site, &page("en"), body).unwrap())
        .collect()
}

#[test]
fn list_pages_leave_out_only_rules_that_cannot_match_them() {
    let files = theme_files();
    let configurations: [&[(&str, &str)]; 5] = [
        &[],
        &[("style", "book")],
        &[("style", "magazine")],
        &[("list_layout", "grid-large")],
        &[("index_layout", "cloud")],
    ];
    for options in configurations {
        let chosen = options.iter().map(|&(k, v)| (k.to_owned(), v.into()));
        let theme = load(&files, &chosen.collect());
        let (full, list) = (theme.css(), theme.list_css());
        assert!(list.len() < full.len(), "{options:?}");
        assert!(!full.chars().chain(list.chars()).any(char::is_control));

        let pages = list_pages(&theme);
        let inlined = format!("<style>{list}</style>");
        for html in &pages {
            assert!(
                html.contains(&inlined),
                "{options:?}: a list page without list_css"
            );
        }
        let present: BTreeSet<String> = pages.iter().flat_map(|h| classes(h)).collect();
        let kept: BTreeSet<String> = rules(list).into_iter().collect();
        for rule in rules(full).iter().filter(|r| !kept.contains(*r)) {
            let head = rule.split('{').next().unwrap();
            for selector in split_top(head) {
                assert!(
                    cannot_match(selector, &present),
                    "{options:?}: list pages leave out {selector:?}, which could match them"
                );
            }
        }
    }
}

#[test]
fn a_post_page_gets_the_whole_sheet() {
    let theme = load(&theme_files(), &BTreeMap::new());
    let a = post("first", "First", 1_772_668_800, false);
    let body = Body::Post {
        post: &a,
        prev: None,
        next: None,
        comments: None,
    };
    let html = theme.render(&site(), &page("en"), &body).unwrap();
    assert!(html.contains(&format!("<style>{}</style>", theme.css())));
}

/// Words for the sample home: distinct titles and excerpts, so the compressed size is that of a
/// real page, not of one row repeated.
const SAMPLE: [(&str, &str); 10] = [
    (
        "A week on the coast",
        "We drove until the road ran out, then walked along the cliffs while the fog lifted off the water.",
    ),
    (
        "Notes on slow cooking",
        "Onions first, always. Give them an hour on a low flame and the rest of the pot takes care of itself.",
    ),
    (
        "Why I still keep a paper diary",
        "A screen forgets nothing and helps me remember less. Ink smudges, and that is half of its charm.",
    ),
    (
        "Repairing a kitchen chair",
        "One loose joint, some hide glue, two clamps and an evening. It no longer creaks when the cat jumps up.",
    ),
    (
        "The library at closing time",
        "Lamps go off row by row. Somebody is always finishing a page, hoping the librarian has not noticed.",
    ),
    (
        "Growing tomatoes on a balcony",
        "Six pots, too much sun and a neighbor with strong opinions about watering after dark.",
    ),
    (
        "Learning to draw hands",
        "Forty pages of fingers that look like carrots, and then one evening a thumb that bends the right way.",
    ),
    (
        "A short history of my bicycle",
        "Bought for a job I left, kept for a commute I no longer make, ridden every Sunday regardless.",
    ),
    (
        "Rain, and what it is good for",
        "Reading, soup, the sound on a tin roof, and an excuse to leave the garden until tomorrow.",
    ),
    (
        "Saying no to the newsletter",
        "I write when there is something to say. A schedule would only teach me to fill the space.",
    ),
];

/// The default home page, written where scripts/check reads it to hold its compressed bytes
/// (budget keys home-html-br and home-css-br).
#[test]
fn the_home_page_is_written_for_the_byte_budget() {
    let theme = load(&theme_files(), &BTreeMap::new());
    let mut site = site();
    site.search_url = Some("/search".into());
    site.indexes = plumblog_render::SiteIndexes {
        tags_url: Some("/tag".into()),
        series_url: Some("/series".into()),
        archive_url: Some("/archive".into()),
    };
    let mut posts: Vec<Post> = SAMPLE
        .iter()
        .enumerate()
        .map(|(i, &(title, excerpt))| {
            let slug = title.to_lowercase().replace([' ', ','], "-");
            let mut p = post(
                &slug,
                title,
                1_772_668_800 - 86_400 * 17 * i64::try_from(i).expect("ten posts"),
                i == 0,
            );
            p.body.excerpt = excerpt.into();
            p
        })
        .collect();
    posts[0].pinned = true;
    let posts: Vec<&Post> = posts.iter().collect();
    let body = Body::Home {
        posts: &posts,
        older_url: Some("/page/2".into()),
        newer_url: None,
        paging: Some(plumblog_render::Paging {
            number: 1,
            count: 3,
        }),
    };
    let html = theme.render(&site, &page("en"), &body).unwrap();
    assert!(html.contains(SAMPLE[9].1), "the excerpts are on the page");
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("home-page.html"), html).unwrap();
}

/// The sheets are joined before the marked blocks are cut, so a mark left open in one sheet
/// would pair with a mark in a later one and drop everything between them from list pages.
#[test]
fn a_sheet_with_unbalanced_marks_is_refused_so_no_cut_crosses_sheets() {
    let pair = "\n/* post-only */\n.prose{color:red}\n/* end post-only */\n";
    for (path, bad) in [
        ("style.css", "\n/* post-only */\n.prose{color:red}\n"),
        ("styles/book.css", "\n/* end post-only */\n"),
        (
            "style.css",
            "\n/* post-only */\n/* post-only */\n/* end post-only */\n",
        ),
        // Cutting these would leave a brace or a selector behind to swallow what follows.
        (
            "style.css",
            "\n@media print{\n/* post-only */\n}\n/* end post-only */\n",
        ),
        (
            "style.css",
            "\n.prose /* post-only */{color:red}\n/* end post-only */\n",
        ),
    ] {
        let mut files = theme_files();
        for (name, sheet) in &mut files {
            if name == "styles/book.css" {
                sheet.push_str(pair);
            }
            if name == path {
                sheet.push_str(bad);
            }
        }
        let loaded = Theme::load(
            &runtime(files.iter().map(|(a, b)| (a, b))),
            None,
            Vec::new(),
            "/theme/assets",
        );
        let Err(err) = loaded else {
            panic!("{path} with {bad:?} loaded");
        };
        assert!(
            err.detail.contains("file.post_only_unbalanced") && err.detail.contains(path),
            "{}",
            err.detail
        );
    }
}
