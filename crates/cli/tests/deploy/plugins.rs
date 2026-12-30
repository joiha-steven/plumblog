//! `blog deploy`'s last step: the blog deploys its background Worker (`POST
//! /api/v1/plugins/jobs/deploy`, #723 part A) with the owner token and this folder's
//! Cloudflare token. The blog is live and recorded by then; a step that did not finish fails
//! the command (`deploy.plugins_incomplete`, exit 1), nothing rolled back.

use super::{FakeClock, NOW, Ran, code, en, load, ok, set_up, write_migrations};
use crate::fake_cf::Fake;
use crate::{GOOD, TempDir, client};
use plumblog_auth::base64url;
use plumblog_cli::deploy::{self, Clock, Options, Runtime};
use plumblog_cli::migrations;
use plumblog_cli::setup::Context;
use plumblog_cli::text::Code;
use plumblog_cli::theme::install::Env;
use plumblog_cli::theme::push::{self, PushOptions};
use std::path::Path;

const ROUTE: &str = "/api/v1/plugins/jobs/deploy";

fn owner_token() -> String {
    format!("plb_{}", base64url::encode(&[7u8; 32]))
}

/// The owner token set, calls going to the fake.
pub(super) fn env(fake: &Fake) -> Env {
    Env {
        token: Some(owner_token()),
        base: Some(fake.base.clone()),
    }
}

/// `blog deploy` (`push: false`) or `blog theme push` with `site`.
pub(super) fn run(fake: &Fake, dir: &TempDir, bundle: &Path, site: Env, push: bool) -> Ran {
    let migs = migrations::bundled();
    write_migrations(bundle, &migs);
    let mut c = client(fake, GOOD);
    let text = en();
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: NOW,
        text: &text,
    };
    let clock = FakeClock::default();
    let rt = Runtime {
        clock: &clock,
        smoke_base: Some(fake.base.clone()),
        smoke_budget: deploy::SMOKE_BUDGET,
        site,
    };
    let source = Options {
        bundle: Some(bundle.to_path_buf()),
        ..Options::default()
    };
    let mut buf = Vec::new();
    let result = if push {
        let theme = dir.0.join("paper");
        plumblog_cli::theme::new(&text, &theme, Some("paper")).unwrap();
        let opts = PushOptions {
            dir: Some(theme),
            source,
        };
        push::push(&mut c, None, &opts, &cx, &rt, &mut buf)
    } else {
        deploy::run(&mut c, None, &source, &cx, &rt, &mut buf)
    };
    Ran {
        result,
        out: String::from_utf8(buf).unwrap(),
        clock: clock.elapsed(),
        waited: clock.waited(),
    }
}

/// A deploy with the owner token, the blog answering `status` `body`.
fn deploy_answered(status: u16, body: &str) -> (Fake, Ran) {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state().site.jobs_deploy = Some((status, body.into()));
    let r = run(&fake, &dir, &bundle, env(&fake), false);
    // The blog's deploy is reported and recorded first, whatever the step's outcome.
    assert!(r.out.contains("Deployed version"), "{}", r.out);
    assert_eq!(load(&dir).deploys.last().unwrap().outcome, "deployed");
    (fake, r)
}

/// The step did not finish: exit 1 with `deploy.plugins_incomplete`; its message.
fn incomplete(r: &Ran) -> String {
    assert_eq!(code(r), Code::PluginsIncomplete);
    let m = r.result.as_ref().unwrap_err().message.clone();
    assert!(
        m.starts_with("The blog is deployed, but its background Worker")
            && m.ends_with("To finish, run `blog deploy` again."),
        "{m}"
    );
    m
}

fn calls_to_route(fake: &Fake) -> usize {
    fake.requests().iter().filter(|r| r.path == ROUTE).count()
}

/// A plugin that is not bundled is on: it may have a server part.
fn installed_plugin_on(fake: &Fake) {
    fake.exec(
        "db-1",
        "INSERT INTO plugins (id, enabled, updated_at) VALUES ('mentions', 1, 1)",
    );
}

#[test]
fn a_deploy_prints_the_parts_and_the_skipped_ones() {
    let body = r#"{"parts":[{"name":"mentions","version":"1.2.0"}],
        "skipped":[{"name":"old","reason":"plugin.server_api"}],"created":true}"#;
    let (fake, r) = deploy_answered(200, body);
    ok(&r);
    let line = "Background Worker updated. Server parts: mentions@1.2.0. \
                Left out: old (plugin.server_api).";
    // The last line: after the deploy is recorded and the site is live.
    assert!(r.out.trim_end().ends_with(line), "{}", r.out);
    assert_eq!(calls_to_route(&fake), 1);
}

