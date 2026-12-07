//! `blog media clean`'s token and site client, against the fake Cloudflare API (real migrations
//! in SQLite) and the fake site Worker (`fake_site`, checked against the model): the token is
//! `media_clean`, expires in one hour, is revoked on success, on error and on Ctrl-C, a failed
//! revoke prints the command with the id, and the secret is never printed, saved or sent to
//! Cloudflare.

use super::{GOOD, TempDir, client};
use crate::fake_cf::{Failure as CfFailure, Fake};
use crate::fake_site::{FakeSite, Inject, Item, fits};
use crate::setup::{ALL, ok as setup_ok, run_with as setup_with, site};
use plumblog_auth::api_token::ApiTokenSecret;
use plumblog_cli::media_clean::{self, Options, Revoked};
use plumblog_cli::migrations;
use plumblog_cli::setup::{Context, Failure, Options as SetupOptions};
use plumblog_cli::site_api::{CleanStatus, SiteApi, SiteError};
use plumblog_cli::text::{Code, Text};
use plumblog_cli::token::{self, MEDIA_CLEAN_NAME, MEDIA_CLEAN_TTL_MS, NewRow};
use plumblog_model::api::RouteId;
use plumblog_model::shape;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

mod orphans;
mod run;

const NOW: i64 = 1_790_000_000_000;
const DB: &str = "db-1";

/// A set-up site with an owner `steven` (id 1) and a writer `wanda` (id 2).
fn set_up() -> (Fake, TempDir) {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    setup_ok(&setup_with(
        &fake,
        &dir,
        &SetupOptions::default(),
        &migrations::bundled(),
        &Text::new("en"),
    ));
    fake.exec(
        DB,
        "INSERT INTO users (id, login, slug, display_name, role, password_hash, created_at, \
         updated_at) VALUES (1, 'steven', 'steven', 'Steven', 'owner', 'pw', 1, 1), \
         (2, 'wanda', 'wanda', 'Wanda', 'writer', 'pw', 1, 1);",
    );
    (fake, dir)
}

fn items() -> Vec<Item> {
    vec![
        Item {
            id: 1,
            variants: 2,
            clean: false,
        },
        Item {
            id: 2,
            variants: 0,
            clean: false,
        },
        Item {
            id: 3,
            variants: 1,
            clean: true,
        },
    ]
}

struct Ran {
    result: Result<(CleanStatus, Revoked), Failure>,
    out: String,
}

/// One run at a time. The run's panic hook revokes every live run's token in the process (one
/// run per process in real use), and these tests share one process: a test that panics on
/// purpose revoked another test's token mid-run, which then read `Already` (#529).
static ONE_RUN: Mutex<()> = Mutex::new(());

fn run_opts(
    fake: &Fake,
    dir: &TempDir,
    opts: &Options,
    after_mint: &dyn Fn(&media_clean::Revoker),
) -> Ran {
    let _turn = ONE_RUN.lock().unwrap_or_else(PoisonError::into_inner);
    let mut c = client(fake, GOOD);
    let migs = migrations::bundled();
    let text = Text::new("en");
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: NOW,
        text: &text,
    };
    let mut buf = Vec::new();
    let result = media_clean::status(&mut c, None, &cx, &mut buf, opts, after_mint);
    Ran {
        result,
        out: String::from_utf8(buf).unwrap(),
    }
}

fn opts(site: &FakeSite) -> Options {
    Options {
        site_base: Some(site.base.clone()),
        timeout: Duration::from_secs(5),
        ..Options::default()
    }
}

fn tokens(fake: &Fake) -> Vec<serde_json::Map<String, Value>> {
    fake.sql(DB, "SELECT * FROM api_tokens ORDER BY id")
}

/// Revoke requests sent to D1.
fn revokes(fake: &Fake) -> usize {
    fake.requests()
        .iter()
        .filter(|r| r.body.contains("UPDATE api_tokens SET revoked_at"))
        .count()
}

/// No secret anywhere the run could leave one: its output, the site folder, Cloudflare's requests.
fn assert_no_secret(fake: &Fake, dir: &TempDir, out: &str) {
    assert!(!out.contains("plb_"), "output holds a token:\n{out}");
    for e in std::fs::read_dir(&dir.0).unwrap().flatten() {
        if e.path().is_file() {
            let text = String::from_utf8_lossy(&std::fs::read(e.path()).unwrap()).into_owned();
            assert!(
                !text.contains("plb_"),
                "{} holds a token",
                e.path().display()
            );
        }
    }
    for r in fake.requests() {
        assert!(
            !r.body.contains("plb_"),
            "a Cloudflare request carries a token: {}",
            r.path
        );
    }
}

