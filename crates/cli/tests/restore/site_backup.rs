//! `blog restore --from-site-backup`: the weekly backup plugin's dump, read from R2, checked
//! against its manifest and restored. The dump is made here by hand as the spec of #658 says
//! the Worker writes it (`quote()` in SQL, a long value inserted empty then appended by
//! `UPDATE`, `-- reconcile` and one orphan cleanup per foreign key before the trailer), so this
//! test does not lean on the CLI's own dump code.

use super::{DB, FILE, code, message, mutating, ok, restore_with, set_up, write_file};
use crate::TempDir;
use crate::fake_cf::{Fake, Object};
use plumblog_auth::base64url::hex;
use plumblog_auth::sha256::sha256;
use plumblog_cli::migrations;
use plumblog_cli::restore::Options;
use plumblog_cli::text::Code;
use plumblog_model::sort_key::tag_sort_key;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

const BUCKET: &str = "plumblog-media";
pub(super) const RUN: &str = "20261206T030000Z";
const OLDER: &str = "20261129T030000Z";
const SAVED: &str = "backups/20261206T030000Z-plumblog.sql";
const MAX: usize = 100_000;
/// Bytes per part: small, so the tiny site still spans several parts.
const PART: usize = 40_000;
/// The plugin's dump carries no rows of these (spec, "File format").
const NO_ROWS: &[&str] = &[
    "sessions",
    "login_failures",
    "generated_keys",
    "two_step_challenges",
];
/// A link written after its post was deleted mid-dump: the cleanup removes it.
pub(super) const ORPHAN: &str =
    "INSERT INTO \"post_tags\"(\"post_id\",\"tag_id\",\"position\") VALUES(999,1,0);";

/// Users, tags, four posts (one far over D1's statement limit, with quotes and non-ASCII) and
/// their links, one search row, and a setting only the backup has. `excerpt_auto` is decided
/// and `sort_key` kept,
/// as the Worker does on save; `blog` fills them after migrations otherwise, which would differ.
pub(super) fn seed(fake: &Fake) {
    let mut long = String::new();
    for i in 0..15_000 {
        writeln!(long, "{i} it's \u{fc}").unwrap();
    }
    fake.exec(
        DB,
        &format!(
            "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) \
             VALUES (9, 'w', 'w', 'W', 'owner', 1, 1); \
             INSERT INTO tags (id, slug, name) VALUES (1, 'a', 'A'), (2, 'b', 'B'); \
             INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
             author_id, title, markdown, html, created_at, updated_at) VALUES \
             (1, 'post', 1, 'en', 'one', 'published', 10, 9, 'One', 'm', 'h', 10, 10), \
             (2, 'post', 2, 'en', 'two', 'published', 11, 9, 'Two''s', 'm', 'h', 11, 11), \
             (3, 'post', 3, 'en', 'three', 'draft', NULL, 9, 'Three', 'm', 'h', 12, 12), \
             (4, 'post', 4, 'en', 'long', 'published', 13, 9, 'Long', '{}', 'h', 13, 13); \
             INSERT INTO post_tags (post_id, tag_id) VALUES (1, 1), (1, 2), (2, 2), (4, 1); \
             INSERT INTO posts_fts (rowid, title, body) VALUES (1, 'One', 'm'); \
             UPDATE posts SET excerpt_auto = 0; \
             UPDATE tags SET sort_key = CASE id WHEN 1 THEN '{a}' ELSE '{b}' END; \
             INSERT INTO settings (key, value_json, updated_at) VALUES ('only_in_backup', '\"b\"', 1);",
            long.replace('\'', "''"),
            a = tag_sort_key("A"),
            b = tag_sort_key("B"),
        ),
    );
}

