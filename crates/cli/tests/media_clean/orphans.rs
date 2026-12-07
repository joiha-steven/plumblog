//! `blog media clean --orphans` (#497) against the fake Cloudflare API: one object of every
//! kind the bucket holds is planted, and only the file under `media/` that no row names and is
//! over a day old is listed, then with `--yes` copied and deleted.

use super::{DB, NOW, TempDir, client, set_up, tokens};
use crate::backup::{BUCKET, media as media_row, put_object};
use crate::fake_cf::{Failure as Fault, Fake};
use plumblog_cli::media_orphans::{self, Summary};
use plumblog_cli::setup::{Context, Failure};
use plumblog_cli::text::{Code, Text};
use plumblog_cli::{deploy, migrations};
use std::fmt::Write;

const STRAY: &str = "media/AAAAstray/lost.pdf";
const OPEN: &str = "media/BBBBopen/uploading.pdf";
const SHA: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
/// Everything else, one of each kind: a live item and its size, an open upload's merged
/// object, a queued old file, a cleaned copy, a site icon, a saved page, a plugin marker, a
/// stats salt, an installed package's blob and manifest, and something under `backups/`.
const KEPT: [&str; 12] = [
    "media/1/photo.jpg",
    "media/1/photo-480.webp",
    OPEN,
    "media/CCCCqueued/old.jpg",
    "media-clean/DDDD/00000000000000ff.jpg",
    "site/icon-192.png",
    "pages/abc/v1/index.html",
    "plugins/on/stats",
    "stats/salt/2020-01-01",
    "packages/blobs/9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
    "packages/theme/steven/paper/1.0.0.json",
    "backups/db.sql",
];

/// [`KEPT`] and one stray, with the rows that name the live ones.
fn site_with_stray() -> (Fake, TempDir) {
    let (fake, dir) = set_up();
    media_row(&fake, 1, KEPT[0], "0123456789", &[(KEPT[1], "size")]);
    fake.exec(
        DB,
        &format!(
            "INSERT INTO media_uploads (id, user_id, r2_key, r2_upload_id, mime, stored_mime, \
             name, bytes, part_bytes, parts, day, created_at) VALUES (1, 1, '{OPEN}', 'u', \
             'application/pdf', 'application/pdf', 'uploading.pdf', 5, 5, 1, 1, 1); \
             INSERT INTO media_trash (key, media_id, at) VALUES ('{}', 1, 1);",
            KEPT[3]
        ),
    );
    for key in &KEPT[2..] {
        put_object(&fake, key, "bytes", None);
    }
    put_object(&fake, STRAY, "lost bytes", None);
    assert!(KEPT[9].ends_with(SHA));
    (fake, dir)
}

fn age(fake: &Fake, key: &str, ms: i64) {
    fake.state()
        .modified
        .insert(format!("{BUCKET}/{key}"), deploy::utc(NOW - ms).0);
}

fn go(fake: &Fake, dir: &TempDir, yes: bool) -> (Result<Summary, Failure>, String) {
    let mut c = client(fake, super::GOOD);
    let migs = migrations::bundled();
    let text = Text::new("en");
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: NOW,
        text: &text,
    };
    let mut out = Vec::new();
    let r = media_orphans::run(&mut c, None, &cx, &mut out, yes);
    (r, String::from_utf8(out).unwrap())
}

fn has(fake: &Fake, key: &str) -> bool {
    fake.state()
        .objects
        .contains_key(&format!("{BUCKET}/{key}"))
}

#[test]
fn a_dry_run_lists_only_the_stray_and_deletes_nothing() {
    let (fake, dir) = site_with_stray();
    let (r, out) = go(&fake, &dir, false);
    assert_eq!(r.unwrap_err().code, Code::MediaCleanUnconfirmed);
    assert!(out.contains(STRAY), "{out}");
    for key in KEPT {
        assert!(!out.contains(key), "{key} listed: {out}");
        assert!(has(&fake, key), "{key}");
    }
    assert!(has(&fake, STRAY));
    assert!(!dir.0.join("backups").exists(), "nothing copied");
    assert!(tokens(&fake).is_empty(), "no site token needed");
}

