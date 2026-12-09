//! The discard of spare cleaned copies, with nothing else left to clean.

use super::{BUCKET, Clock, DB, NOW, clean_objects, go, has_object, ok, site_with};
use crate::backup::put_object;
use plumblog_cli::deploy;
use plumblog_cli::text::Code;

const DIR: &str = "AAAAAAAAAAAAAAAAAAAAAA";
const OTHER: &str = "BBBBBBBBBBBBBBBBBBBBBB";

fn spare(dir: &str, name: &str) -> String {
    format!("media-clean/{dir}/{name}")
}

#[test]
fn the_discard_deletes_old_unused_copies_and_keeps_young_and_named_ones() {
    let (fake, dir) = site_with(0, 0);
    // An item an earlier run cleaned: its original is named by a row.
    let named = spare(DIR, "00000000000000aa.webp");
    // Another copy of the same stem (a size), named by no row but by stem only.
    let sibling = spare(
        OTHER,
        &format!("00000000000000aa-480-{}.webp", "b".repeat(64)),
    );
    let old = spare(OTHER, "00000000000000bb.webp");
    let young = spare(OTHER, "00000000000000cc.webp");
    let foreign = "media-clean/not-a-copy.txt".to_string();
    for k in [&named, &sibling, &old, &young, &foreign] {
        put_object(&fake, k, "bytes", None);
    }
    fake.exec(
        DB,
        &format!(
            "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, stripped, created_at) \
             VALUES (1, '{named}', 'image/webp', 5, 10, 10, '[]', 1, 1)"
        ),
    );
    // R2 lists the default `last_modified` of 2020 for the others; this one is just written.
    fake.state()
        .modified
        .insert(format!("{BUCKET}/{young}"), deploy::utc(NOW).0);

    // Without --yes the run only says what it found.
    let r = go(&fake, &dir, &Clock::new(), false);
    assert_eq!(
        r.result.expect_err("unconfirmed").code,
        Code::MediaCleanUnconfirmed
    );
    assert!(r.out.contains("Finishing an earlier run"), "{}", r.out);
    assert_eq!(clean_objects(&fake).len(), 5);

    let r = go(&fake, &dir, &Clock::new(), true);
    ok(&r);
    assert!(
        r.out.contains("Spare copies: 1 deleted, 1 kept for now."),
        "{}",
        r.out
    );
    assert!(!has_object(&fake, &old), "an old copy no row names goes");
    assert!(
        has_object(&fake, &young),
        "a copy under five minutes old stays"
    );
    assert!(has_object(&fake, &named), "a copy a row names stays");
    assert!(has_object(&fake, &sibling), "a copy of a named stem stays");
    assert!(
        has_object(&fake, &foreign),
        "a key not shaped like a copy stays"
    );
}