fn strings(conn: &Connection, sql: &str) -> Vec<String> {
    let mut st = conn.prepare(sql).unwrap();
    st.query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn q(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `''`-escaped literal text cut into pieces of at most `max` bytes, never inside a `''` pair
/// or a UTF-8 character.
fn pieces(inner: &str, max: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        let mut unit = c.to_string();
        if c == '\'' {
            unit.push(chars.next().unwrap());
        }
        if out.last().unwrap().len() + unit.len() > max {
            out.push(String::new());
        }
        out.last_mut().unwrap().push_str(&unit);
    }
    out
}

/// One table's rows as the plugin writes them; returns the count written.
fn rows(conn: &Connection, name: &str, create: &str, out: &mut String) -> u64 {
    let virt = create.starts_with("CREATE VIRTUAL TABLE");
    let rowid = !create.to_ascii_uppercase().contains("WITHOUT ROWID");
    let mut cols = strings(
        conn,
        &format!("SELECT name FROM pragma_table_info('{name}')"),
    );
    if virt {
        cols.insert(0, "rowid".into());
    }
    let quoted: Vec<String> = cols.iter().map(|c| format!("quote({})", q(c))).collect();
    let key = if rowid { "rowid" } else { "NULL" };
    let sql = format!("SELECT {key}, {} FROM {}", quoted.join(", "), q(name));
    let mut st = conn.prepare(&sql).unwrap();
    let mut it = st.query([]).unwrap();
    let names: Vec<String> = cols.iter().map(|c| q(c)).collect();
    let mut n = 0;
    while let Some(r) = it.next().unwrap() {
        let id: Option<i64> = r.get(0).unwrap();
        let mut vals: Vec<String> = (1..=cols.len()).map(|i| r.get(i).unwrap()).collect();
        let mut appends = Vec::new();
        if vals.iter().map(String::len).sum::<usize>() > MAX - 1000 {
            for (i, v) in vals.iter_mut().enumerate() {
                if v.len() > 1000 && v.starts_with('\'') {
                    appends.push((i, v[1..v.len() - 1].to_string()));
                    *v = "''".into();
                }
            }
        }
        let table = q(name);
        writeln!(
            out,
            "INSERT INTO {table}({}) VALUES({});",
            names.join(","),
            vals.join(",")
        )
        .unwrap();
        for (i, inner) in appends {
            let c = &names[i];
            for p in pieces(&inner, 30_000) {
                let id = id.unwrap();
                writeln!(
                    out,
                    "UPDATE {table} SET {c} = {c} || '{p}' WHERE rowid = {id};"
                )
                .unwrap();
            }
        }
        n += 1;
    }
    n
}

/// `-- reconcile`, then for every foreign key the delete of children whose parent is gone.
fn reconcile(conn: &Connection, tables: &[String], out: &mut String) {
    out.push_str("-- reconcile\n");
    for t in tables {
        let mut st = conn
            .prepare(&format!(
                "SELECT id, \"table\", \"from\", coalesce(\"to\", 'rowid') FROM pragma_foreign_key_list('{t}') ORDER BY id, seq"
            ))
            .unwrap();
        let mut keys: BTreeMap<i64, (String, Vec<String>, Vec<String>)> = BTreeMap::new();
        for r in st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
        {
            let (id, parent, from, to): (i64, String, String, String) = r.unwrap();
            let e = keys.entry(id).or_insert((parent, Vec::new(), Vec::new()));
            e.1.push(q(&from));
            e.2.push(q(&to));
        }
        for (parent, from, to) in keys.values() {
            let nulls: Vec<String> = from.iter().map(|c| format!("{c} IS NOT NULL")).collect();
            writeln!(
                out,
                "DELETE FROM {} WHERE {} AND ({}) NOT IN (SELECT {} FROM {});",
                q(t),
                nulls.join(" AND "),
                from.join(", "),
                to.join(", "),
                q(parent)
            )
            .unwrap();
        }
    }
}

/// The whole dump as the plugin's parts concatenate to, with `orphan` among the rows.
pub(super) fn plugin_dump(conn: &Connection, orphan: &str) -> String {
    let objs: Vec<(String, String, String)> = {
        let mut st = conn
            .prepare(
                "SELECT type, name, sql FROM sqlite_master WHERE sql IS NOT NULL AND name NOT \
                 LIKE 'sqlite_%' AND name NOT LIKE '_cf_%' ORDER BY rowid",
            )
            .unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .filter(|(_, n, _): &(String, String, String)| !n.starts_with("posts_fts_"))
            .collect()
    };
    let mut out = String::from(
        "-- plumblog database dump, format 1\n-- source: weekly-backup plugin\nPRAGMA defer_foreign_keys = true;\n",
    );
    let tables: Vec<&(String, String, String)> = objs.iter().filter(|o| o.0 == "table").collect();
    for (_, _, sql) in &tables {
        writeln!(out, "{sql};").unwrap();
    }
    let mut counts = String::new();
    for (_, name, sql) in &tables {
        let mut n = 0;
        if !NO_ROWS.contains(&name.as_str()) {
            n = rows(conn, name, sql, &mut out);
        }
        if name == "post_tags" && !orphan.is_empty() {
            writeln!(out, "{orphan}").unwrap();
            n += 1;
        }
        writeln!(counts, "-- rows {} {n}", q(name)).unwrap();
    }
    for (_, _, sql) in objs.iter().filter(|o| o.0 != "table") {
        writeln!(out, "{sql};").unwrap();
    }
    let names: Vec<String> = tables.iter().map(|t| t.1.clone()).collect();
    reconcile(conn, &names, &mut out);
    for s in strings(
        conn,
        "SELECT '-- sequence \"' || name || '\" ' || seq FROM sqlite_sequence",
    ) {
        writeln!(out, "{s}").unwrap();
    }
    out + &counts + "-- end of plumblog dump\n"
}

pub(super) fn put_object(fake: &Fake, key: &str, body: &str) {
    fake.state().objects.insert(
        format!("{BUCKET}/{key}"),
        Object {
            body: body.to_string(),
            etag: Some(crate::fake_cf::md5_hex(body.as_bytes())),
            bytes: None,
        },
    );
}

/// Cut at character boundaries near [`PART`] bytes.
fn split(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let mut at = PART.min(rest.len());
        while !rest.is_char_boundary(at) {
            at += 1;
        }
        parts.push(&rest[..at]);
        rest = &rest[at..];
    }
    parts
}

