//! What migration 0019 adds to each write, as SQLite counts changed rows (`total_changes`, rows
//! the triggers write included; index entries are not rows here, D1 bills them too:
//! `tools/worker-test/listing-cost.test.mjs` has D1's own numbers). Each write runs on two copies
//! of the same 2,000-post, 3-language site: with the 0019 triggers and with them dropped (the
//! schema before 0019). Printed as a table:
//! `cargo test -p plumblog-cli --test cloudflare listing::cost -- --nocapture`

use super::rule::{base, db_until};
use super::site_of;
use rusqlite::Connection;
use std::time::Instant;

fn site(with_0019: bool) -> Connection {
    let conn = db_until(None);
    base(&conn);
    conn.execute_batch(
        "INSERT INTO settings (key, value_json, updated_at) \
         VALUES ('site_languages', '[\"en\",\"vi\",\"fr\"]', 0), ('multilang', '\"by_lang\"', 0) \
         ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json; \
         DELETE FROM users WHERE id > 1; DELETE FROM tags; DELETE FROM series;",
    )
    .unwrap();
    site_of(|s| conn.execute_batch(s).unwrap(), 2_000);
    if !with_0019 {
        let names: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'listing\\_%' ESCAPE '\\'")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            names.len(),
            plumblog_cli::listing::TRIGGERS.len() + plumblog_cli::listing::DIRTY_TRIGGERS.len()
        );
        for n in names {
            conn.execute_batch(&format!("DROP TRIGGER {n}")).unwrap();
        }
        // Empty, so the merge's two listing statements find nothing, as before 0019.
        conn.execute_batch(
            "DELETE FROM tag_listing; DELETE FROM listing; DELETE FROM listing_counts;",
        )
        .unwrap();
    }
    conn
}

/// Changed rows and wall time of `sql`.
fn cost(conn: &Connection, sql: &str) -> (i64, u128) {
    let before = conn.total_changes();
    let t = Instant::now();
    conn.execute_batch(sql).unwrap();
    (
        i64::try_from(conn.total_changes()).unwrap() - i64::try_from(before).unwrap(),
        t.elapsed().as_millis(),
    )
}

/// The app's save of post `id` (every column set) with `tags`, as `post_save.rs` sends it.
fn save(id: i64, status: &str, title: &str, tags: &str, series: &str) -> String {
    format!(
        "UPDATE posts SET kind = 'post', lang = 'en', slug = 'w{id}', status = '{status}', \
           trashed_from = NULL, published_at = 5000, author_id = 900, title = '{title}', \
           markdown = 'm', html = 'h', pinned = 0, series_id = {series}, series_position = 1, \
           updated_at = 1, version = version + 1 WHERE id = {id}; \
         DELETE FROM post_tags WHERE post_id = {id} \
           AND tag_id NOT IN (SELECT value FROM json_each('{tags}')); \
         INSERT INTO post_tags (post_id, tag_id) SELECT DISTINCT {id}, value \
           FROM json_each('{tags}') WHERE true ON CONFLICT (post_id, tag_id) DO NOTHING;"
    )
}

/// A draft in a group of its own, so once published it represents all three languages.
fn draft(id: i64, tags: &str) -> String {
    format!(
        "INSERT INTO posts (id, kind, translation_group, lang, slug, status, author_id, title, \
           markdown, html, created_at, updated_at) VALUES ({id}, 'post', {id}, 'en', 'w{id}', \
           'draft', 900, 't', 'm', 'h', 1, 1); \
         INSERT INTO post_tags (post_id, tag_id) SELECT {id}, value FROM json_each('{tags}');"
    )
}

const FIVE: &str = "[1,2,3,4,5]";
const TEN: &str = "[1,2,3,4,5,6,7,8,9,10]";