#[test]
fn yes_copies_the_stray_then_deletes_it_and_keeps_an_open_uploads_object() {
    let (fake, dir) = site_with_stray();
    let (r, out) = go(&fake, &dir, true);
    assert_eq!(
        r.unwrap(),
        Summary {
            found: 1,
            deleted: 1
        },
        "{out}"
    );
    assert!(!has(&fake, STRAY));
    for key in KEPT {
        assert!(has(&fake, key), "{key} deleted");
    }
    let stamp = deploy::utc(NOW).1;
    let copy = dir.0.join(format!("backups/orphans-{stamp}/{STRAY}"));
    assert_eq!(std::fs::read_to_string(copy).unwrap(), "lost bytes");
}

#[test]
fn only_a_file_over_24_hours_old_is_touched() {
    const HOUR: i64 = 3_600_000;
    let (fake, dir) = site_with_stray();
    age(&fake, STRAY, 24 * HOUR - 60_000);
    let (r, out) = go(&fake, &dir, true);
    assert_eq!(r.unwrap(), Summary::default(), "{out}");
    assert!(out.contains("less than a day old"), "{out}");
    assert!(has(&fake, STRAY));
    age(&fake, STRAY, 24 * HOUR + 60_000);
    let (r, out) = go(&fake, &dir, true);
    assert_eq!(r.unwrap().deleted, 1, "{out}");
    assert!(!has(&fake, STRAY));
}

#[test]
fn keys_outside_media_are_left_even_if_the_list_returns_them() {
    let (fake, dir) = site_with_stray();
    fake.state().list_prefix = Some(String::new());
    let (r, out) = go(&fake, &dir, true);
    assert_eq!(r.unwrap().found, 1, "{out}");
    for key in KEPT {
        assert!(has(&fake, key), "{key} deleted");
    }
}

#[test]
fn every_page_of_the_list_and_of_each_table_is_read() {
    let (fake, dir) = set_up();
    // 1,200 objects (two list pages): 1,000 of open uploads (ten pages of rows), 200 strays.
    let mut sql = String::new();
    for i in 0..1000 {
        let key = format!("media/u{i:04}/f.pdf");
        put_object(&fake, &key, "x", None);
        write!(
            sql,
            "INSERT INTO media_uploads (user_id, r2_key, r2_upload_id, mime, stored_mime, name, \
             bytes, part_bytes, parts, day, created_at) VALUES (1, '{key}', 'u', 'a', 'a', 'f', \
             1, 1, 1, 1, 1);"
        )
        .unwrap();
    }
    fake.exec(DB, &sql);
    for i in 0..200 {
        put_object(&fake, &format!("media/z{i:04}/stray.pdf"), "x", None);
    }
    let (r, out) = go(&fake, &dir, false);
    assert_eq!(r.unwrap_err().code, Code::MediaCleanUnconfirmed);
    assert!(
        out.contains("200 files in R2 that nothing names (200"),
        "{out}"
    );
    assert!(!out.contains("media/u0"), "an open upload's file listed");
}

#[test]
fn a_row_that_cannot_be_read_stops_before_anything_is_judged_stray() {
    let (fake, dir) = site_with_stray();
    fake.exec(
        DB,
        "UPDATE media SET variants_json = 'not json' WHERE id = 1",
    );
    let (r, out) = go(&fake, &dir, true);
    assert_eq!(r.unwrap_err().code, Code::MediaCleanRowInvalid, "{out}");
    assert!(has(&fake, STRAY) && has(&fake, KEPT[1]));
}

#[test]
fn a_file_that_cannot_be_copied_stays_in_r2() {
    let (fake, dir) = site_with_stray();
    // `backups` is a file, so no copy can be written.
    std::fs::write(dir.0.join("backups"), "").unwrap();
    let (r, out) = go(&fake, &dir, true);
    assert_eq!(r.unwrap_err().code, Code::MediaCleanStopped, "{out}");
    assert!(out.contains("stays in R2"), "{out}");
    assert!(has(&fake, STRAY));
}

#[test]
fn a_file_written_again_after_the_listing_stays() {
    let (fake, dir) = site_with_stray();
    // A size's key is the hash of its bytes, so a retried upload writes the same object again.
    fake.state()
        .rewritten_on_get
        .insert(format!("{BUCKET}/{STRAY}"), deploy::utc(NOW + 1000).0);
    let (r, out) = go(&fake, &dir, true);
    assert!(has(&fake, STRAY), "deleted a file just written: {out}");
    assert_eq!(r.unwrap().deleted, 0, "{out}");
    assert!(out.contains("written again"), "{out}");
}

