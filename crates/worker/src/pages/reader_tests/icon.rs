//! Site icon, web app manifest, favicon redirect and the default social card image.
//! The same flows run against the real Worker in tools/worker-test/icon.test.mjs.

use super::{MemoryStore, PostKind, SettingsStore, VARIANTS, get, media, published, run, seeded};

fn set(db: &MemoryStore, key: &str, json: &str) {
    run(db.put_setting(key, json, 1)).unwrap();
}

fn body(db: &MemoryStore, path: &str) -> String {
    let (status, b) = get(db, path);
    assert_eq!(status, 200, "{path}");
    b
}

fn manifest(db: &MemoryStore) -> serde_json::Value {
    serde_json::from_str(&body(db, "/manifest.webmanifest")).unwrap()
}

#[test]
fn the_default_icon_is_the_plum_mark_whatever_the_title() {
    use crate::mark::{BRAND_PLATE, FRUIT, LEAF, SITE_PLATE};
    let db = seeded();
    let svg = body(&db, "/icon.svg");
    let mask = body(&db, "/icon-maskable.svg");
    for s in [&svg, &mask] {
        assert!(s.starts_with("<svg "), "{s}");
        assert!(s.contains(FRUIT) && s.contains(LEAF), "{s}");
        assert!(s.contains(&format!("fill=\"{SITE_PLATE}\"")), "{s}");
        assert!(!s.contains(BRAND_PLATE), "not the admin's plate");
        assert!(!s.contains("<text"), "no letter: {s}");
    }
    // The tab icon has round corners; the maskable one fills the square for the platform to cut.
    assert!(svg.contains("rx=\"96\"") && !mask.contains("rx="));
    set(&db, "site_title", "\"<b>&x\"");
    assert_eq!(body(&db, "/icon.svg"), svg);
}

#[test]
fn the_manifest_names_the_site_and_points_at_the_icon() {
    let db = seeded();
    let m = manifest(&db);
    assert_eq!(m["name"], "Plum Notes");
    assert_eq!(m["short_name"], "Plum Notes");
    assert_eq!(m["lang"], "en");
    assert_eq!(m["start_url"], "/");
    assert_eq!(m["scope"], "/");
    assert_eq!(m["display"], "standalone");
    assert_eq!(m["background_color"], "#fbf9f8");
    assert_eq!(m["icons"][0]["src"], "/icon.svg");
    assert_eq!(m["icons"][0]["sizes"], "any");
    assert_eq!(m["icons"][0]["type"], "image/svg+xml");
    assert_eq!(m["icons"][0]["purpose"], "any");
    // The mark sits inside the safe zone: also maskable, as its own entry.
    assert_eq!(m["icons"][1]["src"], "/icon-maskable.svg");
    assert_eq!(m["icons"][1]["type"], "image/svg+xml");
    assert_eq!(m["icons"][1]["purpose"], "maskable");
    // The plum mark's PNGs ship with the Worker: listed on a new site, no admin visit needed.
    assert_eq!(m["icons"][2]["src"], "/icon-192.png");
    assert_eq!(m["icons"][3]["src"], "/icon-512.png");
    assert_eq!(m["icons"].as_array().unwrap().len(), 4);
    let home = body(&db, "/");
    assert!(
        home.contains("<link rel=\"icon\" href=\"/icon.svg\">"),
        "{home}"
    );
    assert!(home.contains("<link rel=\"manifest\" href=\"/manifest.webmanifest\">"));
}

#[test]
fn long_and_vietnamese_titles_stay_sensible_in_the_manifest() {
    let db = seeded();
    set(
        &db,
        "site_title",
        "\"\u{110}\u{E0} L\u{1EA1}t nh\u{1EEF}ng ng\u{E0}y m\u{1B0}a ph\u{F9}n v\u{E0} s\u{1B0}\u{1A1}ng m\u{F9}\"",
    );
    let m = manifest(&db);
    assert_eq!(
        m["name"],
        "\u{110}\u{E0} L\u{1EA1}t nh\u{1EEF}ng ng\u{E0}y m\u{1B0}a ph\u{F9}n v\u{E0} s\u{1B0}\u{1A1}ng m\u{F9}"
    );
    assert_eq!(m["short_name"], "\u{110}\u{E0} L\u{1EA1}t nh\u{1EEF}ng");
    let long = "x".repeat(300);
    set(&db, "site_title", &format!("\"{long}\""));
    let m = manifest(&db);
    assert_eq!(m["name"].as_str().unwrap().len(), 300);
    assert_eq!(m["short_name"].as_str().unwrap().chars().count(), 12);
}

