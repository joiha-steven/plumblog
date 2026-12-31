//! `blog rollback` after a stored secret: Cloudflare makes and deploys a new version of the same
//! code for every secret put or deleted (#978).

use super::known::{context, setup_again};
use super::{
    Migration, Options, RollbackOptions, V2, active, calls, client, code, deploy, deploy_with, en,
    load, ok, rollback, set_up,
};
use crate::fake_cf::{Change, Failure, Fake, State, Token, put_secret_as};
use crate::setup::ALL;
use crate::{GOOD, TempDir};
use plumblog_cli::deploy::OldKeys;
use plumblog_cli::text::Code;
use plumblog_cli::{migrations, one_token, stats};
use serde_json::json;
use std::path::{Path, PathBuf};

/// Another token of the owner's: only another value makes a new version.
const NEW: &str = "tok_NEW_9876543210abcdefABCDEF";

/// `blog deploy` as the command runs it: the token's step first.
fn deploy_command(
    fake: &Fake,
    dir: &TempDir,
    bundle: &Path,
    migs: &[Migration],
    token: &str,
) -> String {
    let text = en();
    let cx = context(dir, migs, &text);
    let opts = Options {
        bundle: Some(bundle.to_path_buf()),
        ..Options::default()
    };
    let run =
        |_: &mut _, _: &mut dyn std::io::Write| deploy_with(fake, dir, &opts, migs, &en()).result;
    let mut out = Vec::new();
    one_token::around(&mut client(fake, token), None, &cx, &mut out, run)
        .unwrap_or_else(|e| panic!("{}", e.message));
    String::from_utf8(out).unwrap()
}

pub(super) fn sync(fake: &Fake, dir: &TempDir) -> String {
    sync_as(fake, dir, GOOD)
}

fn sync_as(fake: &Fake, dir: &TempDir, token: &str) -> String {
    let (migs, text) = (migrations::bundled(), en());
    let mut out = Vec::new();
    let cx = context(dir, &migs, &text);
    one_token::sync(&mut client(fake, token), None, &cx, &mut out);
    String::from_utf8(out).unwrap()
}

fn connect(fake: &Fake, dir: &TempDir) {
    const READ: &str = "stats_read_SECRETvalue0123456789";
    fake.state().tokens.insert(READ.into(), Token::user(ALL));
    let (migs, text) = (migrations::bundled(), en());
    let cx = context(dir, &migs, &text);
    let token = stats::read_token(
        &dir.0,
        &|k| (k == "STATS_READ_TOKEN").then(|| READ.into()),
        &cx,
    )
    .unwrap()
    .unwrap();
    let mut out = Vec::new();
    let r = stats::connect(&mut client(fake, GOOD), None, &token, &cx, &mut out);
    r.unwrap_or_else(|e| panic!("{}", e.message));
    let out = String::from_utf8(out).unwrap();
    assert!(!out.contains("--allow-older"), "{out}");
}

fn deployed() -> (Fake, TempDir, PathBuf) {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state().tokens.insert(NEW.into(), Token::user(ALL));
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(active(&fake), V2);
    (fake, dir, bundle)
}

fn plain() -> RollbackOptions {
    RollbackOptions::default()
}

#[test]
fn after_two_deploys_a_plain_rollback_goes_back() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state().tokens.insert(NEW.into(), Token::user(ALL));
    let migs = migrations::bundled();
    deploy_command(&fake, &dir, &bundle, &migs, GOOD);
    let first = active(&fake);
    deploy_command(&fake, &dir, &bundle, &migs, NEW);
    let second = active(&fake);
    // What served just before the second deploy: the first one's code, with the token stored.
    let before = load(&dir).deploys[1].previous.clone().unwrap();
    assert_ne!(before, first);
    // The next in the fake's own series of versions a secret made.
    assert!(before.contains("-9000-"), "{before}");
    let r = rollback(&fake, &dir, &plain());
    ok(&r);
    assert_eq!(active(&fake), before);
    let says = format!("Version {before} now serves all requests (before: {second}).");
    assert!(r.out.contains(&says), "{}", r.out);
    assert!(!r.out.contains("Warning"), "{}", r.out);
}

