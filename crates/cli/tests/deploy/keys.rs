//! `blog deploy` on a site that made its own keys while it had no `WEBHOOK_KEY` / `LIMIT_KEY`
//! secret (a Deploy to Cloudflare install, `generated_keys`): each row becomes the real secret
//! with the same value; the row goes in a later run, never at once; the values are never printed.

use super::{WORKERS, code, deploy, en, ok, set_up};
use crate::fake_cf::Failure;
use crate::setup::{ok as setup_ok, secret};
use plumblog_cli::text::Code;
use plumblog_cli::{migrations, state};

const WEBHOOK: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
const LIMIT: &str = "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";

/// A site this folder set up whose Worker made its own keys: no key secrets, the keys in D1.
/// The button's own blog, from an empty folder: `a_button_blog_is_set_up_deployed_and_backed_up`.
fn button_site() -> (crate::fake_cf::Fake, super::TempDir, std::path::PathBuf) {
    button_site_with(&[("WEBHOOK_KEY", WEBHOOK), ("LIMIT_KEY", LIMIT)])
}

/// Such a site whose Worker made only the keys `rows` (none: nobody signed in yet; only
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

/// The move was over ten minutes ago: no isolate still runs the version without the secrets.
fn later(dir: &super::TempDir) {
    let mut s = state::load(&dir.0).unwrap().unwrap();
    assert!(!s.moved_keys.is_empty(), "the moves are recorded");
    for m in &mut s.moved_keys {
        m.at -= 11 * 60 * 1000;
    }
    state::save(&dir.0, &s, &[]).unwrap();
}

/// Each row still there holds the value of its secret: whichever a Worker reads, it is one key.
fn rows_equal_secrets(fake: &crate::fake_cf::Fake) {
    let all = fake.sql("db-1", "SELECT name, value FROM generated_keys");
    assert_eq!(all.len(), 2, "{:?}", rows(fake));
    for r in all {
        let name = r["name"].as_str().unwrap();
        assert_eq!(secret(fake, name).as_deref(), r["value"].as_str(), "{name}");
    }
}

