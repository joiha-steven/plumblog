//! Another project's Worker under the blog's name: no command follows it or writes to it.

use super::known::{add_empty, bound, context, setup_again, writes};
use super::{RollbackOptions, V2, client, code, deploy, en, load, metadata, ok, rollback, set_up};
use crate::fake_cf::{Fake, Script, Version};
use crate::setup::{ok as setup_ok, run_with as setup_with};
use crate::{GOOD, TempDir};
use plumblog_cli::setup::{Failure, Options as SetupOptions};
use plumblog_cli::state::{self, FailedMigration};
use plumblog_cli::text::Code;
use plumblog_cli::{admin, backup, migrations, one_token, restore};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// The blog's Worker was deleted; one of another project has its name now.
pub(super) fn other_project(fake: &Fake, bindings: &Value) {
    let id = "33333333-0000-4000-8000-000000000001".to_string();
    let mut st = fake.state();
    st.versions.push(Version {
        id: id.clone(),
        metadata: json!({"main_module": "x.mjs", "bindings": bindings}),
        modules: vec!["x.mjs".into()],
    });
    let mut s = Script {
        workers_dev: true,
        ..Script::default()
    };
    for key in ["WEBHOOK_KEY", "TURNSTILE_SECRET"] {
        s.secrets.insert(key.into(), "theirs".into());
    }
    s.versions.push(id.clone());
    s.deployments.push(id);
    st.scripts.insert("plumblog".into(), s);
}

/// A deployed blog, and in its account a shop's database and bucket and a second plumblog.
fn blog() -> (Fake, TempDir, PathBuf) {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    ok(&deploy(&fake, &dir, &bundle));
    add_empty(&fake, "db-blog2", "blog2");
    fake.exec(
        "db-blog2",
        "INSERT INTO settings (key, value_json, updated_at) VALUES ('site_id', '\"other\"', 1)",
    );
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE orders (id); CREATE TABLE settings (id);")
        .unwrap();
    let mut st = fake.state();
    st.sqlite.insert("db-shop".into(), conn);
    st.d1.push(json!({"uuid": "db-shop", "name": "shop"}));
    st.r2.push("shop-files".into());
    st.bookmarks.push("bm-x".into());
    drop(st);
    (fake, dir, bundle)
}

fn db(id: &str) -> Value {
    json!({"type": "d1", "name": "DB", "id": id})
}

fn media(name: &str) -> Value {
    json!({"type": "r2_bucket", "name": "MEDIA", "bucket_name": name})
}

fn marker(text: &str) -> Value {
    json!({"type": "plain_text", "name": "PLUMBLOG_SITE_ID", "text": text})
}

/// Every command here that opens the blog, and how it ended.
fn commands(fake: &Fake, dir: &TempDir, bundle: &Path) -> Vec<(&'static str, Failure)> {
    let (migs, text) = (migrations::bundled(), en());
    let cx = context(dir, &migs, &text);
    let mut out = Vec::new();
    let c = || client(fake, GOOD);
    let to_bookmark = RollbackOptions {
        db: Some("bm-x".into()),
        yes: true,
        ..RollbackOptions::default()
    };
    let reset = admin::Options {
        login: None,
        yes: true,
        keep_tokens: false,
    };
    let files = restore::media::Options {
        from: None,
        yes: true,
    };
    // Prints nothing: the deploy after it says it.
    one_token::sync(&mut c(), None, &cx, &mut out);
    assert_eq!(String::from_utf8_lossy(&out), "");
    let results = [
        ("deploy", deploy(fake, dir, bundle).result),
        (
            "rollback",
            rollback(fake, dir, &RollbackOptions::default()).result,
        ),
        ("rollback --db", rollback(fake, dir, &to_bookmark).result),
        (
            "backup",
            backup::run(&mut c(), None, &backup::Options::default(), &cx, &mut out).map(drop),
        ),
        (
            "restore --reset-credentials",
            restore::reset_credentials(&mut c(), None, &cx, &mut out),
        ),
        (
            "restore --media",
            restore::media::run(&mut c(), None, &files, &cx, &mut out),
        ),
        (
            "admin reset",
            admin::run(&mut c(), None, &reset, &cx, &mut out),
        ),
        (
            "stats connect",
            one_token::connect_stats(&mut c(), None, &cx, &mut out),
        ),
    ];
    let failed = |(name, r): (&'static str, Result<(), Failure>)| match r {
        Ok(()) => panic!("blog {name} went on"),
        Err(e) => (name, e),
    };
    results.into_iter().map(failed).collect()
}