/// Every command that stores or deletes a secret.
#[test]
fn a_secret_any_command_stored_does_not_stop_a_rollback() {
    type Step = fn(&Fake, &TempDir);
    let steps: [(&str, Step); 4] = [
        ("setup", |f, d| {
            // A secret somebody removed: setup makes it again.
            f.state()
                .scripts
                .get_mut("plumblog")
                .unwrap()
                .secrets
                .clear();
            crate::setup::ok(&setup_again(f, d));
        }),
        ("stats connect", connect),
        ("the token's step", |f, d| drop(sync(f, d))),
        ("a deleted secret", |f, d| {
            connect(f, d);
            f.exec("db-1", "INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('stats_token_id', '\"gone\"', 1)");
            sync(f, d);
        }),
    ];
    for (what, step) in steps {
        let (fake, dir, bundle) = deployed();
        let skip = fake.requests().len();
        step(&fake, &dir);
        let sent = calls(&fake.requests(), skip);
        assert!(
            sent.iter()
                .any(|c| c.contains("/secrets") && !c.starts_with("GET")),
            "{what}"
        );
        if what == "a deleted secret" {
            assert!(
                sent.iter()
                    .any(|c| c.starts_with("DELETE") && c.contains("/secrets/")),
                "{sent:?}"
            );
        }
        let before = active(&fake);
        assert_ne!(before, V2, "{what}");
        ok(&deploy(&fake, &dir, &bundle));
        let r = rollback(&fake, &dir, &plain());
        assert!(r.result.is_ok(), "{what}: {:?}", r.result);
        assert_eq!(active(&fake), before, "{what}");
    }
}

/// The guard itself: the same code through a secret's version is as old as its deploy.
#[test]
fn an_older_code_with_a_new_secret_still_needs_allow_older() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state().tokens.insert(NEW.into(), Token::user(ALL));
    let mut migs = migrations::bundled();
    deploy_command(&fake, &dir, &bundle, &migs, GOOD);
    migs.push(Migration {
        name: "0099_extra.sql".into(),
        sql: "CREATE TABLE extra (x INTEGER);".into(),
    });
    deploy_command(&fake, &dir, &bundle, &migs, NEW);
    let now = active(&fake);
    let r = rollback(&fake, &dir, &plain());
    assert_eq!(code(&r), Code::RollbackOlder);
    let msg = r.result.unwrap_err().message;
    assert!(
        msg.contains("0099_extra.sql") && msg.contains("--allow-older"),
        "{msg}"
    );
    assert_eq!(active(&fake), now);
    let allowed = RollbackOptions {
        allow_older: true,
        ..plain()
    };
    let r = rollback(&fake, &dir, &allowed);
    ok(&r);
    assert!(r.out.contains("0099_extra.sql"), "{}", r.out);
}

const PUT: &str = "PUT /accounts/acc1/workers/scripts/plumblog/secrets";
const LIVE: &str = "GET /accounts/acc1/workers/scripts/plumblog/deployments";

/// Somebody else uploads a version of other code on the same data, and maybe deploys it.
fn other_code(st: &mut State, live: bool) {
    let mut v = st.versions.iter().find(|v| v.id == V2).unwrap().clone();
    v.id = "theirs".into();
    st.versions.push(v);
    let mut kept = st.kept[V2].clone();
    kept.etag = "theirs".into();
    st.kept.insert("theirs".into(), kept);
    let s = st.scripts.get_mut("plumblog").unwrap();
    s.versions.push("theirs".into());
    if live {
        s.deployments.insert(0, "theirs".into());
    }
}

/// Whose code the secret's version runs is not certain: it is said at once, the secret stays
/// stored, and a rollback to that version is refused as before.
#[test]
fn a_version_whose_code_is_not_certain_is_not_recorded() {
    type Setup = fn(&Fake);
    let cases: [(&str, Setup); 2] = [
        ("deployed before the secret", |f| {
            let mut st = f.state();
            st.meanwhile
                .push((PUT.into(), Box::new(|st| other_code(st, true))));
        }),
        ("deployed after the secret", |f| {
            let later: Change = Box::new(|st| {
                st.meanwhile
                    .push((LIVE.into(), Box::new(|st| other_code(st, true))));
            });
            f.state().meanwhile.push((PUT.into(), later));
        }),
    ];
    for (what, arrange) in cases {
        let (fake, dir, bundle) = deployed();
        arrange(&fake);
        let said = sync(&fake, &dir);
        assert!(fake.state().meanwhile.is_empty(), "{what}");
        let stored = fake.state().scripts["plumblog"].secrets.clone();
        assert_eq!(
            stored.get("CLOUDFLARE_TOKEN").map(String::as_str),
            Some(GOOD)
        );
        assert!(said.contains("--allow-older"), "{what}: {said}");
        ok(&deploy(&fake, &dir, &bundle));
        let now = active(&fake);
        let r = rollback(&fake, &dir, &plain());
        assert_eq!(code(&r), Code::RollbackOlder, "{what}");
        assert!(
            r.result.unwrap_err().message.contains("no record"),
            "{what}"
        );
        assert_eq!(active(&fake), now, "{what}");
    }
}

