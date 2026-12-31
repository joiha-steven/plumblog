//! `blog setup` and `blog deploy` store the token they run with as the Worker secret
//! `CLOUDFLARE_TOKEN` (decision 2026-12-14-one-token-stored): checked with reads first, nothing
//! minted, the old minted stats token revoked by id and name only, no value ever shown.

use super::{GOOD, TempDir, client};
use crate::fake_cf::tokens::Made;
use crate::fake_cf::{Failure, Fake, Token};
use crate::setup::{ALL, ok, run_with, secret, site};
use plumblog_cli::migrations;
use plumblog_cli::one_token;
use plumblog_cli::setup::{Context, Options};
use plumblog_cli::text::Text;

const NOW: i64 = 1_790_000_000_000;
const DB: &str = "db-1";
const ONE: &str = "CLOUDFLARE_TOKEN";
const STATS_ON: &str =
    "INSERT OR REPLACE INTO plugins (id, enabled, updated_at) VALUES ('stats', 1, 1)";
const UPDATES_ON: &str = "INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('admin_updates', 'true', 1)";
const OLD_VALUE: &str = "old_minted_SECRETvalue0123456789";

/// A site set up by `blog setup`, whose owner's token then holds `perms`.
fn set_up(perms: &[&'static str]) -> (Fake, TempDir) {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    ok(&run_with(
        &fake,
        &dir,
        &Options::default(),
        &migrations::bundled(),
        &Text::new("en"),
    ));
    fake.state().tokens.insert(GOOD.into(), Token::user(perms));
    // `blog setup` itself stores the token: start each test from a Worker without it.
    fake.state()
        .scripts
        .get_mut("plumblog")
        .unwrap()
        .secrets
        .remove(ONE);
    (fake, dir)
}

fn all_but(word: &str) -> Vec<&'static str> {
    ALL.iter().copied().filter(|p| !p.contains(word)).collect()
}

fn with_cx<T>(dir: &TempDir, f: impl FnOnce(&Context) -> T) -> T {
    let migs = migrations::bundled();
    let text = Text::new("en");
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: NOW,
        text: &text,
    };
    f(&cx)
}

/// What `sync` printed; checked to hold no token.
fn sync(fake: &Fake, dir: &TempDir) -> String {
    let mut c = client(fake, GOOD);
    let mut out = Vec::new();
    with_cx(dir, |cx| one_token::sync(&mut c, None, cx, &mut out));
    let out = String::from_utf8(out).unwrap();
    hidden(dir, &out);
    out
}

fn hidden(dir: &TempDir, shown: &str) {
    for value in [GOOD, OLD_VALUE, "SECRETvalue"] {
        assert!(!shown.contains(value), "{shown}");
    }
    let state = std::fs::read_to_string(dir.0.join("site.local.toml")).unwrap_or_default();
    assert!(!state.contains(GOOD) && !state.contains("SECRETvalue"));
}

fn put_secret(fake: &Fake, name: &str, value: &str) {
    let mut st = fake.state();
    let secrets = &mut st.scripts.get_mut("plumblog").unwrap().secrets;
    secrets.insert(name.into(), value.into());
}

/// A token `blog` minted before, still on the account.
fn old_token(fake: &Fake, id: &str, name: &str) {
    fake.state().made.push(Made {
        id: id.into(),
        name: name.into(),
        value: OLD_VALUE.into(),
    });
}

fn stats_marker(fake: &Fake, id: &str) {
    fake.exec(
        DB,
        &format!(
            "INSERT OR REPLACE INTO settings (key, value_json, updated_at) \
             VALUES ('stats_token_id', '\"{id}\"', 1)"
        ),
    );
}

fn marker_left(fake: &Fake) -> bool {
    fake.count(
        DB,
        "SELECT COUNT(*) FROM settings WHERE key = 'stats_token_id'",
    ) == 1
}

fn token_calls(fake: &Fake, method: &str) -> usize {
    fake.requests()
        .iter()
        .filter(|r| r.method == method && r.path.starts_with("/accounts/acc1/tokens"))
        .filter(|r| !r.path.ends_with("/verify"))
        .count()
}

