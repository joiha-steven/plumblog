//! `blog deploy` and `blog setup` while anonymity mode is on
//! (docs/decisions/2026-12-05-anonymity-mode.md): logs off on every deploy, workers.dev off
//! once the custom domain served the site, and nothing extra while the mode is off.

use super::{WORKERS, code, deploy, en, load, ok, set_up, set_up_domain};
use crate::fake_cf::{Failure, Fake, Recorded};
use crate::setup::{ok as setup_ok, run_with as setup_with};
use plumblog_cli::migrations;
use plumblog_cli::setup::Options as SetupOptions;
use plumblog_cli::text::Code;
use serde_json::{Value, json};

const LOGS_OFF: &str = "Anonymity mode: Workers Logs and Logpush are off for this Worker.";
const JOBS_LOGS_OFF: &str =
    "Anonymity mode: Workers Logs and Logpush are off for the plugin Worker too.";
const DEV_OFF: &str = "Anonymity mode: the workers.dev address and its preview URLs are off; the site answers only at https://blog.example.com.";

#[test]
fn tail_consumers_are_warned_about_and_left_alone() {
    const TAIL: &str = "Warning: logs still go to these tail Workers:";
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    mode_on(&fake);
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(!r.out.contains(TAIL), "{}", r.out);
    let consumers = vec![
        json!({"service": "log-sink"}),
        json!({"service": "audit", "environment": "production"}),
    ];
    fake.state()
        .scripts
        .get_mut("plumblog")
        .unwrap()
        .tail_consumers
        .clone_from(&consumers);
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(
        r.out.contains(
            "Warning: logs still go to these tail Workers: log-sink, audit. Remove them in Cloudflare if you don't want that."
        ),
        "{}",
        r.out
    );
    assert_eq!(fake.state().scripts["plumblog"].tail_consumers, consumers);
}

#[test]
fn an_injected_beacon_on_the_custom_domain_is_warned_about_with_the_anonymity_line() {
    let (fake, dir, bundle) = set_up_domain(true);
    mode_on(&fake);
    fake.state().site.beacon = true;
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert_eq!(
        r.out.matches("deploy.analytics_beacon)").count(),
        1,
        "{}",
        r.out
    );
    assert!(
        r.out.contains("(deploy.analytics_beacon_anonymity)"),
        "{}",
        r.out
    );
}

/// Turns the mode on in the site's D1, as `PUT /api/v1/settings/anonymity` stores it.
pub(super) fn mode_on(fake: &Fake) {
    fake.exec(
        "db-1",
        "INSERT INTO settings (key, value_json, updated_at) VALUES ('anonymity', 'true', 1)",
    );
}

fn settings_patches(reqs: &[Recorded]) -> Vec<Value> {
    reqs.iter()
        .filter(|r| r.method == "PATCH" && r.path == format!("{WORKERS}/script-settings"))
        .map(|r| serde_json::from_str(&r.body).unwrap())
        .collect()
}

fn subdomain_posts(reqs: &[Recorded]) -> Vec<Value> {
    reqs.iter()
        .filter(|r| r.method == "POST" && r.path == format!("{WORKERS}/subdomain"))
        .map(|r| serde_json::from_str(&r.body).unwrap())
        .collect()
}

#[test]
fn on_with_a_working_domain_turns_logs_and_workers_dev_off() {
    let (fake, dir, bundle) = set_up_domain(true);
    mode_on(&fake);
    let skip = fake.requests().len();
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(load(&dir).domain_smoke_passed);
    let reqs = fake.requests();
    assert_eq!(
        settings_patches(&reqs[skip..]),
        [
            json!({"logpush": false, "observability": {"enabled": false, "logs": {"enabled": false, "invocation_logs": false}, "traces": {"enabled": false}}})
        ]
    );
    assert_eq!(
        subdomain_posts(&reqs[skip..]),
        [json!({"enabled": false, "previews_enabled": false})]
    );
    let s = fake.state().scripts["plumblog"].clone();
    assert_eq!((s.logpush, s.observability), (Some(false), Some(false)));
    assert!(!s.workers_dev);
    assert_eq!(s.previews_enabled, Some(false));
    assert!(r.out.contains(LOGS_OFF), "{}", r.out);
    assert!(r.out.contains(DEV_OFF), "{}", r.out);
    // workers.dev went after the domain's check, so the deploy stood on it.
    assert_eq!(load(&dir).deploys.last().unwrap().outcome, "deployed");
}

