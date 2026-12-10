//! Sections in template data: `site.sections`, `post.primary_tag` (list rows and post page)
//! and the tag page's `is_section`; and Spring's Writer style, which prints none of them, stays
//! byte-identical whatever is flagged.

use super::*;
use plumblog_render::{PrimaryTag, SectionLink};

fn section(slug: &str, order: i64) -> SectionLink {
    SectionLink {
        slug: slug.into(),
        name: slug.to_uppercase(),
        url: format!("/tag/{slug}"),
        order,
    }
}

fn primary(slug: &str) -> PrimaryTag {
    PrimaryTag {
        slug: slug.into(),
        name: slug.to_uppercase(),
        url: format!("/tag/{slug}"),
    }
}

/// Spring with its files' `home`, `post` and `tag` templates replaced by ones that print only
/// the section keys, one line per fact.
fn probe_theme() -> Theme {
    let mut files = theme_files();
    let set = |files: &mut Vec<(String, String)>, name: &str, text: &str| {
        let f = files.iter_mut().find(|(n, _)| n == name).unwrap();
        text.clone_into(&mut f.1);
    };
    let list = "{% for s in site.sections %}S{{ s.order }}={{ s.slug }}|{{ s.name }}|{{ s.url }};{% endfor %}\
         {% for p in posts %}[{{ p.title }}:{% if p.primary_tag %}{{ p.primary_tag.slug }}|{{ p.primary_tag.name }}|{{ p.primary_tag.url }}|{% if p.primary_tag.is_section %}yes{% else %}no{% endif %}{% else %}none{% endif %}]{% endfor %}";
    set(&mut files, "templates/home.html", list);
    set(
        &mut files,
        "templates/tag.html",
        &format!("section={{% if is_section %}}yes{{% else %}}no{{% endif %}};{list}"),
    );
    set(
        &mut files,
        "templates/post.html",
        "{% if post.primary_tag %}{{ post.primary_tag.slug }}|{% if post.primary_tag.is_section %}yes{% else %}no{% endif %}{% else %}none{% endif %}",
    );
    load(&files, &BTreeMap::new())
}

fn with_primary(slug: &str, title: &str, first: Option<&str>) -> Post {
    let mut p = post(slug, title, 1_772_668_800, false);
    p.primary_tag = first.map(primary);
    p
}

fn site_with(sections: Vec<SectionLink>) -> Site {
    Site { sections, ..site() }
}

#[test]
fn templates_see_the_sections_and_each_posts_primary_tag() {
    let theme = probe_theme();
    let site = site_with(vec![section("news", 1), section("rust", 2)]);
    let a = with_primary("a", "A", Some("rust"));
    let b = with_primary("b", "B", Some("misc"));
    let c = with_primary("c", "C", None);
    let posts = [&a, &b, &c];
    let home = theme
        .render(
            &site,
            &page("en"),
            &Body::Home {
                posts: &posts,
                older_url: None,
                newer_url: None,
                paging: None,
            },
        )
        .unwrap();
    assert!(
        home.contains("S1=news|NEWS|/tag/news;S2=rust|RUST|/tag/rust;"),
        "ordered sections with their url: {home}"
    );
    assert!(
        home.contains("[A:rust|RUST|/tag/rust|yes]"),
        "section: {home}"
    );
    assert!(
        home.contains("[B:misc|MISC|/tag/misc|no]"),
        "not a section: {home}"
    );
    assert!(home.contains("[C:none]"), "no tags is null: {home}");

    let html = theme
        .render(
            &site,
            &page("en"),
            &Body::Post {
                post: &a,
                prev: None,
                next: None,
                comments: None,
            },
        )
        .unwrap();
    assert_eq!(html.trim(), "rust|yes");
    let html = theme
        .render(
            &site,
            &page("en"),
            &Body::Post {
                post: &c,
                prev: None,
                next: None,
                comments: None,
            },
        )
        .unwrap();
    assert_eq!(html.trim(), "none");
}