#[test]
fn a_deploy_stores_the_run_token_and_mints_nothing() {
    let (fake, dir) = set_up(ALL);
    fake.exec(DB, STATS_ON);
    fake.exec(DB, UPDATES_ON);
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, ONE).as_deref(), Some(GOOD), "{out}");
    assert_eq!(secret(&fake, "STATS_ACCOUNT_ID").as_deref(), Some("acc1"));
    assert_eq!(secret(&fake, "UPDATE_TOKEN"), None);
    assert_eq!(secret(&fake, "STATS_READ_TOKEN"), None);
    assert!(fake.state().made.is_empty());
    assert_eq!(token_calls(&fake, "POST"), 0, "{out}");
    assert!(out.contains(ONE), "{out}");
}

#[test]
fn a_second_deploy_is_stable() {
    let (fake, dir) = set_up(ALL);
    fake.exec(DB, STATS_ON);
    let first = sync(&fake, &dir);
    let second = sync(&fake, &dir);
    assert_eq!(first, second);
    assert_eq!(secret(&fake, ONE).as_deref(), Some(GOOD));
    assert_eq!(token_calls(&fake, "POST") + token_calls(&fake, "DELETE"), 0);
}

#[test]
fn a_token_without_d1_is_not_stored_and_says_which_permission() {
    let (fake, dir) = set_up(&all_but("D1"));
    stats_marker(&fake, "tid-9");
    old_token(&fake, "tid-9", "plumblog plumblog stats");
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, ONE), None, "{out}");
    assert!(out.contains("Account | D1 | Edit"), "{out}");
    assert!(out.contains("not stored"), "{out}");
    assert_eq!(fake.state().made.len(), 1, "nothing revoked");
}

#[test]
fn analytics_is_needed_only_while_stats_uses_the_token() {
    let (fake, dir) = set_up(&all_but("Analytics"));
    fake.exec(DB, STATS_ON);
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, ONE), None, "{out}");
    assert_eq!(secret(&fake, "STATS_ACCOUNT_ID"), None, "{out}");
    assert!(out.contains("Account | Account Analytics | Read"), "{out}");

    // Stats off and never connected: the same token is enough.
    fake.exec(DB, "UPDATE plugins SET enabled = 0 WHERE id = 'stats'");
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, ONE).as_deref(), Some(GOOD), "{out}");
    assert_eq!(secret(&fake, "STATS_ACCOUNT_ID"), None);

    // Connected (an old read token): Analytics is needed again.
    fake.state()
        .scripts
        .get_mut("plumblog")
        .unwrap()
        .secrets
        .remove(ONE);
    put_secret(&fake, "STATS_READ_TOKEN", OLD_VALUE);
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, ONE), None, "{out}");
    assert_eq!(
        secret(&fake, "STATS_READ_TOKEN").as_deref(),
        Some(OLD_VALUE)
    );
}

#[test]
fn the_old_stats_token_is_revoked_by_id_under_its_minted_name_only() {
    let (fake, dir) = set_up(ALL);
    fake.exec(DB, STATS_ON);
    put_secret(&fake, "STATS_READ_TOKEN", OLD_VALUE);
    put_secret(&fake, "STATS_ACCOUNT_ID", "acc1");
    stats_marker(&fake, "tid-9");
    old_token(&fake, "tid-9", "plumblog plumblog stats");
    old_token(&fake, "tid-10", "plumblog plumblog stats");
    let out = sync(&fake, &dir);
    let left: Vec<String> = fake.state().made.iter().map(|t| t.id.clone()).collect();
    assert_eq!(left, ["tid-10"], "only the recorded id: {out}");
    assert_eq!(secret(&fake, "STATS_READ_TOKEN"), None);
    assert!(!marker_left(&fake));
    assert_eq!(token_calls(&fake, "GET"), 1, "one id read, never the list");
}

