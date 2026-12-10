//! `blog restore` and migration 0042 (a post's tag order, sections): a backup from before it
//! restores with its links at position 0, in id order (what readers saw), and no section; a
//! backup from after it brings back the stored order and sections over a live site's changes.

use super::{DB, ok, opts, restore_with, save_backup, set_up};
use crate::deploy::write_migrations;
use crate::fake_cf::Fake;
use plumblog_cli::migrations;

/// Two published posts, tags 1..3; links inserted out of id order.
const SEED: &str = "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) \
     VALUES (9, 'w', 'w', 'W', 'owner', 1, 1); \
     INSERT INTO tags (id, slug, name) VALUES (1, 'a', 'A'), (2, 'b', 'B'), (3, 'c', 'C'); \
     INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
     author_id, title, markdown, html, created_at, updated_at) VALUES \
     (1, 'post', 1, 'en', 'one', 'published', 10, 9, 'One', 'm', 'h', 10, 10), \
     (2, 'post', 2, 'en', 'two', 'published', 11, 9, 'Two', 'm', 'h', 11, 11);";

/// `post: tag tag ...` in the order every read uses.
fn order(fake: &Fake) -> Vec<String> {
    fake.sql(
        DB,
        "SELECT post_id || ':' || group_concat(tag_id, ' ') AS o FROM (SELECT post_id, tag_id \
         FROM post_tags ORDER BY post_id, position, tag_id) GROUP BY post_id ORDER BY post_id",
    )
    .iter()
    .map(|r| r["o"].as_str().unwrap().to_owned())
    .collect()
}

fn sections(fake: &Fake) -> Vec<String> {
    fake.sql(
        DB,
        "SELECT id || '=' || section_order AS s FROM tags WHERE section_order IS NOT NULL \
         ORDER BY section_order, id",
    )
    .iter()
    .map(|r| r["s"].as_str().unwrap().to_owned())
    .collect()
}

#[test]
fn a_backup_from_before_0042_restores_in_id_order_with_no_section() {
    // The site starts before 0042; 0042 and every later migration come in the update.
    let mut old = migrations::bundled();
    let at = old
        .iter()
        .position(|m| m.name == "0042_tag_order.sql")
        .expect("0042_tag_order.sql is bundled");
    let newer = old.split_off(at);
    let (fake, dir, bundle) = set_up(&old);
    fake.exec(DB, SEED);
    fake.exec(
        DB,
        "INSERT INTO post_tags (post_id, tag_id) VALUES (1, 3), (1, 1), (1, 2), (2, 2);",
    );
    let text = save_backup(&fake, &dir);
    assert!(
        !text.contains("post_tags_order") && !text.contains("section_order"),
        "a backup from before 0042"
    );
    // The live site moved on to 0042 and a writer reordered and made a section.
    write_migrations(&bundle, &migrations::bundled());
    for m in &newer {
        fake.exec(DB, &m.sql);
        fake.exec(
            DB,
            &format!("INSERT INTO d1_migrations (name) VALUES ('{}')", m.name),
        );
    }
    fake.exec(
        DB,
        "UPDATE post_tags SET position = 4 - tag_id WHERE post_id = 1; \
         UPDATE tags SET section_order = 1 WHERE id = 2;",
    );
    assert_eq!(order(&fake), ["1:3 2 1", "2:2"]);
    ok(&restore_with(&fake, &dir, &opts(&bundle, true)));
    assert_eq!(
        order(&fake),
        ["1:1 2 3", "2:2"],
        "id order, as readers saw it"
    );
    assert!(sections(&fake).is_empty(), "no section");
    let set = &fake.sql(
        DB,
        "SELECT COUNT(*) AS n FROM post_tags WHERE position != 0",
    )[0];
    assert_eq!(
        set["n"].as_i64(),
        Some(0),
        "old links stay at 0 until saved"
    );
}

#[test]
fn a_backup_from_after_0042_brings_back_the_order_and_sections() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.exec(DB, SEED);
    fake.exec(
        DB,
        "INSERT INTO post_tags (post_id, tag_id, position) VALUES (1, 3, 1), (1, 1, 2), \
         (1, 2, 3), (2, 2, 1); \
         UPDATE tags SET section_order = 2 WHERE id = 3; \
         UPDATE tags SET section_order = 1 WHERE id = 1;",
    );
    let text = save_backup(&fake, &dir);
    assert!(text.contains("section_order"), "the dump names the column");
    fake.exec(
        DB,
        "UPDATE post_tags SET position = 4 - position WHERE post_id = 1; \
         UPDATE tags SET section_order = NULL;",
    );
    ok(&restore_with(&fake, &dir, &opts(&bundle, true)));
    assert_eq!(order(&fake), ["1:3 1 2", "2:2"]);
    assert_eq!(sections(&fake), ["1=1", "3=2"]);
}
