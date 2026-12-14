use super::*;
use plumblog_comments::sql as csql;
use rusqlite::{Connection, params, params_from_iter};
use std::sync::LazyLock;

/// The commit's log row, as the run builds it.
static LOG: LazyLock<[String; 5]> = LazyLock::new(|| {
    [
        "5".into(),
        "cli-media-clean-r".into(),
        "content.changed".into(),
        "1".into(),
        "{}".into(),
    ]
});

fn db() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../migrations");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "sql"))
        .collect();
    files.sort();
    for f in files {
        c.execute_batch(&std::fs::read_to_string(&f).unwrap())
            .unwrap_or_else(|e| panic!("{}: {e}", f.display()));
    }
    c.execute_batch(
        "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) \
         VALUES (1, 'u', 'u', 'U', 'owner', 0, 0); \
         INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, uploaded_by, created_at, sha256) VALUES \
           (7, 'media/r/heron.jpg', 'image/jpeg', 10, 64, 48, '[{\"key\":\"media/r/heron-480-aa.avif\"}]', 1, 0, 'old'), \
           (8, 'media/q/other.jpg', 'image/jpeg', 10, 64, 48, '[]', 1, 0, 'same'); \
         INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) VALUES \
           (1, 'post', 1, 'en', 'a', 'published', 1, 1, 't', '![x](/media/7/heron.jpg) /media/7/heron-480-aa.avif /media/70/heron.jpg', '<img src=\"/media/7/heron.jpg\" srcset=\"/media/7/heron-480-aa.avif 480w\">', 0, 0), \
           (2, 'post', 2, 'en', 'b', 'draft', NULL, 1, 't', '/media/7/heron.jpg', 'h', 0, 0); \
         INSERT INTO post_media (post_id, media_id) VALUES (1, 7); \
         INSERT INTO revisions (post_id, title, markdown, created_at) VALUES (1, 't', 'old ![x](/media/7/heron.jpg)', 0); \
         INSERT INTO posts_fts (rowid, title, body) VALUES (1, 't', 'see /media/7/heron.jpg'); \
         INSERT INTO settings (key, value_json, updated_at) VALUES ('site_icon', '\"/media/7/heron.jpg\"', 0), ('site_logo', '\"/media/7/heron.jpg\"', 0), ('site_logo_size', '\"240x60 /media/7/heron.jpg\"', 0), ('site_title', '\"/media/7/heron.jpg\"', 0); \
         INSERT INTO extension_options (owner_kind, owner_id, key, value_json, updated_at) VALUES ('theme', 'spring', 'logo', '\"/media/7/heron-480-aa.avif\"', 0);",
    )
    .unwrap();
    c
}

/// Runs `stmts` with text params, as D1's REST API binds them; the rows changed by each.
fn run(c: &Connection, stmts: Vec<Sql>) -> Vec<usize> {
    stmts
        .into_iter()
        .map(|(sql, params)| {
            if sql.contains(" RETURNING ") {
                // Its rows are the rows it changed, as the run counts them.
                let mut st = c.prepare(&sql).unwrap();
                let rows = st.query_map(params_from_iter(&params), |_| Ok(())).unwrap();
                rows.count()
            } else {
                c.execute(&sql, params_from_iter(&params)).unwrap()
            }
        })
        .collect()
}

fn names() -> Vec<(String, String)> {
    vec![
        ("heron.jpg".into(), "0123456789abcdef.jpg".into()),
        (
            "heron-480-aa.avif".into(),
            "0123456789abcdef-480-bb.avif".into(),
        ),
    ]
}

fn trash() -> Vec<String> {
    vec![
        "media/r/heron.jpg".to_owned(),
        "media/r/heron-480-aa.avif".to_owned(),
    ]
}

