//! The reads and writes around the batch: keys in use, the trash queue, stems, what is left,
//! the estimate's batch and the upload cap.

use super::super::*;
use super::db;
use rusqlite::Connection;

#[test]
fn in_use_finds_cleaned_originals_and_sizes_only() {
    let c = db();
    c.execute_batch(
        "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, created_at) VALUES \
         (9, 'media-clean/a/0123456789abcdef.jpg', 'image/jpeg', 1, 1, 1, \
          '[{\"key\":\"media-clean/a/0123456789abcdef-480-cc.avif\"}]', 0)",
    )
    .unwrap();
    let keys = [
        "media-clean/a/0123456789abcdef.jpg",
        "media-clean/a/0123456789abcdef-480-cc.avif",
        "media-clean/a/0123456789abcdef-480-c.avif",
        "media-clean/b/free.jpg",
    ]
    .map(String::from);
    let args = rusqlite::params![json_list(&keys), CLEAN_PREFIX, CLEAN_END];
    let found: Vec<String> = c
        .prepare(IN_USE_SQL)
        .unwrap()
        .query_map(args, |r| r.get(0))
        .unwrap()
        .map(std::result::Result::unwrap)
        .collect();
    assert_eq!(
        found,
        keys[..2].to_vec(),
        "a key that is a prefix of a used one is free"
    );
    let plan: Vec<String> = c
        .prepare(&format!("EXPLAIN QUERY PLAN {IN_USE_SQL}"))
        .unwrap()
        .query_map(args, |r| r.get(3))
        .unwrap()
        .map(std::result::Result::unwrap)
        .collect();
    assert!(
        plan.iter().any(|l| l.contains("r2_key>? AND r2_key<?")),
        "{plan:?}"
    );
}

