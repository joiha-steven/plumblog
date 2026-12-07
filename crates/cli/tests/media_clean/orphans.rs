//! `blog media clean --orphans` (#497) against the fake Cloudflare API: only a file under
//! `media/` that no row names and is over a day old is listed, and with `--yes` copied then
//! deleted. An open upload's object, a size, a queued old file and other prefixes stay.

use super::{DB, NOW, TempDir, client, set_up, tokens};
use crate::backup::{BUCKET, media as media_row, put_object};
use crate::fake_cf::Fake;
use plumblog_cli::media_orphans::{self, Summary};
use plumblog_cli::setup::{Context, Failure};
use plumblog_cli::text::{Code, Text};
use plumblog_cli::{deploy, migrations};

const STRAY: &str = "media/AAAAstray/lost.pdf";
const OPEN: &str = "media/BBBBopen/uploading.pdf";
const KEPT: [&str; 6] = [
    "media/1/photo.jpg",
    "media/1/photo-480.webp",
    OPEN,
    "media/CCCCqueued/old.jpg",
    "pages/abc/v1/index.html",
    "media-clean/DDDD/00000000000000ff.jpg",
];

/// An item with a size, an upload still open, a queued old file, two objects of other owners
/// and one stray.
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
    for key in [OPEN, KEPT[3], KEPT[4], KEPT[5]] {
        put_object(&fake, key, "bytes", None);
    }
    put_object(&fake, STRAY, "lost bytes", None);
    (fake, dir)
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
fn a_file_under_a_day_old_is_left_alone() {
    let (fake, dir) = site_with_stray();
    fake.state()
        .modified
        .insert(format!("{BUCKET}/{STRAY}"), deploy::utc(NOW - 3_600_000).0);
    let (r, out) = go(&fake, &dir, true);
    assert_eq!(r.unwrap(), Summary::default(), "{out}");
    assert!(out.contains("less than a day old"), "{out}");
    assert!(has(&fake, STRAY));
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