/// The manifest the plugin writes last, for `text` cut into `parts`.
fn manifest(run: &str, text: &str, parts: &[&str]) -> Value {
    let rows: BTreeMap<String, u64> = plumblog_cli::dump::counts(text)
        .unwrap()
        .into_iter()
        .collect();
    let seqs: BTreeMap<String, i64> = plumblog_cli::dump::sequence_marks(text)
        .into_iter()
        .collect();
    json!({
        "format": 1, "run": run, "site_id": "x", "started_at": 1, "finished_at": 2,
        "keep_applied": 4, "bytes": text.len(),
        "parts": parts.iter().enumerate().map(|(i, p)| json!({
            "name": format!("part-{:05}.sql", i + 1), "bytes": p.len(),
            "sha256": hex(&sha256(p.as_bytes())),
        })).collect::<Vec<_>>(),
        "rows": rows, "sequences": seqs, "verified": {"at": 3, "ok": true},
    })
}

/// Puts the run's parts and, unless `finished` is false, its manifest into the fake R2.
pub(super) fn upload(fake: &Fake, run: &str, text: &str, finished: bool) -> Value {
    let parts = split(text);
    for (i, p) in parts.iter().enumerate() {
        put_object(
            fake,
            &format!("_plumblog/backups/{run}/part-{:05}.sql", i + 1),
            p,
        );
    }
    let m = manifest(run, text, &parts);
    if finished {
        put_object(
            fake,
            &format!("_plumblog/backups/{run}/manifest.json"),
            &m.to_string(),
        );
    }
    m
}

fn site_opts(bundle: &Path, run: &str, yes: bool) -> Options {
    Options {
        yes,
        bundle: Some(bundle.to_path_buf()),
        from_site_backup: Some(run.into()),
        ..Options::default()
    }
}

/// Every row of every table (virtual tables with their rowid), sorted, by table.
fn snapshot(fake: &Fake) -> BTreeMap<String, Vec<String>> {
    let names = fake.sql(
        DB,
        "SELECT name, sql FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' \
         AND name NOT LIKE '_cf_%' AND name NOT LIKE 'posts_fts_%'",
    );
    names
        .iter()
        .map(|r| {
            let name = r["name"].as_str().unwrap();
            let virt = r["sql"].as_str().unwrap().starts_with("CREATE VIRTUAL");
            let cols = if virt { "rowid, *" } else { "*" };
            let mut rows: Vec<String> = fake
                .sql(DB, &format!("SELECT {cols} FROM {}", q(name)))
                .iter()
                .map(|row| Value::Object(row.clone()).to_string())
                .collect();
            rows.sort();
            (name.to_string(), rows)
        })
        .collect()
}

