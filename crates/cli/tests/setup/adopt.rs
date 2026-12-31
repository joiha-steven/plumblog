//! Taking over a blog made with the Deploy to Cloudflare button (`blog setup --adopt`): no
//! marker, no `CF_*`, a database and a bucket the owner renamed in the button's form, keys the
//! Worker made in D1, and an empty folder on this computer. And, for every blog: what the
//! Worker is bound to wins over any lookup by name.

use super::{ALL, GOOD, Ran, TempDir, changes, code_in, fresh, ok, run, site};
use crate::fake_cf::{Failure, Fake, Script, State, Version, Widget};
use plumblog_cli::setup::{self, Options, adoptable_name, ask_adopt};
use plumblog_cli::text::Code;
use plumblog_cli::{migrations, state};
use serde_json::{Value, json};
use std::io::Write;

const DB: &str = "db-button";
pub(crate) const WEBHOOK: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
pub(crate) const LIMIT: &str = "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";

/// A D1 with the bundled migrations up to `last`, as the button's deploy command leaves it.
fn database(last: &str) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE d1_migrations(id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT UNIQUE, \
         applied_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP NOT NULL);",
    )
    .unwrap();
    for m in migrations::bundled() {
        if m.name.as_str() <= last {
            conn.execute_batch(&m.sql).unwrap();
            conn.execute("INSERT INTO d1_migrations (name) VALUES (?1)", [&m.name])
                .unwrap();
        }
    }
    conn
}

/// The Worker `worker` as the button leaves it, bound to D1 `my-notes` and R2 `my-pictures`,
/// claimed by `ann`, with one post and the settings `settings`.
fn button_at(worker: &str, marker: Option<&str>, last: &str, settings: &[(&str, &str)]) -> State {
    let mut st = site(ALL);
    let conn = database(last);
    conn.execute_batch(
        "INSERT INTO users (login, slug, display_name, role, password_hash, created_at, \
         updated_at) VALUES ('ann', 'ann', 'Ann', 'owner', 'x', 1, 1); \
         INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, \
         author_id, title, markdown, html, created_at, updated_at) VALUES ('post', 1, 'en', \
         'hello', 'published', 1, 1, 'Hello', 'Hi there', '<p>Hi there</p>', 1, 1);",
    )
    .unwrap();
    for (k, v) in [("WEBHOOK_KEY", WEBHOOK), ("LIMIT_KEY", LIMIT)] {
        conn.execute(
            "INSERT INTO generated_keys (name, value, created_at) VALUES (?1, ?2, 1)",
            [k, v],
        )
        .unwrap();
    }
    for (k, v) in settings {
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES (?1, ?2, 1)",
            [k, v],
        )
        .unwrap();
    }
    st.sqlite.insert(DB.into(), conn);
    st.d1.push(json!({"uuid": DB, "name": "my-notes"}));
    st.r2.push("my-pictures".into());
    let mut bindings = vec![
        json!({"type": "d1", "name": "DB", "id": DB}),
        json!({"type": "r2_bucket", "name": "MEDIA", "bucket_name": "my-pictures"}),
        json!({"type": "assets", "name": "ASSETS"}),
        json!({"type": "version_metadata", "name": "CF_VERSION_METADATA"}),
    ];
    if let Some(m) = marker {
        bindings.push(json!({"type": "plain_text", "name": "PLUMBLOG_SITE_ID", "text": m}));
    }
    let id = "22222222-0000-4000-8000-000000000001".to_string();
    st.versions.push(Version {
        id: id.clone(),
        metadata: json!({"main_module": "entry.mjs", "bindings": bindings}),
        modules: vec!["entry.mjs".into()],
    });
    let mut s = Script {
        workers_dev: true,
        ..Script::default()
    };
    s.secrets.insert("SETUP_SECRET".into(), "x".into());
    s.versions.push(id.clone());
    s.deployments.push(id);
    st.scripts.insert(worker.into(), s);
    st
}

/// A claimed button blog on the newest schema, at its workers.dev address.
pub(crate) fn button(worker: &str) -> State {
    let origin = format!("\"https://{worker}.steven.workers.dev\"");
    let settings = [
        ("origin", origin.as_str()),
        ("site_id", "\"AAAAAAAAAAAAAAAAAAAAAA\""),
        ("title", "\"My notes\""),
    ];
    button_at(worker, None, "9999", &settings)
}

fn adopting(worker: &str) -> Options {
    Options {
        adopt: Some(worker.into()),
        ..Options::default()
    }
}

/// What the owner has: posts, users and settings (less the ones setup adds beside them).
pub(crate) fn owned(fake: &Fake) -> Value {
    json!([
        fake.sql(
            DB,
            "SELECT id, slug, title, markdown, html, version FROM posts"
        ),
        fake.sql(DB, "SELECT * FROM users"),
        fake.sql(
            DB,
            "SELECT key, value_json FROM settings WHERE key IN ('origin', 'site_id', 'title') \
             ORDER BY key"
        ),
    ])
}

fn keys(fake: &Fake, worker: &str) -> (Option<String>, Option<String>) {
    let st = fake.state();
    let s = &st.scripts[worker].secrets;
    (s.get("WEBHOOK_KEY").cloned(), s.get("LIMIT_KEY").cloned())
}

