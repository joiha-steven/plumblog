//! `blog deploy` on a site that made its own keys while it had no `WEBHOOK_KEY` / `LIMIT_KEY`
//! secret (a Deploy to Cloudflare install, `generated_keys`): each row becomes the real secret
//! with the same value, then goes; the values are never printed.

use super::{WORKERS, code, deploy, en, ok, set_up};
use crate::fake_cf::Failure;
use crate::setup::secret;
use plumblog_cli::migrations;

const WEBHOOK: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
const LIMIT: &str = "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";

/// A site as the button leaves it: no key secrets, the keys in D1.
fn button_site() -> (crate::fake_cf::Fake, super::TempDir, std::path::PathBuf) {
    button_site_with(&[("WEBHOOK_KEY", WEBHOOK), ("LIMIT_KEY", LIMIT)])
}

/// A button site whose Worker made only the keys `rows` (none: nobody signed in yet; only
/// `LIMIT_KEY`: the owner signed in but never made a webhook).
fn button_site_with(
    keys: &[(&str, &str)],
) -> (crate::fake_cf::Fake, super::TempDir, std::path::PathBuf) {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    {
        let mut st = fake.state();
        let script = st.scripts.get_mut("plumblog").unwrap();
        script.secrets.remove("WEBHOOK_KEY");
        script.secrets.remove("LIMIT_KEY");
    }
    for (name, value) in keys {
        fake.exec(
            "db-1",
            &format!(
                "INSERT INTO generated_keys (name, value, created_at) VALUES ('{name}', '{value}', 1)"
            ),
        );
    }
    (fake, dir, bundle)
}