/// The version it made could not be read, so it is not recorded: said, and a rollback finds the
/// proof itself.
#[test]
fn a_version_blog_could_not_read_is_proven_later() {
    let (fake, dir, bundle) = deployed();
    let later: Change = Box::new(|st| st.fail_on.push((LIVE.into(), Failure::Status(400))));
    fake.state().meanwhile.push((PUT.into(), later));
    let said = sync(&fake, &dir);
    assert!(said.contains("--allow-older"), "{said}");
    assert!(load(&dir).deploys[0].same_code.is_empty());
    let before = active(&fake);
    ok(&deploy(&fake, &dir, &bundle));
    ok(&rollback(&fake, &dir, &plain()));
    assert_eq!(active(&fake), before);
}

/// Other code deployed from elsewhere: no record says what that version runs, and a secret `blog`
/// stores on top of it does not make it known.
#[test]
fn a_secret_on_unknown_code_is_still_unknown() {
    let (fake, dir, bundle) = deployed();
    {
        let mut st = fake.state();
        other_code(&mut st, true);
    }
    sync(&fake, &dir);
    assert!(load(&dir).deploys[0].same_code.is_empty());
    ok(&deploy(&fake, &dir, &bundle));
    let r = rollback(&fake, &dir, &plain());
    assert_eq!(code(&r), Code::RollbackOlder);
    assert!(r.result.unwrap_err().message.contains("no record"));
}

/// After a rollback the newest upload is not live, and Cloudflare then refuses any secret.
#[test]
fn a_secret_refused_after_a_rollback_is_said_plainly_and_the_deploy_stores_it() {
    let (fake, dir, bundle) = deployed();
    let migs = migrations::bundled();
    ok(&deploy(&fake, &dir, &bundle));
    ok(&rollback(&fake, &dir, &plain()));
    assert_eq!(active(&fake), V2);
    let said = sync(&fake, &dir);
    assert!(
        said.contains("CLOUDFLARE_TOKEN was not changed") && said.contains("Run `blog deploy`"),
        "{said}"
    );
    assert_eq!(active(&fake), V2);
    let stored = |f: &Fake| {
        f.state().scripts["plumblog"]
            .secrets
            .contains_key("CLOUDFLARE_TOKEN")
    };
    assert!(!stored(&fake));
    let out = deploy_command(&fake, &dir, &bundle, &migs, GOOD);
    assert!(stored(&fake));
    assert!(!out.contains("was not changed"), "{out}");
    ok(&rollback(&fake, &dir, &plain()));
    assert_eq!(active(&fake), V2);
}

#[test]
fn the_same_value_again_makes_no_version_and_no_noise() {
    let (fake, dir, _) = deployed();
    sync(&fake, &dir);
    let (live, state) = (active(&fake), load(&dir));
    let said = sync(&fake, &dir);
    assert_eq!(active(&fake), live);
    assert!(!said.contains("--allow-older"), "{said}");
    assert_eq!(load(&dir), state);
}

const ADMIN: Option<&str> = Some("secret");

fn put(fake: &Fake, name: &str, value: &str, trigger: Option<&str>) {
    put_secret_as(&mut fake.state(), "plumblog", (name, value), trigger);
}

/// Changed in the admin or by the API: Cloudflare says that only a secret changed, and what
/// served before is on record.
#[test]
fn a_secret_changed_elsewhere_is_the_code_before_it() {
    type Change = fn(&Fake, &TempDir);
    let cases: [(&str, Change); 3] = [
        ("one", |f, _| put(f, "MAIL_KEY", "a", ADMIN)),
        ("two", |f, _| {
            put(f, "MAIL_KEY", "a", ADMIN);
            put(f, "MAIL_KEY", "b", ADMIN);
        }),
        ("around one of blog's", |f, d| {
            put(f, "MAIL_KEY", "a", ADMIN);
            sync(f, d);
            put(f, "OTHER_KEY", "a", ADMIN);
        }),
    ];
    for (what, change) in cases {
        let (fake, dir, bundle) = deployed();
        change(&fake, &dir);
        let before = active(&fake);
        ok(&deploy(&fake, &dir, &bundle));
        let r = rollback(&fake, &dir, &plain());
        assert!(r.result.is_ok(), "{what}: {:?}", r.result);
        assert_eq!(active(&fake), before, "{what}");
    }
}

