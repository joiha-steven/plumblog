//! Migration 0042 (a post's tag order) on real SQLite: old links stay at 0 in the order readers
//! saw, a reorder moves neither counts nor listings, and every read of a post's tags
//! comes out in its order through `post_tags_order`, with no sort.

use plumblog_store::ReaderFilter;
use rusqlite::Connection;

use super::post_save::NEW_POST_ID;
use super::posts::post_with_tag_names_sql;
use super::reader_sql as sql;
use super::tag_order::{MERGE_LINKS_SQL, save_tags_sql};

const MIGRATIONS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../migrations");
const ORDER: &str = "0042_tag_order.sql";

/// The files of `migrations/` before (`before = true`) or from 0042 on, in order.
fn files(before: bool) -> Vec<(String, String)> {
    let mut names: Vec<String> = std::fs::read_dir(MIGRATIONS)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| {
            std::path::Path::new(n)
                .extension()
                .is_some_and(|x| x == "sql")
                && (n.as_str() < ORDER) == before
        })
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|n| {
            let text = std::fs::read_to_string(format!("{MIGRATIONS}/{n}")).unwrap();
            (n, text)
        })
        .collect()
}

fn apply(c: &Connection, before: bool) {
    for (name, text) in files(before) {
        c.execute_batch(&text)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

/// 6 published posts (2 languages) and a draft, linked to tags 1..4 in a scrambled insert
/// order, on the schema before 0042.
fn old_db() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    apply(&c, true);
    c.execute_batch(
        "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) \
         VALUES (1, 'u', 'u', 'U', 'owner', 0, 0); \
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 7) \
         INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
         author_id, title, markdown, html, created_at, updated_at) \
         SELECT i, 'post', i, CASE WHEN i % 2 = 0 THEN 'vi' ELSE 'en' END, 's' || i, \
         CASE WHEN i = 7 THEN 'draft' ELSE 'published' END, \
         CASE WHEN i = 7 THEN NULL ELSE i END, 1, 't', 'm', 'h', i, i FROM n; \
         INSERT INTO tags (id, slug, name) VALUES (1, 'a', 'A'), (2, 'b', 'B'), (3, 'c', 'C'), \
         (4, 'd', 'D'); \
         INSERT INTO post_tags (post_id, tag_id) VALUES (1, 3), (1, 1), (1, 2), (2, 4), \
         (2, 2), (3, 1), (4, 4), (4, 3), (4, 2), (4, 1), (5, 2), (7, 3), (7, 1);",
    )
    .unwrap();
    c
}

fn new_db() -> Connection {
    let c = old_db();
    apply(&c, false);
    c
}