fn rows(fake: &crate::fake_cf::Fake) -> Vec<String> {
    fake.sql("db-1", "SELECT name FROM generated_keys ORDER BY name")
        .iter()
        .map(|r| r["name"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn generated_keys_become_secrets_with_the_same_values_and_the_rows_go() {
    let (fake, dir, bundle) = button_site();
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert_eq!(secret(&fake, "WEBHOOK_KEY").as_deref(), Some(WEBHOOK));
    assert_eq!(secret(&fake, "LIMIT_KEY").as_deref(), Some(LIMIT));
    assert!(rows(&fake).is_empty(), "rows left: {:?}", rows(&fake));
    let t = en();
    for name in ["WEBHOOK_KEY", "LIMIT_KEY"] {
        let line = t.t(
            plumblog_i18n::key!("cli.deploy.key_moved"),
            &[("name", name.to_string())],
        );
        assert!(r.out.contains(&line), "{name}: {}", r.out);
    }
    assert!(
        !r.out.contains(WEBHOOK) && !r.out.contains(LIMIT),
        "{}",
        r.out
    );
    // Nothing else to move: a second deploy puts no secret.
    let before = fake.requests().len();
    ok(&deploy(&fake, &dir, &bundle));
    let puts = fake.requests()[before..]
        .iter()
        .filter(|q| q.method == "PUT" && q.path.ends_with("/secrets"))
        .count();
    assert_eq!(puts, 0);
}

#[test]
fn a_secret_already_set_wins_and_the_row_is_kept() {
    let (fake, dir, bundle) = button_site();
    fake.state()
        .scripts
        .get_mut("plumblog")
        .unwrap()
        .secrets
        .insert("LIMIT_KEY".into(), "set-by-hand".into());
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert_eq!(secret(&fake, "LIMIT_KEY").as_deref(), Some("set-by-hand"));
    assert_eq!(secret(&fake, "WEBHOOK_KEY").as_deref(), Some(WEBHOOK));
    // The CLI cannot compare the secret with the row: the row may be the only copy of the
    // key something was sealed with, so it stays (and is said, never shown).
    assert_eq!(rows(&fake), ["LIMIT_KEY"]);
    assert!(!r.out.contains(LIMIT), "{}", r.out);
    let line = en().t(
        plumblog_i18n::key!("cli.deploy.key_row_kept"),
        &[("name", "LIMIT_KEY".to_string())],
    );
    assert!(r.out.contains(&line), "{}", r.out);
}

#[test]
fn a_failed_secret_put_keeps_the_rows_and_never_shows_the_value() {
    let (fake, dir, bundle) = button_site();
    // Cloudflare's error repeats the request body, which holds the value.
    fake.fail_on(&format!("PUT {WORKERS}/secrets"), Failure::EchoBody);
    let r = deploy(&fake, &dir, &bundle);
    let _ = code(&r);
    assert!(
        !r.out.contains(WEBHOOK) && !r.out.contains(LIMIT),
        "{}",
        r.out
    );
    if let Err(e) = &r.result {
        assert!(!e.message.contains(WEBHOOK) && !e.message.contains(LIMIT));
    }
    assert_eq!(rows(&fake), ["LIMIT_KEY", "WEBHOOK_KEY"], "nothing lost");
    // No version went up without the key it inherits.
    assert!(
        !fake
            .requests()
            .iter()
            .any(|q| q.method == "POST" && q.path == format!("{WORKERS}/versions")),
        "a version was uploaded"
    );
}

/// `blog setup` on a button install: the rows become the secrets before setup could make new
/// keys, so every webhook secret sealed with the old `WEBHOOK_KEY` still opens.
#[test]
fn setup_moves_generated_keys_before_it_would_make_new_ones() {
    let (fake, dir, _) = button_site();
    let r = crate::setup::run_with(
        &fake,
        &dir,
        &plumblog_cli::setup::Options::default(),
        &migrations::bundled(),
        &en(),
    );
    crate::setup::ok(&r);
    assert_eq!(secret(&fake, "WEBHOOK_KEY").as_deref(), Some(WEBHOOK));
    assert_eq!(secret(&fake, "LIMIT_KEY").as_deref(), Some(LIMIT));
    assert!(rows(&fake).is_empty(), "rows left: {:?}", rows(&fake));
    let puts = fake
        .requests()
        .iter()
        .filter(|q| q.method == "PUT" && q.path.ends_with("/secrets"))
        .count();
    assert!(
        !r.out.contains(WEBHOOK) && !r.out.contains(LIMIT),
        "{}",
        r.out
    );
    // Run again: nothing left to move, nothing new made.
    crate::setup::ok(&crate::setup::run_with(
        &fake,
        &dir,
        &plumblog_cli::setup::Options::default(),
        &migrations::bundled(),
        &en(),
    ));
    let after = fake
        .requests()
        .iter()
        .filter(|q| q.method == "PUT" && q.path.ends_with("/secrets"))
        .count();
    assert_eq!(after, puts, "a second setup puts no secret");
    assert_eq!(secret(&fake, "WEBHOOK_KEY").as_deref(), Some(WEBHOOK));
}

/// Secrets of the fake script, values never printed by the CLI.
fn both_secrets_set(fake: &crate::fake_cf::Fake, out: &str) -> (String, String) {
    let w = secret(fake, "WEBHOOK_KEY").expect("WEBHOOK_KEY set");
    let l = secret(fake, "LIMIT_KEY").expect("LIMIT_KEY set");
    assert!(!out.contains(&w) && !out.contains(&l), "{out}");
    assert!(rows(fake).is_empty(), "rows left: {:?}", rows(fake));
    (w, l)
}

/// The owner signed in (the limiter made `LIMIT_KEY`) but never made a webhook, so the Worker
/// never made `WEBHOOK_KEY`: the deploy makes it, since the upload inherits it.
#[test]
fn deploy_with_only_a_limit_key_row_makes_the_webhook_key() {
    let (fake, dir, bundle) = button_site_with(&[("LIMIT_KEY", LIMIT)]);
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    let (w, l) = both_secrets_set(&fake, &r.out);
    assert_eq!(l, LIMIT, "the key in use is kept");
    assert_eq!(w.len(), WEBHOOK.len(), "a WEBHOOK_KEY of the usual form");
}

#[test]
fn deploy_with_no_key_at_all_makes_both() {
    let (fake, dir, bundle) = button_site_with(&[]);
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    let (w, l) = both_secrets_set(&fake, &r.out);
    assert_eq!((w.len(), l.len()), (WEBHOOK.len(), LIMIT.len()));
    // A second deploy changes nothing.
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(both_secrets_set(&fake, &r.out), (w, l));
}

/// A webhook created while `blog setup` runs makes the Worker's `WEBHOOK_KEY` row after setup
/// listed the rows: setup's own key goes in with insert-if-absent, so it loses to the Worker's,
/// and the Worker's (the one the webhook was sealed with) becomes the secret.
#[test]
fn setup_racing_a_new_webhook_keeps_the_workers_key() {
    let (fake, dir, _) = button_site_with(&[("LIMIT_KEY", LIMIT)]);
    fake.sql_on_body(
        "ON CONFLICT (name) DO NOTHING",
        "db-1",
        &format!(
            "INSERT INTO generated_keys (name, value, created_at) VALUES ('WEBHOOK_KEY', '{WEBHOOK}', 2)"
        ),
    );
    let r = crate::setup::run_with(
        &fake,
        &dir,
        &plumblog_cli::setup::Options::default(),
        &migrations::bundled(),
        &en(),
    );
    crate::setup::ok(&r);
    assert_eq!(secret(&fake, "WEBHOOK_KEY").as_deref(), Some(WEBHOOK));
    assert_eq!(secret(&fake, "LIMIT_KEY").as_deref(), Some(LIMIT));
    assert!(rows(&fake).is_empty(), "rows left: {:?}", rows(&fake));
}