/// Tables the restore itself changes after the import: the version bump, its own log rows,
/// the credential reset (sessions, setup and device keys) and what a dump never carries.
const CHANGED_BY_RESTORE: &[&str] = &[
    "site",
    "system_log",
    "settings",
    "sessions",
    "login_failures",
    "generated_keys",
    "two_step_challenges",
];

/// The restored database holds exactly the source's rows, apart from what the restore itself
/// changes (checked loosely: nothing the backup lacks, nothing of it lost but reset keys).
fn assert_same(before: &BTreeMap<String, Vec<String>>, after: &BTreeMap<String, Vec<String>>) {
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        after.keys().collect::<Vec<_>>()
    );
    for (t, rows) in before {
        if !CHANGED_BY_RESTORE.contains(&t.as_str()) {
            assert_eq!(rows, &after[t], "table {t}");
        }
    }
    for r in &after["settings"] {
        assert!(
            before["settings"].contains(r),
            "a setting the backup lacks: {r}"
        );
    }
    for r in &before["system_log"] {
        assert!(after["system_log"].contains(r), "a log row lost: {r}");
    }
}

fn post_markdown(fake: &Fake, id: i64) -> String {
    fake.sql(DB, &format!("SELECT markdown FROM posts WHERE id = {id}"))[0]["markdown"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Files left in `backups/` (none are temp files).
pub(super) fn saved_files(dir: &TempDir) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir.0.join("backups")) else {
        return Vec::new();
    };
    let mut v: Vec<String> = rd
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn a_weekly_backup_restores_every_table_as_it_was() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    seed(&fake);
    let long = post_markdown(&fake, 4);
    let text = plugin_dump(&fake.state().sqlite[DB], ORPHAN);
    assert!(
        text.contains("SET \"markdown\" = \"markdown\" || '"),
        "a split row"
    );
    assert!(
        text.lines().all(|l| l.len() < MAX),
        "statements under D1's limit"
    );
    let m = upload(&fake, RUN, &text, true);
    assert!(m["parts"].as_array().unwrap().len() > 3);
    let before = snapshot(&fake);
    // The live site moves on: a post gone, a tag added, the backup's setting removed.
    fake.exec(
        DB,
        "DELETE FROM posts WHERE id = 2; INSERT INTO tags (id, slug, name) VALUES (7, 'n', 'N'); \
         DELETE FROM settings WHERE key = 'only_in_backup';",
    );

    // Without --yes: downloaded, checked, saved, the plan; the database untouched.
    let n = fake.requests().len();
    let r = restore_with(&fake, &dir, &site_opts(&bundle, "", false));
    assert_eq!(code(&r), Code::RestoreUnconfirmed, "{}", r.out);
    assert!(r.out.contains(RUN) && r.out.contains(SAVED), "{}", r.out);
    assert!(
        r.out.contains("2026-12-06T03:00:00Z"),
        "the backup's date: {}",
        r.out
    );
    assert!(!fake.requests()[n..].iter().any(mutating));
    assert_eq!(std::fs::read_to_string(dir.0.join(SAVED)).unwrap(), text);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.0.join(SAVED))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // With --yes: the same copy (already saved) is used, then restored.
    let r = restore_with(&fake, &dir, &site_opts(&bundle, RUN, true));
    ok(&r);
    assert!(r.out.contains("already holds"), "{}", r.out);
    assert!(
        r.out.contains("post_tags 5 -> 4"),
        "the orphan only warns: {}",
        r.out
    );
    assert_eq!(saved_files(&dir), [SAVED.trim_start_matches("backups/")]);
    let after = snapshot(&fake);
    assert_same(&before, &after);
    assert_eq!(
        post_markdown(&fake, 4),
        long,
        "the split row put back together"
    );
    assert!(
        fake.sql(DB, "SELECT 1 FROM post_tags WHERE post_id = 999")
            .is_empty()
    );
    assert!(
        after["settings"]
            .iter()
            .any(|r| r.contains("only_in_backup"))
    );
}

