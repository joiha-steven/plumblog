//! The narrow tokens `blog setup` and `blog deploy` make for the Worker: which are made, what
//! they may do, that they are removed with their switch, and that no value is ever shown.

use super::{GOOD, TempDir, client};
use crate::fake_cf::{Failure, Fake, Token};
use crate::setup::{ALL, ok, run_with, secret, site};
use plumblog_cli::migrations;
use plumblog_cli::narrow_secrets::{self, UPDATE_SECRET};
use plumblog_cli::setup::{Context, Options};
use plumblog_cli::text::Text;

const NOW: i64 = 1_790_000_000_000;
const DB: &str = "db-1";
const STATS_ON: &str =
    "INSERT OR REPLACE INTO plugins (id, enabled, updated_at) VALUES ('stats', 1, 1)";
const UPDATES_ON: &str = "INSERT OR REPLACE INTO settings (key, value_json, updated_at) VALUES ('admin_updates', 'true', 1)";
const UPDATES_OFF: &str = "UPDATE settings SET value_json = 'false' WHERE key = 'admin_updates'";

/// A site set up by `blog setup` with the owner's token holding `perms`.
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
    (fake, dir)
}

/// What `sync` printed.
fn sync(fake: &Fake, dir: &TempDir) -> String {
    let mut c = client(fake, GOOD);
    let migs = migrations::bundled();
    let text = Text::new("en");
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: NOW,
        text: &text,
    };
    let mut out = Vec::new();
    narrow_secrets::sync(&mut c, None, &cx, &mut out);
    String::from_utf8(out).unwrap()
}

/// `(name, groups)` of the tokens that exist.
fn made(fake: &Fake) -> Vec<(String, Vec<&'static str>)> {
    fake.state()
        .made
        .iter()
        .map(|t| (t.name.clone(), t.groups.clone()))
        .collect()
}

fn hidden(fake: &Fake, dir: &TempDir, shown: &str) {
    assert!(
        !shown.contains("SECRETvalue") && !shown.contains(GOOD),
        "{shown}"
    );
    let state = std::fs::read_to_string(dir.0.join(".plumblog.json")).unwrap_or_default();
    assert!(!state.contains("SECRETvalue"), "{state}");
    for r in fake.requests() {
        assert!(!r.path.contains("SECRETvalue") && !r.query.contains("SECRETvalue"));
    }
}

#[test]
fn nothing_is_made_while_both_are_off() {
    let (fake, dir) = set_up(ALL);
    assert_eq!(sync(&fake, &dir), "");
    assert!(made(&fake).is_empty());
}

#[test]
fn the_stats_token_may_only_read_analytics_of_this_account() {
    let (fake, dir) = set_up(ALL);
    fake.exec(DB, STATS_ON);
    let out = sync(&fake, &dir);
    assert_eq!(
        made(&fake),
        [(
            "plumblog plumblog stats".to_string(),
            vec!["Account Analytics Read"]
        )]
    );
    let resources = fake.state().made[0].resources.clone();
    assert_eq!(
        resources,
        serde_json::json!({"com.cloudflare.api.account.acc1": "*"})
    );
    let value = fake.state().made[0].value.clone();
    assert_eq!(secret(&fake, "STATS_READ_TOKEN"), Some(value));
    assert_eq!(secret(&fake, "STATS_ACCOUNT_ID").as_deref(), Some("acc1"));
    assert!(out.contains("plumblog plumblog stats"), "{out}");
    hidden(&fake, &dir, &out);

    // Already there: nothing more.
    assert_eq!(sync(&fake, &dir), "");
    assert_eq!(made(&fake).len(), 1);
}

#[test]
fn the_updater_token_follows_the_owners_switch() {
    let (fake, dir) = set_up(ALL);
    fake.exec(DB, UPDATES_ON);
    let out = sync(&fake, &dir);
    assert_eq!(
        made(&fake),
        [(
            "plumblog plumblog updater".to_string(),
            vec!["Workers Scripts Write", "D1 Write"]
        )]
    );
    assert!(secret(&fake, UPDATE_SECRET).is_some());
    hidden(&fake, &dir, &out);

    // Every deploy stores a fresh one, so whatever the secret held before is gone.
    let first = secret(&fake, UPDATE_SECRET).unwrap();
    fake.state()
        .scripts
        .get_mut("plumblog")
        .unwrap()
        .secrets
        .insert(UPDATE_SECRET.into(), "pasted-by-the-owner".into());
    sync(&fake, &dir);
    let now = secret(&fake, UPDATE_SECRET).unwrap();
    assert_eq!(Some(&now), fake.state().made.first().map(|t| &t.value));
    assert!(now != first && made(&fake).len() == 1, "{:?}", made(&fake));

    fake.exec(DB, UPDATES_OFF);
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, UPDATE_SECRET), None);
    assert!(made(&fake).is_empty(), "{:?}", made(&fake));
    hidden(&fake, &dir, &out);
}