/// Item 7 (heron.jpg and one size) as the tests commit it.
fn heron() -> Item {
    Item {
        id: 7,
        old_key: "media/r/heron.jpg".into(),
        old_variants_json: "[{\"key\":\"media/r/heron-480-aa.avif\"}]".into(),
        old_bytes: 10,
        old_sha256: Some("old".into()),
        old_run: None,
        old_stripped: false,
        new_key: "media-clean/n/0123456789abcdef.jpg".into(),
        bytes: 9,
        variants_json: "[{\"key\":\"media-clean/n/0123456789abcdef-480-bb.avif\"}]".into(),
        names: names(),
        trash: trash(),
    }
}

/// Item 8 (other.jpg, no size).
fn other() -> Item {
    Item {
        id: 8,
        old_key: "media/q/other.jpg".into(),
        old_variants_json: "[]".into(),
        old_bytes: 10,
        old_sha256: Some("same".into()),
        old_run: None,
        old_stripped: false,
        new_key: "media-clean/m/fedcba9876543210.jpg".into(),
        bytes: 8,
        variants_json: "[]".into(),
        names: vec![("other.jpg".into(), "fedcba9876543210.jpg".into())],
        trash: vec!["media/q/other.jpg".into()],
    }
}

fn commit<'a>(run: &'a str, items: &'a [Item]) -> Commit<'a> {
    Commit {
        run,
        items,
        now: 5,
        log: &LOG,
    }
}

fn one(c: &Connection, sql: &str) -> String {
    c.query_row(sql, [], |r| r.get::<_, String>(0)).unwrap()
}

/// Everything a commit may touch, as one string.
fn snapshot(c: &Connection) -> String {
    format!(
        "{} {}",
        texts(c),
        one(c, "SELECT group_concat(version) FROM posts")
    )
}

/// [`snapshot`] without post versions.
fn texts(c: &Connection) -> String {
    let sql = format!(
        "SELECT (SELECT group_concat(markdown || html || excerpt) FROM posts) || \
         (SELECT group_concat(markdown) FROM revisions) || \
         ({}) || \
         (SELECT group_concat(bio) FROM users) || \
         coalesce((SELECT group_concat(description) FROM series), '-') || \
         coalesce((SELECT group_concat(payload) FROM webhook_deliveries), '-') || \
         (SELECT group_concat(value_json) FROM settings) || \
         (SELECT group_concat(value_json) FROM extension_options) || \
         coalesce((SELECT group_concat(key) FROM media_trash), '-') || \
         (SELECT group_concat(body) FROM posts_fts) || \
         (SELECT group_concat(r2_key || bytes || variants_json || coalesce(sha256, '-')) FROM media)",
        csql::ALL_BODIES
    );
    one(c, &sql)
}

/// Places that name item 7 without a `post_media` row: a post that only links it (relative
/// and absolute), an excerpt, a revision of a post that no longer uses it, comments, a bio,
/// a series, webhook payloads; and a post naming only an unrelated file under `/media/7/`.
fn stores(c: &Connection) {
    c.execute_batch(
        "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, excerpt, created_at, updated_at) VALUES \
           (3, 'post', 3, 'en', 'c', 'published', 1, 1, 't', '[o](/media/7/heron.jpg) https://blog.example/media/7/heron-480-aa.avif', '<a href=\"https://blog.example/media/7/heron.jpg\">o</a>', '', 0, 0), \
           (4, 'post', 4, 'en', 'd', 'published', 1, 1, 't', 'none', 'none', 'see /media/7/heron.jpg', 0, 0), \
           (5, 'post', 5, 'en', 'e', 'published', 1, 1, 't', '/media/7/unrelated.png', 'x', '', 0, 0); \
         INSERT INTO revisions (post_id, title, markdown, created_at) VALUES (5, 't', 'was ![x](/media/7/heron-480-aa.avif)', 0); \
         INSERT INTO posts_fts (rowid, title, body) VALUES (3, 't', 'o https://blog.example/media/7/heron.jpg'); \
         UPDATE users SET bio = 'me /media/7/heron.jpg' WHERE id = 1; \
         INSERT INTO series (id, slug, title, description) VALUES (1, 's', 'S', '![b](/media/7/heron.jpg)'); \
         INSERT INTO webhooks (id, url, events, secret, created_at) VALUES (1, 'https://h.example', 'post.published', 'k', 0); \
         INSERT INTO webhook_deliveries (id, webhook_id, msg_id, event, payload, next_at_ms, created_at_ms) VALUES \
           (1, 1, 'm1', 'post.published', '{\"md\":\"/media/7/heron.jpg\"}', 9, 0), \
           (2, 1, 'm2', 'post.published', '{\"md\":\"/media/7/heron.jpg\"}', NULL, 0);",
    )
    .unwrap();
    for (id, who, body, html) in [
        (1, "a", "see /media/7/heron.jpg", None),
        (
            2,
            "b",
            "x",
            Some("<a href=\"/media/7/heron-480-aa.avif\">x</a>"),
        ),
        (3, "c", "/media/70/heron.jpg", None),
    ] {
        c.execute(csql::SEED_APPROVED, params![id, 3, who, body, html])
            .unwrap();
    }
}