/// The leniency is the marker's: the same dump without `-- reconcile` keeps today's strict
/// check, so a file that lost rows is never waved through.
#[test]
fn without_the_reconcile_marker_a_shortfall_is_still_a_count_mismatch() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    seed(&fake);
    let text = plugin_dump(&fake.state().sqlite[DB], ORPHAN);
    write_file(&dir, &text.replace("\n-- reconcile\n", "\n"));
    let r = restore_with(&fake, &dir, &super::opts(&bundle, true));
    assert_eq!(code(&r), Code::RestoreCountMismatch, "{}", r.out);
    assert!(message(&r).contains("post_tags 5 -> 4"), "{}", message(&r));
    // With it, the same file restores, the shortfall a warning.
    write_file(&dir, &text);
    let r = restore_with(&fake, &dir, &super::opts(&bundle, true));
    ok(&r);
    assert!(r.out.contains("post_tags 5 -> 4"), "{}", r.out);
    assert!(Path::new(&dir.0.join(FILE)).exists());
    // The marker forgives only the tables its deletes target: a short parent still stops.
    fake.state().after_import = Some("DELETE FROM settings WHERE key = 'only_in_backup'".into());
    let r = restore_with(&fake, &dir, &super::opts(&bundle, true));
    assert_eq!(code(&r), Code::RestoreCountMismatch, "{}", r.out);
    assert!(message(&r).contains("settings"), "{}", message(&r));
}

/// Each damage the check finds: nothing saved, no call that changes anything.
#[test]
fn a_damaged_run_is_refused_before_anything_changes() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    seed(&fake);
    let text = plugin_dump(&fake.state().sqlite[DB], ORPHAN);
    let part = |i: usize| format!("{BUCKET}/_plumblog/backups/{RUN}/part-{i:05}.sql");
    let damage: Vec<(&str, Damage)> = vec![
        (
            "part-00002.sql",
            Box::new(move |f: &Fake| {
                // Same size, one byte changed: only the SHA-256 tells.
                let mut st = f.state();
                let o = st.objects.get_mut(&part(2)).unwrap();
                let mut b = o.body.clone().into_bytes();
                let i = b.iter().position(u8::is_ascii_digit).unwrap();
                b[i] = if b[i] == b'0' { b'1' } else { b'0' };
                o.body = String::from_utf8(b).unwrap();
            }),
        ),
        (
            "part-00003.sql",
            Box::new(|f: &Fake| {
                f.state()
                    .objects
                    .remove(&format!("{BUCKET}/_plumblog/backups/{RUN}/part-00003.sql"));
            }),
        ),
        (
            "post_tags 5 / 4",
            Box::new(|f: &Fake| edit_manifest(f, |m| m["rows"]["post_tags"] = json!(4))),
        ),
        (
            "verified",
            Box::new(|f: &Fake| edit_manifest(f, |m| m["verified"]["ok"] = json!(false))),
        ),
        (
            "parts add up",
            Box::new(|f: &Fake| edit_manifest(f, |m| m["bytes"] = json!(5))),
        ),
        (
            "format 2",
            Box::new(|f: &Fake| edit_manifest(f, |m| m["format"] = json!(2))),
        ),
        // A table in the file the manifest does not list, and one listed but not in the file.
        (
            "tags 2 / 0",
            Box::new(|f: &Fake| {
                edit_manifest(f, |m| {
                    m["rows"].as_object_mut().unwrap().remove("tags");
                });
            }),
        ),
        (
            "ghost 0 / 3",
            Box::new(|f: &Fake| edit_manifest(f, |m| m["rows"]["ghost"] = json!(3))),
        ),
        // A manifest claiming 10,000 parts of 16 MiB (160 GiB): refused at the first part,
        // never allocated up front.
        (
            "part-00001.sql",
            Box::new(|f: &Fake| {
                edit_manifest(f, |m| {
                    let part = 16 * 1024 * 1024_u64;
                    m["parts"] = (1..=10_000)
                        .map(|i| json!({"name": format!("part-{i:05}.sql"), "bytes": part, "sha256": "00"}))
                        .collect();
                    m["bytes"] = json!(part * 10_000);
                });
            }),
        ),
        (
            "manifest.json cannot be read",
            Box::new(|f: &Fake| {
                put_object(
                    f,
                    &format!("_plumblog/backups/{RUN}/manifest.json"),
                    "{not json",
                );
            }),
        ),
    ];
    for (said, damage) in damage {
        upload(&fake, RUN, &text, true);
        damage(&fake);
        let n = fake.requests().len();
        let r = restore_with(&fake, &dir, &site_opts(&bundle, "", true));
        assert_eq!(
            code(&r),
            Code::RestoreSiteBackupCorrupt,
            "{said}: {}",
            r.out
        );
        assert!(message(&r).contains(said), "{said}: {}", message(&r));
        assert!(!fake.requests()[n..].iter().any(mutating), "{said}");
        assert!(
            saved_files(&dir).is_empty(),
            "{said}: {:?}",
            saved_files(&dir)
        );
    }
    assert_eq!(post_markdown(&fake, 1), "m");
}