#[test]
fn an_owner_token_that_cannot_make_tokens_is_told_and_nothing_is_stored() {
    let perms: Vec<&str> = ALL
        .iter()
        .copied()
        .filter(|p| !p.contains("API Tokens"))
        .collect();
    let (fake, dir) = set_up(&perms);
    fake.exec(DB, STATS_ON);
    let out = sync(&fake, &dir);
    assert!(out.contains("Account API Tokens | Edit"), "{out}");
    assert_eq!(secret(&fake, "STATS_READ_TOKEN"), None);
    hidden(&fake, &dir, &out);
}

#[test]
fn a_token_that_could_not_be_stored_is_deleted() {
    let (fake, dir) = set_up(ALL);
    fake.exec(DB, STATS_ON);
    fake.fail_on(
        "PUT /accounts/acc1/workers/scripts/plumblog/secrets",
        Failure::Status(400),
    );
    let out = sync(&fake, &dir);
    assert!(made(&fake).is_empty(), "{:?}\n{out}", made(&fake));
    assert_eq!(secret(&fake, "STATS_READ_TOKEN"), None);
    hidden(&fake, &dir, &out);
}

#[test]
fn a_stats_token_deleted_on_cloudflare_is_made_again() {
    let (fake, dir) = set_up(ALL);
    fake.exec(DB, STATS_ON);
    sync(&fake, &dir);
    let first = secret(&fake, "STATS_READ_TOKEN").unwrap();
    fake.state().made.clear();
    sync(&fake, &dir);
    let now = secret(&fake, "STATS_READ_TOKEN").unwrap();
    assert!(now != first && made(&fake).len() == 1, "{:?}", made(&fake));
}

#[test]
fn switching_updates_off_removes_the_secret_even_when_the_token_list_fails() {
    let (fake, dir) = set_up(ALL);
    fake.exec(DB, STATS_ON);
    fake.exec(DB, UPDATES_ON);
    sync(&fake, &dir);
    fake.exec(DB, UPDATES_OFF);
    fake.fail_on("GET /accounts/acc1/tokens", Failure::Status(400));
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, UPDATE_SECRET), None, "{out}");
}

#[test]
fn a_stats_token_the_owner_set_is_left_alone() {
    let (fake, dir) = set_up(ALL);
    fake.exec(DB, STATS_ON);
    for name in ["STATS_READ_TOKEN", "STATS_ACCOUNT_ID"] {
        fake.state()
            .scripts
            .get_mut("plumblog")
            .unwrap()
            .secrets
            .insert(name.into(), "the-owners-own".into());
    }
    assert_eq!(sync(&fake, &dir), "");
    assert!(made(&fake).is_empty());
}

#[test]
fn a_failed_store_keeps_the_token_the_worker_holds() {
    let (fake, dir) = set_up(ALL);
    fake.exec(DB, UPDATES_ON);
    sync(&fake, &dir);
    let held = secret(&fake, UPDATE_SECRET).unwrap();
    fake.fail_body("\"UPDATE_TOKEN\"", Failure::Status(400));
    let out = sync(&fake, &dir);
    assert_eq!(secret(&fake, UPDATE_SECRET).as_ref(), Some(&held));
    let left: Vec<String> = fake.state().made.iter().map(|t| t.value.clone()).collect();
    assert_eq!(left, [held], "{out}");
}

/// The account id is stored, the token is not (refused, or its reply lost): the next deploy
/// ends with a token that exists, and no other.
#[test]
fn a_half_stored_stats_pair_heals_on_the_next_deploy() {
    for failure in [Failure::Status(400), Failure::DropAfter] {
        let (fake, dir) = set_up(ALL);
        fake.exec(DB, STATS_ON);
        fake.fail_body("\"STATS_READ_TOKEN\"", failure);
        sync(&fake, &dir);
        assert!(made(&fake).is_empty(), "{:?}", made(&fake));
        sync(&fake, &dir);
        let value = fake.state().made.first().map(|t| t.value.clone());
        assert_eq!(secret(&fake, "STATS_READ_TOKEN"), value, "{failure:?}");
        assert_eq!(made(&fake).len(), 1);
    }
}

#[test]
fn check_token_names_every_missing_row() {
    let (fake, _dir) = set_up(&["Account | D1 | Edit"]);
    let mut c = client(&fake, GOOD);
    c.set_account("acc1").unwrap();
    let rows = plumblog_cli::cloudflare::token::missing_rows(&c);
    let labels: Vec<String> = rows.iter().map(|r| r.label()).collect();
    assert!(
        labels.contains(&"Account | Account API Tokens | Edit".to_string()),
        "{labels:?}"
    );
    assert!(!labels.contains(&"Account | D1 | Edit".to_string()));
}