#[test]
fn a_file_the_database_names_after_the_listing_stays() {
    let appears = [
        format!(
            "UPDATE media SET variants_json = json_insert(variants_json, '$[#]', \
             json_object('key', '{STRAY}', 'bytes', 10)) WHERE id = 1"
        ),
        format!("UPDATE media SET r2_key = '{STRAY}' WHERE id = 1"),
        format!("UPDATE media_uploads SET r2_key = '{STRAY}' WHERE id = 1"),
        format!("INSERT INTO media_trash (key, media_id, at) VALUES ('{STRAY}', 1, 1)"),
    ];
    for sql in appears {
        let (fake, dir) = site_with_stray();
        // After the last read of the table the new name lands in, so the listing misses it.
        // The queue is read twice; a trigger runs once, so the first one only waits.
        let (table, waits) = if sql.contains("media_trash") {
            ("SELECT key AS k FROM media_trash", true)
        } else {
            ("FROM media_uploads", false)
        };
        if waits {
            fake.state()
                .after_query
                .push((table.to_string(), "SELECT 1".to_string()));
        }
        fake.state()
            .after_query
            .push((table.to_string(), sql.clone()));
        let (r, out) = go(&fake, &dir, true);
        assert!(has(&fake, STRAY), "{sql}: deleted a named file: {out}");
        assert_eq!(r.unwrap().deleted, 0, "{sql}: {out}");
        assert!(out.contains("is in use now"), "{sql}: {out}");
    }
}

#[test]
fn a_delete_that_fails_counts_the_file_as_kept() {
    let (fake, dir) = site_with_stray();
    fake.fail_on("DELETE /", Fault::Status(403));
    let (r, out) = go(&fake, &dir, true);
    assert_eq!(r.unwrap_err().code, Code::MediaCleanStopped, "{out}");
    assert!(out.contains("stays in R2"), "{out}");
    assert!(out.contains("Deleted 0 files"), "{out}");
    assert!(has(&fake, STRAY));
}

/// 250 images, each with a size: three pages of the `media` table.
fn many_images() -> (Fake, TempDir) {
    let (fake, dir) = set_up();
    for id in 1..=250_i64 {
        let key = format!("media/i{id:05}/p.jpg");
        let size = format!("media/i{id:05}/p-480.webp");
        media_row(&fake, id, &key, "o", &[(size.as_str(), "s")]);
    }
    put_object(&fake, STRAY, "lost bytes", None);
    (fake, dir)
}

#[test]
fn every_page_of_the_items_is_read() {
    let (fake, dir) = many_images();
    let (r, out) = go(&fake, &dir, false);
    assert_eq!(r.unwrap_err().code, Code::MediaCleanUnconfirmed);
    assert!(out.contains("1 file in R2 that nothing names"), "{out}");
}

#[test]
fn a_database_error_on_a_later_page_stops_the_run() {
    // The items' second page.
    let (fake, dir) = many_images();
    fake.state()
        .fail_body
        .push(("FROM media WHERE id > 100 ".to_string(), Fault::Status(400)));
    let (r, out) = go(&fake, &dir, true);
    assert!(r.is_err() && has(&fake, STRAY), "{out}");
    assert!(
        !out.contains("nothing names"),
        "judged on half a read: {out}"
    );
    // The uploads' second page: its parameter is the last key of the first.
    let (fake, dir) = site_with_stray();
    let mut sql = String::new();
    for i in 0..150 {
        write!(
            sql,
            "INSERT INTO media_uploads (user_id, r2_key, r2_upload_id, mime, stored_mime, name, \
             bytes, part_bytes, parts, day, created_at) VALUES (1, 'media/p{i:04}', 'u', 'a', \
             'a', 'f', 1, 1, 1, 1, 1);"
        )
        .unwrap();
    }
    fake.exec(DB, &sql);
    // 151 rows: the first page ends at media/p0098 (the planted upload sorts first).
    fake.state()
        .fail_body
        .push(("\"media/p0098\"".to_string(), Fault::Status(400)));
    let (r, out) = go(&fake, &dir, true);
    assert!(r.is_err() && has(&fake, STRAY), "{out}");
    assert!(
        !out.contains("nothing names"),
        "judged on half a read: {out}"
    );
    assert!(
        fake.state().fail_body.is_empty(),
        "the page was never asked"
    );
}