#[test]
fn no_command_follows_another_projects_worker_of_the_blogs_name() {
    let cases = [
        ("a site with no bindings", json!([]), "rename or delete"),
        (
            "a shop",
            json!([db("db-shop"), media("shop-files")]),
            "rename or delete",
        ),
        (
            "a shop's database",
            json!([db("db-shop")]),
            "rename or delete",
        ),
        (
            "a bucket only",
            json!([media("shop-files")]),
            "rename or delete",
        ),
        (
            "the blog's bucket only",
            json!([media("plumblog-media")]),
            "rename or delete",
        ),
        (
            "another plumblog",
            json!([db("db-blog2"), media("shop-files")]),
            "blog setup --adopt plumblog",
        ),
        (
            "another plumblog's marker",
            json!([marker("theirs"), db("db-blog2")]),
            "another blog",
        ),
        (
            "a marker and nothing else",
            json!([marker("theirs")]),
            "another blog",
        ),
        (
            "another marker on the blog's own data",
            json!([marker("theirs"), db("db-1"), media("plumblog-media")]),
            "another blog",
        ),
    ];
    for (what, bindings, says) in cases {
        let (fake, dir, bundle) = blog();
        other_project(&fake, &bindings);
        let before = std::fs::read_to_string(dir.0.join("site.local.toml")).unwrap();
        let skip = fake.requests().len();
        for (name, e) in commands(&fake, &dir, &bundle) {
            assert_eq!(e.code, Code::ScriptForeign, "{what}, {name}: {}", e.message);
            assert!(e.message.contains(says), "{what}, {name}: {}", e.message);
        }
        let e = setup_again(&fake, &dir).result.unwrap_err();
        assert_eq!(e.code, Code::ScriptForeign, "{what}: {}", e.message);
        assert!(e.message.contains(says), "{what}: {}", e.message);
        assert_eq!(writes(&fake, skip), Vec::<String>::new(), "{what}");
        assert!(fake.state().restores.is_empty(), "{what}");
        let after = std::fs::read_to_string(dir.0.join("site.local.toml")).unwrap();
        assert_eq!(before, after, "{what}: the record stays");
    }
}

/// The blog's Worker, its marker gone, on a copy of its database and another bucket.
fn moved(fake: &Fake) {
    add_empty(fake, "db-copy", "plumblog-copy");
    let id = fake.sql(
        "db-1",
        "SELECT value_json FROM settings WHERE key = 'site_id'",
    );
    let id = id[0]["value_json"].as_str().unwrap().to_string();
    fake.exec(
        "db-copy",
        &format!(
            "INSERT INTO settings (key, value_json, updated_at) VALUES ('site_id', '{id}', 1)"
        ),
    );
    other_project(fake, &json!([db("db-copy"), media("shop-files")]));
}