#[test]
fn a_site_without_sections_has_an_empty_list_and_no_section_flags() {
    let theme = probe_theme();
    let a = with_primary("a", "A", Some("rust"));
    let posts = [&a];
    let home = theme
        .render(
            &site(),
            &page("en"),
            &Body::Home {
                posts: &posts,
                older_url: None,
                newer_url: None,
                paging: None,
            },
        )
        .unwrap();
    assert!(!home.contains("S1="), "{home}");
    assert!(home.contains("[A:rust|RUST|/tag/rust|no]"), "{home}");
}

#[test]
fn the_tag_page_knows_when_its_tag_is_a_section() {
    let theme = probe_theme();
    let site = site_with(vec![section("rust", 1)]);
    let a = with_primary("a", "A", Some("rust"));
    let posts = [&a];
    let render = |slug: &str| {
        let tag = Link {
            name: slug.to_uppercase(),
            url: format!("/tag/{slug}"),
        };
        theme
            .render(
                &site,
                &page("en"),
                &Body::Tag {
                    tag: &tag,
                    posts: &posts,
                    older_url: None,
                    newer_url: None,
                    paging: None,
                },
            )
            .unwrap()
    };
    assert!(render("rust").starts_with("section=yes;"));
    assert!(render("misc").starts_with("section=no;"));
}

fn render_pages(theme: &Theme, site: &Site, posts: &[&Post], tag: &Link) -> Vec<String> {
    let home = Body::Home {
        posts,
        older_url: Some("/page/2".into()),
        newer_url: None,
        paging: None,
    };
    let one = Body::Post {
        post: posts[0],
        prev: posts.get(1).copied(),
        next: None,
        comments: None,
    };
    let on_tag = Body::Tag {
        tag,
        posts,
        older_url: None,
        newer_url: None,
        paging: None,
    };
    [home, one, on_tag]
        .iter()
        .map(|b| theme.render(site, &page("en"), b).unwrap())
        .collect()
}

fn spring(style: &str) -> Theme {
    load(
        &theme_files(),
        &BTreeMap::from([("style".to_owned(), serde_json::json!(style))]),
    )
}

fn rust_tag() -> Link {
    Link {
        name: "RUST".into(),
        url: "/tag/rust".into(),
    }
}

fn nav_html(html: &str) -> &str {
    // Magazine draws the same links in its nameplate row (`nav.sections`).
    let at = html
        .find("<nav class=\"site-nav\"")
        .or_else(|| html.find("<nav class=\"sections\""))
        .expect("site nav");
    let end = html[at..].find("</nav>").unwrap();
    &html[at..at + end]
}

/// With nothing flagged, Spring prints no kicker and no section link, however the posts' first
/// tags are set, in every style: the pages are the same bytes as for posts with no tags.
#[test]
fn spring_pages_are_byte_identical_with_no_section_flagged() {
    for style in ["writer", "book", "magazine"] {
        let theme = spring(style);
        let mut site = site();
        site.nav = vec![nav_item("About", "/about", "page")];
        let (a, b) = (
            post("first", "First", 1_772_668_800, false),
            post("second", "Second", 1_740_000_000, true),
        );
        let bare = render_pages(&theme, &site, &[&a, &b], &rust_tag());
        let (mut a2, mut b2) = (a.clone(), b.clone());
        a2.primary_tag = Some(primary("rust"));
        b2.primary_tag = Some(primary("misc"));
        let tagged = render_pages(&theme, &site, &[&a2, &b2], &rust_tag());
        assert_eq!(bare, tagged, "{style}: first tags alone changed the HTML");
        for html in &tagged {
            assert!(!html.contains("kicker\""), "{style}: a kicker");
        }
        assert!(
            nav_html(&tagged[0])
                .trim_end()
                .ends_with("<a href=\"/about\">About</a>"),
            "{style}: nav is the owner's items only: {}",
            nav_html(&tagged[0])
        );
    }
}