#[test]
fn rows_are_picked_by_their_text_not_by_post_media() {
    let c = db();
    stores(&c);
    let items = [heron()];
    run(&c, commit_sql(&commit("r1", &items)));
    let q = |sql: &str| one(&c, sql);
    assert_eq!(
        q("SELECT markdown || ' | ' || html || ' | ' || version FROM posts WHERE id = 3"),
        "[o](/media/7/0123456789abcdef.jpg) https://blog.example/media/7/0123456789abcdef-480-bb.avif \
         | <a href=\"https://blog.example/media/7/0123456789abcdef.jpg\">o</a> | 2",
        "a link-only post, relative and absolute"
    );
    assert_eq!(
        q("SELECT excerpt || ' | ' || version FROM posts WHERE id = 4"),
        "see /media/7/0123456789abcdef.jpg | 2",
        "an excerpt alone selects the post and moves its version"
    );
    assert_eq!(
        q("SELECT markdown || ' | ' || version FROM posts WHERE id = 5"),
        "/media/7/unrelated.png | 1",
        "no old name: the version stays"
    );
    assert_eq!(
        q("SELECT markdown FROM revisions WHERE post_id = 5"),
        "was ![x](/media/7/0123456789abcdef-480-bb.avif)",
        "a revision of a post that no longer uses the item"
    );
    assert_eq!(
        q("SELECT body FROM posts_fts WHERE rowid = 3"),
        "o https://blog.example/media/7/0123456789abcdef.jpg"
    );
    assert_eq!(
        q(csql::ALL_BODIES),
        "see /media/7/0123456789abcdef.jpg:- \
         | x:<a href=\"/media/7/0123456789abcdef-480-bb.avif\">x</a> | /media/70/heron.jpg:-"
    );
    assert_eq!(
        q("SELECT bio FROM users WHERE id = 1"),
        "me /media/7/0123456789abcdef.jpg"
    );
    assert_eq!(
        q("SELECT description FROM series"),
        "![b](/media/7/0123456789abcdef.jpg)"
    );
    assert_eq!(
        q("SELECT group_concat(payload, ' | ') FROM webhook_deliveries"),
        "{\"md\":\"/media/7/0123456789abcdef.jpg\"} | {\"md\":\"/media/7/heron.jpg\"}",
        "only the delivery still to be sent"
    );
}

#[test]
fn rewrite_nests_replace_from_the_given_param() {
    assert_eq!(rewrite("x", 0, 3), "x");
    assert_eq!(rewrite("md", 2, 3), "REPLACE(REPLACE(md, ?3, ?4), ?5, ?6)");
}