#[test]
fn without_a_marker_the_site_id_in_the_database_is_the_proof() {
    let (fake, dir, bundle) = blog();
    moved(&fake);
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(
        bound(&fake, "plumblog"),
        (json!("db-copy"), json!("shop-files"))
    );
    assert_eq!(load(&dir).d1.unwrap().id, "db-copy");

    // A record with no site id proves nothing: refused, and the command it names works.
    let (fake, dir, bundle) = blog();
    moved(&fake);
    state::update(&dir.0, &[], |s| s.site_id = None).unwrap();
    let skip = fake.requests().len();
    let e = deploy(&fake, &dir, &bundle).result.unwrap_err();
    assert_eq!(e.code, Code::ScriptForeign);
    assert!(
        e.message.contains("blog setup --adopt plumblog"),
        "{}",
        e.message
    );
    assert_eq!(writes(&fake, skip), Vec::<String>::new());
    let adopt = SetupOptions {
        adopt: Some("plumblog".into()),
        ..SetupOptions::default()
    };
    setup_ok(&setup_with(
        &fake,
        &dir,
        &adopt,
        &migrations::bundled(),
        &en(),
    ));
    ok(&deploy(&fake, &dir, &bundle));
    let s = load(&dir);
    assert_eq!(s.d1.unwrap().id, "db-copy");
    assert!(s.site_id.is_some());
}

/// The GitHub copy of a button blog deployed again: its version has no marker, on the same
/// database and bucket.
#[test]
fn a_button_blog_whose_copy_deployed_again_still_works() {
    let (fake, dir, bundle) = blog();
    other_project(&fake, &json!([db("db-1"), media("plumblog-media")]));
    let (migs, text) = (migrations::bundled(), en());
    let cx = context(&dir, &migs, &text);
    let mut out = Vec::new();
    restore::reset_credentials(&mut client(&fake, GOOD), None, &cx, &mut out)
        .unwrap_or_else(|e| panic!("{}", e.message));
    // Commands that need the marker name the one command that puts it back.
    let reset = admin::Options {
        login: None,
        yes: true,
        keep_tokens: false,
    };
    let e = admin::run(&mut client(&fake, GOOD), None, &reset, &cx, &mut out).unwrap_err();
    assert_eq!(e.code, Code::AdminResetUnmarked);
    assert!(
        e.message.contains("`blog deploy`") && !e.message.contains("`blog setup`"),
        "{}",
        e.message
    );
    ok(&deploy(&fake, &dir, &bundle));
    let id = fake.state().scripts["plumblog"].deployments[0].clone();
    let mine = load(&dir).script_marker.unwrap();
    let all = metadata(&fake, &id)["bindings"].clone();
    assert!(all.as_array().unwrap().contains(&marker(&mine)), "{all}");
}

/// A failed migration, with the bookmark that undoes it, belongs to the database it ran on.
#[test]
fn a_failed_migration_does_not_move_to_another_database() {
    for by_setup in [false, true] {
        let (fake, dir, bundle) = blog();
        state::update(&dir.0, &[], |s| {
            s.d1.as_mut().unwrap().id = "db-blog2".into();
            s.migrations.last_bookmark = Some("bm-of-the-other".into());
            s.migrations.failed = Some(FailedMigration {
                name: "0055_lightbox_on.sql".into(),
                bookmark: "bm-of-the-other".into(),
            });
        })
        .unwrap();
        if by_setup {
            setup_ok(&setup_again(&fake, &dir));
        } else {
            ok(&deploy(&fake, &dir, &bundle));
        }
        let s = load(&dir);
        assert_eq!(s.d1.unwrap().id, "db-1");
        assert_eq!(s.migrations.failed, None);
        assert_ne!(
            s.migrations.last_bookmark.as_deref(),
            Some("bm-of-the-other")
        );
    }
    // On the same database it still blocks.
    let (fake, dir, bundle) = blog();
    state::update(&dir.0, &[], |s| {
        s.migrations.failed = Some(FailedMigration::default());
    })
    .unwrap();
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::MigrationRestorePending);
    assert_eq!(super::active(&fake), V2);
}

