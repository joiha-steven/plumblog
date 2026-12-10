//! Magazine's folio ("Page 2 of 5"), its "Latest" flag on the lead of the newest page and the
//! series "N parts" line; Writer prints none of them.

use super::*;
use plumblog_render::Paging;

fn home(style: &str, posts: &[&Post], paging: Option<Paging>, older: bool) -> String {
    let older_url = older.then(|| "/page/3".to_owned());
    render_with(
        &[("style", serde_json::json!(style))],
        "en",
        &Body::Home {
            posts,
            older_url,
            newer_url: Some("/page/1".to_owned()),
            paging,
        },
    )
}

fn series(style: &str, parts: Option<usize>) -> String {
    let a = post("a", "A", 1_772_668_800, false);
    let link = plumblog_render::Link {
        name: "Orchard".into(),
        url: "/series/orchard".into(),
    };
    render_with(
        &[("style", serde_json::json!(style))],
        "en",
        &Body::Series {
            series: &link,
            description: "",
            posts: &[&a],
            prev_url: None,
            next_url: None,
            parts,
        },
    )
}

#[test]
fn magazine_prints_the_page_number_between_the_pager_links() {
    let a = post("a", "A", 1_772_668_800, false);
    let html = home(
        "magazine",
        &[&a],
        Some(Paging {
            number: 2,
            count: 5,
        }),
        true,
    );
    assert!(
        html.contains(r#"<span class="folio">Page 2 of 5</span>"#),
        "{html}"
    );
    let (newer, folio, older) = (
        html.find(">Newer posts</a>").unwrap(),
        html.find(r#"class="folio""#).unwrap(),
        html.find(">Older posts</a>").unwrap(),
    );
    assert!(newer < folio && folio < older, "newer, folio, older");
}

#[test]
fn a_single_page_or_an_unpaged_page_has_no_folio_and_writer_never_does() {
    let a = post("a", "A", 1_772_668_800, false);
    for (style, paging) in [
        (
            "magazine",
            Some(Paging {
                number: 1,
                count: 1,
            }),
        ),
        ("magazine", None),
        (
            "writer",
            Some(Paging {
                number: 2,
                count: 5,
            }),
        ),
        (
            "book",
            Some(Paging {
                number: 2,
                count: 5,
            }),
        ),
    ] {
        let html = home(style, &[&a], paging, true);
        assert!(
            !html.contains(r#"class="folio""#),
            "{style} {paging:?}: {html}"
        );
    }
}

#[test]
fn the_lead_of_the_newest_page_is_flagged_latest_and_a_pinned_lead_or_page_two_is_not() {
    let a = post("a", "A", 1_772_668_800, false);
    let b = post("b", "B", 1_772_668_700, false);
    let first = home(
        "magazine",
        &[&a, &b],
        Some(Paging {
            number: 1,
            count: 3,
        }),
        true,
    );
    assert_eq!(first.matches(r#"class="flag""#).count(), 1, "{first}");
    assert!(first.contains(r#"<b class="flag">Latest</b>"#), "{first}");
    let second = home(
        "magazine",
        &[&a, &b],
        Some(Paging {
            number: 2,
            count: 3,
        }),
        true,
    );
    assert!(!second.contains(r#"class="flag""#), "page 2: {second}");
    let pinned = post("p", "P", 1_700_000_000, true);
    let with_pin = home(
        "magazine",
        &[&pinned, &a],
        Some(Paging {
            number: 1,
            count: 3,
        }),
        true,
    );
    assert!(
        !with_pin.contains(r#"class="flag""#),
        "a pinned lead: {with_pin}"
    );
    let writer = home(
        "writer",
        &[&a, &b],
        Some(Paging {
            number: 1,
            count: 3,
        }),
        true,
    );
    assert!(!writer.contains(r#"class="flag""#), "writer: {writer}");
}

#[test]
fn a_magazine_series_says_how_many_parts_it_has() {
    assert!(series("magazine", Some(3)).contains(r#"<p class="kicker">3 parts</p>"#));
    assert!(series("magazine", Some(1)).contains(r#"<p class="kicker">1 part</p>"#));
    for html in [
        series("magazine", None),
        series("magazine", Some(0)),
        series("writer", Some(3)),
    ] {
        assert!(!html.contains("part"), "{html}");
    }
}

/// The lead's byline: the author's name after the deck, plain text (a row is one link), on the
/// first row of Magazine's home only, and only while the site shows authors.
#[test]
fn magazine_names_the_author_on_the_lead_only() {
    let mut a = post("a", "A", 1_772_668_800, false);
    let mut b = post("b", "B", 1_772_582_400, false);
    for p in [&mut a, &mut b] {
        p.author = Some(plumblog_render::AuthorRef {
            name: "Ada Quill".into(),
            url: "/author/ada".into(),
        });
    }
    let render = |style: &str, show: bool| {
        render_with(
            &[
                ("style", serde_json::json!(style)),
                ("show_author", serde_json::json!(show)),
            ],
            "en",
            &Body::Home {
                posts: &[&a, &b],
                older_url: None,
                newer_url: None,
                paging: Some(Paging {
                    number: 1,
                    count: 1,
                }),
            },
        )
    };
    let on = render("magazine", true);
    assert_eq!(on.matches(r#"class="lead-by""#).count(), 1, "{on}");
    assert!(on.contains(r#"<p class="lead-by" dir="auto">By Ada Quill</p>"#));
    assert!(
        !on.contains("/author/ada"),
        "a row is one link: no author link"
    );
    assert_eq!(
        render("magazine", false)
            .matches(r#"class="lead-by""#)
            .count(),
        0
    );
    assert_eq!(
        render("writer", true).matches(r#"class="lead-by""#).count(),
        0
    );
}