#[test]
fn a_stats_token_of_another_name_is_left_and_named() {
    let (fake, dir) = set_up(ALL);
    put_secret(&fake, "STATS_READ_TOKEN", OLD_VALUE);
    put_secret(&fake, "STATS_ACCOUNT_ID", "acc1");
    stats_marker(&fake, "tid-9");
    old_token(&fake, "tid-9", "plumblog otherblog stats");
    let out = sync(&fake, &dir);
    assert_eq!(fake.state().made.len(), 1, "{out}");
    assert!(out.contains("plumblog otherblog stats"), "{out}");
    assert_eq!(secret(&fake, "STATS_READ_TOKEN"), None);
    assert!(!marker_left(&fake));
}

#[test]
fn the_new_tokens_own_id_and_a_gone_one_are_never_revoked() {
    for id in ["t1", "tid-404"] {
        let (fake, dir) = set_up(ALL);
        stats_marker(&fake, id);
        old_token(&fake, "t1", "plumblog plumblog stats");
        let out = sync(&fake, &dir);
        assert_eq!(fake.state().made.len(), 1, "{id}: {out}");
        assert_eq!(token_calls(&fake, "DELETE"), 0, "{id}");
        assert!(!marker_left(&fake), "{id}: {out}");
        assert_eq!(secret(&fake, ONE).as_deref(), Some(GOOD));
    }
}

#[test]
fn a_failed_revoke_keeps_the_old_secret_and_id_for_next_time() {
    let (fake, dir) = set_up(ALL);
    put_secret(&fake, "STATS_READ_TOKEN", OLD_VALUE);
    put_secret(&fake, "STATS_ACCOUNT_ID", "acc1");
    stats_marker(&fake, "tid-9");
    old_token(&fake, "tid-9", "plumblog plumblog stats");
    fake.fail_on("DELETE /accounts/acc1/tokens/tid-9", Failure::Status(400));
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, ONE).as_deref(), Some(GOOD), "{out}");
    assert_eq!(
        secret(&fake, "STATS_READ_TOKEN").as_deref(),
        Some(OLD_VALUE)
    );
    assert!(marker_left(&fake));
    assert!(out.contains("next"), "{out}");
    // The next deploy finishes the job.
    sync(&fake, &dir);
    assert!(fake.state().made.is_empty());
    assert!(!marker_left(&fake));
}

#[test]
fn the_old_updater_secret_is_left_for_the_worker_and_said() {
    // A user token is not on the account's list: it reads its own policies at /user.
    let mut may = ALL.to_vec();
    may.push("User | API Tokens | Read");
    let (fake, dir) = set_up(&may);
    put_secret(&fake, "UPDATE_TOKEN", OLD_VALUE);
    old_token(&fake, "tid-9", "plumblog plumblog updater");
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, ONE).as_deref(), Some(GOOD), "{out}");
    // A secret cannot be read back: without listing, `blog` cannot learn its id.
    assert_eq!(secret(&fake, "UPDATE_TOKEN").as_deref(), Some(OLD_VALUE));
    assert_eq!(fake.state().made.len(), 1);
    // Only its own id is read back, to learn the cron may read tokens; nothing is revoked.
    assert_eq!(token_calls(&fake, "GET"), 1);
    assert_eq!(token_calls(&fake, "DELETE"), 0);
    let asked = |p: &str| fake.requests().iter().any(|r| r.path == p);
    assert!(asked("/user/tokens/t1"), "{out}");
    assert!(out.contains("UPDATE_TOKEN"), "{out}");
    assert!(out.contains("removed automatically"), "{out}");
}

#[test]
fn the_updater_line_is_said_only_when_the_token_was_stored() {
    let (fake, dir) = set_up(&all_but("D1"));
    put_secret(&fake, "UPDATE_TOKEN", OLD_VALUE);
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, ONE), None, "{out}");
    assert!(!out.contains("removed automatically"), "{out}");
}

/// An old stats token `blog` minted, recorded and stored, with stats on.
fn old_stats(fake: &Fake) {
    fake.exec(DB, STATS_ON);
    put_secret(fake, "STATS_READ_TOKEN", OLD_VALUE);
    put_secret(fake, "STATS_ACCOUNT_ID", "acc1");
    stats_marker(fake, "tid-9");
    old_token(fake, "tid-9", "plumblog plumblog stats");
}

