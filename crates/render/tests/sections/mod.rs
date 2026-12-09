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
                },
            )
            .unwrap()
    };
    assert!(render("rust").starts_with("section=yes;"));
    assert!(render("misc").starts_with("section=no;"));
}

/// Writer prints none of the new keys: the same pages, byte for byte, with sections flagged
/// and primary tags set or not.
#[test]
fn writer_pages_are_byte_identical_with_and_without_sections() {
    let files = theme_files();
    let writer = load(
        &files,
        &BTreeMap::from([("style".to_owned(), serde_json::json!("writer"))]),
    );
    let plain = |theme: &Theme, site: &Site, posts: &[&Post], tag: &Link| {
        let home = Body::Home {
            posts,
            older_url: Some("/page/2".into()),
            newer_url: None,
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
        };
        [home, one, on_tag]
            .iter()
            .map(|b| theme.render(site, &page("en"), b).unwrap())
            .collect::<Vec<_>>()
    };
    let tag = Link {
        name: "rust".into(),
        url: "/tag/rust".into(),
    };
    let (a, b) = (
        post("first", "First", 1_772_668_800, false),
        post("second", "Second", 1_740_000_000, true),
    );
    let before = plain(&writer, &site(), &[&a, &b], &tag);
    let (mut a2, mut b2) = (a.clone(), b.clone());
    a2.primary_tag = Some(primary("rust"));
    b2.primary_tag = Some(primary("misc"));
    let flagged = site_with(vec![section("rust", 1), section("news", 2)]);
    let after = plain(&writer, &flagged, &[&a2, &b2], &tag);
    assert_eq!(
        before, after,
        "Writer HTML changed when sections were flagged"
    );
    let mut c2 = a.clone();
    c2.primary_tag = None;
    assert_eq!(
        before,
        plain(&writer, &flagged, &[&c2, &b2], &tag),
        "a post with no tags"
    );
}