/// One way a run is damaged in R2.
type Damage = Box<dyn Fn(&Fake)>;

fn edit_manifest(fake: &Fake, edit: impl Fn(&mut Value)) {
    let key = format!("{BUCKET}/_plumblog/backups/{RUN}/manifest.json");
    let mut m: Value = serde_json::from_str(&fake.state().objects[&key].body).unwrap();
    edit(&mut m);
    put_object(
        fake,
        &format!("_plumblog/backups/{RUN}/manifest.json"),
        &m.to_string(),
    );
}

/// A run without its manifest (unfinished or failed) is never used; with none finished, or
/// none by the name given, the restore stops before any change.
#[test]
fn only_a_run_with_a_manifest_is_a_backup() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let r = restore_with(&fake, &dir, &site_opts(&bundle, "", true));
    assert_eq!(code(&r), Code::RestoreSiteBackupMissing, "{}", r.out);
    assert!(
        message(&r).contains("_plumblog/backups/"),
        "{}",
        message(&r)
    );

    seed(&fake);
    let text = plugin_dump(&fake.state().sqlite[DB], "");
    upload(&fake, OLDER, &text, true);
    upload(&fake, RUN, &text, false);
    let n = fake.requests().len();
    let r = restore_with(&fake, &dir, &site_opts(&bundle, RUN, true));
    assert_eq!(code(&r), Code::RestoreSiteBackupMissing, "{}", r.out);
    assert!(
        message(&r).contains(OLDER),
        "lists the finished runs: {}",
        message(&r)
    );
    assert!(!fake.requests()[n..].iter().any(mutating));
    let r = restore_with(&fake, &dir, &site_opts(&bundle, "../x", true));
    assert_eq!(code(&r), Code::RestoreSiteBackupMissing, "{}", r.out);

    // The newest finished one is the older run.
    let r = restore_with(&fake, &dir, &site_opts(&bundle, "", false));
    assert_eq!(code(&r), Code::RestoreUnconfirmed, "{}", r.out);
    assert_eq!(saved_files(&dir), [format!("{OLDER}-plumblog.sql")]);
}

/// A site with no content: the dump is schema, settings and migrations only.
#[test]
fn an_empty_sites_weekly_backup_restores() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let text = plugin_dump(&fake.state().sqlite[DB], "");
    upload(&fake, RUN, &text, true);
    let before = snapshot(&fake);
    fake.exec(DB, "INSERT INTO tags (id, slug, name) VALUES (7, 'n', 'N')");
    let r = restore_with(&fake, &dir, &site_opts(&bundle, "", true));
    ok(&r);
    assert!(
        !r.out.contains("post_tags"),
        "nothing reconciled: {}",
        r.out
    );
    assert_same(&before, &snapshot(&fake));
}

/// Every row of every table of `conn` (virtual tables with their rowid), sorted, by table.
fn table_rows(conn: &Connection) -> BTreeMap<String, Vec<String>> {
    let tables = strings(
        conn,
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' \
         AND name NOT LIKE '_cf_%' AND name NOT LIKE 'posts_fts_%'",
    );
    tables
        .into_iter()
        .map(|t| {
            let cols = if t == "posts_fts" { "rowid, *" } else { "*" };
            let mut stmt = conn
                .prepare(&format!("SELECT {cols} FROM {}", q(&t)))
                .unwrap();
            let n = stmt.column_count();
            let mut rows: Vec<String> = stmt
                .query_map([], |r| {
                    (0..n)
                        .map(|i| r.get::<_, rusqlite::types::Value>(i))
                        .collect::<Result<Vec<_>, _>>()
                })
                .unwrap()
                .map(|r| format!("{:?}", r.unwrap()))
                .collect();
            rows.sort();
            (t, rows)
        })
        .collect()
}

/// The files of `dir`, sorted.
fn files_in(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    v.sort();
    v
}