/// The way out the refusal names: with the other Worker gone, the blog comes back on its own
/// database and files.
#[test]
fn the_blog_comes_back_once_the_other_worker_is_gone() {
    let (fake, dir, bundle) = blog();
    other_project(&fake, &json!([db("db-shop"), media("shop-files")]));
    assert_eq!(code(&deploy(&fake, &dir, &bundle)), Code::ScriptForeign);
    fake.state().scripts.remove("plumblog");
    setup_ok(&setup_again(&fake, &dir));
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(
        bound(&fake, "plumblog"),
        (json!("db-1"), json!("plumblog-media"))
    );
}

/// A record from before the marker cannot say whose marker it meets: the database does.
#[test]
fn a_record_without_a_marker_is_no_reason_to_follow_one() {
    let (fake, dir, bundle) = blog();
    state::update(&dir.0, &[], |s| s.script_marker = None).unwrap();
    ok(&deploy(&fake, &dir, &bundle));
    state::update(&dir.0, &[], |s| s.script_marker = None).unwrap();
    other_project(
        &fake,
        &json!([marker("theirs"), db("db-blog2"), media("shop-files")]),
    );
    for (name, e) in commands(&fake, &dir, &bundle) {
        assert_eq!(e.code, Code::ScriptForeign, "{name}");
    }
    assert_eq!(
        setup_again(&fake, &dir).result.unwrap_err().code,
        Code::ScriptForeign
    );
    assert_eq!(load(&dir).d1.unwrap().id, "db-1");
}

/// A version uploaded to `worker` and never deployed, as `wrangler versions upload` leaves it:
/// the live one's bindings with `change`d ones in place of those of the same name.
fn upload(fake: &Fake, worker: &str, change: &[Value]) -> String {
    let mut st = fake.state();
    let live = st.scripts[worker].deployments[0].clone();
    let mut v = st.versions.iter().find(|v| v.id == live).unwrap().clone();
    v.id = format!("44444444-0000-4000-8000-{:012}", st.versions.len());
    let all = v.metadata["bindings"].as_array_mut().unwrap();
    all.retain(|b| change.iter().all(|c| c["name"] != b["name"]));
    all.extend(change.iter().cloned());
    let id = v.id.clone();
    st.versions.push(v);
    let script = st.scripts.get_mut(worker).unwrap();
    script.versions.push(id.clone());
    id
}

/// Cloudflare's script settings describe the version uploaded last, live or not.
#[test]
fn a_version_uploaded_but_not_live_says_nothing() {
    let (fake, dir, bundle) = blog();
    let elsewhere = [db("db-blog2"), media("shop-files"), marker("theirs")];
    upload(&fake, "plumblog", &elsewhere);
    ok(&deploy(&fake, &dir, &bundle));
    let own = (json!("db-1"), json!("plumblog-media"));
    assert_eq!(bound(&fake, "plumblog"), own);
    // Nor after a rollback, when the newest upload is not the live one again.
    upload(&fake, "plumblog", &elsewhere);
    ok(&rollback(&fake, &dir, &RollbackOptions::default()));
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(bound(&fake, "plumblog"), own);
    upload(&fake, "plumblog", &elsewhere);
    setup_ok(&setup_again(&fake, &dir));
    assert_eq!(load(&dir).d1.unwrap().id, "db-1");
}

/// The live version is another project's; an upload that is not live carries our marker.
#[test]
fn an_upload_that_is_not_live_does_not_prove_the_worker_is_ours() {
    let (fake, dir, bundle) = blog();
    other_project(&fake, &json!([db("db-shop"), media("shop-files")]));
    let mine = load(&dir).script_marker.unwrap();
    upload(&fake, "plumblog", &[marker(&mine)]);
    for (name, e) in commands(&fake, &dir, &bundle) {
        assert_eq!(e.code, Code::ScriptForeign, "{name}: {}", e.message);
    }
}

