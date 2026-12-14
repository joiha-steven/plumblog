//! The plan a deploy learns from its own upload: only Workers Paid takes a CPU limit.

use super::*;

fn setting(fake: &Fake, key: &str) -> Option<String> {
    let rows = fake.sql(
        "db-1",
        &format!("SELECT value_json FROM settings WHERE key = '{key}'"),
    );
    rows.first()
        .and_then(|r| r["value_json"].as_str().map(str::to_owned))
}

/// (the plan, what was detected).
fn stored(fake: &Fake) -> (Option<String>, Option<String>) {
    (
        setting(fake, "cloudflare_plan"),
        setting(fake, "cloudflare_plan_detected"),
    )
}

fn both(plan: &str) -> (Option<String>, Option<String>) {
    let v = Some(format!("\"{plan}\""));
    (v.clone(), v)
}

/// Both plans' versions carry the free numbers: the Worker gives a paid site a second key.
fn assert_declared_limits(meta: &Value) {
    let list = meta["bindings"].as_array().unwrap();
    for l in plumblog_model::api::RateLimit::declared() {
        let b = list.iter().find(|b| b["name"] == l.binding).unwrap();
        assert_eq!(b["simple"]["limit"], l.limit);
    }
}

#[test]
fn a_free_account_refuses_the_cpu_limit_and_the_version_ships_without_it() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(r.out.contains("Cloudflare plan: free"), "{}", r.out);
    assert_eq!(stored(&fake), both("free"));
    let meta = metadata(&fake, V2);
    assert!(meta.get("limits").is_none(), "{meta}");
    assert_declared_limits(&meta);
}

#[test]
fn a_paid_account_takes_the_cpu_limit_and_is_stored_as_paid() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state().cpu_limits = CpuLimits::Paid;
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(r.out.contains("Cloudflare plan: paid"), "{}", r.out);
    assert_eq!(stored(&fake), both("paid"));
    let meta = metadata(&fake, V2);
    assert_eq!(meta["limits"], json!({"cpu_ms": 30_000}));
    assert_declared_limits(&meta);
}

#[test]
fn a_paid_owner_may_stay_lower_and_a_dropped_account_cannot_keep_paid() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state().cpu_limits = CpuLimits::Paid;
    ok(&deploy(&fake, &dir, &bundle));
    // The owner chose free on purpose; a rerun that sees the same account keeps it.
    fake.sql(
        "db-1",
        "UPDATE settings SET value_json = '\"free\"' WHERE key = 'cloudflare_plan'",
    );
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(r.out.contains("stays on free"), "{}", r.out);
    assert_eq!(
        setting(&fake, "cloudflare_plan").as_deref(),
        Some("\"free\"")
    );
    fake.sql(
        "db-1",
        "UPDATE settings SET value_json = '\"paid\"' WHERE key = 'cloudflare_plan'",
    );
    fake.state().cpu_limits = CpuLimits::Free;
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(stored(&fake), both("free"));
}

#[test]
fn a_refusal_in_unknown_words_says_the_free_numbers_are_a_fallback() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state().cpu_limits = CpuLimits::OddWords;
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(r.out.contains("not detected"), "{}", r.out);
    assert!(r.out.contains("a fallback"), "{}", r.out);
    assert!(r.out.contains("switched off"), "{}", r.out);
    assert_eq!(stored(&fake), (None, None));
}

#[test]
fn a_free_account_without_rate_limiting_is_asked_twice_and_ships_without_either() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state().refuse_ratelimit = true;
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert_eq!(stored(&fake), both("free"));
    let meta = metadata(&fake, V2);
    assert!(meta.get("limits").is_none(), "{meta}");
    let bindings = meta["bindings"].as_array().unwrap();
    assert!(bindings.iter().all(|b| b["type"] != "ratelimit"), "{meta}");
}

#[test]
fn a_server_error_while_asking_stops_the_deploy_and_says_nothing_about_the_plan() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state().cpu_limits = CpuLimits::Paid;
    fake.fail_on(&format!("POST {WORKERS}/versions"), Failure::Status(500));
    let r = deploy(&fake, &dir, &bundle);
    assert!(r.result.is_err(), "{}", r.out);
    assert!(!r.out.contains("Cloudflare plan:"), "{}", r.out);
    assert_eq!(stored(&fake), (None, None));
}