#[test]
fn status_mints_a_one_hour_media_clean_token_calls_the_site_and_revokes_it() {
    let (fake, dir) = set_up();
    let site = FakeSite::start(items());
    let r = run_opts(&fake, &dir, &opts(&site), &|_| {});
    let (status, revoked) = r
        .result
        .unwrap_or_else(|e| panic!("{:?}: {}\n{}", e.code, e.message, r.out));
    assert_eq!(
        status,
        CleanStatus {
            left: 2,
            objects_left: 4,
            // The run's smallest call asks the cheap status: no cost counted.
            rows_per_batch: None,
            trash_queued: 0,
            files_kept: 0
        }
    );
    assert_eq!(revoked, Revoked::Now);
    let rows = tokens(&fake);
    assert_eq!(rows.len(), 1);
    let t = &rows[0];
    assert_eq!(t["name"], json!(MEDIA_CLEAN_NAME));
    assert_eq!(t["scope"], json!("media_clean"));
    assert_eq!(t["user_id"], json!(1));
    assert_eq!(t["expires_at"], json!(NOW + MEDIA_CLEAN_TTL_MS));
    assert!(t["revoked_at"].is_i64(), "revoked: {t:?}");
    // The site saw exactly the minted token (its hash is the row's), on the status route only.
    let reqs = site.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].route, Some(RouteId::MediaCleanStatus));
    assert_eq!(reqs[0].token_sha256.as_deref(), t["token_hash"].as_str());
    assert_eq!(revokes(&fake), 1);
    assert_no_secret(&fake, &dir, &r.out);
    assert!(
        site.state().violations.is_empty(),
        "{:?}",
        site.state().violations
    );
}

#[test]
fn an_error_answer_still_revokes_and_names_the_error() {
    let (fake, dir) = set_up();
    let site = FakeSite::start(items());
    site.inject(RouteId::MediaCleanStatus, Inject::D1Limit);
    let r = run_opts(&fake, &dir, &opts(&site), &|_| {});
    let e = r.result.expect_err("a refused status is a failure");
    assert_eq!(e.code, Code::SiteApi);
    assert!(e.message.contains("store.daily_limit"), "{}", e.message);
    assert!(tokens(&fake)[0]["revoked_at"].is_i64());
    assert_eq!(revokes(&fake), 1);
    assert_no_secret(&fake, &dir, &format!("{}{}", r.out, e.message));
}

#[test]
fn an_unreachable_site_still_revokes() {
    let (fake, dir) = set_up();
    // Nothing listens on port 1.
    let o = Options {
        site_base: Some("http://127.0.0.1:1".into()),
        timeout: Duration::from_secs(5),
        ..Options::default()
    };
    let r = run_opts(&fake, &dir, &o, &|_| {});
    assert_eq!(r.result.expect_err("no site").code, Code::SiteApi);
    assert!(tokens(&fake)[0]["revoked_at"].is_i64());
    assert_eq!(revokes(&fake), 1);
}

#[test]
fn ctrl_c_revokes_at_once_and_only_once() {
    let (fake, dir) = set_up();
    let site = FakeSite::start(items());
    let seen = RefCell::new(None);
    let r = run_opts(&fake, &dir, &opts(&site), &|rev| {
        let id = rev.id();
        // What the handler runs, before the run reaches the site.
        assert_eq!(rev.interrupt(), Revoked::Now);
        assert_eq!(rev.id(), None, "nothing left to revoke");
        *seen.borrow_mut() = Some((id, tokens(&fake)[0]["revoked_at"].is_i64()));
    });
    let (id, revoked_in_handler) = seen.borrow().expect("the hook ran");
    assert_eq!(id, tokens(&fake)[0]["id"].as_i64());
    assert!(
        revoked_in_handler,
        "the interrupt revoked the token before the run went on"
    );
    let (_, end) = r
        .result
        .unwrap_or_else(|e| panic!("{:?}: {}", e.code, e.message));
    assert_eq!(end, Revoked::Already, "the run's end found it revoked");
    assert_eq!(revokes(&fake), 1, "exactly one revoke");
    assert_no_secret(&fake, &dir, &r.out);
}