fn rows(fake: &crate::fake_cf::Fake) -> Vec<String> {
    fake.sql("db-1", "SELECT name FROM generated_keys ORDER BY name")
        .iter()
        .map(|r| r["name"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn generated_keys_become_secrets_with_the_same_values_and_the_rows_go_later() {
    let (fake, dir, bundle) = button_site();
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert_eq!(secret(&fake, "WEBHOOK_KEY").as_deref(), Some(WEBHOOK));
    assert_eq!(secret(&fake, "LIMIT_KEY").as_deref(), Some(LIMIT));
    rows_equal_secrets(&fake);
    let text = std::fs::read_to_string(state::path(&dir.0)).unwrap();
    assert!(!text.contains(WEBHOOK) && !text.contains(LIMIT), "{text}");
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
    // Nothing else to move: a second deploy puts no secret. Right after, the rows stay and
    // nothing is said about them; later they go.
    let before = fake.requests().len();
    let again = deploy(&fake, &dir, &bundle);
    ok(&again);
    let kept = t.t(
        plumblog_i18n::key!("cli.deploy.key_row_kept"),
        &[("name", "WEBHOOK_KEY".to_string())],
    );
    assert!(!again.out.contains(&kept), "{}", again.out);
    rows_equal_secrets(&fake);
    later(&dir);
    ok(&deploy(&fake, &dir, &bundle));
    assert!(rows(&fake).is_empty(), "rows left: {:?}", rows(&fake));
    assert!(state::load(&dir.0).unwrap().unwrap().moved_keys.is_empty());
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
    later(&dir);
    ok(&deploy(&fake, &dir, &bundle));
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
    rows_equal_secrets(&fake);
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
    // Run again: nothing left to move, nothing new made, and the rows go.
    later(&dir);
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
    assert!(rows(&fake).is_empty(), "rows left: {:?}", rows(&fake));
    assert_eq!(secret(&fake, "WEBHOOK_KEY").as_deref(), Some(WEBHOOK));
}

/// Secrets of the fake script, values never printed by the CLI.
fn both_secrets_set(fake: &crate::fake_cf::Fake, out: &str) -> (String, String) {
    let w = secret(fake, "WEBHOOK_KEY").expect("WEBHOOK_KEY set");
    let l = secret(fake, "LIMIT_KEY").expect("LIMIT_KEY set");
    assert!(!out.contains(&w) && !out.contains(&l), "{out}");
    rows_equal_secrets(fake);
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
    rows_equal_secrets(&fake);
}

/// The whole way for a button blog, from an empty folder: `blog setup --adopt`, `blog deploy`,
/// `blog backup`, each on the database and bucket the owner named.
#[test]
fn a_button_blog_is_set_up_deployed_and_backed_up() {
    use crate::setup::adopt::{button, owned};
    let fake = crate::fake_cf::Fake::start(button("plumblog"));
    fake.state().site.script = "plumblog".into();
    let dir = super::TempDir::new();
    let before = owned(&fake);
    let opts = plumblog_cli::setup::Options {
        adopt: Some("plumblog".into()),
        ..plumblog_cli::setup::Options::default()
    };
    let all = migrations::bundled();
    crate::setup::ok(&crate::setup::run_with(&fake, &dir, &opts, &all, &en()));
    let bundle = super::make_bundle(&dir);
    ok(&deploy(&fake, &dir, &bundle));

    let marker = state::load(&dir.0).unwrap().unwrap().script_marker.unwrap();
    let bound = {
        let st = fake.state();
        let active = st.scripts["plumblog"].deployments[0].clone();
        let v = st.versions.iter().find(|v| v.id == active).unwrap();
        v.metadata["bindings"].clone()
    };
    let field = |name: &str, field: &str| {
        let all = bound.as_array().unwrap();
        let b = all
            .iter()
            .find(|b| b["name"] == name)
            .unwrap_or_else(|| panic!("no {name}"));
        b[field].as_str().unwrap_or_default().to_string()
    };
    assert_eq!(field("DB", "id"), "db-button");
    assert_eq!(field("MEDIA", "bucket_name"), "my-pictures");
    // What the admin's Update and token screens ask for.
    assert_eq!(field("PLUMBLOG_SITE_ID", "text"), marker);
    assert_eq!(field("CF_SCRIPT_NAME", "text"), "plumblog");
    assert_eq!(field("CF_ACCOUNT_ID", "text"), "acc1");

    crate::backup::ok(&crate::backup::backup(&fake, &dir));
    let backups: Vec<String> = std::fs::read_dir(dir.0.join("backups"))
        .unwrap()
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(
        backups.iter().any(|f| f.contains("my-notes")),
        "{backups:?}"
    );
    // Marked now: `blog setup` in another empty folder needs no question.
    let other = super::TempDir::new();
    let plain = plumblog_cli::setup::Options::default();
    crate::setup::ok(&crate::setup::run_with(&fake, &other, &plain, &all, &en()));
    assert_eq!(fake.state().d1.len(), 2);
    assert_eq!(owned(&fake), before);
}

fn setup_again(fake: &crate::fake_cf::Fake, dir: &super::TempDir) -> crate::setup::Ran {
    let opts = plumblog_cli::setup::Options::default();
    crate::setup::run_with(fake, dir, &opts, &migrations::bundled(), &en())
}

fn wall_ms() -> i64 {
    let now = std::time::SystemTime::now();
    let since = now.duration_since(std::time::UNIX_EPOCH).unwrap();
    i64::try_from(since.as_millis()).unwrap()
}

/// The ten minutes start when the secret is set, not when the command started: a prompt or an
/// export in between can take longer than that. The command's own time (`Context::now_ms`) is
/// months back here, as after a very long wait.
#[test]
fn the_wait_starts_when_the_secret_was_set() {
    let (fake, dir, bundle) = button_site();
    let put = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(0));
    let seen = put.clone();
    fake.on_request(&format!("PUT {WORKERS}/secrets"), move || {
        std::thread::sleep(std::time::Duration::from_millis(20));
        seen.store(wall_ms(), std::sync::atomic::Ordering::SeqCst);
    });
    ok(&deploy(&fake, &dir, &bundle));
    let put = put.load(std::sync::atomic::Ordering::SeqCst);
    assert!(put > super::NOW, "the clock moved past the command's start");
    let moved = state::load(&dir.0).unwrap().unwrap().moved_keys;
    assert_eq!(moved.len(), 2);
    for m in &moved {
        assert!(m.at >= put, "{}: {} is before {put}", m.name, m.at);
    }
    // Seconds later the rows stay, whatever the command's own time says.
    ok(&deploy(&fake, &dir, &bundle));
    rows_equal_secrets(&fake);
}

/// The record says the secret holds the value that was moved. A row that holds another one now
/// may be the only copy of a key: it stays, and is said.
#[test]
fn a_row_that_changed_since_the_move_is_never_deleted() {
    let (fake, dir, bundle) = button_site();
    ok(&deploy(&fake, &dir, &bundle));
    let other = "AQECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";
    fake.exec(
        "db-1",
        &format!("UPDATE generated_keys SET value = '{other}' WHERE name = 'WEBHOOK_KEY'"),
    );
    later(&dir);
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert_eq!(rows(&fake), ["WEBHOOK_KEY"]);
    let kept = en().t(
        plumblog_i18n::key!("cli.deploy.key_row_kept"),
        &[("name", "WEBHOOK_KEY".to_string())],
    );
    assert!(r.out.contains(&kept), "{}", r.out);
}

/// While a key can be read in D1 the output says so, and when it goes.
#[test]
fn a_copy_left_in_the_database_is_said_until_it_goes() {
    let (fake, dir, bundle) = button_site();
    let later_line = |name: &str| {
        en().t(
            plumblog_i18n::key!("cli.deploy.key_row_later"),
            &[("name", name.to_string()), ("minutes", "10".to_string())],
        )
    };
    let first = setup_again(&fake, &dir);
    crate::setup::ok(&first);
    let second = deploy(&fake, &dir, &bundle);
    ok(&second);
    for out in [&first.out, &second.out] {
        for name in ["WEBHOOK_KEY", "LIMIT_KEY"] {
            assert!(out.contains(&later_line(name)), "{name}: {out}");
        }
    }
    later(&dir);
    let last = setup_again(&fake, &dir);
    crate::setup::ok(&last);
    assert!(rows(&fake).is_empty());
    assert!(!last.out.contains(&later_line("LIMIT_KEY")), "{}", last.out);
}

/// The secret was set and the reply lost: the same run sets it again, so the row is proven
/// equal and goes like any other.
#[test]
fn a_lost_reply_to_the_secret_does_not_leave_the_row_for_good() {
    let (fake, dir, bundle) = button_site();
    fake.fail_on(&format!("PUT {WORKERS}/secrets"), Failure::DropAfter);
    ok(&deploy(&fake, &dir, &bundle));
    rows_equal_secrets(&fake);
    later(&dir);
    ok(&deploy(&fake, &dir, &bundle));
    assert!(rows(&fake).is_empty(), "{:?}", rows(&fake));
}

/// The run died after setting the secret and before recording it: nothing proves the two are
/// one, so the row stays, however long it takes, and every run says so.
#[test]
fn a_move_that_was_never_recorded_keeps_the_row_and_says_so() {
    let (fake, dir, bundle) = button_site();
    ok(&deploy(&fake, &dir, &bundle));
    let mut s = state::load(&dir.0).unwrap().unwrap();
    s.moved_keys.clear();
    state::save(&dir.0, &s, &[]).unwrap();
    let r = setup_again(&fake, &dir);
    crate::setup::ok(&r);
    rows_equal_secrets(&fake);
    let kept = en().t(
        plumblog_i18n::key!("cli.deploy.key_row_kept"),
        &[("name", "LIMIT_KEY".to_string())],
    );
    assert!(r.out.contains(&kept), "{}", r.out);
}

/// An upload somebody left undeployed that has neither key; Cloudflare takes no secret until
/// the newest upload is live. `live`: whether the version that serves has the webhook key.
fn stuck(live: bool) -> (crate::fake_cf::Fake, super::TempDir, std::path::PathBuf) {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    ok(&deploy(&fake, &dir, &bundle));
    let mut st = fake.state();
    let serves = active_of(&st);
    let mut v = (st.versions.iter())
        .find(|v| v.id == serves)
        .unwrap()
        .clone();
    v.id = "stray".into();
    st.versions.push(v);
    let kept = st.kept.get_mut(&serves).unwrap();
    kept.secrets.remove("LIMIT_KEY");
    if live {
        kept.secrets.insert("WEBHOOK_KEY".into(), WEBHOOK.into());
    } else {
        kept.secrets.remove("WEBHOOK_KEY");
    }
    let s = st.scripts.get_mut("plumblog").unwrap();
    s.secrets.remove("WEBHOOK_KEY");
    s.secrets.remove("LIMIT_KEY");
    let left = crate::fake_cf::Kept {
        secrets: s.secrets.clone(),
        ..Default::default()
    };
    s.versions.push("stray".into());
    st.kept.insert("stray".into(), left);
    drop(st);
    (fake, dir, bundle)
}

fn active_of(st: &crate::fake_cf::State) -> String {
    st.scripts["plumblog"].deployments[0].clone()
}

/// The keys wait in the database, where the Worker reads them, until the deploy is live.
#[test]
fn a_deploy_gets_out_when_cloudflare_takes_no_secret() {
    for made in [true, false] {
        let (fake, dir, bundle) = stuck(false);
        if made {
            // The Worker sealed webhooks with this one.
            fake.exec(
                "db-1",
                &format!(
                    "INSERT INTO generated_keys (name, value, created_at) VALUES ('WEBHOOK_KEY', '{WEBHOOK}', 1)"
                ),
            );
        }
        // `blog setup` cannot; what it says is true.
        let e = setup_again(&fake, &dir).result.unwrap_err();
        assert_eq!(e.code, Code::SecretNotLive);
        assert!(e.message.contains("blog deploy"), "{}", e.message);
        assert_eq!(rows(&fake).len(), usize::from(made), "setup makes no key");

        let r = deploy(&fake, &dir, &bundle);
        ok(&r);
        assert!(r.out.contains("WEBHOOK_KEY, LIMIT_KEY"), "{}", r.out);
        rows_equal_secrets(&fake);
        if made {
            assert_eq!(secret(&fake, "WEBHOOK_KEY").as_deref(), Some(WEBHOOK));
        }
        // The version uploaded without them was live only while both rows were there.
        let all = fake.requests();
        let live = (all.iter())
            .rposition(|r| r.method == "POST" && r.path.ends_with("/plumblog/deployments"));
        let row = all
            .iter()
            .position(|r| r.body.contains("INSERT INTO generated_keys"));
        let put = (all.iter()).rposition(|r| r.method == "PUT" && r.body.contains("\"LIMIT_KEY\""));
        assert!(row < live && live < put, "{row:?} {live:?} {put:?}");
        setup_ok(&setup_again(&fake, &dir));
        ok(&deploy(&fake, &dir, &bundle));
        rows_equal_secrets(&fake);
    }
}

/// The new version failed its check: the same keys serve the next try.
#[test]
fn a_failed_deploy_on_the_way_out_makes_no_second_key() {
    let (fake, dir, bundle) = stuck(false);
    let next = "00000000-0000-4000-8000-000000000003";
    fake.state().site.home_status = Some((next.into(), 503));
    assert_eq!(
        super::code(&deploy(&fake, &dir, &bundle)),
        Code::SmokeFailed
    );
    let keys = fake.sql("db-1", "SELECT * FROM generated_keys ORDER BY name");
    assert_eq!(keys.len(), 2);
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(
        fake.sql("db-1", "SELECT * FROM generated_keys ORDER BY name"),
        keys
    );
    rows_equal_secrets(&fake);
}

/// The version that serves has the key and the newest upload lost it: that key goes along, for
/// no other opens the webhooks sealed with it.
#[test]
fn a_key_only_the_live_version_has_is_taken_from_it() {
    let (fake, dir, bundle) = stuck(true);
    let e = setup_again(&fake, &dir).result.unwrap_err();
    assert_eq!(e.code, Code::SecretNotLive);
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(secret(&fake, "WEBHOOK_KEY").as_deref(), Some(WEBHOOK));
    assert_eq!(rows(&fake), ["LIMIT_KEY"], "no second webhook key");
}