#[test]
fn two_live_versions_must_agree_on_the_blogs_data() {
    for change in [db("db-blog2"), media("shop-files"), marker("theirs")] {
        let (fake, dir, bundle) = blog();
        let other = upload(&fake, "plumblog", std::slice::from_ref(&change));
        fake.state().scripts.get_mut("plumblog").unwrap().also_live = Some(other);
        let skip = fake.requests().len();
        for (name, e) in commands(&fake, &dir, &bundle) {
            assert_eq!(e.code, Code::VersionsDisagree, "{name}: {}", e.message);
            assert!(e.message.contains("Deployments"), "{}", e.message);
        }
        let e = setup_again(&fake, &dir).result.unwrap_err();
        assert_eq!(e.code, Code::VersionsDisagree);
        assert_eq!(writes(&fake, skip), Vec::<String>::new(), "{change}");
    }
    // Two versions of the same blog on the same data are fine.
    let (fake, dir, bundle) = blog();
    let other = upload(&fake, "plumblog", &[]);
    fake.state().scripts.get_mut("plumblog").unwrap().also_live = Some(other);
    ok(&deploy(&fake, &dir, &bundle));
}

/// The plugin Worker's database, and the blog's binding to that Worker, are the live ones too.
#[test]
fn the_plugin_worker_is_read_from_its_live_version() {
    let (fake, dir, bundle) = blog();
    upload(&fake, "plumblog-jobs", &[db("db-blog2")]);
    let had = load(&dir).jobs_d1;
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(load(&dir).jobs_d1, had);

    // No tag and no record: only the live blog's binding to it counts.
    let to_jobs = json!({"type": "service", "name": "JOBS", "service": "plumblog-jobs"});
    let elsewhere = json!({"type": "service", "name": "JOBS", "service": "other"});
    for (live, last, ours) in [(&to_jobs, &elsewhere, true), (&elsewhere, &to_jobs, false)] {
        let (fake, dir, bundle) = blog();
        let id = upload(&fake, "plumblog", std::slice::from_ref(live));
        {
            let mut st = fake.state();
            let s = st.scripts.get_mut("plumblog").unwrap();
            s.deployments.insert(0, id);
            st.scripts.get_mut("plumblog-jobs").unwrap().tags.clear();
        }
        upload(&fake, "plumblog", std::slice::from_ref(last));
        state::update(&dir.0, &[], |s| s.jobs_d1 = None).unwrap();
        let r = deploy(&fake, &dir, &bundle);
        if ours {
            ok(&r);
        } else {
            assert_eq!(code(&r), Code::JobsTaken);
        }
    }
}

/// With no tag and no binding from the blog, the recorded database is the last proof: the one
/// the live plugin Worker uses, not the one of an upload.
#[test]
fn the_recorded_plugin_database_is_compared_with_the_live_one() {
    let elsewhere = json!({"type": "service", "name": "JOBS", "service": "other"});
    for live_is_ours in [true, false] {
        let (fake, dir, bundle) = blog();
        let id = upload(&fake, "plumblog", std::slice::from_ref(&elsewhere));
        let theirs = upload(&fake, "plumblog-jobs", &[db("db-blog2")]);
        {
            let mut st = fake.state();
            let s = st.scripts.get_mut("plumblog").unwrap();
            s.deployments.insert(0, id);
            let jobs = st.scripts.get_mut("plumblog-jobs").unwrap();
            jobs.tags.clear();
            if !live_is_ours {
                jobs.deployments.insert(0, theirs);
                // The newest upload is the blog's own again.
                jobs.versions.rotate_right(1);
            }
        }
        let r = deploy(&fake, &dir, &bundle);
        if live_is_ours {
            ok(&r);
        } else {
            assert_eq!(code(&r), Code::JobsTaken);
        }
    }
}

