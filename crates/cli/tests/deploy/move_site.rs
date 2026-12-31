//! `guides/move.md`, "Move to another account or domain", every command in its order.

use super::{NOW, TempDir, client, deploy, en, make_bundle, ok};
use crate::GOOD;
use crate::backup::{backup, media, ok as backup_ok, set_up as old_site};
use crate::fake_cf::{Fake, Widget};
use crate::setup::{ALL, ok as setup_ok, run_with as setup_with, secret, site};
use plumblog_cli::setup::{Context, Options as SetupOptions};
use plumblog_cli::{migrations, restore, state};
use std::path::PathBuf;

const HOST: &str = "new.example.com";

fn site_key(fake: &Fake) -> String {
    let sql = "SELECT value_json FROM settings WHERE key = 'turnstile_site_key'";
    let v = fake.sql("db-1", sql)[0]["value_json"].clone();
    serde_json::from_str(v.as_str().unwrap()).unwrap()
}

/// The old site, backed up; its widget has another key than the one the new account makes.
fn backed_up() -> (TempDir, PathBuf, Widget) {
    let (fake, dir) = old_site();
    let widget = {
        let mut st = fake.state();
        st.widgets[0].sitekey = "0xOLD".into();
        st.widgets[0].secret = "old-secret".into();
        // The new site has another `--name`, so its own widget is another one.
        st.widgets[0].name = "plumblog-old".into();
        st.widgets[0].clone()
    };
    fake.exec(
        "db-1",
        "UPDATE settings SET value_json = '\"0xOLD\"' WHERE key = 'turnstile_site_key'; \
         INSERT INTO users (login, slug, display_name, role, password_hash, created_at, \
         updated_at) VALUES ('ann', 'ann', 'Ann', 'owner', 'x', 1, 1); \
         INSERT INTO posts (kind, translation_group, lang, slug, status, published_at, \
         author_id, title, markdown, html, created_at, updated_at) VALUES ('post', 1, 'en', \
         'moved', 'published', 1, 1, 'Moved', 'Hi', '<p>Hi</p>', 1, 1)",
    );
    media(&fake, 1, "media/a/a.png", "AAAA", &[]);
    backup_ok(&backup(&fake, &dir));
    let sql = std::fs::read_dir(dir.0.join("backups"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "sql"))
        .unwrap();
    (dir, sql, widget)
}

#[test]
fn a_moved_blog_ends_with_one_widgets_key_and_secret() {
    for same_account in [true, false] {
        let (old, file, widget) = backed_up();
        let fake = Fake::start(site(ALL));
        fake.state().site.script = "plumblog".into();
        if same_account {
            fake.state().widgets.push(widget);
        }
        let dir = TempDir::new();
        let (migs, text) = (migrations::bundled(), en());
        let setup = |opts: &SetupOptions| {
            let r = setup_with(&fake, &dir, opts, &migs, &text);
            setup_ok(&r);
            r.out
        };
        let bundle = make_bundle(&dir);
        let cx = Context {
            dir: &dir.0,
            migrations: &migs,
            now_ms: NOW,
            text: &text,
        };

        setup(&SetupOptions {
            domain: Some(HOST.into()),
            ..SetupOptions::default()
        });
        let key = site_key(&fake);
        assert_ne!(key, "0xOLD");
        ok(&deploy(&fake, &dir, &bundle));
        let mut out = Vec::new();
        let opts = restore::Options {
            file,
            yes: true,
            bundle: Some(bundle.clone()),
            allow_other_site: true,
            ..restore::Options::default()
        };
        let clock = super::FakeClock::default();
        restore::run(&mut client(&fake, GOOD), None, &opts, &cx, &clock, &mut out)
            .unwrap_or_else(|e| panic!("{:?}: {}", e.code, e.message));
        assert_eq!(site_key(&fake), "0xOLD", "the restore brings the old key");
        setup(&SetupOptions {
            change_origin: true,
            ..SetupOptions::default()
        });
        let opts = restore::media::Options {
            from: Some(old.0.join("backups")),
            yes: true,
        };
        restore::media::run(&mut client(&fake, GOOD), None, &opts, &cx, &mut out)
            .unwrap_or_else(|e| panic!("{:?}: {}", e.code, e.message));
        ok(&deploy(&fake, &dir, &bundle));

        assert_eq!(site_key(&fake), key, "same account: {same_account}");
        let st = fake.state();
        let w = st.widgets.iter().find(|w| w.sitekey == key).unwrap();
        assert!(w.domains.iter().any(|d| d == HOST), "{:?}", w.domains);
        let set = w.secret.clone();
        drop(st);
        assert_eq!(secret(&fake, "TURNSTILE_SECRET"), Some(set));
        let posts = fake.sql("db-1", "SELECT slug FROM posts WHERE slug = 'moved'");
        assert_eq!(posts.len(), 1);
        assert!(
            fake.state()
                .objects
                .contains_key("plumblog-media/media/a/a.png")
        );
    }
}

