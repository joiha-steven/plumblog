use super::*;
use serde_json::{Value, json};

#[test]
fn step_and_code_names_are_the_contracts() {
    let names: Vec<Value> = Step::ALL.iter().map(|s| json!(s)).collect();
    assert_eq!(
        Value::Array(names),
        json!([
            "verify_sums",
            "fetch_index",
            "fetch_blob",
            "assets_session",
            "upload_assets",
            "bookmark",
            "migrate",
            "upload_version",
            "deploy_canary",
            "health",
            "promote",
            "cleanup"
        ])
    );
    assert_eq!(Step::VerifySums.next(), Some(Step::FetchIndex));
    assert_eq!(Step::Cleanup.next(), None);
    let codes = [
        Code::TokenMissing,
        Code::TokenRejected,
        Code::AccountMismatch,
        Code::SignatureInvalid,
        Code::HashMismatch,
        Code::OlderRelease,
        Code::MinFrom,
        Code::PackInvalid,
        Code::CloudflareError,
        Code::MigrationFailed,
        Code::HealthFailed,
        Code::HealthTimeout,
        Code::RunBusy,
        Code::RunMissing,
        Code::Stalled,
    ];
    assert_eq!(
        json!(codes),
        json!([
            "token_missing",
            "token_rejected",
            "account_mismatch",
            "signature_invalid",
            "hash_mismatch",
            "older_release",
            "min_from",
            "pack_invalid",
            "cloudflare_error",
            "migration_failed",
            "health_failed",
            "health_timeout",
            "run_busy",
            "run_missing",
            "stalled"
        ])
    );
    assert_eq!(json!(Status::RolledBack), json!("rolled_back"));
    assert_eq!(
        json!(Blocked::GithubUnreachable),
        json!("github_unreachable")
    );
}

fn secret_run() -> Run {
    let mut r = Run::new("r1".into(), "0.2.0".into(), "0.1.2".into(), "old-id".into());
    r.assets_jwt = Some("SESSION-JWT".into());
    r.completion_jwt = Some("COMPLETION-JWT".into());
    r.sums = Some("SUMS".into());
    r.buckets = vec![vec!["h".into()]];
    r.step = Step::Migrate;
    r.detail.migration = Some("0035_update.sql".into());
    r.bookmark = Some("bm".into());
    r
}