#[test]
fn a_commit_moves_the_row_and_rewrites_every_name_once() {
    let c = db();
    let items = [heron()];
    assert_eq!(run(&c, commit_sql(&commit("r1", &items)))[0], 1);
    // The cleaned original is not hashed: its row holds no hash (NULL never dedupes).
    assert_eq!(
        c.query_row(
            "SELECT r2_key, bytes, sha256 IS NULL, clean_run FROM media WHERE id = 7",
            [],
            |r| Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, bool>(2)?,
                r.get::<_, String>(3)?
            ))
        )
        .unwrap(),
        (
            "media-clean/n/0123456789abcdef.jpg".into(),
            9,
            true,
            "r1".into()
        )
    );
    assert_eq!(
        one(&c, "SELECT markdown FROM posts WHERE id = 1"),
        "![x](/media/7/0123456789abcdef.jpg) /media/7/0123456789abcdef-480-bb.avif /media/70/heron.jpg",
        "another item's path is left alone"
    );
    assert_eq!(
        one(&c, "SELECT html FROM posts WHERE id = 1"),
        "<img src=\"/media/7/0123456789abcdef.jpg\" srcset=\"/media/7/0123456789abcdef-480-bb.avif 480w\">"
    );
    assert_eq!(
        one(&c, "SELECT CAST(version AS TEXT) FROM posts WHERE id = 1"),
        "2"
    );
    // Not in post_media (it only names the file as text): still rewritten.
    assert_eq!(
        one(&c, "SELECT markdown FROM posts WHERE id = 2"),
        "/media/7/0123456789abcdef.jpg"
    );
    assert_eq!(
        one(&c, "SELECT markdown FROM revisions"),
        "old ![x](/media/7/0123456789abcdef.jpg)"
    );
    assert_eq!(
        one(&c, "SELECT body FROM posts_fts WHERE rowid = 1"),
        "see /media/7/0123456789abcdef.jpg"
    );
    assert_eq!(
        one(
            &c,
            "SELECT value_json FROM settings WHERE key = 'site_icon'"
        ),
        "\"/media/7/0123456789abcdef.jpg\""
    );
    assert_eq!(
        one(
            &c,
            "SELECT value_json FROM settings WHERE key = 'site_title'"
        ),
        "\"/media/7/heron.jpg\"",
        "only the site image settings hold media paths"
    );
    assert_eq!(
        one(
            &c,
            "SELECT value_json FROM settings WHERE key = 'site_logo'"
        ),
        "\"/media/7/0123456789abcdef.jpg\""
    );
    assert_eq!(
        one(
            &c,
            "SELECT value_json FROM settings WHERE key = 'site_logo_size'"
        ),
        "\"240x60 /media/7/0123456789abcdef.jpg\"",
        "the size still names the renamed file"
    );
    assert_eq!(
        one(&c, "SELECT value_json FROM extension_options"),
        "\"/media/7/0123456789abcdef-480-bb.avif\""
    );
    assert_eq!(
        one(
            &c,
            "SELECT group_concat(key || ':' || media_id, ' ') FROM media_trash"
        ),
        "media/r/heron-480-aa.avif:7 media/r/heron.jpg:7"
    );
}

/// An old name that is the start of the new stem (`1`, possible through the API): the
/// chained REPLACE rewrites `/media/7/1` again inside the size's new path, so the commit
/// must refuse such a batch before it runs.
#[test]
fn an_old_path_inside_a_new_path_breaks_links_so_it_is_refused() {
    let c = db();
    let size_new = "1f3a5c7e9b0d2f4a-480-bb.avif";
    c.execute_batch(
        "UPDATE media SET r2_key = 'media/r/1' WHERE id = 7; \
         UPDATE posts SET markdown = '![x](/media/7/1) /media/7/heron-480-aa.avif' WHERE id = 1;",
    )
    .unwrap();
    let mut it = heron();
    it.old_key = "media/r/1".into();
    it.new_key = "media-clean/n/1f3a5c7e9b0d2f4a.jpg".into();
    it.variants_json = format!("[{{\"key\":\"media-clean/n/{size_new}\"}}]");
    it.names = vec![
        ("1".into(), "1f3a5c7e9b0d2f4a.jpg".into()),
        ("heron-480-aa.avif".into(), size_new.into()),
    ];
    let items = [it];
    assert_eq!(path_clash(&items), Some(7), "the commit refuses this batch");
    assert_eq!(path_clash(&[heron(), other()]), None, "no false alarm");
    // Why: run anyway, the size's link is rewritten twice and points nowhere.
    run(&c, commit_sql(&commit("r1", &items)));
    assert_eq!(
        one(&c, "SELECT markdown FROM posts WHERE id = 1"),
        "![x](/media/7/1f3a5c7e9b0d2f4a.jpg) \
         /media/7/1f3a5c7e9b0d2f4a.jpgf3a5c7e9b0d2f4a-480-bb.avif"
    );
    // The undo direction: a new path inside an old one.
    let mut back = heron();
    back.names = vec![(
        "0123456789abcdef.jpg.old".into(),
        "0123456789abcdef.jpg".into(),
    )];
    assert_eq!(path_clash(&[back]), Some(7));
}