#[test]
fn an_unknown_analytics_answer_stores_nothing_and_keeps_the_old_setup() {
    // The Worker reads statistics with CLOUDFLARE_TOKEN first: storing one that may not read
    // them would stop the statistics (the admin's Replace refuses it the same way).
    let (fake, dir) = set_up(ALL);
    old_stats(&fake);
    fake.fail_on(
        "POST /accounts/acc1/analytics_engine/sql",
        Failure::Status(500),
    );
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, ONE), None, "{out}");
    assert_eq!(fake.state().made.len(), 1, "not revoked: {out}");
    assert_eq!(token_calls(&fake, "DELETE"), 0);
    assert_eq!(
        secret(&fake, "STATS_READ_TOKEN").as_deref(),
        Some(OLD_VALUE)
    );
    assert!(marker_left(&fake));
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(out.contains("couldn't confirm"), "{out}");
    assert!(out.contains("old setup is kept"), "{out}");
    // A later run that can tell stores it and finishes the job.
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, ONE).as_deref(), Some(GOOD), "{out}");
    assert!(fake.state().made.is_empty());
    assert!(!marker_left(&fake));
}

#[test]
fn a_token_that_cannot_read_tokens_is_stored_and_the_old_one_kept() {
    // Reading a token by id needs API Tokens permission: without it, a 403.
    let (fake, dir) = set_up(&all_but("API Tokens"));
    old_stats(&fake);
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, ONE).as_deref(), Some(GOOD), "{out}");
    assert_eq!(fake.state().made.len(), 1, "{out}");
    assert_eq!(token_calls(&fake, "DELETE"), 0);
    assert_eq!(
        secret(&fake, "STATS_READ_TOKEN").as_deref(),
        Some(OLD_VALUE)
    );
    assert!(marker_left(&fake));
    assert!(out.contains("next `blog deploy` tries again"), "{out}");
}

#[test]
fn an_updater_token_this_token_cannot_read_is_left_to_the_owner_not_promised_away() {
    let (fake, dir) = set_up(&all_but("API Tokens"));
    old_stats(&fake);
    put_secret(&fake, "UPDATE_TOKEN", OLD_VALUE);
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, ONE).as_deref(), Some(GOOD), "{out}");
    assert!(!out.contains("within a few minutes."), "no promise: {out}");
    assert!(out.contains("can't be removed automatically"), "{out}");
    assert!(out.contains("Account API Tokens"), "{out}");
    assert!(out.contains("\"plumblog plumblog updater\""), "{out}");
}

/// What `sync` said of the old updater secret when run with `token`.
#[derive(Debug, PartialEq)]
enum Said {
    Left,
    ByHand,
    Unchecked,
}

fn said(token: Token, break_read: bool) -> (Said, String) {
    let (fake, dir) = set_up(ALL);
    fake.state().tokens.insert(GOOD.into(), token);
    if break_read {
        // Once per try: the client retries a 500.
        for _ in 0..6 {
            fake.fail_on("GET /accounts/acc1/tokens/t1", Failure::Status(500));
        }
    }
    put_secret(&fake, "UPDATE_TOKEN", OLD_VALUE);
    let out = sync(&fake, &dir);
    let said = if out.contains("could not check") {
        Said::Unchecked
    } else if out.contains("can't be removed automatically") {
        Said::ByHand
    } else {
        assert!(out.contains("removed automatically within"), "{out}");
        Said::Left
    };
    (said, out)
}

#[test]
fn the_updater_token_is_promised_away_only_to_a_token_that_may_revoke_it() {
    // #923: reading the account's tokens is not enough, the cron has to delete one.
    let account = |perms: &[&'static str]| Token {
        owner: crate::fake_cf::Owner::Account("acc1".into()),
        ..Token::user(perms)
    };
    let mut read_only = all_but("API Tokens");
    read_only.push("Account | Account API Tokens | Read");
    let mut user_read = ALL.to_vec();
    user_read.push("User | API Tokens | Read");
    assert_eq!(said(account(ALL), false).0, Said::Left);
    assert_eq!(said(Token::user(&user_read), false).0, Said::Left);
    assert_eq!(said(account(&read_only), false).0, Said::ByHand);
    assert_eq!(
        said(Token::user(&all_but("API Tokens")), false).0,
        Said::ByHand
    );
}