#[test]
fn the_items_are_read_again_once_a_batch_not_once_a_file() {
    let (fake, dir) = set_up();
    media_row(&fake, 1, KEPT[0], "o", &[]);
    for i in 0..250 {
        put_object(&fake, &format!("media/z{i:04}/stray.pdf"), "x", None);
    }
    let (r, out) = go(&fake, &dir, true);
    assert_eq!(r.unwrap().deleted, 250, "{out}");
    let reads = fake
        .requests()
        .iter()
        .filter(|r| r.body.contains("FROM media WHERE id > 0 "))
        .count();
    assert_eq!(reads, 4, "the listing, then three batches of up to 100");
    // And no query looks one key up inside the sizes: that scans the whole table each time.
    let scans = fake
        .requests()
        .iter()
        .filter(|r| r.body.contains("json_each(media"))
        .count();
    assert_eq!(scans, 0);
}

#[test]
fn a_row_that_breaks_after_the_listing_stops_before_the_batch_is_deleted() {
    let (fake, dir) = site_with_stray();
    fake.state().after_query.push((
        "FROM media_uploads".to_string(),
        "UPDATE media SET variants_json = 'not json' WHERE id = 1".to_string(),
    ));
    let (r, out) = go(&fake, &dir, true);
    assert_eq!(r.unwrap_err().code, Code::MediaCleanRowInvalid, "{out}");
    assert!(has(&fake, STRAY));
}

#[test]
fn a_file_gone_meanwhile_is_not_counted_as_deleted() {
    let (fake, dir) = site_with_stray();
    fake.state()
        .deleted_on_get
        .push(format!("{BUCKET}/{STRAY}"));
    let (r, out) = go(&fake, &dir, true);
    assert_eq!(r.unwrap().deleted, 0, "{out}");
    assert!(out.contains("already gone"), "{out}");
}

#[test]
fn a_file_that_lost_its_date_is_kept_and_said_so() {
    let (fake, dir) = site_with_stray();
    fake.state()
        .rewritten_on_get
        .insert(format!("{BUCKET}/{STRAY}"), String::new());
    let (r, out) = go(&fake, &dir, true);
    assert_eq!(r.unwrap().deleted, 0, "{out}");
    assert!(has(&fake, STRAY));
    assert!(
        out.contains("no date") && !out.contains("written again"),
        "{out}"
    );
}

/// `cargo test --release -p plumblog-cli --test cloudflare ten_thousand -- --ignored --nocapture`:
/// the API calls of a dry run and of a run that deletes, on 10,000 objects (2,500 images of
/// four files each) and ten strays.
#[test]
#[ignore = "a measurement, not a check"]
fn ten_thousand_objects_cost() {
    let (fake, dir) = set_up();
    for id in 1..=2500_i64 {
        let base = format!("media/i{id:05}");
        let sizes = [480, 960, 1600].map(|w| format!("{base}/p-{w}.webp"));
        let vs: Vec<(&str, &str)> = sizes.iter().map(|k| (k.as_str(), "s")).collect();
        media_row(&fake, id, &format!("{base}/p.jpg"), "o", &vs);
    }
    for i in 0..10 {
        put_object(&fake, &format!("media/z{i}/stray.pdf"), "x", None);
    }
    for yes in [false, true] {
        let before = fake.requests().len();
        let started = std::time::Instant::now();
        let (_, out) = go(&fake, &dir, yes);
        let calls = fake.requests().split_off(before);
        let count =
            |f: &dyn Fn(&str, &str) -> bool| calls.iter().filter(|r| f(&r.method, &r.path)).count();
        println!(
            "yes={yes}: {} calls ({} list pages, {} D1 queries, {} object reads, {} deletes), \
             {:?} against the local fake",
            calls.len(),
            count(&|m, p| m == "GET" && p.ends_with("/objects")),
            count(&|_, p| p.ends_with("/query")),
            count(&|m, p| m == "GET" && p.contains("/objects/")),
            count(&|m, p| m == "DELETE" && p.contains("/objects/")),
            started.elapsed(),
        );
        assert!(out.contains("10 files in R2 that nothing names"), "{out}");
    }
}