#[test]
fn sections_join_the_nav_after_the_owners_items_and_never_twice() {
    for style in ["writer", "book", "magazine"] {
        let theme = spring(style);
        let mut site = site_with(vec![
            section("news", 1),
            section("rust", 2),
            section("zen", 3),
        ]);
        site.nav = vec![
            nav_item("About", "/about", "page"),
            nav_item("My rust", "/tag/rust", "tag"),
        ];
        let a = post("a", "A", 1_772_668_800, false);
        let html = render_pages(&theme, &site, &[&a], &rust_tag());
        let nav = nav_html(&html[0]);
        let links: Vec<&str> = nav.matches("<a href=\"").collect();
        assert_eq!(links.len(), 4, "{style}: About, My rust, News, Zen: {nav}");
        let at = |needle: &str| {
            nav.find(needle)
                .unwrap_or_else(|| panic!("{needle} in {nav}"))
        };
        assert!(at(">About<") < at(">My rust<") && at(">My rust<") < at(">NEWS<"));
        assert!(at(">NEWS<") < at(">ZEN<"), "section order");
        assert!(!nav.contains(">RUST<"), "{style}: duplicate of a menu url");
        assert!(
            html[0].contains("<a href=\"/tag/news\">NEWS</a>"),
            "{style}: no aria-current off the tag page"
        );
        // On the tag page of a section the section's own link is the current one.
        let tag_nav = nav_html(&html[2]);
        let on_zen = render_pages(
            &theme,
            &site,
            &[&a],
            &Link {
                name: "ZEN".into(),
                url: "/tag/zen".into(),
            },
        );
        assert!(
            nav_html(&on_zen[2]).contains("<a href=\"/tag/zen\" aria-current=\"page\">ZEN</a>")
        );
        assert!(!tag_nav.contains("aria-current=\"page\">NEWS"));
    }
}

#[test]
fn sections_alone_open_the_menu_with_no_owner_items() {
    let theme = spring("writer");
    let site = site_with(vec![section("news", 1)]);
    let a = post("a", "A", 1_772_668_800, false);
    let html = render_pages(&theme, &site, &[&a], &rust_tag());
    assert!(nav_html(&html[0]).contains("<a href=\"/tag/news\">NEWS</a>"));
}

/// The kicker shows for a post whose first tag is a section, on the post page (a link) and in
/// list rows (plain text: a row is one link), and for no other post.
#[test]
fn the_kicker_shows_only_for_a_posts_first_tag_that_is_a_section() {
    for style in ["writer", "book", "magazine"] {
        let theme = spring(style);
        let site = site_with(vec![section("rust", 1)]);
        let (mut a, mut b) = (
            post("a", "A", 1_772_668_800, false),
            post("b", "B", 1_772_000_000, false),
        );
        a.primary_tag = Some(primary("rust"));
        b.primary_tag = Some(primary("misc"));
        let c = post("c", "C", 1_771_000_000, false);
        let pages = render_pages(&theme, &site, &[&a, &b, &c], &rust_tag());
        // The post page: A, a link.
        assert!(
            pages[1].contains("<p class=\"kicker\"><a href=\"/tag/rust\">RUST</a></p>"),
            "{style}: post kicker"
        );
        // Lists: one kicker, A's; B (not a section) and C (no tags) have none.
        for list in [&pages[0], &pages[2]] {
            assert_eq!(
                list.matches("class=\"kicker\">RUST</span>").count(),
                1,
                "{style}: list kicker"
            );
        }
        for (slug, shown) in [("b", false), ("c", false)] {
            let one = render_pages(
                &theme,
                &site,
                &[if slug == "b" { &b } else { &c }],
                &rust_tag(),
            );
            assert_eq!(
                one[1].contains("class=\"kicker\""),
                shown,
                "{style}: post {slug}"
            );
            assert_eq!(
                one[0].contains("class=\"kicker\""),
                shown,
                "{style}: list {slug}"
            );
        }
    }
}