/// End to end: a copy the Worker's own job made (tools/worker-test/backup-dump.test.mjs writes
/// it with `BLESS=1`: a post added mid-dump, its tag link reconciled away), put in R2 as the
/// job left it and restored by the whole command; every table then holds what the copy imports
/// to, apart from what the restore itself changes.
#[test]
fn the_jobs_own_copy_restores_through_the_command() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/worker-test/fixtures/site-backup");
    // Flat (repo paths are lowercase): the manifest names the run.
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("manifest.json")).unwrap())
            .unwrap();
    let run = manifest["run"].as_str().unwrap().to_string();
    let mut text = String::new();
    for f in files_in(&root) {
        let name = f.file_name().unwrap().to_str().unwrap().to_string();
        let body = std::fs::read_to_string(&f).unwrap();
        put_object(&fake, &format!("_plumblog/backups/{run}/{name}"), &body);
        if name.starts_with("part-") {
            text.push_str(&body);
        }
    }
    assert!(
        text.contains("\n-- reconcile\n"),
        "the job's orphan cleanup"
    );
    let o = Options {
        allow_other_site: true,
        ..site_opts(&bundle, &run, true)
    };
    let r = restore_with(&fake, &dir, &o);
    ok(&r);
    assert!(
        r.out.contains("Fewer rows than the file in post_tags"),
        "the reconciled link only warns: {}",
        r.out
    );
    let copy = Connection::open_in_memory().unwrap();
    // One transaction, as D1 import runs it: keys are checked at the end.
    copy.execute_batch(&format!("BEGIN;\n{text}\nCOMMIT;"))
        .unwrap();
    let want = table_rows(&copy);
    let got = table_rows(&fake.state().sqlite[DB]);
    assert_eq!(
        want.keys().collect::<Vec<_>>(),
        got.keys().collect::<Vec<_>>()
    );
    // Derived tables the heal every restore runs rebuilds (crates/cli/src/listing.rs, the tag
    // counters): the copy's are as read, so they still hold the late post's listing row (no key
    // to `posts`) and count its reconciled tag link (the cleanup runs before the triggers
    // exist). The restore drops that row and counts one link fewer; nothing else differs.
    let healed = ["listing", "tag_listing", "listing_counts", "tag_counts"];
    // A migration newer than the plugin's copy is applied on top of it, and recorded.
    let recorded = &got["d1_migrations"];
    assert!(want["d1_migrations"].iter().all(|r| recorded.contains(r)));
    assert_eq!(recorded.len(), migrations::bundled().len());
    for (t, rows) in &want {
        let apart = t == "d1_migrations" || t == "plugins" || healed.contains(&t.as_str());
        if !CHANGED_BY_RESTORE.contains(&t.as_str()) && !apart {
            assert_eq!(rows, &got[t], "table {t}");
        }
    }
    let diff = |t: &str| {
        let gone = want[t].iter().filter(|r| !got[t].contains(r)).count();
        let added = got[t].iter().filter(|r| !want[t].contains(r)).count();
        (gone, added)
    };
    // 0055, newer than the copy, turns the bundled `lightbox` plugin on: its row alone is added.
    assert_eq!(diff("plugins"), (0, 1), "only the lightbox row added");
    assert!(
        got["plugins"]
            .iter()
            .any(|r| r.starts_with("[Text(\"lightbox\"), Integer(1),"))
    );
    assert_eq!(diff("listing"), (1, 0), "only the late post's row dropped");
    assert_eq!(diff("tag_listing").1, 0, "no listing row added");
    // Counters change in place: each changed one is a row gone and a row added. The late post
    // touched its language's, its author's and its tag's.
    for t in ["listing_counts", "tag_counts"] {
        let (gone, added) = diff(t);
        assert!(
            gone == added && gone <= 3,
            "{t}: {gone} rows gone, {added} added"
        );
    }
    let orphans = fake.sql(
        DB,
        "SELECT count(*) AS n FROM listing WHERE post_id NOT IN (SELECT id FROM posts)",
    );
    assert_eq!(orphans[0]["n"], 0);
    for r in &got["settings"] {
        assert!(
            want["settings"].contains(r),
            "a setting the copy lacks: {r}"
        );
    }
    assert!(want["posts"].len() > 1 && !want["post_tags"].is_empty());
}