/// The tag merge of `merge_tags` (crates/worker/src/d1/taxonomy.rs, the same statements; on the
/// schema without 0019 its two listing statements write nothing), tag 51 (on every post) into
/// 52 (on every 5th), without its redirect rows.
const MERGE: &str = "\
    UPDATE posts SET version = version + 1 \
      WHERE id IN (SELECT post_id FROM post_tags WHERE tag_id = 51); \
    UPDATE tag_listing SET tag_id = 52 WHERE tag_id = 51 AND lang IN \
      (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0) \
      AND NOT EXISTS (SELECT 1 FROM tag_listing t WHERE t.grp = tag_listing.grp \
      AND t.lang = tag_listing.lang AND t.tag_id = 52); \
    INSERT INTO listing_counts (kind, lang, key_id, entries, native) \
      SELECT 'tag', c.lang, 52, \
      (SELECT COUNT(*) FROM tag_listing t WHERE t.lang = c.lang AND t.tag_id = 52), \
      (SELECT COALESCE(SUM(t.native), 0) FROM tag_listing t WHERE t.lang = c.lang AND t.tag_id = 52) \
      FROM listing_counts c WHERE c.kind = 'home' AND c.key_id = 0 \
      AND EXISTS (SELECT 1 FROM tag_listing t WHERE t.lang = c.lang AND t.tag_id = 52) \
      ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = excluded.entries, \
      native = excluded.native \
      WHERE entries IS NOT excluded.entries OR native IS NOT excluded.native; \
    INSERT OR IGNORE INTO post_tags (post_id, tag_id) \
      SELECT post_id, 52 FROM post_tags WHERE tag_id = 51; \
    DELETE FROM tags WHERE id = 51;";
const MERGE_SEED: &str = "\
    INSERT INTO tags (id, slug, name) VALUES (51, 'm1', 'M1'), (52, 'm2', 'M2'); \
    INSERT INTO post_tags (post_id, tag_id) SELECT id, 51 FROM posts WHERE id <= 2000; \
    INSERT INTO post_tags (post_id, tag_id) SELECT id, 52 FROM posts WHERE id <= 2000 AND id % 5 = 0;";

struct Row {
    what: &'static str,
    before: (i64, u128),
    after: (i64, u128),
}

/// Runs the same steps on both copies.
/// The writes, and of the site as the flips found it (no post changes between them) the `en`
/// fallback rows off wants: listing rows and their tag rows (migration 0028).
fn compare() -> (Vec<Row>, i64, i64) {
    let steps: Vec<(&'static str, String)> = vec![
        ("create a draft with 5 tags", draft(5001, FIVE)),
        ("draft autosave (title, body)", save(5001, "draft", "autosaved", FIVE, "NULL")),
        ("publish that draft, 5 tags + series", save(5001, "published", "t", FIVE, "2")),
        ("re-save, nothing changed", save(5001, "published", "t", FIVE, "2")),
        ("title and body edit", save(5001, "published", "new title", FIVE, "2")),
        ("re-save with one tag swapped", save(5001, "published", "new title", "[1,2,3,4,6]", "2")),
        ("trash", "UPDATE posts SET trashed_from = status, status = 'trashed' WHERE id = 5001;".into()),
        ("draft with 10 tags", draft(5002, TEN)),
        ("publish, 10 tags + series (worst case)", save(5002, "published", "t", TEN, "2")),
        ("unpublish it", save(5002, "draft", "t", TEN, "2")),
        ("tag merge setup", MERGE_SEED.into()),
        ("tag merge, 2,000 posts", MERGE.into()),
        (
            "languages 3 -> 2",
            "UPDATE settings SET value_json = '[\"en\",\"vi\"]' WHERE key = 'site_languages';".into(),
        ),
        (
            "languages 2 -> 3",
            "UPDATE settings SET value_json = '[\"en\",\"vi\",\"fr\"]' WHERE key = 'site_languages';"
                .into(),
        ),
        (
            "multilang by_lang -> off",
            "UPDATE settings SET value_json = '\"off\"' WHERE key = 'multilang';".into(),
        ),
        (
            "site_languages edit while off",
            "UPDATE settings SET value_json = '[\"en\",\"de\"]' WHERE key = 'site_languages';"
                .into(),
        ),
        (
            "multilang off -> by_lang",
            "UPDATE settings SET value_json = '[\"en\",\"vi\",\"fr\"]' \
             WHERE key = 'site_languages'; \
             UPDATE settings SET value_json = '\"by_lang\"' WHERE key = 'multilang';"
                .into(),
        ),
        ("settings save, languages unchanged",
            "INSERT INTO settings (key, value_json, updated_at) VALUES ('site_languages', \
             '[\"en\",\"vi\",\"fr\"]', 9) ON CONFLICT (key) DO UPDATE SET \
             value_json = excluded.value_json, updated_at = excluded.updated_at;".into()),
    ];
    let (with, without) = (site(true), site(false));
    let rows = steps
        .iter()
        .map(|(what, sql)| Row {
            what,
            before: cost(&without, sql),
            after: cost(&with, sql),
        })
        .collect();
    assert_eq!(
        super::rule::drift(&with, &["en", "vi", "fr"].map(str::to_owned)),
        Vec::<String>::new()
    );
    let fallbacks = |count: &str| -> i64 {
        with.query_row(
            &format!(
                "SELECT {count} FROM posts p WHERE p.status = 'published' AND p.kind = 'post' \
                 AND p.id = (SELECT MIN(o.id) FROM posts o WHERE o.translation_group = \
                   p.translation_group AND o.status = 'published' AND o.kind = 'post') \
                 AND NOT EXISTS (SELECT 1 FROM posts o WHERE o.translation_group = \
                   p.translation_group AND o.lang = 'en' AND o.status = 'published' \
                   AND o.kind = 'post')"
            ),
            [],
            |r| r.get(0),
        )
        .unwrap()
    };
    let rows_ = fallbacks("COUNT(*)");
    let tags =
        fallbacks("COALESCE(SUM((SELECT COUNT(*) FROM post_tags t WHERE t.post_id = p.id)), 0)");
    (rows, rows_, tags)
}