#[test]
fn trash_never_lists_a_live_original_or_size_and_carries_the_live_keys() {
    type Got = (String, i64, Option<String>, Option<String>);
    let c = db();
    // A live size of another item (9), named in the trash under item 8.
    c.execute_batch(
        "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, created_at) VALUES \
         (9, 'media-clean/a/0123456789abcdef.jpg', 'image/jpeg', 1, 1, 1, \
          '[{\"key\":\"media-clean/a/0123456789abcdef-480-cc.avif\"}]', 0); \
         INSERT INTO media_trash (key, media_id, at) VALUES \
         ('media/r/heron.jpg', 7, 1), ('media/r/heron-480-aa.avif', 7, 1), \
         ('media/r/gone.jpg', 7, 1), ('media/q/else.jpg', 8, 1), \
         ('media-clean/a/0123456789abcdef-480-cc.avif', 8, 1), ('media/x/orphan.jpg', 99, 1)",
    )
    .unwrap();
    let list = |c: &Connection| -> rusqlite::Result<Vec<Got>> {
        c.prepare(TRASH_SQL)?
            .query_map(["10", "5"], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect()
    };
    let heron = Some("media/r/heron.jpg".to_owned());
    let sizes = Some("[{\"key\":\"media/r/heron-480-aa.avif\"}]".to_owned());
    assert_eq!(
        list(&c).unwrap(),
        vec![
            ("media/r/gone.jpg".into(), 7, heron, sizes),
            (
                "media/q/else.jpg".into(),
                8,
                Some("media/q/other.jpg".into()),
                Some("[]".into())
            ),
            ("media/x/orphan.jpg".into(), 99, None, None),
        ],
        "a live original or size (any item's) is never listed"
    );
    c.execute(UNTRASH_SQL, [json_list(&["media/r/gone.jpg".to_owned()])])
        .unwrap();
    assert_eq!(list(&c).unwrap().len(), 2);
    // A row whose sizes cannot be read fails the read: nothing is deleted on a guess.
    c.execute(
        "UPDATE media SET variants_json = 'not json' WHERE id = 8",
        [],
    )
    .unwrap();
    assert!(list(&c).is_err());
}

#[test]
fn trash_lists_young_keys_last_and_marks_them() {
    let c = db();
    c.execute_batch(
        "INSERT INTO media_trash (key, media_id, at) VALUES \
         ('media/a/new.jpg', 1, 900), ('media/b/old.jpg', 9, 100), ('media/c/edge.jpg', 5, 500)",
    )
    .unwrap();
    let got: Vec<(String, bool)> = c
        .prepare(TRASH_SQL)
        .unwrap()
        .query_map(["10", "500"], |r| Ok((r.get(0)?, r.get(4)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        got,
        vec![
            ("media/c/edge.jpg".into(), false),
            ("media/b/old.jpg".into(), false),
            ("media/a/new.jpg".into(), true),
        ],
        "queued after the cutoff: young, after every key old enough"
    );
}

#[test]
fn stems_in_use_finds_a_stem_in_any_original_or_size() {
    let c = db();
    c.execute_batch(
        "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, created_at) VALUES \
         (9, 'media-clean/a/0123456789abcdef.jpg', 'image/jpeg', 1, 1, 1, \
          '[{\"key\":\"media-clean/b/fedcba9876543210-480-cc.avif\"}]', 0)",
    )
    .unwrap();
    let stems = ["0123456789abcdef", "fedcba9876543210", "1111111111111111"].map(String::from);
    let found: Vec<String> = c
        .prepare(STEMS_IN_USE_SQL)
        .unwrap()
        .query_map([json_list(&stems)], |r| r.get(0))
        .unwrap()
        .map(std::result::Result::unwrap)
        .collect();
    let mut found = found;
    found.sort();
    assert_eq!(found, stems[..2].to_vec());
}

#[test]
fn a_batch_of_the_estimate_follows_the_client_caps() {
    let batch = |items: i64, posts: i64, files: i64| {
        ROWS_FIXED + ROWS_PER_ITEM * items + ROWS_PER_POST * posts + ROWS_PER_FILE * files
    };
    // Originals alone: the item cap (6). Two files each: still 6 (12 files).
    assert_eq!(rows_per_batch(100, 50, 50, 50), 100 + batch(6, 6, 6));
    assert_eq!(rows_per_batch(100, 50, 100, 50), 100 + batch(6, 6, 12));
    // Nine files each: two items fill 18 files.
    assert_eq!(rows_per_batch(100, 10, 90, 10), 100 + batch(2, 2, 18));
    // Items of 4 and 5 files alternate: the client packs 4 (18 files), not 3.
    assert_eq!(batch_items(10, 45), 4);
    // Three posts an item: a batch of 6 touches 18 posts.
    assert_eq!(rows_per_batch(0, 12, 24, 36), batch(6, 18, 12));
    // Fewer left than a batch: only those. Nothing left: no per-item part.
    assert_eq!(rows_per_batch(100, 3, 6, 3), 100 + batch(3, 3, 6));
    assert_eq!(rows_per_batch(100, 0, 0, 0), 100 + ROWS_FIXED);
}

/// Only the `stripped` mark decides what is left, never the key: a pre-mode photo with a
/// 16-hex name, or even a `media-clean/` key, still counts while its mark is 0. Files and
/// videos are never cleaned.
#[test]
fn left_and_cost_count_only_pictures_not_marked_stripped() {
    let c = db();
    // The fixture's own items are marked, so only the rows below are in question.
    c.execute_batch(
        "UPDATE media SET stripped = 1; \
         INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, uploaded_by, created_at, stripped) VALUES \
         (901, 'media/a/0123456789abcdef.jpg', 'image/jpeg', 1, 1, 1, '[{\"key\":\"s\"}]', 1, 0, 0), \
         (902, 'media-clean/x/0123456789abcdef.jpg', 'image/jpeg', 1, 1, 1, '[]', 1, 0, 0), \
         (903, 'media/b/heron.jpg', 'image/jpeg', 1, 1, 1, '[{\"key\":\"s1\"},{\"key\":\"s2\"}]', 1, 0, 0), \
         (904, 'media/c/fedcba9876543210.jpg', 'image/jpeg', 1, 1, 1, '[{\"key\":\"t\"}]', 1, 0, 1), \
         (905, 'media/d/holiday.jpg', 'image/jpeg', 1, 1, 1, '[]', 1, 0, 1); \
         INSERT INTO media (id, r2_key, mime, kind, bytes, width, height, variants_json, uploaded_by, created_at, stripped) VALUES \
         (906, 'media/e/report.pdf', 'application/pdf', 'file', 1, 1, 1, '[]', 1, 0, 0); \
         INSERT INTO post_media (post_id, media_id) VALUES (2, 901), (2, 904), (2, 906);",
    )
    .unwrap();
    let left = |after: &str| -> Vec<i64> {
        c.prepare(LEFT_SQL)
            .unwrap()
            .query_map([after, "2"], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(left("0"), [901, 902], "a page of two, in id order");
    assert_eq!(left("902"), [903], "the next page");
    let refs: i64 = c.query_row(&cost_sql(), [], |r| r.get(1)).unwrap();
    assert_eq!(refs, 1, "only 901's post: 904 is clean, 906 is a file");
    c.execute_batch("UPDATE media SET stripped = 1").unwrap();
    assert!(left("0").is_empty());
}

/// D1's REST docs do not say a batch is atomic: whichever statement a commit stopped after, the
/// recovery puts every row, text and trash key back, and running it twice changes nothing more.
#[test]
fn reserve_takes_bytes_only_under_the_cap_and_release_gives_them_back() {
    let c = db();
    let n = |sql: &str, p: [&str; 3]| c.execute(sql, p).unwrap();
    assert_eq!(n(RESERVE_SQL, ["3", "60", "100"]), 1);
    assert_eq!(n(RESERVE_SQL, ["3", "40", "100"]), 1, "exactly the cap");
    assert_eq!(n(RESERVE_SQL, ["3", "1", "100"]), 0, "over it");
    assert_eq!(n(RESERVE_SQL, ["4", "101", "100"]), 0, "one copy over it");
    c.execute(RELEASE_SQL, ["3", "30"]).unwrap();
    let used: i64 = c.query_row(USED_SQL, ["3"], |r| r.get(0)).unwrap();
    assert_eq!(used, 70);
}