#[test]
fn a_user_token_that_cannot_read_its_own_policies_is_not_told_to_add_what_it_has() {
    // A token made in My Profile with exactly what `blog` asks for: neither path answers.
    let (said, out) = said(Token::user(ALL), false);
    assert_eq!(said, Said::Unchecked, "{out}");
    assert!(!out.contains("Add the permission"), "{out}");
    assert!(out.contains("can't read its own permissions"), "{out}");
    assert!(out.contains("Account | Account API Tokens | Edit"), "{out}");
}

#[test]
fn an_answer_that_is_no_answer_is_said_as_unchecked_with_what_came_back() {
    let (said, out) = said(Token::user(ALL), true);
    assert_eq!(said, Said::Unchecked, "{out}");
    assert!(!out.contains("Add the permission"), "{out}");
    assert!(!out.contains("can't read its own permissions"), "{out}");
}

#[test]
fn an_updater_token_on_a_site_without_stats_is_not_promised_away_either() {
    // No stats marker, no stats secret, the plugin off: the stats part reads no token, so the
    // updater line asks on its own whether the cron's token read would be refused.
    let (fake, dir) = set_up(&all_but("API Tokens"));
    put_secret(&fake, "UPDATE_TOKEN", OLD_VALUE);
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, ONE).as_deref(), Some(GOOD), "{out}");
    assert_eq!(secret(&fake, "UPDATE_TOKEN").as_deref(), Some(OLD_VALUE));
    assert_eq!(token_calls(&fake, "DELETE"), 0);
    assert!(!out.contains("within a few minutes."), "no promise: {out}");
    assert!(out.contains("can't be removed automatically"), "{out}");
    assert!(out.contains("Account API Tokens"), "{out}");
    assert!(out.contains("`blog deploy` again"), "{out}");
}

#[test]
fn a_sync_that_cannot_start_says_so_in_one_line() {
    let (fake, dir) = set_up(ALL);
    // A token Cloudflare rejects: deploy::start fails before anything is read.
    let mut c = client(&fake, "rejected_SECRETvalue0123456789abcdef");
    let mut out = Vec::new();
    with_cx(&dir, |cx| one_token::sync(&mut c, None, cx, &mut out));
    let out = String::from_utf8(out).unwrap();
    hidden(&dir, &out);
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(out.contains("the token was not stored"), "{out}");
    assert_eq!(secret(&fake, ONE), None);
    // A folder with no site stays silent: the command that follows says so.
    let empty = TempDir::new();
    let mut out = Vec::new();
    with_cx(&empty, |cx| one_token::sync(&mut c, None, cx, &mut out));
    assert!(out.is_empty(), "{}", String::from_utf8_lossy(&out));
}

#[test]
fn a_site_from_before_the_marker_is_told_the_next_deploy_stores_the_token() {
    let (fake, dir) = set_up(ALL);
    {
        let mut st = fake.state();
        for v in &mut st.versions {
            if let Some(b) = v.metadata["bindings"].as_array_mut() {
                b.retain(|b| b["name"] != "PLUMBLOG_SITE_ID");
            }
        }
    }
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, ONE), None, "{out}");
    assert!(out.contains("next `blog deploy` stores the token"), "{out}");
}

#[test]
fn a_failed_store_never_shows_the_token_and_revokes_nothing() {
    for failure in [Failure::EchoBody, Failure::EchoToken] {
        let (fake, dir) = set_up(ALL);
        stats_marker(&fake, "tid-9");
        old_token(&fake, "tid-9", "plumblog plumblog stats");
        fake.fail_body("\"CLOUDFLARE_TOKEN\"", failure);
        let out = sync(&fake, &dir);
        assert_eq!(secret(&fake, ONE), None, "{out}");
        assert_eq!(fake.state().made.len(), 1, "{out}");
        assert!(marker_left(&fake));
    }
}