fn saved(dir: &TempDir) -> state::SiteState {
    state::load(&dir.0).unwrap().unwrap_or_default()
}

/// The folder runs the button blog, and nothing was made beside it.
fn check_adopted(fake: &Fake, dir: &TempDir, worker: &str, before: &Value, ctx: &str) {
    let s = saved(dir);
    let d1 = s.d1.unwrap_or_default();
    assert_eq!(
        (d1.id.as_str(), d1.name.as_str()),
        (DB, "my-notes"),
        "{ctx}"
    );
    assert_eq!(s.r2.unwrap_or_default().bucket, "my-pictures", "{ctx}");
    assert_eq!(s.worker.as_deref(), Some(worker), "{ctx}");
    assert_eq!(s.script_marker.map(|m| m.len()), Some(32), "{ctx}");
    assert_eq!(owned(fake), *before, "{ctx}");
    assert_eq!(
        keys(fake, worker),
        (Some(WEBHOOK.into()), Some(LIMIT.into())),
        "{ctx}: the keys keep their values"
    );
    let st = fake.state();
    let jobs = format!("{worker}-jobs");
    let names: Vec<&str> = st.d1.iter().filter_map(|d| d["name"].as_str()).collect();
    assert_eq!(names, ["my-notes", jobs.as_str()], "{ctx}");
    assert_eq!(st.r2, ["my-pictures"], "{ctx}");
    assert_eq!(st.scripts.len(), 2, "{ctx}");
    assert_eq!(
        st.scripts[worker].uploads, 0,
        "{ctx}: its code is untouched"
    );
    assert!(
        st.scripts[worker].secrets.contains_key("SETUP_SECRET"),
        "{ctx}"
    );
    assert!(!st.scripts[&jobs].workers_dev, "{ctx}");
    assert_eq!(st.widgets.len(), 1, "{ctx}");
    assert_eq!(
        st.scripts[worker].secrets["TURNSTILE_SECRET"], st.widgets[0].secret,
        "{ctx}"
    );
}

/// Refused with `code`, nothing changed on Cloudflare and nothing recorded here.
fn check_refused(fake: &Fake, dir: &TempDir, r: Ran, code: Code, ctx: &str) -> String {
    let e = r.result.expect_err(ctx);
    assert_eq!(e.code, code, "{ctx}: {}", e.message);
    assert_eq!(changes(&fake.requests()), Vec::<String>::new(), "{ctx}");
    assert!(!state::path(&dir.0).exists(), "{ctx}: nothing recorded");
    e.message
}

#[test]
fn a_button_blog_is_taken_over_with_everything_kept() {
    // Any Worker name Cloudflare took, as long as `<name>-jobs` is one too.
    let long = "b".repeat(58);
    for worker in ["plumblog", "my-blog", "my_blog", long.as_str()] {
        let fake = Fake::start(button(worker));
        let dir = TempDir::new();
        let before = owned(&fake);
        let r = run(&fake, &dir, &adopting(worker));
        ok(&r);
        check_adopted(&fake, &dir, worker, &before, worker);
        for shown in [worker, "my-notes", "my-pictures", "steven.workers.dev"] {
            assert!(r.out.contains(shown), "{shown}: {}", r.out);
        }
        assert!(code_in(&r.out).is_none(), "it has an owner: {}", r.out);
        let last = r.out.lines().last().unwrap();
        assert!(
            last.contains("`blog deploy`") && last.contains("Update"),
            "{last}"
        );
        assert!(
            !r.out.contains(WEBHOOK) && !r.out.contains(LIMIT),
            "{}",
            r.out
        );

        // Known from now on: no flag, no question, nothing new.
        let n = fake.requests().len();
        ok(&run(&fake, &dir, &Options::default()));
        check_adopted(&fake, &dir, worker, &before, worker);
        let more = changes(&fake.requests()[n..]);
        assert!(more.is_empty(), "{more:?}");
        ok(&run(&fake, &dir, &adopting(worker)));
    }
}

#[test]
fn without_a_yes_it_is_refused_and_the_flag_is_named() {
    let fake = Fake::start(button("plumblog"));
    let dir = TempDir::new();
    let r = run(&fake, &dir, &Options::default());
    let m = check_refused(&fake, &dir, r, Code::AdoptUnconfirmed, "no flag");
    for part in ["--adopt plumblog", "my-notes", "my-pictures", super::ORIGIN] {
        assert!(m.contains(part), "{part}: {m}");
    }
}

fn says(out: &mut dyn Write, name: &str, yes: bool) -> bool {
    writeln!(out, "asked for {name}").unwrap();
    yes
}

#[test]
fn a_person_is_asked_even_with_the_flag() {
    let ask = |adopt: Option<&str>, confirm: setup::Confirm| Options {
        adopt: adopt.map(str::to_string),
        confirm: Some(confirm),
        ..Options::default()
    };
    for adopt in [None, Some("plumblog")] {
        let fake = Fake::start(button("plumblog"));
        let dir = TempDir::new();
        let r = run(&fake, &dir, &ask(adopt, |o, _, n| says(o, n, false)));
        // The facts come before the question.
        let at = |s: &str| r.out.find(s).unwrap_or_else(|| panic!("{s}: {}", r.out));
        assert!(at("my-notes") < at("asked for plumblog"));
        check_refused(&fake, &dir, r, Code::AdoptUnconfirmed, "said no");
        let before = owned(&fake);
        ok(&run(&fake, &dir, &ask(adopt, |o, _, n| says(o, n, true))));
        check_adopted(&fake, &dir, "plumblog", &before, "said yes");
    }
}