#[test]
fn a_deploy_with_nothing_to_run_says_none() {
    let (_, r) = deploy_answered(200, r#"{"parts":[],"skipped":[],"created":false}"#);
    ok(&r);
    assert!(
        r.out
            .contains("Background Worker updated. Server parts: none. Left out: none."),
        "{}",
        r.out
    );
}

#[test]
fn a_partial_deploy_fails_with_the_done_list_and_the_retry_command() {
    let body = r#"{"error":"update.partial","done":["d1_created","worker_uploaded",
        "address_off","uninstalled:old","later_step"]}"#;
    let (_, r) = deploy_answered(502, body);
    let m = incomplete(&r);
    assert!(
        m.contains(
            "(update.partial): it stopped partway. Already done: created its database, \
             uploaded the background Worker, turned off its workers.dev address, removed the \
             server part of old, later_step."
        ),
        "{m}"
    );
}

#[test]
fn a_busy_blog_fails_and_says_wait() {
    let (_, r) = deploy_answered(409, r#"{"error":"update.run_busy"}"#);
    let m = incomplete(&r);
    assert!(
        m.contains("(update.run_busy): another update is running on the blog. Wait a few minutes."),
        "{m}"
    );
}

#[test]
fn a_rejected_cloudflare_token_fails_and_says_check_it() {
    let (_, r) = deploy_answered(403, r#"{"error":"update.token_rejected"}"#);
    let m = incomplete(&r);
    assert!(
        m.contains(
            "(update.token_rejected): Cloudflare did not accept this folder's Cloudflare token"
        ),
        "{m}"
    );
}

#[test]
fn a_token_without_the_owner_permission_names_the_variable() {
    let (_, r) = deploy_answered(403, r#"{"error":"auth.forbidden"}"#);
    let m = incomplete(&r);
    assert!(
        m.contains("(auth.forbidden): the blog does not accept PLUMBLOG_TOKEN as an owner token"),
        "{m}"
    );
}

#[test]
fn any_other_answer_fails_with_its_code() {
    let (_, r) = deploy_answered(500, r#"{"error":"internal"}"#);
    let m = incomplete(&r);
    assert!(m.contains("the blog answered 500 internal."), "{m}");
}

#[test]
fn no_owner_token_with_a_plugin_on_that_may_have_a_server_part_fails_and_says_how() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    installed_plugin_on(&fake);
    let site = Env {
        token: None,
        base: Some(fake.base.clone()),
    };
    let r = run(&fake, &dir, &bundle, site, false);
    let m = incomplete(&r);
    assert!(
        m.contains(
            "needs an owner token in PLUMBLOG_TOKEN. Make one with `blog token create` and set \
             PLUMBLOG_TOKEN to it."
        ),
        "{m}"
    );
    assert!(r.out.contains("Deployed version"), "{}", r.out);
    assert_eq!(calls_to_route(&fake), 0);
}

#[test]
fn no_owner_token_with_only_bundled_plugins_without_server_parts_is_quiet() {
    // `embeds` and `lightbox` are on by default (migrations 0051, 0055) and have no server part.
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let site = Env {
        token: None,
        base: Some(fake.base.clone()),
    };
    let r = run(&fake, &dir, &bundle, site, false);
    ok(&r);
    assert!(!r.out.contains("PLUMBLOG_TOKEN"), "{}", r.out);
    assert!(!r.out.contains("Background Worker updated"), "{}", r.out);
    assert_eq!(calls_to_route(&fake), 0);
}

#[test]
fn a_malformed_owner_token_is_never_sent() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let site = Env {
        token: Some("not-a-token".into()),
        base: Some(fake.base.clone()),
    };
    let r = run(&fake, &dir, &bundle, site, false);
    let m = incomplete(&r);
    assert!(
        m.contains("PLUMBLOG_TOKEN is not an owner token from `blog token create`."),
        "{m}"
    );
    assert!(
        !m.contains("not-a-token") && !r.out.contains("not-a-token"),
        "{m}"
    );
    assert_eq!(calls_to_route(&fake), 0);
}

#[test]
fn the_cloudflare_token_goes_in_the_body_to_the_blog_only_and_is_never_printed() {
    // The blog echoing the token back must not get it printed either.
    let echo = format!(r#"{{"error":"update.cloudflare_error","detail":"{GOOD}"}}"#);
    let (fake, r) = deploy_answered(502, &echo);
    let m = incomplete(&r);
    assert!(m.contains("before anything changed"), "{m}");
    let reqs = fake.requests();
    let call = reqs.iter().find(|q| q.path == ROUTE).unwrap();
    let body: serde_json::Value = serde_json::from_str(&call.body).unwrap();
    assert_eq!(body, serde_json::json!({"token": GOOD}));
    // The owner token is the credential; the Cloudflare one is never a header here.
    let auth = format!("Bearer {}", owner_token());
    assert_eq!(call.header("authorization"), Some(auth.as_str()));
    let in_body: Vec<&str> = reqs
        .iter()
        .filter(|q| q.body.contains(GOOD))
        .map(|q| q.path.as_str())
        .collect();
    assert_eq!(in_body, [ROUTE]);
    // An echoed code is shown as it came, scrubbed.
    let (_, r) = deploy_answered(500, &format!(r#"{{"error":"{GOOD}"}}"#));
    let m = incomplete(&r);
    assert!(!m.contains(GOOD) && !r.out.contains(GOOD), "{m}");
    assert!(m.contains("[hidden]"), "{m}");
}

#[test]
fn an_echoed_owner_token_is_never_printed() {
    for status in [500, 403] {
        let echo = format!(r#"{{"error":"{}"}}"#, owner_token());
        let (_, r) = deploy_answered(status, &echo);
        let m = incomplete(&r);
        assert!(!m.contains(&owner_token()), "{m}");
        assert!(!r.out.contains(&owner_token()), "{}", r.out);
        assert!(m.contains("[hidden]"), "{m}");
    }
    let echo = format!(
        r#"{{"error":"update.partial","done":["{}"]}}"#,
        owner_token()
    );
    let (_, r) = deploy_answered(502, &echo);
    assert!(!incomplete(&r).contains(&owner_token()));
}

#[test]
fn a_deploy_that_fails_before_it_is_recorded_never_calls_the_route() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state().site.jobs_deploy = Some((200, r#"{"parts":[],"skipped":[]}"#.into()));
    // The new version answers as another: the smoke check fails and the deploy rolls back.
    fake.state().site.version_override = Some("old-version".into());
    let r = run(&fake, &dir, &bundle, env(&fake), false);
    assert_eq!(code(&r), Code::SmokeFailed);
    assert_eq!(calls_to_route(&fake), 0);
}

#[test]
fn theme_push_never_calls_the_route() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    installed_plugin_on(&fake);
    fake.state().site.jobs_deploy = Some((200, r#"{"parts":[],"skipped":[]}"#.into()));
    let r = run(&fake, &dir, &bundle, env(&fake), true);
    ok(&r);
    assert!(r.out.contains("Pushing theme paper"), "{}", r.out);
    assert_eq!(calls_to_route(&fake), 0);
    assert!(!r.out.contains("Background Worker updated"), "{}", r.out);
    assert!(!r.out.contains("PLUMBLOG_TOKEN"), "{}", r.out);
}

#[test]
fn an_unreachable_blog_fails_and_says_it_may_have_finished() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    // Port 1 on loopback: nothing listens, so the call gets no answer at all.
    let site = Env {
        token: Some(owner_token()),
        base: Some("http://127.0.0.1:1".into()),
    };
    let r = run(&fake, &dir, &bundle, site, false);
    let m = incomplete(&r);
    assert!(m.contains("the blog did not answer ("), "{m}");
    assert!(m.contains("so it may have finished anyway."), "{m}");
    assert!(!m.contains(GOOD) && !m.contains(&owner_token()), "{m}");
}

/// A deploy with the owner token against a blog without the route (`jobs_deploy` unset: 404
/// `api.not_found`, an older bundle), or one answering `answer`.
fn deploy_old_blog(plugin_on: bool, answer: Option<(u16, &str)>) -> Ran {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    if plugin_on {
        installed_plugin_on(&fake);
    }
    fake.state().site.jobs_deploy = answer.map(|(s, b)| (s, b.to_string()));
    let r = run(&fake, &dir, &bundle, env(&fake), false);
    assert_eq!(calls_to_route(&fake), 1);
    r
}

#[test]
fn a_blog_without_the_route_and_nothing_that_needs_it_skips_with_one_line() {
    for answer in [None, Some((405, "")), Some((404, "<html>not found</html>"))] {
        let r = deploy_old_blog(false, answer);
        ok(&r);
        assert!(
            r.out
                .trim_end()
                .ends_with("This blog version has no background plugins step; skipped."),
            "{answer:?}: {}",
            r.out
        );
    }
}

#[test]
fn a_blog_without_the_route_and_a_plugin_that_needs_it_fails_and_says_update() {
    let r = deploy_old_blog(true, None);
    let m = incomplete(&r);
    assert!(
        m.contains(
            "(api.not_found): this blog version has no background plugins step, and a plugin \
             that is on may need it. Update blog with `blog update`."
        ),
        "{m}"
    );
    let m = incomplete(&deploy_old_blog(true, Some((405, ""))));
    assert!(m.contains("(405: ") && m.contains("`blog update`"), "{m}");
}

/// A body echoing `secret` so a 120-character excerpt would end in the middle of it.
fn cut_inside(secret: &str, json: bool) -> String {
    let start = 120 - secret.len() / 2;
    if json {
        // `{"x":"` is 6 characters of the answer as `blog` shows it.
        format!(r#"{{"x":"{}{secret}"}}"#, "p".repeat(start - 6))
    } else {
        format!("{}{secret} tail", "p".repeat(start))
    }
}

#[test]
fn an_echoed_token_cut_by_the_excerpt_never_shows_even_in_part() {
    for secret in [GOOD.to_string(), owner_token()] {
        let half = &secret[..secret.len() / 2];
        // Not JSON, then JSON of the wrong shape: both are shown as an excerpt.
        for (status, json) in [(502, false), (200, true)] {
            let (_, r) = deploy_answered(status, &cut_inside(&secret, json));
            let m = incomplete(&r);
            assert!(!m.contains(half) && !r.out.contains(half), "{status}: {m}");
        }
    }
}