#[test]
fn stats_connect_without_a_token_of_the_owners_stores_the_run_token() {
    let (fake, dir) = set_up(ALL);
    let mut c = client(&fake, GOOD);
    let mut out = Vec::new();
    let r = with_cx(&dir, |cx| {
        one_token::connect_stats(&mut c, None, cx, &mut out)
    });
    let out = String::from_utf8(out).unwrap();
    hidden(&dir, &out);
    assert!(r.is_ok(), "{out}");
    assert_eq!(secret(&fake, ONE).as_deref(), Some(GOOD));
    assert_eq!(secret(&fake, "STATS_ACCOUNT_ID").as_deref(), Some("acc1"));
    assert!(fake.state().made.is_empty());

    let (fake, dir) = set_up(&all_but("Analytics"));
    let mut c = client(&fake, GOOD);
    let mut out = Vec::new();
    let r = with_cx(&dir, |cx| {
        one_token::connect_stats(&mut c, None, cx, &mut out)
    });
    let Err(f) = r else {
        panic!("stored without Analytics")
    };
    assert!(
        f.message.contains("Account | Account Analytics | Read"),
        "{}",
        f.message
    );
    assert!(!f.message.contains(GOOD));
    assert_eq!(secret(&fake, ONE), None);
}

#[test]
fn a_worker_that_is_not_this_folders_site_gets_no_secret() {
    let (fake, dir) = set_up(ALL);
    plumblog_cli::state::update(&dir.0, &[], |s| {
        s.script_marker = Some("someone-else".into());
    })
    .unwrap();
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, ONE), None, "{out}");
}

/// `blog setup` then `blog deploy` (its token sync, then the upload) with stats on and admin
/// updates on: not one token is made, on the account or the user.
#[test]
fn setup_and_deploy_mint_no_token_at_all() {
    use crate::deploy::{FakeClock, make_bundle};
    use plumblog_cli::deploy::{self, Runtime};
    let (fake, dir) = set_up(ALL);
    fake.exec(DB, STATS_ON);
    fake.exec(DB, UPDATES_ON);
    fake.state().site.script = "plumblog".into();
    let bundle = make_bundle(&dir);
    let out = sync(&fake, &dir);
    let opts = deploy::Options {
        bundle: Some(bundle),
        ..deploy::Options::default()
    };
    let clock = FakeClock::default();
    let rt = Runtime {
        clock: &clock,
        smoke_base: Some(fake.base.clone()),
        smoke_budget: deploy::SMOKE_BUDGET,
        site: plumblog_cli::theme::install::Env::default(),
    };
    let mut c = client(&fake, GOOD);
    let mut buf = Vec::new();
    let r = with_cx(&dir, |cx| {
        deploy::run(&mut c, None, &opts, cx, &rt, &mut buf)
    });
    let shown = String::from_utf8(buf).unwrap();
    assert!(r.is_ok(), "{out}{shown}");
    hidden(&dir, &shown);
    assert_eq!(secret(&fake, ONE).as_deref(), Some(GOOD), "{out}");
    let minted: Vec<_> = fake
        .requests()
        .iter()
        .filter(|r| r.method == "POST" && r.path.contains("/tokens"))
        .map(|r| r.path.clone())
        .collect();
    assert!(minted.is_empty(), "a token was made: {minted:?}");
    assert!(fake.state().made.is_empty());
    for name in ["UPDATE_TOKEN", "STATS_READ_TOKEN"] {
        assert_eq!(secret(&fake, name), None, "{name}");
    }
}

/// `blog deploy` runs this first, then stops with "Nothing was changed".
#[test]
fn nothing_is_stored_when_the_deploy_that_follows_will_stop_for_a_lost_resource() {
    for id in ["db-1", "db-2", "plumblog-media"] {
        let (fake, dir) = set_up(ALL);
        {
            let mut st = fake.state();
            st.d1.retain(|d| d["uuid"] != id);
            st.r2.retain(|b| b != id);
        }
        let out = sync(&fake, &dir);
        assert_eq!(secret(&fake, ONE), None, "{id}");
        // The deploy says it, once.
        assert_eq!(out, "", "{id}");
    }
    // The same for a plugin Worker that is another blog's.
    let (fake, dir) = set_up(ALL);
    fake.state().scripts.get_mut("plumblog-jobs").unwrap().tags = vec!["plumblog:other".into()];
    assert_eq!(sync(&fake, &dir), "");
    assert_eq!(secret(&fake, ONE), None);
}
