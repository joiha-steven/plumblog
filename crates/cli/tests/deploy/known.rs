//! What every command writes to: the database and bucket the blog's Worker is bound to, then
//! the ones this folder recorded, looked up before the first write (#961).

use super::{
    NOW, RollbackOptions, V2, V3, active, all_but_last, client, code, deploy, en, load, metadata,
    ok, rollback, set_up,
};
use crate::fake_cf::{Failure, Fake, Version};
use crate::setup::{ok as setup_ok, run_with as setup_with};
use crate::{GOOD, TempDir};
use plumblog_cli::setup::{Context, Options as SetupOptions};
use plumblog_cli::state::{self, D1State};
use plumblog_cli::text::Code;
use plumblog_cli::{backup, migrations, restore};
use serde_json::{Value, json};

/// Requests that change something on Cloudflare after the first `skip`.
pub(super) fn writes(fake: &Fake, skip: usize) -> Vec<String> {
    let changes = |body: &str| {
        let b = body.to_ascii_uppercase();
        ["INSERT", "UPDATE", "DELETE", "CREATE"]
            .iter()
            .any(|w| b.contains(w))
    };
    fake.requests()[skip..]
        .iter()
        .filter(|r| r.method != "GET")
        .filter(|r| !r.path.ends_with("/query") || changes(&r.body))
        .map(|r| format!("{} {}", r.method, r.path))
        .collect()
}

/// `(DB, MEDIA)` of what serves.
pub(super) fn bound(fake: &Fake, worker: &str) -> (Value, Value) {
    let id = fake.state().scripts[worker].deployments[0].clone();
    let all = metadata(fake, &id)["bindings"].clone();
    let of = |name: &str, field: &str| {
        let b = all.as_array().unwrap().iter().find(|b| b["name"] == name);
        b.map_or(Value::Null, |b| b[field].clone())
    };
    (of("DB", "id"), of("MEDIA", "bucket_name"))
}

/// A database another run made, with every migration and nothing in it.
pub(super) fn add_empty(fake: &Fake, id: &str, name: &str) {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE d1_migrations(id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT UNIQUE, \
         applied_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP NOT NULL);",
    )
    .unwrap();
    for m in migrations::bundled() {
        conn.execute_batch(&m.sql).unwrap();
        conn.execute("INSERT INTO d1_migrations (name) VALUES (?1)", [&m.name])
            .unwrap();
    }
    let mut st = fake.state();
    st.d1.push(json!({"uuid": id, "name": name}));
    st.sqlite.insert(id.into(), conn);
}

/// A deployed blog whose stores were renamed, and a folder in which an older `blog setup` then
/// recorded empty ones of the usual names.
fn stale() -> (Fake, TempDir, std::path::PathBuf) {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    ok(&deploy(&fake, &dir, &bundle));
    {
        let mut st = fake.state();
        st.d1[0]["name"] = json!("renamed");
        st.d1[1]["name"] = json!("renamed-jobs");
        st.r2.push("empty-media".into());
    }
    add_empty(&fake, "db-empty", "plumblog");
    add_empty(&fake, "db-empty-jobs", "plumblog-jobs");
    let d1 = |name: &str, id: &str| {
        Some(D1State {
            name: name.into(),
            id: id.into(),
        })
    };
    state::update(&dir.0, &[], |s| {
        s.d1 = d1("plumblog", "db-empty");
        s.jobs_d1 = d1("plumblog-jobs", "db-empty-jobs");
        s.r2.as_mut().unwrap().bucket = "empty-media".into();
    })
    .unwrap();
    (fake, dir, bundle)
}

pub(super) fn context<'a>(
    dir: &'a TempDir,
    migs: &'a [migrations::Migration],
    text: &'a plumblog_cli::text::Text,
) -> Context<'a> {
    Context {
        dir: &dir.0,
        migrations: migs,
        now_ms: NOW,
        text,
    }
}