/// The loser of two commits changes nothing, even when both sent the same body (the row's
/// new state is then the same, but its run is the winner's).
#[test]
fn a_losing_commit_changes_nothing_even_with_the_same_body() {
    let c = db();
    let items = [heron()];
    assert_eq!(run(&c, commit_sql(&commit("winner", &items)))[0], 1);
    // The winner deletes its old objects and forgets them.
    c.execute_batch("DELETE FROM media_trash").unwrap();
    let won = snapshot(&c);
    let changed = run(&c, commit_sql(&commit("loser", &items)));
    assert!(changed.iter().all(|n| *n == 0), "{changed:?}");
    assert_eq!(snapshot(&c), won);
    let loser = vec![("heron.jpg".to_owned(), "fedcba9876543210.jpg".to_owned())];
    let mut o = heron();
    o.names = loser;
    o.new_key = "media-clean/l/fedcba9876543210.jpg".into();
    let others = [o];
    assert!(
        run(&c, commit_sql(&commit("other", &others)))
            .iter()
            .all(|n| *n == 0)
    );
    assert_eq!(snapshot(&c), won);
}

/// Two items: the undo's last statement reads its count once, so both rows go back.
#[test]
fn an_undo_puts_everything_back() {
    let c = db();
    stores(&c);
    c.execute_batch("UPDATE posts SET markdown = markdown || ' /media/8/other.jpg' WHERE id = 2;")
        .unwrap();
    c.execute(csql::APPEND_BODY, params![1, " /media/8/other.jpg"])
        .unwrap();
    let before = texts(&c);
    let items = [heron(), other()];
    let cm = commit("r1", &items);
    run(&c, commit_sql(&cm));
    assert_ne!(texts(&c), before);
    // Another run's undo does nothing.
    assert!(
        run(&c, undo_sql(&commit("r2", &items)))
            .iter()
            .all(|n| *n == 0)
    );
    assert_eq!(*run(&c, undo_sql(&cm)).last().unwrap(), 2);
    // Same text everywhere; post versions moved twice (each a change an editor must see).
    assert_eq!(texts(&c), before);
    assert_eq!(
        one(
            &c,
            "SELECT group_concat(version) FROM posts WHERE id IN (1, 2)"
        ),
        "3,3"
    );
    assert_eq!(
        one(
            &c,
            "SELECT group_concat(coalesce(clean_run, '-') || sha256) FROM media WHERE id IN (7, 8)"
        ),
        "-old,-same"
    );
}