/// The release build sets `panic = "abort"`, so no destructor runs on a panic: the panic hook
/// must revoke on its own. A panic caught right where it happens runs the hook but drops nothing
/// of the run, which is what abort leaves.
#[test]
fn a_panic_revokes_from_the_hook_without_any_drop() {
    let (fake, dir) = set_up();
    let site = FakeSite::start(items());
    let seen = RefCell::new(None);
    let r = run_opts(&fake, &dir, &opts(&site), &|rev| {
        let caught = std::panic::catch_unwind(|| panic!("simulated panic under abort"));
        assert!(caught.is_err());
        *seen.borrow_mut() = Some((rev.id(), tokens(&fake)[0]["revoked_at"].is_i64()));
    });
    let (left, revoked) = seen.borrow().expect("the hook ran");
    assert_eq!(left, None, "the panic hook took the token");
    assert!(
        revoked,
        "the panic hook revoked it before anything was dropped"
    );
    assert_eq!(revokes(&fake), 1, "exactly one revoke");
    assert_no_secret(&fake, &dir, &r.out);
}

#[test]
fn a_failed_revoke_prints_the_command_with_the_id_and_no_secret() {
    let (fake, dir) = set_up();
    let site = FakeSite::start(items());
    fake.fail_body("UPDATE api_tokens SET revoked_at", CfFailure::Status(500));
    let r = run_opts(&fake, &dir, &opts(&site), &|_| {});
    let (_, revoked) = r
        .result
        .unwrap_or_else(|e| panic!("{:?}: {}", e.code, e.message));
    let id = tokens(&fake)[0]["id"].as_i64().unwrap();
    assert!(
        tokens(&fake)[0]["revoked_at"].is_null(),
        "the revoke failed"
    );
    let Revoked::Failed(line) = revoked else {
        panic!("expected a failed revoke, got {revoked:?}");
    };
    let command = format!("blog token revoke {id} --yes");
    assert!(
        line.contains("[media_clean.revoke_failed]") && line.contains(&command),
        "{line}"
    );
    assert!(r.out.contains(&command), "shown to the owner:\n{}", r.out);
    assert_no_secret(&fake, &dir, &r.out);
}

#[test]
fn a_writer_gets_no_token_and_the_site_is_not_called() {
    let (fake, dir) = set_up();
    let site = FakeSite::start(items());
    let o = Options {
        login: Some("wanda".into()),
        ..opts(&site)
    };
    let r = run_opts(&fake, &dir, &o, &|_| panic!("nothing was minted"));
    assert_eq!(
        r.result.expect_err("a writer").code,
        Code::TokenScopeTooHigh
    );
    assert!(tokens(&fake).is_empty());
    assert!(site.requests().is_empty());
}

#[test]
fn blog_token_create_refuses_the_media_clean_scope() {
    let (fake, dir) = set_up();
    let mut c = client(&fake, GOOD);
    let migs = migrations::bundled();
    let text = Text::new("en");
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: NOW,
        text: &text,
    };
    let a = token::Action::Create(token::Create {
        name: "x".into(),
        scope: "media_clean".into(),
        login: None,
        expires: None,
    });
    let e =
        token::run(&mut c, None, &a, &cx, &mut Vec::new()).expect_err("not a scope a person picks");
    assert_eq!(e.code, Code::TokenScopeUnknown);
    assert!(
        !e.message.contains("media_clean,") && e.message.contains("read, writer, owner"),
        "{}",
        e.message
    );
    assert!(tokens(&fake).is_empty());
}

fn api(site: &FakeSite) -> SiteApi {
    let secret = ApiTokenSecret::parse(&format!("plb_{}", "A".repeat(43))).expect("a valid token");
    SiteApi::new(
        "https://blog.example",
        Some(&site.base),
        secret,
        Duration::from_secs(5),
    )
    .unwrap()
}