#[test]
fn only_the_workers_exact_name_is_a_yes() {
    let en = crate::setup::en();
    let answer = |typed: &str| ask_adopt(&mut typed.as_bytes(), &mut Vec::new(), &en, "my-blog");
    assert!(answer("my-blog\n"));
    assert!(answer("yes\n\n my-blog \n"));
    for no in ["", "\n", "y\n", "yes\nMy-Blog\nmy-blo\nmy-blog\n"] {
        assert!(!answer(no), "{no:?}");
    }
}

#[test]
fn adopt_never_makes_a_blog_and_takes_only_a_name_it_can_extend() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let r = run(&fake, &dir, &adopting("my-blog"));
    let m = check_refused(&fake, &dir, r, Code::AdoptNotFound, "no Worker");
    assert!(m.contains("my-blog"), "{m}");
    let long = "b".repeat(59);
    for bad in [long.as_str(), "foo-jobs", "Blog", "-a", "a-", "a/b", ""] {
        assert!(!adoptable_name(bad), "{bad}");
        let r = run(&fake, &dir, &adopting(bad));
        let m = check_refused(&fake, &dir, r, Code::NameInvalid, bad);
        assert!(m.contains(&format!("{bad}-jobs")), "{m}");
    }
}

/// A database wrangler migrated for something else, with tables of the same names.
fn another_project() -> rusqlite::Connection {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE d1_migrations(id INTEGER PRIMARY KEY, name TEXT); \
         INSERT INTO d1_migrations (name) VALUES ('0001_init.sql'); \
         CREATE TABLE users (id); CREATE TABLE posts (id); \
         CREATE TABLE settings (key); CREATE TABLE site (id);",
    )
    .unwrap();
    conn
}

/// Each change to a button blog that makes it unfit, and the refusal.
#[test]
fn anything_not_whole_or_not_plumblog_is_refused_untouched() {
    type Break = fn(&mut State);
    fn bindings(st: &mut State) -> &mut Vec<Value> {
        st.versions[0].metadata["bindings"].as_array_mut().unwrap()
    }
    let cases: [(&str, Break, Code); 12] = [
        (
            "no DB",
            |st| bindings(st).retain(|b| b["name"] != "DB"),
            Code::ScriptForeign,
        ),
        (
            "no MEDIA",
            |st| bindings(st).retain(|b| b["name"] != "MEDIA"),
            Code::AdoptBinding,
        ),
        ("bucket gone", |st| st.r2.clear(), Code::AdoptBinding),
        (
            "bucket under a jurisdiction",
            |st| bindings(st)[1]["jurisdiction"] = json!("eu"),
            Code::BucketJurisdiction,
        ),
        ("database gone", |st| st.d1.clear(), Code::AdoptBinding),
        (
            "an empty database",
            |st| {
                let empty = rusqlite::Connection::open_in_memory().unwrap();
                st.sqlite.insert(DB.into(), empty);
            },
            Code::ScriptForeign,
        ),
        (
            "another wrangler project",
            |st| {
                st.sqlite.insert(DB.into(), another_project());
            },
            Code::ScriptForeign,
        ),
        (
            "a newer schema",
            |st| {
                st.sqlite[DB]
                    .execute(
                        "INSERT INTO d1_migrations (name) VALUES ('9999_later.sql')",
                        [],
                    )
                    .unwrap();
            },
            Code::DatabaseNewer,
        ),
        (
            "the jobs Worker is another project's",
            |st| {
                let theirs = Script {
                    tags: vec!["plumblog:other".into(), "jobs".into()],
                    versions: vec!["theirs-1".into()],
                    deployments: vec!["theirs-1".into()],
                    ..Script::default()
                };
                st.scripts.insert("plumblog-jobs".into(), theirs);
            },
            Code::JobsTaken,
        ),
        (
            "the jobs database holds another project's data",
            |st| {
                let conn = rusqlite::Connection::open_in_memory().unwrap();
                conn.execute_batch("CREATE TABLE theirs (id);").unwrap();
                st.sqlite.insert("db-theirs".into(), conn);
                st.d1
                    .push(json!({"uuid": "db-theirs", "name": "plumblog-jobs"}));
            },
            Code::JobsTaken,
        ),
        (
            "an address that is not this Worker's",
            |st| {
                let origin = "UPDATE settings SET value_json = '\"https://blog.example.com\"' \
                              WHERE key = 'origin'";
                st.sqlite[DB].execute(origin, []).unwrap();
                st.domains
                    .push(json!({"id": "d", "hostname": "blog.example.com",
                    "service": "someone-else", "zone_id": "zone-1"}));
            },
            Code::OriginChangeUnconfirmed,
        ),
        (
            "two accounts",
            |st| st.accounts.push(("acc2".into(), "Other".into())),
            Code::AccountAmbiguous,
        ),
    ];
    for (what, broken, code) in cases {
        let mut st = button("plumblog");
        broken(&mut st);
        let fake = Fake::start(st);
        let dir = TempDir::new();
        let r = run(&fake, &dir, &adopting("plumblog"));
        check_refused(&fake, &dir, r, code, what);
    }
}