#[test]
fn deploy_keeps_what_the_worker_is_bound_to_and_corrects_the_record() {
    let (fake, dir, bundle) = stale();
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert_eq!(
        bound(&fake, "plumblog"),
        (json!("db-1"), json!("plumblog-media"))
    );
    let s = load(&dir);
    assert_eq!(s.d1.unwrap().id, "db-1");
    assert_eq!(s.r2.unwrap().bucket, "plumblog-media");
    let jobs = s.jobs_d1.unwrap();
    assert_eq!(
        (jobs.id.as_str(), jobs.name.as_str()),
        ("db-2", "renamed-jobs")
    );
    for (old, new) in [
        ("db-empty", "db-1"),
        ("empty-media", "plumblog-media"),
        ("db-empty-jobs", "db-2"),
    ] {
        let said = |l: &str| l.contains(&format!(" {old} ")) && l.contains(&format!(" {new} "));
        assert!(r.out.lines().any(said), "{old} -> {new}\n{}", r.out);
    }
    for db in ["db-empty", "db-empty-jobs"] {
        assert!(
            !fake.requests().iter().any(|q| q.path.contains(db)),
            "{db} was called"
        );
    }
    // Said once: the record is right from now on.
    let again = deploy(&fake, &dir, &bundle);
    ok(&again);
    assert!(!again.out.contains("db-empty"), "{}", again.out);
}

/// The other commands that write to the database or the bucket.
#[test]
fn every_writing_command_uses_what_the_worker_is_bound_to() {
    let (fake, dir, _) = stale();
    fake.state().bookmarks.push("bm-1".into());
    let r = rollback(
        &fake,
        &dir,
        &RollbackOptions {
            db: Some("bm-1".into()),
            yes: true,
            ..RollbackOptions::default()
        },
    );
    ok(&r);
    assert_eq!(fake.state().restores[0].0, "db-1");
    assert_eq!(load(&dir).d1.unwrap().id, "db-1");

    let (migs, text) = (migrations::bundled(), en());
    let (fake, dir, _) = stale();
    let cx = context(&dir, &migs, &text);
    let mut out = Vec::new();
    restore::reset_credentials(&mut client(&fake, GOOD), None, &cx, &mut out)
        .unwrap_or_else(|e| panic!("{}", e.message));
    let used = |fake: &Fake, what: &str| fake.requests().iter().any(|q| q.path.contains(what));
    assert!(!used(&fake, "db-empty"));

    let (fake, dir, _) = stale();
    let cx = context(&dir, &migs, &text);
    crate::backup::media(&fake, 1, "media/a/a.png", "AAAA", &[]);
    backup::run(
        &mut client(&fake, GOOD),
        None,
        &backup::Options::default(),
        &cx,
        &mut out,
    )
    .unwrap_or_else(|e| panic!("{}", e.message));
    assert!(!used(&fake, "db-empty") && !used(&fake, "empty-media"));
}

/// A Worker of this name that is not this folder's: its bindings are never followed.
#[test]
fn another_sites_worker_is_never_followed() {
    let (fake, dir, bundle) = stale();
    state::update(&dir.0, &[], |s| s.script_marker = Some("f".repeat(32))).unwrap();
    let before = load(&dir);
    let skip = fake.requests().len();
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::ScriptForeign);
    assert_eq!(writes(&fake, skip), Vec::<String>::new());
    assert_eq!(load(&dir).d1, before.d1);
}

/// Pending migrations, keys, markers: none of it runs when a store is gone.
#[test]
fn deploy_writes_nothing_when_something_is_gone() {
    for (what, id) in [
        ("d1", "db-1"),
        ("jobs", "db-2"),
        ("bucket", "plumblog-media"),
    ] {
        for deployed in [false, true] {
            let ctx = format!("{what} deployed {deployed}");
            let (fake, dir, bundle) = set_up(&all_but_last());
            if deployed {
                ok(&super::deploy_with(
                    &fake,
                    &dir,
                    &super::Options {
                        bundle: Some(bundle.clone()),
                        ..super::Options::default()
                    },
                    &all_but_last(),
                    &en(),
                ));
            }
            {
                let mut st = fake.state();
                st.d1.retain(|d| d["uuid"] != id);
                st.r2.retain(|b| b != id);
            }
            let skip = fake.requests().len();
            let r = deploy(&fake, &dir, &bundle);
            assert_eq!(code(&r), Code::ResourceMissing, "{ctx}");
            assert_eq!(writes(&fake, skip), Vec::<String>::new(), "{ctx}");
            let said = r.result.unwrap_err().message;
            assert!(said.contains(id), "{ctx}: {said}");
            match what {
                // Deleting the Worker would lose its keys, for pictures that are gone anyway.
                "bucket" => {
                    assert!(!said.contains("delete"), "{said}");
                    fake.state().r2.push(id.into());
                    ok(&deploy(&fake, &dir, &bundle));
                }
                "jobs" => assert!(said.contains("only the Worker plumblog-jobs"), "{said}"),
                _ => {
                    let at = |w: &str| said.find(w).unwrap_or_else(|| panic!("{w}: {said}"));
                    assert!(at("backup") < at("delete the Worker"), "{said}");
                    assert!(said.contains("WEBHOOK_KEY"), "{said}");
                }
            }
        }
    }
}

