//! Migration 0054: translations made posts before #897 take their group's first row's kind.

use super::plan::statements;
use super::rule::{db_until, migration_sql};
use rusqlite::Connection;

const NAME: &str = "0054_translation_kind.sql";

fn kinds(db: &Connection) -> Vec<(i64, String)> {
    let mut q = db
        .prepare("SELECT id, kind FROM posts ORDER BY id")
        .unwrap();
    q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn a_translation_takes_its_first_rows_kind_and_nothing_else_changes() {
    let db = db_until(Some(NAME));
    db.execute_batch(
        "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at)
           VALUES (1, 'a', 'a', 'A', 'owner', 0, 0);",
    )
    .unwrap();
    // (id, kind, group, lang): a page wrongly translated as a post (2), a right one (3), a post
    // made a page's kind (5), and a group whose first row is gone (7).
    for (id, kind, group, lang) in [
        (1, "page", 1, "en"),
        (2, "post", 1, "vi"),
        (3, "page", 1, "fr"),
        (4, "post", 4, "en"),
        (5, "page", 4, "vi"),
        (6, "post", 6, "en"),
        (7, "post", 99, "vi"),
    ] {
        db.execute(
            "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at,
               author_id, title, markdown, html, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 's' || ?1, 'published', 1, 1, 't', 'm', 'h', 1, 1)",
            rusqlite::params![id, kind, group, lang],
        )
        .unwrap();
    }
    let sql = migration_sql(NAME);
    let update = &statements(&sql)[0];
    assert_eq!(db.execute(update, []).unwrap(), 2);
    let want = ["page", "page", "page", "post", "post", "post", "post"];
    assert_eq!(
        kinds(&db),
        (1..).zip(want.map(str::to_owned)).collect::<Vec<_>>()
    );
    assert_eq!(
        db.execute(update, []).unwrap(),
        0,
        "a second run writes nothing"
    );
}

#[test]
fn the_first_row_is_found_by_id() {
    let db = db_until(None);
    let update = statements(&migration_sql(NAME)).remove(0);
    let mut q = db.prepare(&format!("EXPLAIN QUERY PLAN {update}")).unwrap();
    let plan: Vec<String> = q
        .query_map([], |r| r.get(3))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let lookups: Vec<_> = plan.iter().filter(|l| l.contains(" r ")).collect();
    assert!(!lookups.is_empty(), "{plan:?}");
    for l in lookups {
        assert!(l.contains("INTEGER PRIMARY KEY"), "{plan:?}");
    }
}
