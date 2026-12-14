//! The header logo: the title until the owner sets one, then the picture with its recorded
//! size, its dark variant, and the publisher's logo in JSON-LD. The settings API and real
//! uploads are in tools/worker-test/logo.test.mjs.

use super::{MemoryStore, PostKind, SettingsStore, get, published, run, seeded};

fn set(db: &MemoryStore, key: &str, json: &str) {
    run(db.put_setting(key, json, 1)).unwrap();
}

fn body(db: &MemoryStore, path: &str) -> String {
    let (status, b) = get(db, path);
    assert_eq!(status, 200, "{path}");
    b
}

/// The header's name link, whatever it holds.
fn name_link(page: &str) -> &str {
    let at = page.find("<a class=\"site-name").expect("a name link");
    &page[at..at + page[at..].find("</a>").unwrap() + 4]
}

fn site() -> MemoryStore {
    let db = seeded();
    set(&db, "origin", "\"https://blog.test\"");
    set(&db, "site_title", "\"Quiet <Room>\"");
    published(&db, PostKind::Post, "one", None);
    db
}

#[test]
fn without_a_logo_the_header_is_the_title_and_json_ld_names_no_picture() {
    let db = site();
    // A dark variant alone has nothing to vary.
    set(&db, "site_logo_dark", "\"/media/4/night.svg\"");
    let home = body(&db, "/");
    assert_eq!(
        name_link(&home),
        "<a class=\"site-name\" href=\"/\">Quiet &lt;Room&gt;</a>"
    );
    assert!(!home.contains("night.svg"));
    assert!(!home.contains("\"logo\""));
}

#[test]
fn a_logo_replaces_the_title_with_its_recorded_size() {
    let db = site();
    set(&db, "site_logo", "\"/media/3/mark.svg\"");
    set(&db, "site_logo_size", "\"240x60 /media/3/mark.svg\"");
    let home = body(&db, "/");
    let link = name_link(&home);
    assert!(
        link.starts_with("<a class=\"site-name has-logo\""),
        "{link}"
    );
    assert!(
        link.contains(
            "<img class=\"site-logo\" src=\"/media/3/mark.svg\" \
             alt=\"Quiet &lt;Room&gt;\" width=\"240\" height=\"60\">"
        ),
        "{link}"
    );
    assert_eq!(link.matches("<img").count(), 1);
    assert!(
        home.contains(
            "\"logo\":{\"@type\":\"ImageObject\",\"url\":\"https://blog.test/media/3/mark.svg\",\
             \"width\":240,\"height\":60}"
        ),
        "{home}"
    );
    let post = body(&db, "/one");
    assert!(post.contains("\"publisher\":{\"@type\":\"Organization\""));
    assert!(post.contains("https://blog.test/media/3/mark.svg"));
}

#[test]
fn a_dark_logo_is_a_second_picture_the_theme_switches() {
    let db = site();
    set(&db, "site_logo", "\"https://cdn.example/day.png\"");
    set(&db, "site_logo_dark", "\"/media/4/night.svg\"");
    // Read from another value: ignored, so no wrong shape is printed.
    set(&db, "site_logo_dark_size", "\"10x10 /media/9/old.svg\"");
    let home = body(&db, "/");
    let link = name_link(&home);
    assert!(link.contains("class=\"site-logo on-light\""), "{link}");
    assert!(link.contains("class=\"site-logo on-dark\""), "{link}");
    assert!(link.contains("loading=\"lazy\""), "{link}");
    assert!(!link.contains("width="), "no known size: {link}");
}

#[test]
fn a_value_the_rule_refuses_leaves_the_title() {
    let db = site();
    set(&db, "site_logo", "\"javascript:alert(1)\"");
    let home = body(&db, "/");
    assert!(name_link(&home).ends_with(">Quiet &lt;Room&gt;</a>"));
}
