//! `blog restore` on a site whose Worker made its own keys (`generated_keys`, a Deploy to
//! Cloudflare install before any `blog deploy`): a dump never holds those rows and the import
//! drops every table, so the restore carries them across, with the same values, never shown.

use super::{DB, load, ok, opts, restore_with, save_backup, set_up};
use crate::deploy::write_migrations;
use crate::fake_cf::Fake;
use plumblog_cli::migrations;

const WEBHOOK: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
const LIMIT: &str = "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";
const ROWS: &str = "SELECT name, value, created_at FROM generated_keys ORDER BY name";

fn insert_keys(fake: &Fake) {
    fake.exec(
        DB,
        &format!(
            "INSERT INTO generated_keys (name, value, created_at) VALUES \
             ('WEBHOOK_KEY', '{WEBHOOK}', 11), ('LIMIT_KEY', '{LIMIT}', 12)"
        ),
    );
}

fn rows(fake: &Fake) -> Vec<(String, String, i64)> {
    fake.sql(DB, ROWS)
        .iter()
        .map(|r| {
            (
                r["name"].as_str().unwrap().to_string(),
                r["value"].as_str().unwrap().to_string(),
                r["created_at"].as_i64().unwrap(),
            )
        })
        .collect()
}

fn expected() -> Vec<(String, String, i64)> {
    vec![
        ("LIMIT_KEY".into(), LIMIT.into(), 12),
        ("WEBHOOK_KEY".into(), WEBHOOK.into(), 11),
    ]
}

#[test]
fn a_restore_keeps_the_generated_keys_and_never_shows_them() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    // Rows made after the backup, as a `blog backup` never holds them anyway.
    let text = save_backup(&fake, &dir);
    insert_keys(&fake);
    assert!(!text.contains(WEBHOOK) && !text.contains(LIMIT));
    let r = restore_with(&fake, &dir, &opts(&bundle, true));
    ok(&r);
    assert_eq!(rows(&fake), expected(), "the keys survive the import");
    assert!(
        !r.out.contains(WEBHOOK) && !r.out.contains(LIMIT),
        "{}",
        r.out
    );
    assert!(
        !format!("{:?}", load(&dir)).contains(WEBHOOK),
        "no key in state"
    );
}

#[test]
fn a_restore_of_a_backup_from_before_the_table_keeps_the_keys_too() {
    // The backup predates the keys table; the live site has it and every later migration.
    let all = migrations::bundled();
    let at = all
        .iter()
        .position(|m| m.name == "0035_generated_keys.sql")
        .expect("the keys migration");
    let (old, newer) = all.split_at(at);
    let (fake, dir, bundle) = set_up(old);
    save_backup(&fake, &dir);
    write_migrations(&bundle, &all);
    for m in newer {
        fake.exec(DB, &m.sql);
        fake.exec(
            DB,
            &format!("INSERT INTO d1_migrations (name) VALUES ('{}')", m.name),
        );
    }
    insert_keys(&fake);
    let r = restore_with(&fake, &dir, &opts(&bundle, true));
    ok(&r);
    assert_eq!(rows(&fake), expected());
    assert_eq!(
        load(&dir).migrations.applied,
        migrations::bundled()
            .into_iter()
            .map(|m| m.name)
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_restore_without_generated_keys_adds_nothing() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    save_backup(&fake, &dir);
    ok(&restore_with(&fake, &dir, &opts(&bundle, true)));
    assert!(rows(&fake).is_empty());
}