/// The way back the message for the plugin database gives: the blog's own keys stay.
#[test]
fn a_lost_plugin_database_is_replaced_without_touching_the_blogs_keys() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    ok(&deploy(&fake, &dir, &bundle));
    let key = crate::setup::secret(&fake, "WEBHOOK_KEY");
    {
        let mut st = fake.state();
        st.d1.retain(|d| d["uuid"] != "db-2");
        st.scripts.remove("plumblog-jobs");
    }
    state::update(&dir.0, &[], |s| s.jobs_d1 = None).unwrap();
    let skip = fake.requests().len();
    ok(&deploy(&fake, &dir, &bundle));
    let made = writes(&fake, skip);
    assert!(
        made.contains(&"POST /accounts/acc1/d1/database".into()),
        "{made:?}"
    );
    assert_eq!(crate::setup::secret(&fake, "WEBHOOK_KEY"), key);
    let s = load(&dir);
    assert_eq!(s.d1.unwrap().id, "db-1");
    assert!(s.jobs_d1.is_some());
}

/// Only Cloudflare's own "not found" for that id says it is gone.
#[test]
fn an_unclear_answer_is_an_error_not_a_missing_store() {
    for path in [
        "/d1/database/db-1",
        "/d1/database/db-2",
        "/r2/buckets/plumblog-media",
    ] {
        // A 404 with another code than the store's own, or no permission.
        for status in [404, 403] {
            let (fake, dir, bundle) = set_up(&all_but_last());
            fake.fail_on(path, Failure::Status(status));
            let skip = fake.requests().len();
            let r = deploy(&fake, &dir, &bundle);
            assert_ne!(code(&r), Code::ResourceMissing, "{path} {status}");
            assert_eq!(writes(&fake, skip), Vec::<String>::new(), "{path} {status}");
        }
    }
}

/// A plugin Worker with the blog's tag says which database is its own, though the folder never
/// recorded one and the database has another name; one without the tag says nothing.
#[test]
fn deploy_finds_the_plugin_database_by_its_own_worker_only() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state().d1[1]["name"] = json!("renamed-jobs");
    state::update(&dir.0, &[], |s| s.jobs_d1 = None).unwrap();
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(load(&dir).jobs_d1.unwrap().id, "db-2");
    assert_eq!(fake.state().d1.len(), 2);
}

/// `plumblog-jobs` with these tags, bound to a database this folder never recorded.
fn plugin_worker_of(fake: &Fake, tags: &[&str]) {
    add_empty(fake, "db-other", "other");
    let mut st = fake.state();
    let jobs = st.scripts.get_mut("plumblog-jobs").unwrap();
    jobs.tags = tags.iter().map(|t| (*t).into()).collect();
    jobs.workers_dev = true;
    let id = jobs.deployments[0].clone();
    let v = st.versions.iter_mut().find(|v| v.id == id).unwrap();
    v.metadata["bindings"][0]["id"] = json!("db-other");
}

pub(super) fn setup_again(fake: &Fake, dir: &TempDir) -> crate::setup::Ran {
    let opts = SetupOptions::default();
    setup_with(fake, dir, &opts, &migrations::bundled(), &en())
}

/// The name alone is no proof: this Worker's address would be switched off and the blog's
/// plugins sent to it.
#[test]
fn a_plugin_worker_that_is_not_the_blogs_stops_setup_and_deploy_before_any_write() {
    // Not bound by the blog: `blog setup` ran, no deploy yet.
    for tags in [&[][..], &["mine"], &["plumblog:other"]] {
        let (fake, dir, bundle) = set_up(&migrations::bundled());
        plugin_worker_of(&fake, tags);
        let before = std::fs::read_to_string(dir.0.join("site.local.toml")).unwrap();
        let skip = fake.requests().len();
        let failed = [
            deploy(&fake, &dir, &bundle).result.unwrap_err(),
            setup_again(&fake, &dir).result.unwrap_err(),
            // An empty folder has no record to compare with.
            setup_again(&fake, &TempDir::new()).result.unwrap_err(),
        ];
        for e in failed {
            assert_eq!(e.code.as_str(), "setup.jobs_taken", "{tags:?}");
            assert!(e.message.contains("plumblog-jobs"), "{}", e.message);
            assert!(e.message.contains("blog setup --name"), "{}", e.message);
        }
        assert_eq!(writes(&fake, skip), Vec::<String>::new(), "{tags:?}");
        assert!(fake.state().scripts["plumblog-jobs"].workers_dev);
        let after = std::fs::read_to_string(dir.0.join("site.local.toml")).unwrap();
        assert_eq!(before, after);
    }
    // Another blog's tag wins over a binding an older `blog` made by name.
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    ok(&deploy(&fake, &dir, &bundle));
    plugin_worker_of(&fake, &["plumblog:other"]);
    let skip = fake.requests().len();
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r).as_str(), "setup.jobs_taken");
    let e = setup_again(&fake, &dir).result.unwrap_err();
    assert_eq!(e.code.as_str(), "setup.jobs_taken");
    assert_eq!(writes(&fake, skip), Vec::<String>::new());
}