/// The `stripped` mark: a commit sets it on every row in the row update; its undo and a
/// reverted batch put back each row's own old value (0 on one, 1 on the other here).
#[test]
fn a_commit_marks_rows_stripped_and_its_undo_or_revert_puts_the_old_mark_back() {
    let marks = |c: &Connection| {
        one(
            c,
            "SELECT group_concat(stripped) FROM (SELECT stripped FROM media WHERE id IN (7, 8) ORDER BY id)",
        )
    };
    let c = db();
    c.execute_batch("UPDATE media SET stripped = 1 WHERE id = 8")
        .unwrap();
    let mut o = other();
    o.old_stripped = true;
    let items = [heron(), o];
    let cm = commit("r1", &items);
    run(&c, commit_sql(&cm));
    assert_eq!(marks(&c), "1,1", "the commit marks both rows");
    assert_eq!(*run(&c, undo_sql(&cm)).last().unwrap(), 2);
    assert_eq!(marks(&c), "0,1", "the undo puts each row's old mark back");

    // Item 8 lost its race (a size was added): item 7's row update ran, then the revert.
    let c = db();
    c.execute_batch(
        "UPDATE media SET stripped = 1, variants_json = '[{\"key\":\"x\"}]' WHERE id = 8",
    )
    .unwrap();
    let changed = run(&c, commit_sql(&commit("r2", &items)));
    assert_eq!(
        changed[..3],
        [1, 0, 1],
        "row 7 moved, row 8 lost, row 7 reverted"
    );
    assert_eq!(
        marks(&c),
        "0,1",
        "a reverted batch leaves every mark as it was"
    );
}

/// A row of the same uploader with item 7's old hash and mark, as an upload of the same
/// bytes stores it while a commit holds item 7's hash cleared.
const SAME_BYTES: &str = "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, uploaded_by, created_at, sha256, stripped) VALUES \
     (20, 'media/s/heron.jpg', 'image/jpeg', 10, 64, 48, '[]', 1, 1, 'old', 0)";

/// Row 7 back on its old keys without its hash (row 20 holds it), row 8 with its own, row
/// 20 untouched: id, key, hash, mark, run.
const BACK_WITHOUT_HASH: &str =
    "7:media/r/heron.jpg:-:0:- 8:media/q/other.jpg:same:0:- 20:media/s/heron.jpg:old:0:-";

fn hash_rows(c: &Connection) -> String {
    one(
        c,
        "SELECT group_concat(id || ':' || r2_key || ':' || coalesce(sha256, '-') || ':' || stripped || ':' || coalesce(clean_run, '-'), ' ') \
         FROM (SELECT * FROM media WHERE id IN (7, 8, 20) ORDER BY id)",
    )
}

/// An upload of the same bytes lands between a commit and its undo: putting the old hash
/// back would fail the UNIQUE index and leave posts naming missing copies.
#[test]
fn an_undo_after_a_same_bytes_upload_goes_back_without_the_hash() {
    let c = db();
    let items = [heron(), other()];
    let cm = commit("r1", &items);
    run(&c, commit_sql(&cm));
    c.execute_batch(SAME_BYTES).unwrap();
    assert_eq!(*run(&c, undo_sql(&cm)).last().unwrap(), 2);
    assert_eq!(hash_rows(&c), BACK_WITHOUT_HASH);
}

/// The revert of a batch with a lost item (8: a size was added) while another row holds
/// item 7's old hash. A D1 batch is one transaction, so this stands in for a body whose old
/// hash another row holds by the time the batch runs.
#[test]
fn a_revert_after_a_same_bytes_upload_goes_back_without_the_hash() {
    let c = db();
    c.execute_batch("UPDATE media SET variants_json = '[{\"key\":\"x\"}]' WHERE id = 8")
        .unwrap();
    let items = [heron(), other()];
    let mut stmts = commit_sql(&commit("r2", &items));
    let rest = stmts.split_off(2);
    assert_eq!(run(&c, stmts), [1, 0], "row 7 moved, row 8 lost");
    c.execute_batch(SAME_BYTES).unwrap();
    assert_eq!(run(&c, rest)[0], 1, "row 7 reverted");
    assert_eq!(hash_rows(&c), BACK_WITHOUT_HASH);
}