/// Every migration recorded, one of the first tables not there: not a database to take over.
#[test]
fn each_of_the_first_tables_is_part_of_the_proof() {
    for gone in ["posts", "settings", "site", "users"] {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE d1_migrations(id INTEGER PRIMARY KEY, name TEXT);")
            .unwrap();
        for m in migrations::bundled() {
            conn.execute("INSERT INTO d1_migrations (name) VALUES (?1)", [&m.name])
                .unwrap();
        }
        for t in ["posts", "settings", "site", "users"] {
            if t != gone {
                conn.execute_batch(&format!("CREATE TABLE {t} (id);"))
                    .unwrap();
            }
        }
        let mut st = button("plumblog");
        st.sqlite.insert(DB.into(), conn);
        let (fake, dir) = (Fake::start(st), TempDir::new());
        let r = run(&fake, &dir, &adopting("plumblog"));
        check_refused(&fake, &dir, r, Code::ScriptForeign, gone);
    }
}

/// The button shipped with migration 0035: a database that stops before it is refused, one that
/// stops there is taken over and migrated.
#[test]
fn a_button_database_has_migration_0035_at_least() {
    let bar = "0035_generated_keys.sql";
    let mut st = button("plumblog");
    let before = migrations::bundled();
    let before = before.iter().rfind(|m| m.name.as_str() < bar).unwrap();
    st.sqlite.insert(DB.into(), database(&before.name));
    let (fake, dir) = (Fake::start(st), TempDir::new());
    let r = run(&fake, &dir, &adopting("plumblog"));
    check_refused(&fake, &dir, r, Code::ScriptForeign, "before the bar");

    let (fake, dir) = (
        Fake::start(button_at("plumblog", None, bar, &[])),
        TempDir::new(),
    );
    ok(&run(&fake, &dir, &adopting("plumblog")));
    assert_eq!(saved(&dir).d1.unwrap().id, DB);
}

#[test]
fn a_missing_permission_or_an_unreadable_database_changes_nothing() {
    for gone in ["D1", "Workers Scripts", "Workers R2 Storage"] {
        let mut st = button("plumblog");
        let perms: Vec<&'static str> = ALL.iter().copied().filter(|p| !p.contains(gone)).collect();
        st.tokens = site(&perms).tokens;
        let fake = Fake::start(st);
        let dir = TempDir::new();
        let r = run(&fake, &dir, &adopting("plumblog"));
        let m = check_refused(&fake, &dir, r, Code::PermissionMissing, gone);
        assert!(m.contains(gone), "{m}");
    }
    let fake = Fake::start(button("plumblog"));
    let dir = TempDir::new();
    fake.fail_on("/query", Failure::Status(400));
    let r = run(&fake, &dir, &adopting("plumblog"));
    assert!(r.result.is_err());
    assert_eq!(changes(&fake.requests()), Vec::<String>::new());
    assert!(!state::path(&dir.0).exists());
}

/// Another site's marker: refused whatever the flag says.
#[test]
fn a_worker_marked_for_another_site_is_never_taken_over() {
    let fake = Fake::start(button_at("plumblog", Some("theirs"), "9999", &[]));
    let dir = TempDir::new();
    let mine = state::SiteState {
        script_marker: Some("mine".into()),
        ..state::SiteState::default()
    };
    state::save(&dir.0, &mine, &[]).unwrap();
    let r = run(&fake, &dir, &adopting("plumblog"));
    assert_eq!(r.result.unwrap_err().code, Code::ScriptForeign);
    assert_eq!(changes(&fake.requests()), Vec::<String>::new());
    assert_eq!(saved(&dir), mine);
}

#[test]
fn its_own_custom_domain_stays_its_address() {
    let origin = [("origin", "\"https://blog.example.com\"")];
    let mut st = button_at("plumblog", None, "9999", &origin);
    st.domains
        .push(json!({"id": "d", "hostname": "blog.example.com",
        "service": "plumblog", "zone_id": "zone-1"}));
    let fake = Fake::start(st);
    let dir = TempDir::new();
    let r = run(&fake, &dir, &adopting("plumblog"));
    ok(&r);
    assert!(r.out.contains("https://blog.example.com"), "{}", r.out);
    let s = saved(&dir);
    assert_eq!(s.domain.as_deref(), Some("blog.example.com"));
    assert_eq!(s.origin.as_deref(), Some("https://blog.example.com"));
    let stored = fake.sql(DB, "SELECT value_json FROM settings WHERE key = 'origin'");
    assert_eq!(stored[0]["value_json"], "\"https://blog.example.com\"");
    assert_eq!(fake.state().domains.len(), 1);
}

/// Installed with an older release: the usual path, a bookmark and then the missing ones.
#[test]
fn an_older_schema_is_migrated_after_a_bookmark() {
    let st = button_at("plumblog", None, "0035_generated_keys.sql", &[]);
    let fake = Fake::start(st);
    let dir = TempDir::new();
    let posts = "SELECT id, slug, title, markdown, html FROM posts";
    let before = fake.sql(DB, posts);
    ok(&run(&fake, &dir, &adopting("plumblog")));
    assert_eq!(fake.sql(DB, posts), before);
    let n = migrations::bundled().len();
    let s = saved(&dir);
    assert_eq!(s.migrations.applied.len(), n);
    assert!(s.migrations.last_bookmark.is_some());
}