fn jobs_tags(fake: &Fake) -> Vec<String> {
    fake.state().scripts["plumblog-jobs"].tags.clone()
}

/// The blog's live version is bound to it: the blog's, whatever its database, and tagged now.
#[test]
fn an_untagged_plugin_worker_the_blog_is_bound_to_is_kept_and_tagged() {
    for by_setup in [false, true] {
        let (fake, dir, bundle) = set_up(&migrations::bundled());
        ok(&deploy(&fake, &dir, &bundle));
        plugin_worker_of(&fake, &["mine"]);
        if by_setup {
            setup_ok(&setup_again(&fake, &dir));
        } else {
            ok(&deploy(&fake, &dir, &bundle));
        }
        assert_eq!(jobs_tags(&fake), ["mine", "plumblog:plumblog"]);
        let st = fake.state();
        assert_eq!(st.scripts["plumblog-jobs"].uploads, 1, "parts kept");
        assert!(!st.scripts["plumblog-jobs"].workers_dev);
        drop(st);
        assert_eq!(load(&dir).jobs_d1.unwrap().id, "db-other");
    }
}

/// A run that stopped right after the upload: no blog Worker yet, so nothing is bound to it,
/// and Cloudflare may not have kept the upload's tag. Its database is the one recorded before.
#[test]
fn a_plugin_worker_a_stopped_setup_left_is_recognised_by_its_recorded_database() {
    let fake = Fake::start(crate::setup::site(crate::setup::ALL));
    let dir = TempDir::new();
    fake.fail_on("plumblog-jobs/subdomain", Failure::Status(400));
    assert!(setup_again(&fake, &dir).result.is_err());
    {
        let mut st = fake.state();
        assert!(!st.scripts.contains_key("plumblog"));
        st.scripts.get_mut("plumblog-jobs").unwrap().tags.clear();
    }
    setup_ok(&setup_again(&fake, &dir));
    assert_eq!(jobs_tags(&fake), ["plumblog:plumblog"]);
    // Set up, never deployed: the same for `blog deploy`.
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state()
        .scripts
        .get_mut("plumblog-jobs")
        .unwrap()
        .tags
        .clear();
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(jobs_tags(&fake), ["plumblog:plumblog"]);
}

/// Such a bucket is there and holds the pictures: "make it again" would leave them behind.
#[test]
fn a_bucket_under_a_jurisdiction_is_told_as_one_blog_cannot_use() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    ok(&deploy(&fake, &dir, &bundle));
    {
        let mut st = fake.state();
        let v = st.versions.iter_mut().find(|v| v.id == V2).unwrap();
        for b in v.metadata["bindings"].as_array_mut().unwrap() {
            if b["name"] == "MEDIA" {
                b["jurisdiction"] = json!("eu");
            }
        }
    }
    let skip = fake.requests().len();
    for e in [
        deploy(&fake, &dir, &bundle).result.unwrap_err(),
        setup_again(&fake, &dir).result.unwrap_err(),
    ] {
        assert_eq!(e.code.as_str(), "setup.bucket_jurisdiction");
        assert!(e.message.contains("plumblog-media (eu)"), "{}", e.message);
        assert!(!e.message.contains("make an empty one"), "{}", e.message);
    }
    assert_eq!(writes(&fake, skip), Vec::<String>::new());
}