fn strings(c: &Connection, q: &str) -> Vec<String> {
    let mut st = c.prepare(q).unwrap();
    st.query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Every row of the tables a link's triggers write, as text, so a test can compare them.
fn derived(c: &Connection) -> Vec<String> {
    let mut all = Vec::new();
    for t in [
        "tag_counts",
        "tag_listing",
        "listing_counts",
        "listing_dirty",
        "listing",
    ] {
        let cols = strings(
            c,
            &format!("SELECT group_concat(name) FROM pragma_table_info('{t}')"),
        );
        all.extend(strings(
            c,
            &format!(
                "SELECT '{t} ' || json_array({}) FROM {t} ORDER BY 1",
                cols[0]
            ),
        ));
    }
    all
}

fn version(c: &Connection) -> i64 {
    c.query_row("SELECT content_version FROM site", [], |r| r.get(0))
        .unwrap()
}

/// `post: tag tag ...` by position, as every read orders.
fn order(c: &Connection) -> Vec<String> {
    strings(
        c,
        "SELECT post_id || ':' || group_concat(tag_id, ' ') FROM (SELECT post_id, tag_id \
         FROM post_tags ORDER BY post_id, position, tag_id) GROUP BY post_id ORDER BY post_id",
    )
}

/// Saves `tags` (a JSON array) as post `id`'s links, as a post save does.
fn save(c: &Connection, id: i64, tags: &str) -> usize {
    let sql = save_tags_sql("?1").replace("json_each(?)", "json_each(?2)");
    c.execute(&sql, rusqlite::params![id, tags]).unwrap()
}

#[test]
fn old_links_stay_at_0_in_id_order_until_their_post_is_saved() {
    let c = old_db();
    let before = derived(&c);
    let rows = c.total_changes();
    apply(&c, false);
    assert_eq!(
        strings(&c, "SELECT DISTINCT CAST(position AS TEXT) FROM post_tags"),
        ["0"],
        "no link written"
    );
    assert_eq!(derived(&c), before, "counts and listings untouched");
    assert_eq!(
        order(&c).join(", "),
        "1:1 2 3, 2:2 4, 3:1, 4:1 2 3 4, 5:2, 7:1 3",
        "the id order readers saw"
    );
    // The primary section of an unsaved old post is its lowest tag id, as before the migration.
    assert!(
        order(&c).iter().all(|row| {
            let (_, ids) = row.split_once(':').unwrap();
            let ids: Vec<i64> = ids.split(' ').map(|i| i.parse().unwrap()).collect();
            ids[0] == *ids.iter().min().unwrap()
        }),
        "the first tag of an old post is its lowest id"
    );
    // The migration's own rows: the site row of its trigger changes, never a link.
    assert!(c.total_changes() - rows < 10, "the migration rewrote rows");
    save(&c, 4, "[3,1,4,2]");
    assert_eq!(
        strings(
            &c,
            "SELECT tag_id || '@' || position FROM post_tags WHERE post_id = 4 \
             ORDER BY position"
        )
        .join(" "),
        "3@1 1@2 4@3 2@4",
        "a post saved after the migration gets 1..n"
    );
}

#[test]
fn a_reorder_moves_the_version_but_no_count_listing_or_dirty_row() {
    let c = new_db();
    // A frozen language: link triggers would mark the group dirty (0022).
    c.execute_batch("INSERT INTO listing_frozen (lang) VALUES ('en')")
        .unwrap();
    let before = derived(&c);
    save(&c, 1, "[1,2,3]");
    let v = version(&c);
    let rows = c.total_changes();
    let n = save(&c, 1, "[3,1,2]");
    assert_eq!(n, 3, "1, 2, 3 at 2, 3, 1: every link moved");
    // A count or listing trigger rewriting its rows to the same values would still write.
    assert_eq!(
        c.total_changes() - rows,
        4,
        "the 3 links and the site row, no trigger write besides"
    );
    assert_eq!(order(&c)[0], "1:3 1 2");
    assert_eq!(derived(&c), before, "no count, listing or dirty row");
    assert_eq!(version(&c), v + 1, "a published post's reorder bumps once");
    let v = version(&c);
    save(&c, 7, "[3,1]");
    assert_eq!(order(&c)[5], "7:3 1");
    assert_eq!(version(&c), v, "a draft's reorder does not");
    assert_eq!(save(&c, 1, "[3,1,2]"), 0, "the same order writes nothing");
    // A link written by a Worker from before 0042 (position 0) sorts by id among equals.
    save(&c, 3, "[1]");
    c.execute_batch("INSERT INTO post_tags (post_id, tag_id) VALUES (3, 4), (3, 2)")
        .unwrap();
    assert_eq!(order(&c)[2], "3:2 4 1");
}

#[test]
fn a_merge_takes_the_merged_tags_place() {
    let c = new_db();
    save(&c, 1, "[1,2,3]");
    save(&c, 4, "[1,2,3,4]");
    // Post 1: [1, 2, 3], no 4: 4 takes 2's place. Post 4: [1, 2, 3, 4]: keeps 4 where it was.
    c.execute(MERGE_LINKS_SQL, rusqlite::params![2, 4]).unwrap();
    c.execute("DELETE FROM tags WHERE id = 2", []).unwrap();
    let got = order(&c);
    assert_eq!(got[0], "1:1 4 3");
    assert_eq!(got[3], "4:1 3 4");
}

fn plan(c: &Connection, q: &str) -> String {
    let q = format!("EXPLAIN QUERY PLAN {q}");
    let mut st = c.prepare(&q).unwrap();
    let n = st.parameter_count();
    let args: Vec<rusqlite::types::Value> = (0..n).map(|_| rusqlite::types::Value::Null).collect();
    st.query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(3))
        .unwrap()
        .map(Result::unwrap)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The reads that return a post's tags, and the writes of 0042.
fn queries() -> Vec<(&'static str, String)> {
    let lang = sql::listing_from(ReaderFilter::Lang("en")).unwrap();
    let home = sql::grouped(ReaderFilter::Home("en")).unwrap().rows;
    vec![
        ("post page", sql::post()),
        ("home rows", home),
        ("language rows", sql::rows(&lang)),
        ("feed", sql::feed()),
        ("related", sql::related()),
        ("editor", post_with_tag_names_sql()),
        (
            "get_post",
            format!(
                "SELECT {} FROM posts p WHERE p.id = ?",
                super::posts::POST_COLS
            ),
        ),
    ]
}

#[test]
fn every_tag_read_walks_post_tags_order_without_a_sort() {
    let c = new_db();
    for (name, q) in queries() {
        let p = plan(&c, &q);
        assert!(
            p.contains("post_tags_order"),
            "{name}: not on post_tags_order:\n{p}"
        );
        // Related posts rank their candidates (GROUP BY, ORDER BY): sorts of its own.
        let sorts = if name == "related" { 2 } else { 0 };
        assert_eq!(
            p.matches("TEMP B-TREE").count(),
            sorts,
            "{name}: a sort:\n{p}"
        );
        assert!(
            !p.contains("SCAN post_tags"),
            "{name}: a scan of every link:\n{p}"
        );
    }
    // The index is what spares the sort: without it the same reads sort each post's tags.
    c.execute_batch("DROP INDEX post_tags_order").unwrap();
    assert!(plan(&c, &sql::post()).contains("TEMP B-TREE"));
}

#[test]
fn the_writes_seek_their_keys() {
    let c = new_db();
    let save = plan(&c, &save_tags_sql(NEW_POST_ID));
    assert!(
        save.contains("posts_lang_slug") || save.contains("USING INDEX"),
        "{save}"
    );
    assert!(!save.contains("SCAN post_tags"), "{save}");
    let merge = plan(&c, MERGE_LINKS_SQL);
    // Not covering (position is not in post_tags_tag): one primary-key read per moved link.
    assert!(
        merge.contains("SEARCH post_tags USING INDEX post_tags_tag (tag_id=?)"),
        "{merge}"
    );
}

#[test]
fn reads_return_the_post_order() {
    let c = new_db();
    save(&c, 1, "[3,2,1]");
    let tags: String = c
        .query_row(
            &format!(
                "SELECT {} FROM posts p WHERE p.id = 1",
                super::tag_order::READER_TAGS_COL
            ),
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(tags, r#"[[3,"c","C"],[2,"b","B"],[1,"a","A"]]"#);
    let names: String = c
        .query_row(
            &format!(
                "SELECT {} FROM posts p WHERE p.id = 1",
                super::tag_order::TAG_NAMES_COL
            ),
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        names,
        r#"[{"id":3,"name":"C"},{"id":2,"name":"B"},{"id":1,"name":"A"}]"#
    );
    let list: String = c
        .query_row(
            concat!(
                "SELECT ",
                super::tag_order::tag_ids_col!(),
                " FROM posts p WHERE p.id = 1"
            ),
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(list, "3,2,1");
}