#[test]
fn on_without_a_domain_turns_logs_off_and_keeps_workers_dev() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    mode_on(&fake);
    let skip = fake.requests().len();
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    let reqs = fake.requests();
    assert_eq!(settings_patches(&reqs[skip..]).len(), 1);
    assert_eq!(subdomain_posts(&reqs[skip..]), Vec::<Value>::new());
    let s = fake.state().scripts["plumblog"].clone();
    assert_eq!((s.logpush, s.observability), (Some(false), Some(false)));
    assert!(s.workers_dev, "the only address the site has");
    assert!(r.out.contains(LOGS_OFF), "{}", r.out);
    assert!(
        r.out.contains(
            "Anonymity mode: the site is still reachable at its workers.dev address, because it has no custom domain."
        ),
        "{}",
        r.out
    );
}

#[test]
fn on_with_a_domain_not_serving_yet_keeps_workers_dev() {
    let (fake, dir, bundle) = set_up_domain(true);
    fake.state().site.down_hosts = vec!["blog.example.com".into()];
    mode_on(&fake);
    let skip = fake.requests().len();
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(!load(&dir).domain_smoke_passed);
    assert_eq!(
        subdomain_posts(&fake.requests()[skip..]),
        Vec::<Value>::new()
    );
    assert!(fake.state().scripts["plumblog"].workers_dev);
    assert!(r.out.contains(LOGS_OFF), "{}", r.out);
    assert!(
        r.out.contains(
            "Anonymity mode: the workers.dev address stays on, because https://blog.example.com has not passed its check yet."
        ),
        "{}",
        r.out
    );
}

#[test]
fn off_changes_neither_logs_nor_workers_dev() {
    let (fake, dir, bundle) = set_up_domain(true);
    let skip = fake.requests().len();
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    let reqs = fake.requests();
    assert_eq!(settings_patches(&reqs[skip..]), Vec::<Value>::new());
    assert_eq!(subdomain_posts(&reqs[skip..]), Vec::<Value>::new());
    assert!(fake.state().scripts["plumblog"].workers_dev);
    assert!(!r.out.contains("Anonymity mode"), "{}", r.out);
}

#[test]
fn a_failed_step_fails_the_command_but_the_deploy_stands_and_a_rerun_fixes_it() {
    let (fake, dir, bundle) = set_up_domain(true);
    mode_on(&fake);
    fake.fail_on(
        &format!("PATCH {WORKERS}/script-settings"),
        Failure::Status(400),
    );
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::AnonymityIncomplete, "{}", r.out);
    let msg = &r.result.as_ref().unwrap_err().message;
    assert!(msg.starts_with("The new version is deployed"), "{msg}");
    assert!(r.out.contains("Deployed version"), "{}", r.out);
    assert!(
        r.out
            .lines()
            .any(|l| l.starts_with("Anonymity mode: ") && l != LOGS_OFF && l != DEV_OFF),
        "{}",
        r.out
    );
    assert!(!r.out.contains(LOGS_OFF), "{}", r.out);
    // The other step is still tried.
    assert!(r.out.contains(DEV_OFF), "{}", r.out);
    assert_eq!(load(&dir).deploys.last().unwrap().outcome, "deployed");
    assert_eq!(fake.state().scripts["plumblog"].logpush, None);
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(r.out.contains(LOGS_OFF), "{}", r.out);
    let s = fake.state().scripts["plumblog"].clone();
    assert_eq!((s.logpush, s.observability), (Some(false), Some(false)));
    assert!(!s.workers_dev);
}