/// The hash check in the statements that put rows back is an index lookup, not a scan.
#[test]
fn the_hash_check_of_rows_back_searches_the_index() {
    let c = db();
    let items = [heron()];
    let (sql, params) = rows_back(&commit("r", &items), "=");
    let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let plan: Vec<String> = st
        .query_map(params_from_iter(&params), |r| r.get::<_, String>(3))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    let plan = plan.join("\n");
    println!("{plan}");
    assert!(
        plan.contains("SEARCH o USING COVERING INDEX media_uploader_sha256")
            || plan.contains("SEARCH o USING INDEX media_uploader_sha256"),
        "{plan}"
    );
    assert!(!plan.contains("SCAN o"), "{plan}");
}

#[test]
fn a_size_added_after_staging_makes_the_commit_lose() {
    let c = db();
    let mut h = heron();
    h.trash = Vec::new();
    let items = [h];
    c.execute_batch(
        "UPDATE media SET variants_json = '[{\"key\":\"x\"},{\"key\":\"y\"}]' WHERE id = 7",
    )
    .unwrap();
    assert!(
        run(&c, commit_sql(&commit("r", &items)))
            .iter()
            .all(|n| *n == 0)
    );
    assert_eq!(
        one(&c, "SELECT r2_key FROM media WHERE id = 7"),
        "media/r/heron.jpg"
    );
}

/// Two items in one batch: one statement (one scan) per table renames both, a post naming
/// both moves its version once, and the trash gets every old key with its item.
#[test]
fn a_batch_renames_every_item_in_one_statement_per_table() {
    let c = db();
    c.execute_batch("UPDATE posts SET markdown = markdown || ' /media/8/other.jpg' WHERE id = 1;")
        .unwrap();
    let body = "/media/8/other.jpg and /media/7/heron.jpg";
    c.execute(csql::SEED_APPROVED, params![1, 1, "a", body, None::<&str>])
        .unwrap();
    let items = [heron(), other()];
    let stmts = commit_sql(&commit("b", &items));
    assert_eq!(
        stmts
            .iter()
            .filter(|s| s.0.starts_with("UPDATE posts "))
            .count(),
        1
    );
    let changed = run(&c, stmts);
    assert_eq!(&changed[..3], &[1, 1, 0], "both rows move, none goes back");
    assert_eq!(
        one(
            &c,
            "SELECT markdown || ' | ' || version FROM posts WHERE id = 1"
        ),
        "![x](/media/7/0123456789abcdef.jpg) /media/7/0123456789abcdef-480-bb.avif \
         /media/70/heron.jpg /media/8/fedcba9876543210.jpg | 2"
    );
    assert_eq!(
        one(&c, &csql::body_of(1)),
        "/media/8/fedcba9876543210.jpg and /media/7/0123456789abcdef.jpg"
    );
    assert_eq!(
        one(
            &c,
            "SELECT group_concat(key || ':' || media_id, ' ') FROM media_trash"
        ),
        "media/q/other.jpg:8 media/r/heron-480-aa.avif:7 media/r/heron.jpg:7"
    );
}

/// A batch of three whose middle item lost (a size was added since it was staged): the rows
/// of the other two go back in the same batch, to their old run too, and nothing else
/// changes for any of the three.
#[test]
fn a_batch_with_one_lost_item_changes_nothing_for_any() {
    let c = db();
    stores(&c);
    c.execute_batch(
        "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, uploaded_by, created_at, sha256, clean_run) VALUES \
           (9, 'media/z/third.png', 'image/png', 10, 64, 48, '[]', 1, 0, 'third', 'earlier'); \
         UPDATE posts SET markdown = markdown || ' /media/8/other.jpg /media/9/third.png' WHERE id = 2; \
         INSERT INTO revisions (post_id, title, markdown, created_at) VALUES (2, 't', '/media/9/third.png', 0); \
         UPDATE media SET variants_json = '[{\"key\":\"media/q/other-480-cc.avif\"}]' WHERE id = 8;",
    )
    .unwrap();
    c.execute(csql::APPEND_BODY, params![1, " /media/8/other.jpg"])
        .unwrap();
    let state = |c: &Connection| {
        format!(
            "{} {}",
            snapshot(c),
            one(
                c,
                "SELECT group_concat(coalesce(clean_run, '-')) FROM (SELECT clean_run FROM media ORDER BY id)"
            )
        )
    };
    let before = state(&c);
    let third = Item {
        id: 9,
        old_key: "media/z/third.png".into(),
        old_variants_json: "[]".into(),
        old_bytes: 10,
        old_sha256: Some("third".into()),
        old_run: Some("earlier".into()),
        old_stripped: false,
        new_key: "media-clean/t/1111111111111111.png".into(),
        bytes: 7,
        variants_json: "[]".into(),
        names: vec![("third.png".into(), "1111111111111111.png".into())],
        trash: vec!["media/z/third.png".into()],
    };
    let items = [heron(), other(), third];
    let changed = run(&c, commit_sql(&commit("batch", &items)));
    assert_eq!(&changed[..3], &[1, 0, 1], "7 and 9 moved, 8 lost");
    assert!(changed[4..].iter().all(|n| *n == 0), "{changed:?}");
    assert_eq!(state(&c), before);
}