/// Nobody claimed it yet: taken over, and the setup code is how its owner is made.
#[test]
fn an_unclaimed_blog_gets_a_setup_code() {
    let st = button("plumblog");
    st.sqlite[DB]
        .execute_batch("DELETE FROM posts; DELETE FROM users; DELETE FROM settings;")
        .unwrap();
    let fake = Fake::start(st);
    let dir = TempDir::new();
    let r = run(&fake, &dir, &adopting("plumblog"));
    ok(&r);
    assert!(code_in(&r.out).is_some(), "{}", r.out);
}

/// Every write of a first run stops it once in three ways; a plain `blog setup` then finishes.
#[test]
fn stopped_at_any_write_the_next_run_finishes_without_a_question() {
    let last = "0052";
    let start = || {
        let mut st = button("plumblog");
        // The last migrations are pending, so that write is in the list too.
        let conn = database(last);
        for t in ["users", "posts", "settings", "generated_keys"] {
            copy_rows(&st.sqlite[DB], &conn, t);
        }
        st.sqlite.insert(DB.into(), conn);
        // workers.dev off, so switching it on is one of the writes.
        st.scripts.get_mut("plumblog").unwrap().workers_dev = false;
        Fake::start(st)
    };
    let (fake, dir) = (start(), TempDir::new());
    ok(&run(&fake, &dir, &adopting("plumblog")));
    let writes: Vec<usize> = {
        let all = fake.requests();
        let changed = changes(&all);
        let is_write = |r: &crate::fake_cf::Recorded| {
            changed.contains(&format!("{} {} {}", r.method, r.path, r.body))
        };
        (0..all.len())
            .filter(|&i| is_write(&all[i]))
            .map(|i| i + 1)
            .collect()
    };
    let paths: Vec<String> = {
        let all = fake.requests();
        writes
            .iter()
            .map(|&n| format!("{} {}", all[n - 1].method, all[n - 1].path))
            .collect()
    };
    for wanted in [
        "POST /accounts/acc1/d1/database",
        "PUT /accounts/acc1/workers/scripts/plumblog-jobs",
        "POST /accounts/acc1/workers/scripts/plumblog-jobs/subdomain",
        "POST /accounts/acc1/workers/scripts/plumblog/subdomain",
        "PUT /accounts/acc1/workers/scripts/plumblog/secrets",
        "POST /accounts/acc1/challenges/widgets",
        "POST /accounts/acc1/d1/database/db-button/query",
    ] {
        assert!(
            paths.iter().any(|p| p == wanted),
            "{wanted} not in {paths:?}"
        );
    }
    for (n, path) in writes.iter().zip(&paths) {
        for failure in [Failure::Status(400), Failure::Drop, Failure::DropAfter] {
            let ctx = format!("request {n}, {path}, {failure:?}");
            let (fake, dir) = (start(), TempDir::new());
            let before = owned(&fake);
            fake.fail(*n, failure);
            let first = run(&fake, &dir, &adopting("plumblog"));
            let mut next = Options::default();
            if first
                .result
                .as_ref()
                .is_err_and(|e| e.code == Code::MigrationFailed)
                || first
                    .result
                    .as_ref()
                    .is_err_and(|e| e.code == Code::MigrationUnrecorded)
            {
                // As for any site: the owner puts the database back to its bookmark, then says
                // so. The fake cannot rewind, so only a write that never landed is finished.
                assert!(saved(&dir).migrations.failed.is_some(), "{ctx}");
                assert_eq!(owned(&fake), before, "{ctx}");
                if matches!(failure, Failure::DropAfter) {
                    continue;
                }
                next.clear_failed_migration = true;
            }
            ok(&run(&fake, &dir, &next));
            check_adopted(&fake, &dir, "plumblog", &before, &ctx);
        }
    }
}