/// "Same domain, new account": set up on workers.dev, the domain only after the zone has moved.
#[test]
fn a_blog_that_keeps_its_domain_moves_to_a_new_account() {
    let (old, file, _) = backed_up();
    let fake = Fake::start(site(ALL));
    let zones = {
        let mut st = fake.state();
        st.site.script = "plumblog".into();
        // Still in the old account.
        std::mem::take(&mut st.zones)
    };
    let dir = TempDir::new();
    let (migs, text) = (migrations::bundled(), en());
    let setup = |opts: &SetupOptions| setup_with(&fake, &dir, opts, &migs, &text);
    let bundle = make_bundle(&dir);
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: NOW,
        text: &text,
    };
    setup_ok(&setup(&SetupOptions::default()));
    let key = site_key(&fake);
    ok(&deploy(&fake, &dir, &bundle));
    let mut out = Vec::new();
    let opts = restore::Options {
        file,
        yes: true,
        bundle: Some(bundle.clone()),
        allow_other_site: true,
        ..restore::Options::default()
    };
    let clock = super::FakeClock::default();
    restore::run(&mut client(&fake, GOOD), None, &opts, &cx, &clock, &mut out)
        .unwrap_or_else(|e| panic!("{:?}: {}", e.code, e.message));
    // The backup names the domain the blog keeps.
    let sql = format!("UPDATE settings SET value_json = '\"https://{HOST}\"' WHERE key = 'origin'");
    fake.exec("db-1", &sql);
    let opts = restore::media::Options {
        from: Some(old.0.join("backups")),
        yes: true,
    };
    restore::media::run(&mut client(&fake, GOOD), None, &opts, &cx, &mut out)
        .unwrap_or_else(|e| panic!("{:?}: {}", e.code, e.message));
    ok(&deploy(&fake, &dir, &bundle));
    // Between the two accounts the old key is stored; the domain cannot be added yet.
    let domain = SetupOptions {
        domain: Some(HOST.into()),
        ..SetupOptions::default()
    };
    assert!(setup(&domain).result.is_err());
    assert_eq!(site_key(&fake), "0xOLD");
    assert_eq!(state::load(&dir.0).unwrap().unwrap().domain, None);

    fake.state().zones = zones;
    setup_ok(&setup(&domain));
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(site_key(&fake), key);
    let st = fake.state();
    let w = st.widgets.iter().find(|w| w.sitekey == key).unwrap();
    assert!(w.domains.iter().any(|d| d == HOST), "{:?}", w.domains);
    let set = w.secret.clone();
    drop(st);
    assert_eq!(secret(&fake, "TURNSTILE_SECRET"), Some(set));
    let origin = fake.sql(
        "db-1",
        "SELECT value_json FROM settings WHERE key = 'origin'",
    );
    assert_eq!(origin[0]["value_json"], format!("\"https://{HOST}\""));
    let posts = fake.sql("db-1", "SELECT slug FROM posts WHERE slug = 'moved'");
    assert_eq!(posts.len(), 1);
}