#[test]
fn the_manifest_direction_follows_the_default_language() {
    let db = seeded();
    assert_eq!(manifest(&db)["dir"], "ltr");
    set(&db, "site_lang", "\"ar\"");
    let m = manifest(&db);
    assert_eq!(m["dir"], "rtl");
    assert_eq!(m["lang"], "ar");
    set(&db, "site_lang", "\"vi\"");
    assert_eq!(manifest(&db)["dir"], "ltr");
}

#[test]
fn favicon_redirects_to_the_icon_never_a_404() {
    let db = seeded();
    assert_eq!(get(&db, "/favicon.ico"), (302, "/icon.svg".to_owned()));
    set(&db, "site_icon", "\"/media/7/icon.png\"");
    assert_eq!(
        get(&db, "/favicon.ico"),
        (302, "/media/7/icon.png".to_owned())
    );
    // An off-site icon wins too: some services fetch only this file.
    set(&db, "site_icon", "\"https://cdn.example/i.png\"");
    assert_eq!(
        get(&db, "/favicon.ico"),
        (302, "https://cdn.example/i.png".to_owned())
    );
}

#[test]
fn an_https_site_icon_that_is_no_url_leaves_the_favicon_to_the_mark() {
    let db = seeded();
    for bad in ["https://", "https://["] {
        set(&db, "site_icon", &format!("\"{bad}\""));
        assert_eq!(
            get(&db, "/favicon.ico"),
            (302, "/icon.svg".to_owned()),
            "{bad}"
        );
    }
}

#[test]
fn only_the_external_redirect_may_leave_the_site() {
    use super::super::{Outcome, redirect_allowed};
    let away = || "https://cdn.example/i.png".to_owned();
    for stays in [
        Outcome::Redirect(away()),
        Outcome::Stored(away()),
        Outcome::TempRedirect(away()),
        Outcome::TempRedirect("//cdn.example/i.png".to_owned()),
        Outcome::ExternalRedirect("http://cdn.example/i.png".to_owned()),
    ] {
        assert!(!redirect_allowed(&stays), "{stays:?}");
    }
    assert!(redirect_allowed(&Outcome::ExternalRedirect(away())));
    assert!(redirect_allowed(&Outcome::TempRedirect(
        "/icon.svg".to_owned()
    )));
}

#[test]
fn a_site_icon_replaces_the_mark_in_the_page_and_the_manifest() {
    let db = seeded();
    set(&db, "site_icon", "\"/media/7/icon.png\"");
    let home = body(&db, "/");
    assert!(
        home.contains("<link rel=\"icon\" href=\"/media/7/icon.png\">"),
        "{home}"
    );
    let m = manifest(&db);
    assert_eq!(m["icons"][0]["src"], "/media/7/icon.png");
    assert!(m["icons"][0].get("type").is_none());
    assert_eq!(m["icons"][0]["purpose"], "any");
    assert_eq!(
        m["icons"].as_array().unwrap().len(),
        1,
        "only any: the padding is unknown"
    );
}

#[test]
fn the_icon_and_manifest_stay_fresh_for_five_minutes_but_pages_revalidate() {
    use super::super::{FILE_CACHE_CONTROL, docs, policy_for};
    for ct in [docs::SVG, docs::MANIFEST, docs::PNG] {
        assert_eq!(policy_for(ct, 200, true), (true, FILE_CACHE_CONTROL));
        assert_eq!(policy_for(ct, 200, false), (false, "no-store"));
    }
    assert!(FILE_CACHE_CONTROL.contains("max-age=300"));
    let (_, page) = policy_for("text/html; charset=utf-8", 200, true);
    assert!(page.contains("max-age=0, must-revalidate"));
}

#[test]
fn an_invalid_site_icon_falls_back_to_the_mark() {
    let db = seeded();
    for bad in [
        "\"http://x.test/i.png\"",
        "\"javascript:alert(1)\"",
        "\"/media/../x\"",
        "\"/media/%2e%2e/admin/\"",
        "\"/media/a b\"",
        "42",
        "\"//evil.test/i.png\"",
    ] {
        set(&db, "site_icon", bad);
        let home = body(&db, "/");
        assert!(
            home.contains("<link rel=\"icon\" href=\"/icon.svg\">"),
            "{bad}"
        );
    }
}