/// Without that proof it stays unknown, and refused.
#[test]
fn a_version_not_proven_to_change_only_a_secret_is_refused() {
    type Change = fn(&Fake);
    let cases: [(&str, Change); 5] = [
        ("made by another call", |f| {
            put(f, "MAIL_KEY", "a", Some("create_version_api"));
        }),
        ("cause not said", |f| put(f, "MAIL_KEY", "a", None)),
        ("other code", |f| {
            put(f, "MAIL_KEY", "a", ADMIN);
            let live = active(f);
            f.state().kept.get_mut(&live).unwrap().etag = "theirs".into();
        }),
        ("on code no record knows", |f| {
            other_code(&mut f.state(), true);
            put(f, "MAIL_KEY", "a", ADMIN);
        }),
        ("a chain with one of another cause", |f| {
            put(f, "MAIL_KEY", "a", Some("create_version_api"));
            put(f, "MAIL_KEY", "b", ADMIN);
        }),
    ];
    for (what, change) in cases {
        let (fake, dir, bundle) = deployed();
        change(&fake);
        ok(&deploy(&fake, &dir, &bundle));
        let now = active(&fake);
        let r = rollback(&fake, &dir, &plain());
        assert_eq!(code(&r), Code::RollbackOlder, "{what}");
        assert_eq!(active(&fake), now, "{what}");
    }
    // The traffic was split when the secret changed.
    let (fake, dir, bundle) = deployed();
    put(&fake, "MAIL_KEY", "a", ADMIN);
    let secret = active(&fake);
    ok(&deploy(&fake, &dir, &bundle));
    let now = active(&fake);
    let all = |v: &str| json!([{"version_id": v, "percentage": 100}]);
    fake.state().deployments_override = Some(json!({"deployments": [
        {"id": "3", "versions": all(&now)},
        {"id": "2", "versions": all(&secret)},
        {"id": "1", "versions": [{"version_id": V2, "percentage": 60},
                                 {"version_id": "theirs", "percentage": 40}]},
    ]}));
    let r = rollback(&fake, &dir, &plain());
    assert_eq!(code(&r), Code::RollbackOlder);
}

/// A version whose token has another value than the live one's, and what is live.
fn old_keys() -> (Fake, TempDir, PathBuf, String, String) {
    let (fake, dir, bundle) = deployed();
    fake.state().tokens.insert(NEW.into(), Token::user(ALL));
    sync(&fake, &dir);
    put(&fake, "MAIL_KEY", "old", ADMIN);
    let old = active(&fake);
    put(&fake, "MAIL_KEY", "new", ADMIN);
    sync_as(&fake, &dir, NEW);
    ok(&deploy(&fake, &dir, &bundle));
    let now = active(&fake);
    (fake, dir, bundle, old, now)
}

fn back_to(v: &str, allow_old_keys: bool) -> RollbackOptions {
    RollbackOptions {
        to: Some(v.into()),
        old_keys: if allow_old_keys {
            OldKeys::BringBack
        } else {
            OldKeys::Refuse
        },
        ..plain()
    }
}

fn forced(fake: &Fake) -> usize {
    let all = fake.requests();
    all.iter().filter(|r| r.query.contains("force")).count()
}

#[test]
fn old_secret_values_come_back_only_on_purpose() {
    let (fake, dir, bundle, old, now) = old_keys();
    let r = rollback(&fake, &dir, &back_to(&old, false));
    assert_eq!(code(&r), Code::RollbackOldKeys);
    let msg = r.result.unwrap_err().message;
    let way = format!("blog rollback --to {old} --allow-old-keys");
    assert!(msg.contains(&way), "{msg}");
    assert_eq!((active(&fake), forced(&fake)), (now.clone(), 0));
    assert!(load(&dir).rollbacks.is_empty());

    let r = rollback(&fake, &dir, &back_to(&old, true));
    ok(&r);
    assert_eq!((active(&fake), forced(&fake)), (old.clone(), 1));
    assert!(r.out.contains("MAIL_KEY"), "{}", r.out);
    // Cloudflare takes no secret until the next deploy: the owner is told, and it does it.
    assert!(
        r.out.contains("CLOUDFLARE_TOKEN was not changed") && r.out.contains("`blog deploy`"),
        "{}",
        r.out
    );
    let out = deploy_command(&fake, &dir, &bundle, &migrations::bundled(), NEW);
    let live = active(&fake);
    let st = fake.state();
    assert_eq!(st.kept[&live].secrets["CLOUDFLARE_TOKEN"], NEW, "{out}");
    assert_eq!(st.kept[&live].secrets["MAIL_KEY"], "new");
}

/// Undoing what this very command did needs no flag: those values were live a minute ago.
#[test]
fn a_failed_check_goes_back_through_other_secret_values() {
    let (fake, dir, bundle, old, now) = old_keys();
    fake.state().site.home_status = Some((old.clone(), 503));
    let r = rollback(&fake, &dir, &back_to(&old, true));
    assert_eq!(code(&r), Code::SmokeFailed);
    assert_eq!(active(&fake), now);

    fake.state().site.home_status = None;
    ok(&rollback(&fake, &dir, &back_to(&old, true)));
    let next = "00000000-0000-4000-8000-000000000004";
    fake.state().site.home_status = Some((next.into(), 503));
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::SmokeFailed);
    assert_eq!(active(&fake), old);
}