/// Every route the clean uses, its normal answers and every injected error, through the CLI's
/// client: the fake's answers fit the model (else `violations`), errors come back typed, and the
/// requests are recorded in order.
#[test]
fn fake_answers_match_the_model_and_errors_come_back_typed() {
    let site = FakeSite::start(items());
    let a = api(&site);
    let orig = a
        .post(
            "/api/v1/media/1/clean/stage",
            Some(&json!({"part": "original"})),
        )
        .unwrap();
    let stem = orig["stem"].as_str().unwrap().to_string();
    let v0 = a
        .post(
            "/api/v1/media/1/clean/stage",
            Some(&json!({"part": 0, "stem": stem})),
        )
        .unwrap();
    assert!(v0["sha256"].is_string() && v0["etag"].is_null());
    assert_eq!(
        a.post(
            "/api/v1/media/3/clean/stage",
            Some(&json!({"part": "original"}))
        )
        .unwrap()["clean"],
        json!(true)
    );
    let committed = a
        .post(
            "/api/v1/media/clean/commit",
            Some(&json!({"items": [{"id": 1}]})),
        )
        .unwrap();
    assert_eq!(committed["old_keys_left"].as_array().unwrap().len(), 3);
    site.state().young = true;
    let young = a.post("/api/v1/media/clean/trash", None).unwrap();
    assert_eq!(young["young"].as_array().unwrap().len(), 3);
    let kept = a
        .post(
            "/api/v1/media/clean/discard",
            Some(&json!({"keys": ["media-clean/AAAAAAAAAAAAAAAAAAAAA1/0123456789abcdef.jpg"]})),
        )
        .unwrap();
    assert_eq!(
        kept["young"],
        json!(["media-clean/AAAAAAAAAAAAAAAAAAAAA1/0123456789abcdef.jpg"])
    );
    site.state().young = false;
    assert_eq!(
        a.post("/api/v1/media/clean/trash", None).unwrap()["deleted"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        a.clean_status(true).unwrap(),
        CleanStatus {
            left: 1,
            objects_left: 1,
            rows_per_batch: Some(1000),
            trash_queued: 0,
            files_kept: 0
        }
    );

    // As on the Worker, the media_clean scope reads nothing else: not even the media list.
    assert_eq!(
        a.get("/api/v1/media").unwrap_err(),
        SiteError::Refused {
            status: 403,
            code: "auth.forbidden".into()
        }
    );
    let order: Vec<Option<RouteId>> = site.requests().iter().map(|r| r.route).collect();
    assert_eq!(
        order[..4],
        [
            Some(RouteId::MediaCleanStage),
            Some(RouteId::MediaCleanStage),
            Some(RouteId::MediaCleanStage),
            Some(RouteId::MediaCleanCommit)
        ]
    );
    let reqs = site.requests();
    assert_eq!(
        (reqs[0].method.as_str(), reqs[0].path.as_str()),
        ("POST", "/api/v1/media/1/clean/stage")
    );
    assert_eq!(reqs[3].body, json!({"items": [{"id": 1}]}));
    assert!(reqs.iter().all(|r| r.token_sha256.is_some()));
    assert!(
        site.state().violations.is_empty(),
        "{:?}",
        site.state().violations
    );
}

/// Every injected error comes back as its typed error, and the fake's error bodies fit the model.
#[test]
fn injected_errors_come_back_typed() {
    let site = FakeSite::start(items());
    let a = api(&site);
    for (route, what, path, body, want) in [
        (
            RouteId::MediaCleanStage,
            Inject::Quota,
            "/api/v1/media/2/clean/stage",
            Some(json!({"part": "original"})),
            SiteError::DailyQuota,
        ),
        (
            RouteId::MediaCleanStatus,
            Inject::D1Limit,
            "/api/v1/media/clean/status",
            None,
            SiteError::D1DailyLimit {
                resets_at: Some(1_790_006_400_000),
            },
        ),
        (
            RouteId::MediaCleanCommit,
            Inject::Conflict(2),
            "/api/v1/media/clean/commit",
            Some(json!({"items": [{"id": 2}]})),
            SiteError::CleanConflict { media_id: Some(2) },
        ),
        (
            RouteId::MediaCleanTrash,
            Inject::Missing,
            "/api/v1/media/clean/trash",
            None,
            SiteError::CleanMissing,
        ),
        (
            RouteId::MediaCleanCommit,
            Inject::TooMany,
            "/api/v1/media/clean/commit",
            Some(json!({"items": [{"id": 2}]})),
            SiteError::CleanTooMany {
                limit_items: Some(6),
                items: Some(7),
                limit_objects: Some(18),
                objects: Some(21),
            },
        ),
        (
            RouteId::MediaCleanStage,
            Inject::AnonymityOff,
            "/api/v1/media/2/clean/stage",
            Some(json!({"part": "original"})),
            SiteError::AnonymityOff,
        ),
    ] {
        site.inject(route, what);
        let got = if body.is_none() && route == RouteId::MediaCleanStatus {
            a.get(path)
        } else {
            a.post(path, body.as_ref())
        };
        assert_eq!(got.unwrap_err(), want, "{route:?}");
    }
    assert!(
        site.state().violations.is_empty(),
        "{:?}",
        site.state().violations
    );
}

/// The shape check bites: an answer missing a field, with an extra one, or of the wrong type fails.
#[test]
fn the_shape_check_rejects_answers_that_do_not_fit() {
    let props = shape::all_props(shape::shape("media_clean_status").unwrap());
    let good = json!({"left": 1, "objects_left": 2, "rows_per_batch": 3, "trash_queued": 0, "files_kept": 0});
    assert_eq!(fits(&good, &props), Ok(()));
    assert!(
        fits(
            &json!({"left": 1, "objects_left": 2, "rows_per_batch": 3}),
            &props
        )
        .is_err()
    );
    assert!(
        fits(
            &json!({"left": 1, "objects_left": 2, "rows_per_batch": 3, "trash_queued": 0, "files_kept": 0, "x": 1}),
            &props
        )
        .is_err()
    );
    assert!(
        fits(
            &json!({"left": "1", "objects_left": 2, "rows_per_batch": 3, "trash_queued": 0, "files_kept": 0}),
            &props
        )
        .is_err()
    );
    let stage = shape::all_props(shape::shape("media_clean_stage").unwrap());
    assert!(fits(&json!({"clean": null, "key": null, "bytes": null, "sha256": null, "etag": null, "stem": null}), &stage).is_err());
}

/// tools/worker-test replays this exact SQL (fixtures/media-clean-token.json): the mint and the
/// revoke of a `media_clean` token. `$user`, `$hash`, `$now`, `$expires`, `$id` stand for the
/// values; `BLESS=1` rewrites it.
#[test]
fn the_worker_test_fixture_is_the_mint_and_revoke_sql() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/worker-test/fixtures/media-clean-token.json");
    let log = token::created_log("$user", MEDIA_CLEAN_NAME, "media_clean", 0);
    let log = [
        "$now".to_string(),
        log[1].replace("-0", "-$now"),
        log[2].clone(),
        log[3].clone(),
    ];
    let create = token::create_statements(&NewRow {
        user: "$user",
        role: "owner",
        name: MEDIA_CLEAN_NAME,
        hash: "$hash",
        scope: "media_clean",
        now: "$now",
        expires: "$expires",
        log: &log,
    });
    // Sentinels a real id, user or time never equals, swapped for the placeholders.
    let revoke = token::media_clean_revoke_statements(919_191, 1, 737_373);
    let fill = |s: &str| s.replace("919191", "$id").replace("737373", "$now");
    let json_of = |stmts: Vec<(&str, Vec<String>)>, f: &dyn Fn(&str) -> String| {
        Value::Array(
            stmts
                .into_iter()
                .map(|(sql, params)| json!({"sql": sql, "params": params.iter().map(|p| f(p)).collect::<Vec<_>>()}))
                .collect(),
        )
    };
    let want = serde_json::to_string_pretty(&json!({
        "create": json_of(create, &|s: &str| s.to_string()),
        "revoke": json_of(revoke, &fill),
    }))
    .unwrap()
        + "\n";
    if std::env::var_os("BLESS").is_some() {
        std::fs::write(&path, &want).unwrap();
    }
    let got = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        got == want,
        "{} is stale: run `BLESS=1 cargo test -p plumblog-cli --test cloudflare media_clean::` after changing the mint or revoke SQL",
        path.display()
    );
}

/// The mint the run really sends is the fixture's SQL (so the worker test replays the real thing).
#[test]
fn the_run_sends_the_fixture_sql() {
    let (fake, dir) = set_up();
    let site = FakeSite::start(items());
    let r = run_opts(&fake, &dir, &opts(&site), &|_| {});
    assert!(r.result.is_ok());
    let create = token::create_statements(&NewRow {
        user: "",
        role: "",
        name: "",
        hash: "",
        scope: "",
        now: "",
        expires: "",
        log: &[String::new(), String::new(), String::new(), String::new()],
    });
    let revoke = token::media_clean_revoke_statements(0, 0, 0);
    let bodies: Vec<String> = fake.requests().iter().map(|r| r.body.clone()).collect();
    for (sql, _) in create.iter().chain(revoke.iter()) {
        let quoted = serde_json::to_string(sql).unwrap();
        assert!(
            bodies.iter().any(|b| b.contains(&quoted)),
            "not sent: {sql}"
        );
    }
}