#[test]
fn a_commit_stopped_after_any_statement_is_recovered() {
    let c0 = db();
    stores(&c0);
    let items = [heron(), other()];
    let cm = commit("r1", &items);
    let all = commit_sql(&cm);
    let rows = |c: &Connection| {
        one(
            c,
            "SELECT group_concat(id || ':' || r2_key || ':' || bytes || ':' || variants_json || ':' \
             || coalesce(sha256, '-') || ':' || stripped || ':' || coalesce(clean_run, '-'), ' ') \
             FROM (SELECT * FROM media WHERE id IN (7, 8) ORDER BY id)",
        )
    };
    let after = |c: &Connection| -> (i64, i64) {
        c.query_row(AFTER_SQL, ["cli-media-clean-r", "[7,8]", "r1"], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap()
    };
    for k in 0..=all.len() {
        let c = db();
        stores(&c);
        let (before, before_rows) = (texts(&c), rows(&c));
        run(&c, all[..k].to_vec());
        let (landed, held) = after(&c);
        assert_eq!(landed, i64::from(k == all.len()), "log row only at the end");
        // Nothing held: nothing else can have run, so the run need not write to know it.
        if held == 0 {
            assert_eq!(
                (texts(&c), rows(&c)),
                (before.clone(), before_rows.clone()),
                "k {k}"
            );
        }
        run(&c, recover_sql(&cm));
        assert_eq!(texts(&c), before, "after {k} statements");
        // Back without its hash: the commit cleared it, as an undo does.
        assert_eq!(rows(&c), before_rows, "after {k} statements");
        let again = texts(&c);
        assert!(run(&c, recover_sql(&cm)).iter().all(|n| *n == 0), "k {k}");
        assert_eq!(texts(&c), again);
        // And the rows can be committed again from there.
        assert_eq!(
            run(&c, commit_sql(&commit("r2", &items)))[..2],
            [1, 1],
            "k {k}"
        );
    }
    // A recovery that itself stopped partway is finished by sending it again.
    let full = recover_sql(&cm);
    for k in 0..full.len() {
        let c = db();
        stores(&c);
        let before = texts(&c);
        run(&c, all.clone());
        run(&c, full[..k].to_vec());
        run(&c, full.clone());
        assert_eq!(texts(&c), before, "recovery stopped after {k}");
    }
    drop(c0);
}

/// The trash insert binds `now` as text and the guard compares a count with text `?3`: both
/// CAST, so a text param still lands (without the CAST, `count(*) = '2'` is false in SQLite).
#[test]
fn text_params_still_pass_the_guard() {
    let c = db();
    let items = [heron(), other()];
    run(&c, commit_sql(&commit("r1", &items)));
    assert_eq!(
        one(
            &c,
            "SELECT group_concat(DISTINCT typeof(at) || at) FROM media_trash"
        ),
        "integer5"
    );
}

mod keys;
mod scale;
