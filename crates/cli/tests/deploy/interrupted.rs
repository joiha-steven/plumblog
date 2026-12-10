//! A deploy cut short (#650). Case 1: the migrations ran, then the new version could not be
//! uploaded, so the old Worker still serves a database one step ahead. Case 2: the new
//! version is live and a later step (the cron schedule) failed. Either way the site keeps
//! serving, the record says how far it got, and running the same command again finishes
//! cleanly without applying anything twice.

use super::{P, V2, WORKERS, active, all_but_last, code, deploy, load, log_rows, ok, set_up};
use crate::fake_cf::{Failure, Fake};
use plumblog_cli::migrations;
use plumblog_cli::text::Code;

#[test]
fn migrations_applied_then_upload_fails_the_old_version_serves_and_a_rerun_finishes() {
    let (fake, dir, bundle) = set_up(&all_but_last());
    let last = migrations::bundled().pop().unwrap().name;
    fake.fail_on(&format!("POST {WORKERS}/versions"), Failure::Status(500));
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::HttpFailed, "{}", r.out);
    // The line the re-run must not print is printed here, so its absence below means something.
    assert!(r.out.contains("Database migrations applied"), "{}", r.out);
    // The migration is in D1, the old version still takes the traffic.
    assert_eq!(
        log_rows(&fake, "system.migration"),
        std::slice::from_ref(&last)
    );
    assert_eq!(active(&fake), P);
    assert_eq!(serving(&fake), P, "still serving the old version");
    assert_eq!(applied(&fake, &last), 1);
    let rec = load(&dir).deploys[0].clone();
    assert_eq!(rec.outcome, "failed");
    assert_eq!(rec.migrations, std::slice::from_ref(&last));
    assert!(rec.bookmark.is_some(), "the restore point is recorded");
    assert!(rec.version.is_none());
    assert!(
        load(&dir).migrations.failed.is_none(),
        "not a failed migration: no restore is pending"
    );

    // The next run needs no flag: the applied migration is not run again, the version goes live.
    let r2 = deploy(&fake, &dir, &bundle);
    ok(&r2);
    assert!(
        !r2.out.contains("Database migrations applied"),
        "{}",
        r2.out
    );
    assert_eq!(
        applied(&fake, &last),
        1,
        "D1 holds it once (its name is UNIQUE)"
    );
    assert_eq!(serving(&fake), V2);
    assert_eq!(active(&fake), V2);
    assert_eq!(
        log_rows(&fake, "system.migration"),
        [last],
        "the log lists it once"
    );
    let rec2 = load(&dir).deploys.last().unwrap().clone();
    assert_eq!(rec2.outcome, "deployed");
    assert_eq!(rec2.smoke.as_deref(), Some("passed"));
    assert!(rec2.migrations.is_empty());
}

#[test]
fn deployed_then_cron_fails_serves_the_new_version_and_a_rerun_finishes() {
    let (fake, dir, bundle) = set_up(&all_but_last());
    let last = migrations::bundled().pop().unwrap().name;
    fake.fail_on(&format!("PUT {WORKERS}/schedules"), Failure::Status(500));
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::CronFailed);
    assert!(r.out.contains("Database migrations applied"), "{}", r.out);
    assert!(
        r.result
            .as_ref()
            .unwrap_err()
            .message
            .contains("blog deploy")
    );
    assert_eq!(active(&fake), V2);
    assert_eq!(serving(&fake), V2);
    assert_eq!(load(&dir).deploys[0].outcome, "deployed_cron_failed");

    let r2 = deploy(&fake, &dir, &bundle);
    ok(&r2);
    assert!(!r2.out.contains("warning"), "{}", r2.out);
    assert!(
        !r2.out.contains("Database migrations applied"),
        "{}",
        r2.out
    );
    assert_eq!(applied(&fake, &last), 1);
    let rec = load(&dir).deploys.last().unwrap().clone();
    assert_eq!(rec.outcome, "deployed");
    assert_eq!(rec.smoke.as_deref(), Some("passed"));
    assert_eq!(
        log_rows(&fake, "system.migration").len(),
        1,
        "migration not repeated"
    );
}

/// How many times D1 itself records `name` as applied.
fn applied(fake: &Fake, name: &str) -> i64 {
    let rows = fake.sql(
        "db-1",
        &format!("SELECT count(*) AS n FROM d1_migrations WHERE name = '{name}'"),
    );
    rows[0]["n"].as_i64().unwrap()
}

/// The version id `/healthz` reports right now: the Worker that serves.
fn serving(fake: &Fake) -> String {
    let url = format!("{}{}/healthz", fake.base, super::HOST);
    let r = ureq::get(&url).call().unwrap();
    r.headers()
        .get("x-plumblog-version")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string()
}