/// `blog deploy` as the command runs it, the token's step included; what it printed.
fn deploy_command(fake: &Fake, dir: &TempDir, bundle: &Path) -> String {
    let (migs, text) = (migrations::bundled(), en());
    let cx = context(dir, &migs, &text);
    let mut out = Vec::new();
    let run = |_: &mut _, out: &mut dyn std::io::Write| {
        let r = deploy(fake, dir, bundle);
        let _ = write!(out, "{}", r.out);
        r.result
    };
    one_token::around(&mut client(fake, GOOD), None, &cx, &mut out, run)
        .unwrap_or_else(|e| panic!("{}", e.message));
    String::from_utf8(out).unwrap()
}

fn token(fake: &Fake) -> bool {
    let st = fake.state();
    st.scripts["plumblog"]
        .secrets
        .contains_key("CLOUDFLARE_TOKEN")
}

/// Just taken over, or deployed again by the button's copy: one deploy marks the Worker and
/// then stores the token.
#[test]
fn one_deploy_of_an_unmarked_blog_stores_the_token() {
    let (fake, dir, bundle) = blog();
    other_project(&fake, &json!([db("db-1"), media("plumblog-media")]));
    let out = deploy_command(&fake, &dir, &bundle);
    assert!(token(&fake), "{out}");
    assert!(!out.contains("Warning: the token"), "{out}");
    // Never before the mark: the put comes after the version that has it is live.
    let all = fake.requests();
    let live = all
        .iter()
        .rposition(|r| r.method == "POST" && r.path.ends_with("/plumblog/deployments"));
    let put = all
        .iter()
        .position(|r| r.method == "PUT" && r.body.contains("CLOUDFLARE_TOKEN"));
    assert!(live.is_some() && live < put, "{live:?} {put:?}");
    // The version a secret makes keeps the blog's data.
    assert_eq!(bound(&fake, "plumblog").0, json!("db-1"));
}

#[test]
fn a_deploy_that_fails_stores_no_token_on_an_unmarked_worker() {
    let (fake, dir, _) = blog();
    other_project(&fake, &json!([db("db-1"), media("plumblog-media")]));
    let (migs, text) = (migrations::bundled(), en());
    let cx = context(&dir, &migs, &text);
    let stop = |_: &mut _, _: &mut dyn std::io::Write| {
        Err(Failure {
            code: Code::SmokeFailed,
            message: String::new(),
        })
    };
    let mut out = Vec::new();
    one_token::around(&mut client(&fake, GOOD), None, &cx, &mut out, stop).unwrap_err();
    assert!(!token(&fake));
}

/// Adopts another whole blog that took the name, in the folder of the blog that had it.
fn adopt_other(fake: &Fake, dir: &TempDir) -> crate::setup::Ran {
    other_project(fake, &json!([db("db-blog2"), media("shop-files")]));
    fake.exec(
        "db-blog2",
        "INSERT INTO settings (key, value_json, updated_at) VALUES \
         ('origin', '\"https://plumblog.steven.workers.dev\"', 1)",
    );
    let opts = SetupOptions {
        adopt: Some("plumblog".into()),
        ..SetupOptions::default()
    };
    setup_with(fake, dir, &opts, &migrations::bundled(), &en())
}

/// Its plugins' Worker has the right name and tag, and is still the other blog's.
#[test]
fn adopting_another_blog_does_not_take_the_first_ones_plugins() {
    let (fake, dir, _) = blog();
    let before = load(&dir);
    let skip = fake.requests().len();
    let e = adopt_other(&fake, &dir).result.unwrap_err();
    assert_eq!(e.code, Code::JobsTaken, "{}", e.message);
    assert_eq!(writes(&fake, skip), Vec::<String>::new());
    assert_eq!(load(&dir), before);

    // Its Worker gone and its database renamed: nothing is taken by the recorded id either.
    let (fake, dir, bundle) = blog();
    let old = load(&dir).jobs_d1.unwrap().id;
    {
        let mut st = fake.state();
        st.scripts.remove("plumblog-jobs");
        let d = st.d1.iter_mut().find(|d| d["uuid"] == old.as_str());
        d.unwrap()["name"] = json!("kept-for-later");
    }
    let r = adopt_other(&fake, &dir);
    setup_ok(&r);
    assert_ne!(load(&dir).jobs_d1.unwrap().id, old);
    assert!(
        r.out.contains("db-1") && r.out.contains("plumblog-media"),
        "says where the first blog's data stays: {}",
        r.out
    );
    ok(&deploy(&fake, &dir, &bundle));
}