/// `table`'s rows, by the columns both databases have.
fn copy_rows(from: &rusqlite::Connection, to: &rusqlite::Connection, table: &str) {
    let columns = |c: &rusqlite::Connection| -> Vec<String> {
        let mut s = c
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .unwrap();
        s.query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let there = columns(to);
    let cols: Vec<String> = columns(from)
        .into_iter()
        .filter(|c| there.contains(c))
        .collect();
    let marks = vec!["?"; cols.len()].join(",");
    let cols = cols.join(",");
    let mut s = from
        .prepare(&format!("SELECT {cols} FROM {table}"))
        .unwrap();
    let mut rows = s.query([]).unwrap();
    while let Some(r) = rows.next().unwrap() {
        let v: Vec<rusqlite::types::Value> = (0..r.as_ref().column_count())
            .map(|i| r.get(i).unwrap())
            .collect();
        to.execute(
            &format!("INSERT OR REPLACE INTO {table} ({cols}) VALUES ({marks})"),
            rusqlite::params_from_iter(v),
        )
        .unwrap();
    }
}

/// The owner's widget has a name of its own; it is the blog's because the site stores its key.
#[test]
fn the_widget_the_site_uses_is_kept_whatever_its_name() {
    let mut st = button("plumblog");
    st.sqlite[DB]
        .execute(
            "INSERT INTO settings (key, value_json, updated_at) \
             VALUES ('turnstile_site_key', '\"0xMINE\"', 1)",
            [],
        )
        .unwrap();
    let secrets = &mut st.scripts.get_mut("plumblog").unwrap().secrets;
    secrets.insert("TURNSTILE_SECRET".into(), "mine".into());
    let widget = Widget {
        sitekey: "0xMINE".into(),
        secret: "mine".into(),
        name: "my own".into(),
        domains: vec!["plumblog.steven.workers.dev".into()],
        mode: "managed".into(),
    };
    let key = |fake: &Fake| {
        let sql = "SELECT value_json FROM settings WHERE key = 'turnstile_site_key'";
        fake.sql(DB, sql)[0]["value_json"].clone()
    };
    st.widgets.push(widget);
    let fake = Fake::start(st);
    let dir = TempDir::new();
    let r = run(&fake, &dir, &adopting("plumblog"));
    ok(&r);
    assert!(r.out.contains("my own"), "{}", r.out);
    assert_eq!(fake.state().widgets.len(), 1);
    assert_eq!(key(&fake), "\"0xMINE\"");

    // Made in another account, or deleted: kept, said, and nothing made.
    fake.state().widgets.clear();
    for dir in [dir, TempDir::new()] {
        let r = run(&fake, &dir, &adopting("plumblog"));
        ok(&r);
        assert!(r.out.contains("0xMINE"), "{}", r.out);
        assert!(fake.state().widgets.is_empty());
        assert_eq!(key(&fake), "\"0xMINE\"");
        assert_eq!(
            fake.state().scripts["plumblog"].secrets["TURNSTILE_SECRET"],
            "mine"
        );
        assert_eq!(saved(&dir).turnstile_site_key.as_deref(), Some("0xMINE"));
    }
}

/// Taken over and deployed once (so marked), then the folder is lost.
#[test]
fn a_lost_folder_finds_the_renamed_database_again() {
    let fake = Fake::start(button_at("plumblog", Some("a-marker"), "9999", &[]));
    let dir = TempDir::new();
    ok(&run(&fake, &dir, &Options::default()));
    let s = saved(&dir);
    assert_eq!(s.d1.unwrap().id, DB);
    assert_eq!(s.r2.unwrap().bucket, "my-pictures");
    let st = fake.state();
    assert_eq!((st.d1.len(), st.r2.len()), (2, 1));
}

/// No button here: a blog `blog` made and deployed, whose owner renamed the database in the
/// dashboard. Found by name alone, the next setup made an empty one and the next deploy bound it.
#[test]
fn a_renamed_database_of_a_blog_made_here_is_still_the_blogs() {
    let (fake, dir, _) = fresh();
    let marker = saved(&dir).script_marker.unwrap();
    {
        let mut st = fake.state();
        st.d1[0]["name"] = json!("renamed");
        let v = "22222222-0000-4000-8000-000000000001".to_string();
        st.versions.push(Version {
            id: v.clone(),
            metadata: json!({"main_module": "entry.mjs", "bindings": [
                {"type": "d1", "name": "DB", "id": "db-1"},
                {"type": "r2_bucket", "name": "MEDIA", "bucket_name": "plumblog-media"},
                {"type": "plain_text", "name": "PLUMBLOG_SITE_ID", "text": marker},
            ]}),
            modules: vec!["entry.mjs".into()],
        });
        let s = st.scripts.get_mut("plumblog").unwrap();
        s.versions.push(v.clone());
        s.deployments.insert(0, v);
    }
    let lost = TempDir::new();
    for dir in [&dir, &lost] {
        ok(&run(&fake, dir, &Options::default()));
        let d1 = saved(dir).d1.unwrap();
        assert_eq!((d1.id.as_str(), d1.name.as_str()), ("db-1", "renamed"));
        assert_eq!(fake.state().d1.len(), 2, "no database made");
    }
}

/// The program itself, with no terminal: the flag is the yes, and what it prints last is what to
/// run next, not that the token could not be stored.
#[test]
fn the_binary_takes_the_flag_and_ends_with_the_next_step() {
    let fake = Fake::start(button("my-blog"));
    let dir = TempDir::new();
    std::fs::write(dir.0.join(".env"), format!("CLOUDFLARE_API_TOKEN={GOOD}\n")).unwrap();
    let both = super::blog_setup(
        &dir,
        &fake.base,
        &["setup", "--adopt", "my-blog", "--name", "x"],
    );
    assert!(!both.status.success());
    assert_eq!(changes(&fake.requests()), Vec::<String>::new());
    let o = super::blog_setup(&dir, &fake.base, &["setup", "--adopt", "my-blog"]);
    let out = String::from_utf8(o.stdout).unwrap();
    assert!(
        o.status.success(),
        "{out}{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let en = crate::setup::en();
    let origin = ("origin", "https://my-blog.steven.workers.dev".to_string());
    let last = en.t(plumblog_i18n::key!("cli.setup.done_unmarked"), &[origin]);
    assert_eq!(out.trim_end().lines().last(), Some(last.as_str()));
}

/// The yes is recorded before anything else can fail: once it is, a read that fails does not
/// make the next run ask again (with no terminal: refuse).
#[test]
fn a_read_that_fails_after_the_yes_does_not_ask_again() {
    let (fake, dir) = (Fake::start(button("plumblog")), TempDir::new());
    ok(&run(&fake, &dir, &adopting("plumblog")));
    let all = fake.requests();
    let first_write = changes(&all)[0].clone();
    let reads = all
        .iter()
        .position(|r| format!("{} {} {}", r.method, r.path, r.body) == first_write)
        .unwrap();
    let mut after_the_yes = 0;
    for n in 1..=reads {
        let (fake, dir) = (Fake::start(button("plumblog")), TempDir::new());
        let before = owned(&fake);
        fake.fail(n, Failure::Status(400));
        let first = run(&fake, &dir, &adopting("plumblog"));
        let recorded = dir.0.join("site.local.toml").exists() && saved(&dir).worker.is_some();
        if first.result.is_ok() || !recorded {
            continue;
        }
        after_the_yes += 1;
        ok(&run(&fake, &dir, &Options::default()));
        check_adopted(&fake, &dir, "plumblog", &before, &format!("read {n}"));
    }
    assert!(after_the_yes > 0);
}

fn site_key(fake: &Fake, db: &str) -> String {
    let sql = "SELECT value_json FROM settings WHERE key = 'turnstile_site_key'";
    let v = fake.sql(db, sql)[0]["value_json"].clone();
    serde_json::from_str(v.as_str().unwrap()).unwrap()
}

/// The site key visitors get and the secret the Worker checks with are one widget's.
fn check_pair(fake: &Fake, db: &str, want: &str, ctx: &str) {
    let key = site_key(fake, db);
    assert_eq!(key, want, "{ctx}");
    let st = fake.state();
    let widget = st.widgets.iter().find(|w| w.sitekey == key).expect(ctx);
    let secret = &st.scripts["plumblog"].secrets["TURNSTILE_SECRET"];
    assert_eq!(*secret, widget.secret, "{ctx}");
}

fn old_widget() -> Widget {
    Widget {
        sitekey: "0xOLD".into(),
        secret: "old-secret".into(),
        name: "plumblog-old".into(),
        domains: vec!["old.example.com".into()],
        mode: "managed".into(),
    }
}

/// What `blog restore --allow-other-site` leaves in the settings: the old site's rows.
fn restored_settings(fake: &Fake) {
    fake.state().sqlite["db-1"]
        .execute_batch(
            "UPDATE settings SET value_json = '\"0xOLD\"' WHERE key = 'turnstile_site_key'; \
             UPDATE settings SET value_json = '\"https://old.example.com\"' \
             WHERE key = 'origin'",
        )
        .unwrap();
}

fn moving() -> Options {
    Options {
        change_origin: true,
        ..Options::default()
    }
}

/// `guides/move.md`: the restore brings the old site's site key, while the secret is the new
/// widget's. Same account or another one, and stopped at any write.
#[test]
fn after_a_restore_from_another_site_the_key_and_secret_are_one_widgets() {
    for same_account in [true, false] {
        let start = || {
            let (fake, dir, _) = fresh();
            let key = site_key(&fake, "db-1");
            if same_account {
                fake.state().widgets.push(old_widget());
            }
            restored_settings(&fake);
            (fake, dir, key)
        };
        let (fake, dir, key) = start();
        let before = fake.requests().len();
        ok(&run(&fake, &dir, &moving()));
        check_pair(&fake, "db-1", &key, "whole run");
        let all = fake.requests();
        let count = all.len();
        for n in before + 1..=count {
            if changes(&all[n - 1..n]).is_empty() {
                continue;
            }
            for failure in [Failure::Status(400), Failure::Drop, Failure::DropAfter] {
                let ctx = format!("{same_account} {n} {} {failure:?}", all[n - 1].path);
                let (fake, dir, key) = start();
                fake.fail(n, failure);
                let _ = run(&fake, &dir, &moving());
                ok(&run(&fake, &dir, &moving()));
                check_pair(&fake, "db-1", &key, &ctx);
            }
        }
    }
}

/// The folder is lost too: no record says which widget the secret came from, so the listed
/// widget of the stored key gives its secret again.
#[test]
fn with_no_record_the_secret_is_set_from_the_widget_of_the_stored_key() {
    let start = || {
        let (fake, _, _) = fresh();
        fake.state().widgets.push(old_widget());
        restored_settings(&fake);
        fake
    };
    let fake = start();
    let before = fake.requests().len();
    ok(&run(&fake, &TempDir::new(), &moving()));
    check_pair(&fake, "db-1", "0xOLD", "whole run");
    let all = fake.requests();
    for n in before + 1..=all.len() {
        if changes(&all[n - 1..n]).is_empty() {
            continue;
        }
        for failure in [Failure::Drop, Failure::DropAfter] {
            let (fake, dir) = (start(), TempDir::new());
            fake.fail(n, failure);
            let _ = run(&fake, &dir, &moving());
            ok(&run(&fake, &dir, &moving()));
            check_pair(&fake, "db-1", "0xOLD", &format!("{n} {failure:?}"));
        }
    }
}

/// The recorded widget was deleted and the restored key is another listed one's: that one is
/// used, and a stop between its secret and the record of it never leaves half a pair.
#[test]
fn when_the_recorded_widget_is_gone_the_stored_one_gives_its_secret() {
    for failure in [None, Some(Failure::Drop), Some(Failure::DropAfter)] {
        let (fake, dir, _) = fresh();
        fake.state().widgets = vec![old_widget()];
        restored_settings(&fake);
        let stopped = failure.is_some();
        if let Some(f) = failure {
            fake.fail_on("PUT /accounts/acc1/workers/scripts/plumblog/secrets", f);
            assert!(run(&fake, &dir, &moving()).result.is_err());
            // Nothing recorded claims a pair the stop may have broken.
            assert_eq!(saved(&dir).turnstile_site_key, None);
        }
        ok(&run(&fake, &dir, &moving()));
        check_pair(&fake, "db-1", "0xOLD", &format!("stopped {stopped}"));
    }
}

/// A set-up site (`db-1`, not deployed) loses `what` from the account: setup stops before any
/// write, names it, and says how to go on; once the owner says it is gone for good, it runs.
#[test]
fn what_the_blog_had_is_never_replaced_by_an_empty_one() {
    for (what, id) in [
        ("d1", "db-1"),
        ("jobs_d1", "db-2"),
        ("r2", "plumblog-media"),
    ] {
        // Recorded by the folder only, bound to the Worker only, or both.
        for (recorded, bound) in [(true, false), (false, true), (true, true)] {
            let ctx = format!("{what} recorded {recorded} bound {bound}");
            let (fake, dir, _) = fresh();
            let dir = if recorded { dir } else { TempDir::new() };
            if bound {
                bind_active(&fake);
            } else {
                fake.state().scripts.remove("plumblog");
                fake.state().scripts.remove("plumblog-jobs");
            }
            {
                let mut st = fake.state();
                st.d1.retain(|d| d["uuid"] != id);
                st.r2.retain(|b| b != id);
            }
            let before = fake.requests().len();
            let r = run(&fake, &dir, &Options::default());
            let e = r.result.expect_err(&ctx);
            assert_eq!(e.code, Code::ResourceMissing, "{ctx}: {}", e.message);
            assert!(e.message.contains(id), "{ctx}: {}", e.message);
            let made = changes(&fake.requests()[before..]);
            assert_eq!(made, Vec::<String>::new(), "{ctx}");

            // What each message says to do once it is gone for good.
            if what == "r2" {
                fake.state().r2.push(id.into());
            } else {
                let worker = match what {
                    "d1" => "plumblog",
                    _ => "plumblog-jobs",
                };
                fake.state().scripts.remove(worker);
                if recorded {
                    state::update(&dir.0, &[], |s| match what {
                        "d1" => s.d1 = None,
                        _ => s.jobs_d1 = None,
                    })
                    .unwrap();
                }
            }
            ok(&run(&fake, &dir, &Options::default()));
        }
    }
}

/// The blog's Worker of [`fresh`] as `blog deploy` leaves it: bound to its database and bucket.
fn bind_active(fake: &Fake) {
    let mut st = fake.state();
    let placeholder = st.scripts["plumblog"].versions[0].clone();
    let old = st.versions.iter().find(|v| v.id == placeholder).unwrap();
    let marker = old.metadata["bindings"][0].clone();
    let v = "22222222-0000-4000-8000-000000000001".to_string();
    st.versions.push(Version {
        id: v.clone(),
        metadata: json!({"main_module": "entry.mjs", "bindings": [
            {"type": "d1", "name": "DB", "id": "db-1"},
            {"type": "r2_bucket", "name": "MEDIA", "bucket_name": "plumblog-media"},
            marker,
        ]}),
        modules: vec!["entry.mjs".into()],
    });
    let s = st.scripts.get_mut("plumblog").unwrap();
    s.versions.push(v.clone());
    s.deployments.insert(0, v);
}

/// Both databases renamed while no Worker is bound to the blog's yet: the recorded ids.
#[test]
fn renamed_databases_are_found_by_the_recorded_id() {
    let (fake, dir, _) = fresh();
    {
        let mut st = fake.state();
        st.d1[0]["name"] = json!("renamed");
        st.d1[1]["name"] = json!("renamed-jobs");
        st.scripts.remove("plumblog-jobs");
    }
    ok(&run(&fake, &dir, &Options::default()));
    let s = saved(&dir);
    assert_eq!(s.d1.unwrap().id, "db-1");
    let jobs = s.jobs_d1.unwrap();
    assert_eq!(
        (jobs.id.as_str(), jobs.name.as_str()),
        ("db-2", "renamed-jobs")
    );
    assert_eq!(fake.state().d1.len(), 2);
    // The record is stale: what the Workers are bound to wins.
    bind_active(&fake);
    let mut stale = saved(&dir);
    stale.d1.as_mut().unwrap().id = "db-0".into();
    stale.jobs_d1.as_mut().unwrap().id = "db-0".into();
    stale.r2.as_mut().unwrap().bucket = "gone".into();
    state::save(&dir.0, &stale, &[]).unwrap();
    ok(&run(&fake, &dir, &Options::default()));
    let s = saved(&dir);
    let r2 = s.r2.unwrap().bucket;
    assert_eq!(
        (s.d1.unwrap().id, r2),
        ("db-1".into(), "plumblog-media".into())
    );
    assert_eq!(s.jobs_d1.unwrap().id, "db-2");
    // An empty folder finds the jobs database by what the jobs Worker is bound to.
    let lost = TempDir::new();
    fake.state().d1[0]["name"] = json!("plumblog");
    ok(&run(&fake, &lost, &Options::default()));
    assert_eq!(saved(&lost).jobs_d1.unwrap().id, "db-2");
    assert_eq!(fake.state().d1.len(), 2);
}