#[test]
fn the_stored_run_round_trips_and_the_public_view_has_no_secret() {
    let r = secret_run();
    let stored = serde_json::to_string(&r).unwrap();
    assert_eq!(serde_json::from_str::<Run>(&stored).unwrap(), r);
    let public = serde_json::to_value(r.public()).unwrap();
    let text = public.to_string();
    for secret in ["SESSION-JWT", "COMPLETION-JWT", "SUMS", "buckets", "jwt"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
    assert_eq!(
        public,
        json!({"id": "r1", "version": "0.2.0", "from_version": "0.1.2", "step": "migrate",
               "index": 6, "total": 12, "status": "running",
               "detail": {"migration": "0035_update.sql"}, "error": null, "bookmark": "bm",
               "previous_version_id": "old-id"})
    );
}

#[test]
fn run_states_decide_cancel_and_rollback() {
    let mut r = secret_run();
    assert!(r.busy() && r.cancellable() && !r.deployed() && !r.can_roll_back());
    r.step = Step::DeployCanary;
    r.new_version_id = Some("new".into());
    assert!(r.deployed() && !r.cancellable());
    r.fail(Code::CloudflareError, Some("HTTP 500".into()));
    assert!(!r.busy() && r.can_roll_back());
    let e = r.public().error.unwrap().clone();
    assert_eq!(
        (e.code, e.step),
        (Code::CloudflareError, Step::DeployCanary)
    );
}

#[test]
fn a_stalled_run_between_bookmark_and_canary_may_be_abandoned() {
    let mut r = secret_run();
    r.step = Step::UploadVersion;
    r.moved_at = Some(1_000);
    let late = 1_000 + STALL_MS + 1;
    assert!(r.can_abandon(late, None));
    assert!(
        r.can_abandon(late, Some(late)),
        "a lease that ends now is not live"
    );
    assert!(
        !r.can_abandon(1_000 + STALL_MS, None),
        "fresh: not over STALL_MS yet"
    );
    assert!(
        !r.can_abandon(late, Some(late + 1)),
        "a live lease: a request is mid-step"
    );
    r.moved_at = None;
    r.started_at = Some(late);
    assert!(
        !r.can_abandon(late, None),
        "no moved_at: counts from started_at"
    );
    r.moved_at = Some(1_000);
    r.step = Step::DeployCanary;
    assert!(
        !r.can_abandon(late, None),
        "a canary may exist: roll back instead"
    );
    r.step = Step::Migrate;
    r.bookmark = None;
    assert!(!r.can_abandon(late, None), "no bookmark: cancel instead");
    r.bookmark = Some("bm".into());
    r.fail(Code::CloudflareError, None);
    assert!(!r.can_abandon(late, None), "not running");
}

fn running_bindings() -> Vec<Value> {
    vec![
        json!({"type": "d1", "name": "DB", "id": "db-1"}),
        json!({"type": "r2_bucket", "name": "MEDIA", "bucket_name": "m"}),
        json!({"type": "assets", "name": "ASSETS"}),
        json!({"type": "version_metadata", "name": "CF_VERSION_METADATA"}),
        json!({"type": "plain_text", "name": "PLUMBLOG_SITE_ID", "text": "mk"}),
        json!({"type": "plain_text", "name": "CF_ACCOUNT_ID", "text": "stale"}),
        json!({"type": "ratelimit", "name": "WRITE_LIMIT", "namespace_id": "7",
               "simple": {"limit": 300, "period": 60}}),
        json!({"type": "secret_text", "name": "WEBHOOK_KEY"}),
        json!({"type": "secret_key", "name": "K"}),
    ]
}

#[test]
fn metadata_keeps_every_binding_and_inherits_secrets() {
    let (index, _) = pack();
    let m = metadata(&index, &running_bindings(), "acc", "blog", "CJWT").unwrap();
    let mut want = running_bindings();
    want.remove(5);
    want.truncate(6);
    want.push(json!({"type": "inherit", "name": "WEBHOOK_KEY"}));
    want.push(json!({"type": "inherit", "name": "K"}));
    want.push(json!({"type": "plain_text", "name": "CF_ACCOUNT_ID", "text": "acc"}));
    want.push(json!({"type": "plain_text", "name": "CF_SCRIPT_NAME", "text": "blog"}));
    assert_eq!(
        m,
        json!({"main_module": "index.js", "compatibility_date": "2026-11-01",
               "bindings": want, "keep_bindings": ["secret_text", "secret_key"],
               "assets": {"jwt": "CJWT",
                          "config": {"_headers": "/*\n  X-Frame-Options: DENY\n"}}})
    );
    assert_eq!(UPLOAD_QUERY, ("bindings_inherit", "strict"));
}

#[test]
fn metadata_refuses_a_version_without_its_database_or_a_bad_binding() {
    let (index, _) = pack();
    let mut b = running_bindings();
    b.remove(0);
    assert_eq!(
        metadata(&index, &b, "a", "s", "j"),
        Err(MetaError::Missing("d1", "DB"))
    );
    let mut b = running_bindings();
    b.push(json!({"type": "plain_text"}));
    assert_eq!(
        metadata(&index, &b, "a", "s", "j"),
        Err(MetaError::Malformed)
    );
}

#[test]
fn multipart_plans_match_the_cli_layout_and_length() {
    let (index, blob) = pack();
    let meta = json!({"main_module": "index.js"});
    let body = version_body(&index, &meta, "B0undary");
    assert!(is_boundary("B0undary") && !is_boundary("a b") && !is_boundary(""));
    assert_eq!(body.content_type, "multipart/form-data; boundary=B0undary");
    let bytes = body.to_bytes(&blob);
    assert_eq!(bytes.len() as u64, body.len());
    let want = "--B0undary\r\nContent-Disposition: form-data; name=\"metadata\"\r\n\
                Content-Type: application/json\r\n\r\n{\"main_module\":\"index.js\"}\r\n\
                --B0undary\r\nContent-Disposition: form-data; name=\"index.js\"; \
                filename=\"index.js\"\r\nContent-Type: application/javascript+module\r\n\r\n\
                export default {}\r\n\
                --B0undary\r\nContent-Disposition: form-data; name=\"index_bg.wasm\"; \
                filename=\"index_bg.wasm\"\r\nContent-Type: application/wasm\r\n\r\n\0asm\r\n\
                --B0undary--\r\n";
    assert_eq!(String::from_utf8(bytes).unwrap(), want);

    let batch = plan_batch(&index, &[vec![index.assets.files[0].hash.clone()]], None).unwrap();
    let a = batch.files[0];
    let body = assets_body(&batch.files, "X");
    let bytes = body.to_bytes(&blob);
    assert_eq!(bytes.len() as u64, body.len());
    let h = &a.hash;
    assert_eq!(
        String::from_utf8(bytes).unwrap(),
        format!(
            "--X\r\nContent-Disposition: form-data; name=\"{h}\"; filename=\"{h}\"\r\n\
             Content-Type: text/css\r\n\r\nYXt9\r\n--X--\r\n"
        )
    );
    assert_eq!(ASSETS_QUERY, ("base64", "true"));
}

#[test]
fn deployment_bodies_and_the_health_verdict() {
    let d = |ids: Value| json!({"strategy": "percentage", "versions": ids});
    assert_eq!(
        canary_body("old", "new"),
        d(json!([{"version_id": "old", "percentage": 100},
                 {"version_id": "new", "percentage": 0}]))
    );
    assert_eq!(
        promote_body("new"),
        d(json!([{"version_id": "new", "percentage": 100}]))
    );
    assert_eq!(
        rollback_body("old"),
        d(json!([{"version_id": "old", "percentage": 100}]))
    );
    assert_eq!(override_value("blog", "v-1"), "blog=\"v-1\"");
    let c = HealthCheck {
        proof: true,
        status: Some(200),
        seen: Some("new"),
        new: "new",
        passes: 0,
        elapsed_ms: 1_000,
        tries: 0,
    };
    assert_eq!(health(&c), Health::Pass);
    assert_eq!(
        health(&HealthCheck {
            passes: HEALTH_PASSES - 1,
            ..c
        }),
        Health::Healthy
    );
    // The override has not reached the new version yet: wait, the streak starts over.
    let old = HealthCheck {
        proof: false,
        seen: Some("old"),
        ..c
    };
    assert_eq!(health(&old), Health::Retry);
    assert_eq!(
        health(&HealthCheck {
            status: None,
            seen: None,
            ..old
        }),
        Health::Retry
    );
    // The new version itself fails: at once, whatever the clock.
    let broken = HealthCheck {
        proof: false,
        status: Some(500),
        ..c
    };
    assert_eq!(health(&broken), Health::Unhealthy);
    // The old version's 500 is not the new one's.
    assert_eq!(
        health(&HealthCheck {
            seen: Some("old"),
            ..broken
        }),
        Health::Retry
    );
    let late = HealthCheck {
        elapsed_ms: HEALTH_WINDOW_MS,
        ..old
    };
    assert_eq!(health(&late), Health::Timeout);
    // Past the window nothing promotes, a check that would complete the streak included.
    for passes in 0..HEALTH_PASSES {
        assert_eq!(
            health(&HealthCheck {
                proof: true,
                passes,
                ..late
            }),
            Health::Timeout,
            "{passes} proofs in a row at the window's end"
        );
    }
    assert_eq!(
        health(&HealthCheck {
            tries: MAX_HEALTH_TRIES - 1,
            ..old
        }),
        Health::Timeout
    );
}