#[test]
fn an_unreadable_mode_stops_the_deploy_before_any_change() {
    let (fake, dir, bundle) = set_up_domain(true);
    mode_on(&fake);
    let deploys = load(&dir).deploys.len();
    let skip = fake.requests().len();
    fake.fail_body(
        "SELECT value_json FROM settings WHERE key = ?",
        Failure::Status(400),
    );
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::AnonymityUnreadable, "{}", r.out);
    let msg = &r.result.as_ref().unwrap_err().message;
    assert!(msg.starts_with("Nothing was changed"), "{msg}");
    for q in &fake.requests()[skip..] {
        assert!(
            q.method == "GET" || q.path.ends_with("/query"),
            "{} {}",
            q.method,
            q.path
        );
    }
    assert_eq!(load(&dir).deploys.len(), deploys);
}

#[test]
fn setup_keeps_workers_dev_off_while_on_with_a_working_domain() {
    let (fake, dir, bundle) = set_up_domain(true);
    mode_on(&fake);
    ok(&deploy(&fake, &dir, &bundle));
    assert!(!fake.state().scripts["plumblog"].workers_dev);
    let opts = SetupOptions {
        domain: Some("blog.example.com".into()),
        ..SetupOptions::default()
    };
    let skip = fake.requests().len();
    let r = setup_with(&fake, &dir, &opts, &migrations::bundled(), &en());
    setup_ok(&r);
    assert_eq!(
        subdomain_posts(&fake.requests()[skip..]),
        Vec::<Value>::new()
    );
    assert!(!fake.state().scripts["plumblog"].workers_dev);
    assert!(
        r.out.contains(
            "workers.dev address: kept off (anonymity mode is on and the custom domain works)"
        ),
        "{}",
        r.out
    );
    // Mode off: setup turns it on again, as before.
    fake.exec("db-1", "DELETE FROM settings WHERE key = 'anonymity'");
    setup_ok(&setup_with(
        &fake,
        &dir,
        &opts,
        &migrations::bundled(),
        &en(),
    ));
    assert!(fake.state().scripts["plumblog"].workers_dev);
}

/// The settings `PATCH`es of the plugin Worker, `<name>-jobs`.
fn jobs_patches(reqs: &[Recorded]) -> Vec<Value> {
    reqs.iter()
        .filter(|r| r.method == "PATCH" && r.path == format!("{WORKERS}-jobs/script-settings"))
        .map(|r| serde_json::from_str(&r.body).unwrap())
        .collect()
}

#[test]
fn on_turns_the_plugin_workers_logs_off_too_and_off_leaves_them() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let skip = fake.requests().len();
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(
        jobs_patches(&fake.requests()[skip..]),
        Vec::<Value>::new(),
        "mode off: nothing sent"
    );
    mode_on(&fake);
    let skip = fake.requests().len();
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert_eq!(
        jobs_patches(&fake.requests()[skip..]),
        [
            json!({"logpush": false, "observability": {"enabled": false, "logs": {"enabled": false, "invocation_logs": false}, "traces": {"enabled": false}}})
        ]
    );
    let s = fake.state().scripts["plumblog-jobs"].clone();
    assert_eq!((s.logpush, s.observability), (Some(false), Some(false)));
    assert!(r.out.contains(JOBS_LOGS_OFF), "{}", r.out);
}

#[test]
fn no_plugin_worker_is_skipped_and_its_refused_patch_fails_the_command() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    mode_on(&fake);
    fake.fail_on(
        &format!("PATCH {WORKERS}-jobs/script-settings"),
        Failure::Status(404),
    );
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(r.out.contains(LOGS_OFF), "{}", r.out);
    assert!(!r.out.contains(JOBS_LOGS_OFF), "{}", r.out);
    assert!(
        !r.out.lines().any(|l| l.starts_with("Anonymity mode: ")
            && l != LOGS_OFF
            && !l.contains("workers.dev")),
        "{}",
        r.out
    );
    fake.fail_on(
        &format!("PATCH {WORKERS}-jobs/script-settings"),
        Failure::Status(400),
    );
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::AnonymityIncomplete, "{}", r.out);
    assert!(
        r.out.contains(LOGS_OFF),
        "the blog Worker's step still ran: {}",
        r.out
    );
    assert!(!r.out.contains(JOBS_LOGS_OFF), "{}", r.out);
    assert_eq!(load(&dir).deploys.last().unwrap().outcome, "deployed");
}