/// An earlier version bound to another database would bring back that database's posts, or
/// none, with a green check: only an explicit `--to` does it.
#[test]
fn rollback_to_a_version_with_another_database_is_said_or_refused() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    ok(&deploy(&fake, &dir, &bundle));
    add_empty(&fake, "db-empty", "plumblog-old");
    {
        let mut st = fake.state();
        let v = st.versions.iter_mut().find(|v| v.id == V2).unwrap();
        let bindings = v.metadata["bindings"].as_array_mut().unwrap();
        let db = bindings.iter_mut().find(|b| b["name"] == "DB").unwrap();
        db["id"] = json!("db-empty");
    }
    // The last deploy went to `db-1` again.
    state::update(&dir.0, &[], |s| {
        s.d1.as_mut().unwrap().id = "db-empty".into();
    })
    .unwrap();
    fix_back(&fake, &dir, &bundle);
    let skip = fake.requests().len();
    let r = rollback(&fake, &dir, &RollbackOptions::default());
    assert_eq!(code(&r).as_str(), "rollback.other_data");
    assert_eq!(writes(&fake, skip), Vec::<String>::new());
    let said = r.result.unwrap_err().message;
    assert!(
        said.contains("db-empty") && said.contains("db-1") && said.contains("--to"),
        "{said}"
    );
    let to = RollbackOptions {
        to: Some(V2.into()),
        ..RollbackOptions::default()
    };
    // Gone since: no flag helps, and nothing is sent.
    let gone = fake.state().d1.iter().position(|d| d["uuid"] == "db-empty");
    let gone = fake.state().d1.remove(gone.unwrap());
    let skip = fake.requests().len();
    let r = rollback(
        &fake,
        &dir,
        &RollbackOptions {
            allow_older: true,
            ..to.clone()
        },
    );
    assert_eq!(code(&r).as_str(), "rollback.other_data");
    assert_eq!(writes(&fake, skip), Vec::<String>::new());
    let said = r.result.unwrap_err().message;
    assert!(
        said.contains("db-empty") && !said.contains("--to"),
        "{said}"
    );
    fake.state().d1.push(gone);
    let r = rollback(&fake, &dir, &to);
    ok(&r);
    assert!(r.out.contains("db-empty"), "{}", r.out);
    assert_eq!(active(&fake), V2);
    assert_eq!(load(&dir).d1.unwrap().id, "db-empty");
}

/// A version bound to `db-1` serves, made by a deploy whose record names it.
fn fix_back(fake: &Fake, dir: &TempDir, bundle: &std::path::Path) {
    {
        let mut st = fake.state();
        let mut v: Version = st.versions.iter().find(|v| v.id == V2).unwrap().clone();
        v.id = "by-hand".into();
        for b in v.metadata["bindings"].as_array_mut().unwrap() {
            if b["name"] == "DB" {
                b["id"] = json!("db-1");
            }
        }
        st.versions.push(v);
        let s = st.scripts.get_mut("plumblog").unwrap();
        s.versions.push("by-hand".into());
        s.deployments.insert(0, "by-hand".into());
    }
    ok(&deploy(fake, dir, bundle));
    assert_eq!(active(fake), V3);
    assert_eq!(bound(fake, "plumblog").0, json!("db-1"));
    // As if the version before this deploy were the one on the other database.
    state::update(&dir.0, &[], |s| {
        s.deploys.last_mut().unwrap().previous = Some(V2.into());
    })
    .unwrap();
}

/// A stored site key of another account and no secret: recording the key would make every
/// deploy inherit a secret that is not there.
#[test]
fn an_unlisted_key_without_a_secret_does_not_block_deploys() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    ok(&deploy(&fake, &dir, &bundle));
    {
        let mut st = fake.state();
        st.widgets.clear();
        let s = st.scripts.get_mut("plumblog").unwrap();
        s.secrets.remove("TURNSTILE_SECRET");
    }
    let setup = |opts: &SetupOptions| {
        let r = setup_with(&fake, &dir, opts, &migrations::bundled(), &en());
        setup_ok(&r);
        r.out
    };
    let out = setup(&SetupOptions::default());
    let line = out.lines().find(|l| l.contains("no TURNSTILE_SECRET"));
    let line = line.unwrap_or_else(|| panic!("{out}"));
    assert!(
        line.contains("blog setup --no-turnstile --yes-i-understand"),
        "{line}"
    );
    assert_eq!(load(&dir).turnstile_site_key, None);
    ok(&deploy(&fake, &dir, &bundle));
    // The command it names leads to a pair of one widget.
    setup(&SetupOptions {
        turnstile: plumblog_cli::setup::Turnstile::Off,
        ..SetupOptions::default()
    });
    setup(&SetupOptions::default());
    let w = fake.state().widgets[0].clone();
    assert_eq!(load(&dir).turnstile_site_key, Some(w.sitekey));
    assert_eq!(
        crate::setup::secret(&fake, "TURNSTILE_SECRET"),
        Some(w.secret)
    );
    ok(&deploy(&fake, &dir, &bundle));
}