#[test]
fn listing_write_costs() {
    let (rows, fb_rows, fb_tags) = compare();
    println!(
        "{:<40} {:>10} {:>10} {:>8}",
        "write (2,000 posts, 3 languages)", "before", "0019", "ms"
    );
    for r in &rows {
        println!(
            "{:<40} {:>10} {:>10} {:>8}",
            r.what, r.before.0, r.after.0, r.after.1
        );
    }
    let get = |w: &str| rows.iter().find(|r| r.what == w).unwrap();
    let extra = |w: &str| get(w).after.0 - get(w).before.0;
    // Writes that change no listing add nothing.
    for w in [
        "draft autosave (title, body)",
        "re-save, nothing changed",
        "title and body edit",
        "settings save, languages unchanged",
        "create a draft with 5 tags",
    ] {
        assert_eq!(extra(w), 0, "{w}");
    }
    // While off, the stored language list is only kept: editing it changes no listing row.
    assert_eq!(extra("site_languages edit while off"), 0);
    // PM bound: a post's publish, unpublish or trash changes at most languages x (1 + tags)
    // listing rows, plus one counter row per listing row and key (home, author, series, tag).
    for (w, tags) in [
        ("publish, 10 tags + series (worst case)", 10),
        ("unpublish it", 10),
        ("publish that draft, 5 tags + series", 5),
        ("trash", 5),
    ] {
        let listing = 3 * (1 + tags);
        let counters = 3 * (3 + tags);
        assert!(
            extra(w) <= listing + counters,
            "{w}: {} > {}",
            extra(w),
            listing + counters
        );
    }
    // A flip freezes (off) and thaws (on) vi and fr: their rows stay, so with no post changed
    // in between it writes the two frozen marks, their run rows (0022) and the dirty set's run
    // row, each way, and en's mark (0028). Since 0028 off also builds en's fallback rows and
    // by_lang deletes them: per listing row itself, its home, author and series counters, per
    // tag row itself and its counter.
    let fallbacks = 4 * fb_rows + 2 * fb_tags;
    println!("en fallbacks: {fb_rows} listing rows, {fb_tags} tag rows");
    assert!(fb_rows > 0, "the site has groups with no en post");
    for w in ["multilang by_lang -> off", "multilang off -> by_lang"] {
        assert!(
            extra(w) >= fb_rows + fb_tags && extra(w) <= 6 + fallbacks,
            "{w}: {} not in {}..={}",
            extra(w),
            fb_rows + fb_tags,
            6 + fallbacks
        );
    }
    // Times are printed, not asserted (machine-dependent; `scripts/perf` never gates either).
}