#[test]
fn nothing_of_the_first_blog_stays_in_the_record() {
    let (fake, dir, _) = blog();
    fake.state().scripts.remove("plumblog-jobs");
    fake.state().d1.retain(|d| d["name"] != "plumblog-jobs");
    let old = state::update(&dir.0, &[], |s| {
        s.domain = Some("first.example.com".into());
        s.aliases = vec!["www.first.example.com".into()];
        s.keep_workers_dev = true;
        s.domain_smoke_passed = true;
        s.region = Some("weur".into());
        s.turnstile_site_key = Some("0xFIRST".into());
        s.backup_recipient = Some("the-owners-key".into());
        s.last_backup = Some(state::BackupRecord::default());
        s.moved_keys = vec![state::MovedKey::default()];
        s.rollbacks = vec![state::RollbackRecord::default()];
        s.migrations.failed = Some(FailedMigration::default());
    })
    .unwrap();
    setup_ok(&adopt_other(&fake, &dir));
    let s = load(&dir);
    assert_eq!(s.d1.unwrap().id, "db-blog2");
    assert_eq!(s.r2.unwrap().bucket, "shop-files");
    assert_eq!(s.site_id.as_deref(), Some("other"));
    assert_ne!(s.script_marker, old.script_marker);
    assert_ne!(s.turnstile_site_key.as_deref(), Some("0xFIRST"));
    assert_eq!(
        s.origin.as_deref(),
        Some("https://plumblog.steven.workers.dev")
    );
    assert_eq!(
        (s.domain, s.region, s.placeholder_version),
        (None, None, None)
    );
    assert!(s.aliases.is_empty() && !s.keep_workers_dev && !s.domain_smoke_passed);
    assert!(s.deploys.is_empty() && s.rollbacks.is_empty());
    // Only what this setup moved itself.
    assert!(s.moved_keys.iter().all(|k| !k.name.is_empty()));
    assert!(s.last_backup.is_none() && s.migrations.failed.is_none());
    // The owner's own: without it the next backup would be written in the clear.
    assert_eq!(s.backup_recipient.as_deref(), Some("the-owners-key"));
    assert_eq!(s.account_id, old.account_id);
}

/// Somebody deployed a version on another database to the blog's own Worker: `--adopt` would
/// take that database, so the advice is the version to go back to.
#[test]
fn a_stray_version_on_the_blogs_worker_is_undone_not_adopted() {
    for id in ["db-blog2", "db-shop"] {
        let (fake, dir, bundle) = blog();
        let good = load(&dir).deploys[0].version.clone().unwrap();
        {
            let mut st = fake.state();
            st.versions.push(Version {
                id: "stray".into(),
                metadata: json!({"bindings": [db(id), media("plumblog-media")]}),
                modules: vec![],
            });
            let s = st.scripts.get_mut("plumblog").unwrap();
            s.versions.push("stray".into());
            s.deployments.insert(0, "stray".into());
        }
        for (what, e) in commands(&fake, &dir, &bundle) {
            assert_eq!(e.code, Code::ScriptForeign, "{what}");
            assert!(e.message.contains(&good), "{what}: {}", e.message);
            assert!(!e.message.contains("--adopt"), "{what}: {}", e.message);
        }
        // The way it names.
        {
            let s = &mut fake.state().scripts;
            s.get_mut("plumblog").unwrap().deployments.insert(0, good);
        }
        ok(&deploy(&fake, &dir, &bundle));
    }
}