#[test]
fn the_site_image_is_the_social_card_of_pages_without_a_cover() {
    let db = seeded();
    set(&db, "origin", "\"https://blog.example\"");
    set(&db, "site_image", "\"/media/9/card.png\"");
    let card = "https://blog.example/media/9/card.png";
    for path in ["/", "/vi/", "/tag/life", "/archive/2025", "/first-post"] {
        let (status, html) = get(&db, path);
        assert_eq!(status, 200, "{path}");
        assert!(
            html.contains(&format!("<meta property=\"og:image\" content=\"{card}\">")),
            "{path}"
        );
        assert!(
            html.contains(&format!("<meta name=\"twitter:image\" content=\"{card}\">")),
            "{path}"
        );
    }
    assert!(get(&db, "/").1.contains("og:image"), "home gets the card");
    // A cover still wins.
    let id = media(&db, "x", VARIANTS);
    published(&db, PostKind::Post, "with-cover", Some(id));
    let html = get(&db, "/with-cover").1;
    assert!(html.contains(&format!("/media/{}/cover-1600.webp", id.0)));
    assert!(!html.contains(card));
    // An absolute https image is used as is.
    set(&db, "site_image", "\"https://cdn.example/c.png\"");
    assert!(
        get(&db, "/")
            .1
            .contains("og:image\" content=\"https://cdn.example/c.png\"")
    );
    // No origin, no image tags.
    set(&db, "origin", "\"\"");
    let home = get(&db, "/").1;
    assert!(!home.contains("og:image") && !home.contains("twitter:image"));
    // An invalid image is ignored.
    set(&db, "origin", "\"https://blog.example\"");
    set(&db, "site_image", "\"ftp://x/c.png\"");
    assert!(!get(&db, "/").1.contains("og:image"));
}

/// The inputs hash the reader expects now, as `GET /api/v1/site/icons` gives it.
fn current_hash(db: &MemoryStore) -> String {
    use crate::pages::source::ReaderSource;
    let theme = crate::theme_runtime::current().unwrap();
    let s = run(crate::pages::db::Db(db).settings()).unwrap();
    crate::pages::docs::icon_pngs(&theme, &s).hash
}

fn store_hashes(db: &MemoryStore, hash: &str) {
    for key in plumblog_model::api::ICON_PNG_SETTINGS {
        set(db, key, &format!("\"{hash}\""));
    }
}

const TOUCH: &str = "<link rel=\"apple-touch-icon\" href=\"/apple-touch-icon.png\">";
const PNGS: [&str; 3] = ["/apple-touch-icon.png", "/icon-192.png", "/icon-512.png"];

/// Nothing PNG: no touch link, only the owner icon's manifest entry, every PNG route a 404.
fn no_pngs(db: &MemoryStore) {
    assert!(!body(db, "/").contains("apple-touch-icon"));
    assert_eq!(manifest(db)["icons"].as_array().unwrap().len(), 1);
    for p in PNGS {
        assert_eq!(get(db, p).0, 404, "{p}");
    }
}

#[test]
fn without_a_site_icon_the_plum_pngs_are_linked_and_served_at_once() {
    let db = seeded();
    for path in ["/", "/first-post", "/vi/bai-viet-dau-tien"] {
        assert!(body(&db, path).contains(TOUCH), "{path}");
    }
    // An empty body tells `serve` to answer with the static asset, not from R2.
    for p in PNGS {
        assert_eq!(get(&db, p), (200, String::new()), "{p}");
    }
    // Hash rows of an older drawing (the first letter) change nothing.
    store_hashes(&db, &"0".repeat(64));
    assert_eq!(get(&db, PNGS[0]), (200, String::new()));
}

#[test]
fn an_owner_icon_wins_and_its_pngs_are_served_only_while_drawn_from_the_current_inputs() {
    let db = seeded();
    set(&db, "site_icon", "\"/media/7/icon.png\"");
    // Never the plum mark in place of the owner's icon, not even before its PNGs are drawn.
    no_pngs(&db);
    assert!(!body(&db, "/").contains("/icon.svg"));
    // A hash from other inputs (an old theme or icon) is stale.
    store_hashes(&db, &"0".repeat(64));
    no_pngs(&db);
    let hash = current_hash(&db);
    store_hashes(&db, &hash);
    assert!(body(&db, "/").contains(TOUCH));
    let m = manifest(&db);
    let icons = m["icons"].as_array().unwrap();
    assert_eq!(icons.len(), 3, "{m}");
    assert_eq!(icons[0]["src"], "/media/7/icon.png");
    for (entry, size) in icons[1..].iter().zip([192, 512]) {
        assert_eq!(entry["src"], format!("/icon-{size}.png"));
        assert_eq!(entry["sizes"], format!("{size}x{size}"));
        assert_eq!(entry["type"], "image/png");
        assert_eq!(entry["purpose"], "any");
    }
    // The route answers the hash the stored object must carry (`serve` reads R2).
    for p in PNGS {
        assert_eq!(get(&db, p), (200, hash.clone()), "{p}");
    }
    // The title is not an input: the same PNGs stay current.
    set(&db, "site_title", "\"Quiet\"");
    assert_eq!(current_hash(&db), hash);
    // Another icon is another drawing.
    set(&db, "site_icon", "\"/media/8/icon.png\"");
    assert_ne!(current_hash(&db), hash);
    no_pngs(&db);
}
