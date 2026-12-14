//! `blog setup` against the fake API, with the real migrations run in SQLite.

use super::{GOOD, TempDir, client, en};
use crate::fake_cf::{Failure, Fake, Recorded, State, Token};
use plumblog_cli::migrations::{self, Migration};
use plumblog_cli::region::Region;
use plumblog_cli::setup::{self, Context, Failure as SetupFailure, Options, Turnstile, code_hash};
use plumblog_cli::state;
use plumblog_cli::text::{Code, Text};
use plumblog_i18n::key;
use plumblog_store::setup_hash_json;
use serde_json::{Value, json};
use std::process::Command;

pub(crate) const ALL: &[&str] = &[
    "Account | D1 | Edit",
    "Account | Workers Scripts | Edit",
    "Account | Workers R2 Storage | Edit",
    "Account | Turnstile | Edit",
    "Account | Billing | Read",
    "Zone | Zone | Read",
    "Account | Account API Tokens | Edit",
];
const NOW: i64 = 1_790_000_000_000;
const ORIGIN: &str = "https://plumblog.steven.workers.dev";

pub(crate) fn site(perms: &[&'static str]) -> State {
    let mut st = State::default();
    st.accounts.push(("acc1".into(), "Steven's blog".into()));
    st.tokens.insert(GOOD.into(), Token::user(perms));
    st.subdomain = Some("steven".into());
    st.zones
        .push(json!({"id": "zone-1", "name": "example.com", "account": {"id": "acc1"}}));
    st
}

pub(crate) struct Ran {
    pub(crate) result: Result<(), SetupFailure>,
    pub(crate) out: String,
}

pub(crate) fn run_with(
    fake: &Fake,
    dir: &TempDir,
    opts: &Options,
    migs: &[Migration],
    text: &Text,
) -> Ran {
    let mut c = client(fake, GOOD);
    let cx = Context {
        dir: &dir.0,
        migrations: migs,
        now_ms: NOW,
        text,
    };
    let mut buf = Vec::new();
    let result = setup::run(&mut c, None, opts, &cx, &mut buf);
    Ran {
        result,
        out: String::from_utf8(buf).unwrap(),
    }
}

fn run(fake: &Fake, dir: &TempDir, opts: &Options) -> Ran {
    run_with(fake, dir, opts, &migrations::bundled(), &en())
}

pub(crate) fn ok(r: &Ran) {
    if let Err(e) = &r.result {
        panic!("{:?}: {}\n{}", e.code, e.message, r.out);
    }
}

/// The setup code printed in `out` (English).
fn code_in(out: &str) -> Option<String> {
    let prefix = en().t(key!("cli.setup.code"), &[("code", String::new())]);
    out.lines()
        .find_map(|l| l.strip_prefix(prefix.as_str()))
        .map(str::to_string)
}

fn writes(reqs: &[Recorded]) -> Vec<String> {
    reqs.iter()
        .filter(|r| r.method != "GET")
        .map(|r| format!("{} {}", r.method, r.path))
        .collect()
}

/// Requests that create or change something: every non-GET except D1 reads.
fn changes(reqs: &[Recorded]) -> Vec<String> {
    reqs.iter()
        .filter(|r| r.method != "GET")
        .filter(|r| {
            !r.path.ends_with("/query") || {
                let b = r.body.to_ascii_uppercase();
                ["INSERT", "UPDATE", "DELETE", "CREATE"]
                    .iter()
                    .any(|w| b.contains(w))
            }
        })
        .map(|r| format!("{} {} {}", r.method, r.path, r.body))
        .collect()
}

fn setting(fake: &Fake, key: &str) -> Option<String> {
    fake.sql(
        "db-1",
        &format!("SELECT value_json FROM settings WHERE key = '{key}'"),
    )
    .first()
    .and_then(|r| r["value_json"].as_str().map(str::to_string))
}

pub(crate) fn secret(fake: &Fake, name: &str) -> Option<String> {
    fake.state()
        .scripts
        .get("plumblog")?
        .secrets
        .get(name)
        .cloned()
}

fn add_owner(fake: &Fake) {
    fake.exec(
        "db-1",
        "INSERT INTO users (login, slug, display_name, role, password_hash, created_at, \
         updated_at) VALUES ('steven', 'steven', 'Steven', 'owner', 'x', 1, 1)",
    );
}

/// Nothing in `dir` but `.env` holds any of `values`.
fn assert_not_in_files(dir: &TempDir, values: &[&str]) {
    for e in std::fs::read_dir(&dir.0).unwrap().flatten() {
        if e.file_name() == ".env" {
            continue;
        }
        let text = std::fs::read_to_string(e.path()).unwrap_or_default();
        for v in values {
            assert!(
                !v.is_empty() && !text.contains(v),
                "{v} in {}",
                e.path().display()
            );
        }
    }
}

/// The plugin Worker as setup makes it: runtime only, its own D1 (`db-2`) as `DB`, tagged,
/// no workers.dev; the blog's placeholder carries the same tag. `off`: the switch-off body.
fn check_jobs_worker(fake: &Fake, off: &Value) {
    assert_eq!(off, &json!({"enabled": false}));
    let st = fake.state();
    let jobs = &st.scripts["plumblog-jobs"];
    assert_eq!(jobs.tags, ["plumblog:plumblog"]);
    assert_eq!(st.scripts["plumblog"].tags, ["plumblog:plumblog"]);
    assert!(!jobs.workers_dev);
    assert_eq!(jobs.uploads, 1);
    let v = st
        .versions
        .iter()
        .find(|v| v.id == jobs.versions[0])
        .unwrap();
    assert_eq!(v.modules, ["index.mjs", "runtime.mjs"]);
    assert_eq!(v.metadata["main_module"], "index.mjs");
    assert_eq!(
        v.metadata["compatibility_date"],
        plumblog_cli::deploy::COMPATIBILITY_DATE
    );
    assert_eq!(
        v.metadata["bindings"],
        json!([{"type": "d1", "name": "DB", "id": "db-2"}])
    );
}

/// What setup says and saves about the plugin Worker's D1 and Worker on a fresh run.
fn check_jobs_output(dir: &TempDir, out: &str) {
    let saved = state::load(&dir.0).unwrap().unwrap().jobs_d1.unwrap();
    for line in [
        "D1 database plumblog-jobs: created",
        "Background Worker plumblog-jobs: created (runs plugins' server parts",
        "Background Worker plumblog-jobs: its workers.dev address is off.",
    ] {
        assert!(out.contains(line), "{line}\n{out}");
    }
    assert_eq!(
        (saved.name.as_str(), saved.id.as_str()),
        ("plumblog-jobs", "db-2")
    );
}

fn fresh() -> (Fake, TempDir, Ran) {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let r = run(&fake, &dir, &Options::default());
    ok(&r);
    (fake, dir, r)
}

#[test]
fn fresh_setup_creates_everything_with_the_expected_requests() {
    let (fake, dir, r) = fresh();
    check_jobs_output(&dir, &r.out);
    let reqs = fake.requests();
    let w: Vec<String> = writes(&reqs)
        .into_iter()
        .filter(|w| !w.ends_with("/query"))
        .collect();
    assert_eq!(
        w,
        [
            "POST /accounts/acc1/d1/database",
            // The plugin Worker's own D1, then the plugin Worker before the blog's.
            "POST /accounts/acc1/d1/database",
            "POST /accounts/acc1/r2/buckets",
            "PUT /accounts/acc1/workers/scripts/plumblog-jobs",
            "POST /accounts/acc1/workers/scripts/plumblog-jobs/subdomain",
            "PUT /accounts/acc1/workers/scripts/plumblog",
            "POST /accounts/acc1/workers/scripts/plumblog/subdomain",
            "PUT /accounts/acc1/workers/scripts/plumblog/secrets",
            "PUT /accounts/acc1/workers/scripts/plumblog/secrets",
            "POST /accounts/acc1/challenges/widgets",
            "PUT /accounts/acc1/workers/scripts/plumblog/secrets",
        ]
    );
    let body = |path: &str| -> Value {
        let r = reqs
            .iter()
            .find(|r| r.path == path && r.method != "GET")
            .unwrap();
        serde_json::from_str(&r.body).unwrap()
    };
    let d1: Vec<Value> = reqs
        .iter()
        .filter(|r| r.path == "/accounts/acc1/d1/database" && r.method == "POST")
        .map(|r| serde_json::from_str(&r.body).unwrap())
        .collect();
    assert_eq!(
        d1,
        [
            json!({"name": "plumblog"}),
            json!({"name": "plumblog-jobs"})
        ]
    );
    check_jobs_worker(
        &fake,
        &body("/accounts/acc1/workers/scripts/plumblog-jobs/subdomain"),
    );
    assert_eq!(
        body("/accounts/acc1/r2/buckets"),
        json!({"name": "plumblog-media"})
    );
    assert_eq!(
        body("/accounts/acc1/challenges/widgets"),
        json!({"name": "plumblog-plumblog", "domains": ["plumblog.steven.workers.dev"],
               "mode": "managed"})
    );
    assert_eq!(
        body("/accounts/acc1/workers/scripts/plumblog/subdomain"),
        json!({"enabled": true})
    );

    // Migrations: wrangler's table, one row per file, in order; a bookmark was taken first.
    let names: Vec<String> = migrations::bundled().into_iter().map(|m| m.name).collect();
    let rows: Vec<String> = fake
        .sql("db-1", "SELECT name FROM d1_migrations ORDER BY id")
        .iter()
        .map(|r| r["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(rows, names);
    let cols: Vec<String> = fake
        .sql(
            "db-1",
            "SELECT name FROM pragma_table_info('d1_migrations') ORDER BY cid",
        )
        .iter()
        .map(|r| r["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(cols, ["id", "name", "applied_at"]);
    let bm_at = reqs
        .iter()
        .position(|r| r.path.ends_with("/bookmark"))
        .unwrap();
    let first_migration = reqs
        .iter()
        .position(|r| r.body.contains("CREATE TABLE site"))
        .unwrap();
    assert!(bm_at < first_migration);

    for line in [
        "D1 database plumblog: created",
        "R2 bucket plumblog-media: created",
        "Worker plumblog: created",
        "Worker secret WEBHOOK_KEY: set",
        "Worker secret LIMIT_KEY: set",
        "Turnstile widget plumblog-plumblog: created",
        "blog deploy",
    ] {
        assert!(r.out.contains(line), "{line}\n{}", r.out);
    }
}

#[test]
fn fresh_setup_writes_what_the_worker_reads_and_keeps_secrets_out_of_files() {
    let (fake, dir, r) = fresh();
    let names: Vec<String> = migrations::bundled().into_iter().map(|m| m.name).collect();
    // Settings exactly as the Worker reads them.
    assert_eq!(setting(&fake, "origin").unwrap(), format!("\"{ORIGIN}\""));
    let sitekey = fake.state().widgets[0].sitekey.clone();
    assert_eq!(
        setting(&fake, "turnstile_site_key").unwrap(),
        format!("\"{sitekey}\"")
    );
    let site_id = setting(&fake, "site_id").unwrap();
    let inner: String = serde_json::from_str(&site_id).unwrap();
    assert_eq!(inner.len(), 22, "{site_id}");
    assert!(
        inner
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    );
    let code = code_in(&r.out).expect("a setup code");
    assert_eq!(
        setting(&fake, "setup_code_hash").unwrap(),
        setup_hash_json(&code_hash(&code))
    );
    assert_eq!(
        setting(&fake, "setup_code_expires_at").unwrap(),
        (NOW + 24 * 3600 * 1000).to_string()
    );
    // Writing origin, Turnstile key and site language moves the content version (the CLI's own
    // bump and, since migration 0039, the settings triggers: how far is not the point). The
    // plan is not detected here (no subscriptions), so none is stored.
    let v = fake.sql("db-1", "SELECT content_version FROM site WHERE id = 1");
    assert!(v[0]["content_version"].as_i64().unwrap() > 1, "{v:?}");
    // The Worker's create_first_owner guard accepts this code now, and not after expiry.
    let guard = |now: i64| {
        fake.sql(
            "db-1",
            &format!(
                "SELECT (NOT EXISTS (SELECT 1 FROM users) \
                 AND EXISTS (SELECT 1 FROM settings WHERE key = 'setup_code_hash' AND value_json = '{}') \
                 AND EXISTS (SELECT 1 FROM settings WHERE key = 'setup_code_expires_at' \
                   AND CAST(CAST(value_json AS INTEGER) AS TEXT) = value_json \
                   AND CAST(value_json AS INTEGER) > {now})) AS ok",
                setup_hash_json(&code_hash(&code))
            ),
        )[0]["ok"]
            .clone()
    };
    assert_eq!(guard(NOW + 1000), 1);
    assert_eq!(guard(NOW + 24 * 3600 * 1000), 0);

    // Secrets: WEBHOOK_KEY parses as the Worker reads it; TURNSTILE_SECRET is the widget's.
    let key = secret(&fake, "WEBHOOK_KEY").unwrap();
    assert!(
        plumblog_webhook::SealKey::parse(Some(&key)).is_ok(),
        "{key}"
    );
    // LIMIT_KEY: 64 hex characters, the master of the limiter keys; never the same as WEBHOOK_KEY.
    let limit = secret(&fake, "LIMIT_KEY").unwrap();
    assert!(
        limit.len() == 64
            && limit
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "{limit}"
    );
    assert_ne!(limit, key);
    let tsecret = fake.state().widgets[0].secret.clone();
    assert_eq!(secret(&fake, "TURNSTILE_SECRET").unwrap(), tsecret);
    assert!(fake.state().scripts["plumblog"].workers_dev);

    // The state file: names and ids, never a secret, the token or the code; mode 0600.
    let st = state::load(&dir.0).unwrap().unwrap();
    assert_eq!(st.account_id.as_deref(), Some("acc1"));
    assert_eq!(st.d1.unwrap().id, "db-1");
    assert_eq!(st.r2.unwrap().bucket, "plumblog-media");
    assert_eq!(st.origin.as_deref(), Some(ORIGIN));
    assert_eq!(st.turnstile_site_key.as_deref(), Some(sitekey.as_str()));
    assert_eq!(st.migrations.applied, names);
    assert_eq!(st.migrations.last_bookmark.as_deref(), Some("bm-db-1-1"));
    assert_not_in_files(&dir, &[GOOD, &key, &tsecret, &code]);
    for v in [&key, &tsecret] {
        assert!(!r.out.contains(v.as_str()), "secret printed: {}", r.out);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(state::path(&dir.0))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn rerun_is_a_noop_and_users_get_no_code() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    ok(&run(&fake, &dir, &Options::default()));
    add_owner(&fake);
    let key = secret(&fake, "WEBHOOK_KEY");
    let limit = secret(&fake, "LIMIT_KEY");
    let hash = setting(&fake, "setup_code_hash");
    let state_before = std::fs::read_to_string(state::path(&dir.0)).unwrap();
    let n = fake.requests().len();

    let r = run(&fake, &dir, &Options::default());
    ok(&r);
    let again = &fake.requests()[n..];
    assert_eq!(changes(again), Vec::<String>::new());
    assert_eq!(secret(&fake, "WEBHOOK_KEY"), key);
    assert_eq!(
        secret(&fake, "LIMIT_KEY"),
        limit,
        "never rotated by a rerun"
    );
    assert_eq!(setting(&fake, "setup_code_hash"), hash);
    assert!(code_in(&r.out).is_none(), "{}", r.out);
    assert!(
        r.out
            .contains("The site already has an owner, so no setup code was created."),
        "{}",
        r.out
    );
    for line in [
        "D1 database plumblog: already there",
        "D1 database plumblog-jobs: already there",
        "Worker plumblog-jobs: already there",
        "Worker plumblog: already there",
        "Worker secret WEBHOOK_KEY: already set",
        "Worker secret LIMIT_KEY: already set",
        "Worker secret TURNSTILE_SECRET: already set",
        "Site settings: unchanged",
        "up to date",
    ] {
        assert!(r.out.contains(line), "{line}\n{}", r.out);
    }
    assert_eq!(
        std::fs::read_to_string(state::path(&dir.0)).unwrap(),
        state_before
    );
    let st = fake.state();
    assert_eq!((st.d1.len(), st.r2.len(), st.widgets.len()), (2, 1, 1));
    assert_eq!(st.scripts["plumblog"].uploads, 1);
    assert_eq!(st.scripts["plumblog-jobs"].uploads, 1);
}

#[test]
fn a_rerun_without_users_replaces_the_code() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let first = code_in(&run(&fake, &dir, &Options::default()).out).unwrap();
    let r = run(&fake, &dir, &Options::default());
    let second = code_in(&r.out).unwrap();
    assert_ne!(first, second);
    assert_eq!(
        setting(&fake, "setup_code_hash").unwrap(),
        setup_hash_json(&code_hash(&second))
    );
}

/// Each request setup makes that may fail, and how. A pattern ending in `$` is the whole
/// request line (the blog's `PUT .../plumblog`, not the plugin Worker's `.../plumblog-jobs`).
const FAILURE_CASES: &[(&str, Failure)] = &[
    ("GET /user/tokens/verify", Failure::Status(400)),
    ("GET /zones", Failure::Status(400)),
    ("POST /accounts/acc1/d1/database", Failure::Status(400)),
    ("POST /accounts/acc1/d1/database", Failure::DropAfter),
    ("POST /accounts/acc1/r2/buckets", Failure::Status(400)),
    ("POST /accounts/acc1/r2/buckets", Failure::DropAfter),
    ("/time_travel/bookmark", Failure::Status(400)),
    ("/query", Failure::Status(400)),
    (
        "PUT /accounts/acc1/workers/scripts/plumblog-jobs",
        Failure::Status(400),
    ),
    (
        "PUT /accounts/acc1/workers/scripts/plumblog-jobs",
        Failure::DropAfter,
    ),
    (
        "POST /accounts/acc1/workers/scripts/plumblog-jobs/subdomain",
        Failure::Status(400),
    ),
    (
        "PUT /accounts/acc1/workers/scripts/plumblog$",
        Failure::Status(400),
    ),
    (
        "PUT /accounts/acc1/workers/scripts/plumblog$",
        Failure::DropAfter,
    ),
    (
        "POST /accounts/acc1/workers/scripts/plumblog/subdomain",
        Failure::Status(400),
    ),
    (
        "PUT /accounts/acc1/workers/scripts/plumblog/secrets",
        Failure::Status(400),
    ),
    (
        "PUT /accounts/acc1/workers/scripts/plumblog/secrets",
        Failure::DropAfter,
    ),
    (
        "POST /accounts/acc1/challenges/widgets",
        Failure::Status(400),
    ),
    ("POST /accounts/acc1/challenges/widgets", Failure::DropAfter),
    ("PUT /accounts/acc1/workers/domains", Failure::Status(400)),
    ("PUT /accounts/acc1/workers/domains", Failure::DropAfter),
];

/// A failure at each step stops setup; the next run completes with nothing duplicated, and
/// the secrets are never rotated. `DropAfter`: Cloudflare did it, the reply was lost.
#[test]
fn a_failure_at_any_step_then_a_rerun_completes_without_duplicates() {
    let cases = FAILURE_CASES;
    let opts = Options {
        domain: Some("blog.example.com".into()),
        ..Options::default()
    };
    for (pattern, failure) in cases {
        let fake = Fake::start(site(ALL));
        let dir = TempDir::new();
        fake.fail_on(pattern, *failure);
        let first = run(&fake, &dir, &opts);
        // A lost reply to a create (POST) is recovered in the same run, by listing again;
        // every other injected failure stops the run.
        let recovered = matches!(failure, Failure::DropAfter) && pattern.starts_with("POST");
        assert_eq!(
            first.result.is_ok(),
            recovered,
            "{pattern} {failure:?}: {:?}",
            first.result
        );
        let key = secret(&fake, "WEBHOOK_KEY");
        let second = run(&fake, &dir, &opts);
        ok(&second);
        let ctx = format!("{pattern} {failure:?}");
        let st = fake.state();
        assert_eq!(st.d1.len(), 2, "{ctx}");
        assert_eq!(st.r2.len(), 1, "{ctx}");
        assert_eq!(st.widgets.len(), 1, "{ctx}");
        assert_eq!(st.domains.len(), 1, "{ctx}");
        assert_eq!(st.scripts.len(), 2, "{ctx}");
        assert_eq!(st.scripts["plumblog"].uploads, 1, "{ctx}");
        // Never uploaded twice, and its address is off even after a lost reply.
        assert_eq!(st.scripts["plumblog-jobs"].uploads, 1, "{ctx}");
        assert!(!st.scripts["plumblog-jobs"].workers_dev, "{ctx}");
        if key.is_some() {
            assert_eq!(
                st.scripts["plumblog"].secrets.get("WEBHOOK_KEY"),
                key.as_ref(),
                "{ctx}"
            );
        }
        assert_eq!(
            st.scripts["plumblog"].secrets["TURNSTILE_SECRET"], st.widgets[0].secret,
            "{ctx}"
        );
        drop(st);
        let rows = fake.sql(
            "db-1",
            "SELECT COUNT(*) AS n, COUNT(DISTINCT name) AS d FROM d1_migrations",
        );
        let n = migrations::bundled().len();
        assert_eq!(
            (rows[0]["n"].clone(), rows[0]["d"].clone()),
            (json!(n), json!(n)),
            "{ctx}"
        );
        assert_eq!(
            setting(&fake, "origin").unwrap(),
            "\"https://blog.example.com\"",
            "{ctx}"
        );
        assert!(code_in(&second.out).is_some(), "{ctx}");
    }
}

#[test]
fn no_turnstile_needs_confirmation_and_then_warns() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let refused = run(
        &fake,
        &dir,
        &Options {
            turnstile: Turnstile::OffUnconfirmed,
            ..Options::default()
        },
    );
    let e = refused.result.unwrap_err();
    assert_eq!(e.code, Code::NoTurnstileUnconfirmed);
    assert!(e.message.contains("--yes-i-understand"), "{}", e.message);
    assert!(fake.requests().is_empty(), "nothing is called");

    let r = run(
        &fake,
        &dir,
        &Options {
            turnstile: Turnstile::Off,
            ..Options::default()
        },
    );
    ok(&r);
    assert!(r.out.contains("Warning: Turnstile is off."), "{}", r.out);
    assert!(r.out.contains("15-minute") && r.out.contains("comments stay off"));
    assert!(
        fake.requests()
            .iter()
            .all(|q| !q.path.contains("/challenges/"))
    );
    assert_eq!(secret(&fake, "TURNSTILE_SECRET"), None);
    assert_eq!(setting(&fake, "turnstile_site_key"), None);
    assert!(setting(&fake, "origin").is_some());
}

#[test]
fn a_domain_without_a_zone_stops_before_changing_anything() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let r = run(
        &fake,
        &dir,
        &Options {
            domain: Some("Blog.Unknown.ORG".into()),
            ..Options::default()
        },
    );
    let e = r.result.unwrap_err();
    assert_eq!(e.code, Code::ZoneNotFound);
    assert!(
        e.message.contains("blog.unknown.org") && e.message.contains("unknown.org"),
        "{}",
        e.message
    );
    assert_eq!(writes(&fake.requests()), Vec::<String>::new());
    let zone_queries: Vec<String> = fake
        .requests()
        .iter()
        .filter(|q| q.path == "/zones")
        .map(|q| q.query.clone())
        .collect();
    assert_eq!(
        zone_queries,
        [
            "name=blog.unknown.org&account.id=acc1",
            "name=unknown.org&account.id=acc1"
        ]
    );
    // A bad domain is refused before any call.
    let fake = Fake::start(site(ALL));
    let r = run(
        &fake,
        &dir,
        &Options {
            domain: Some("https://blog.example.com/".into()),
            ..Options::default()
        },
    );
    assert_eq!(r.result.unwrap_err().code, Code::DomainInvalid);
    assert!(fake.requests().is_empty());
}

#[test]
fn a_domain_on_another_worker_is_not_taken_over() {
    let mut st = site(ALL);
    st.domains.push(
        json!({"id": "d1", "hostname": "blog.example.com", "service": "other",
                           "zone_id": "zone-1"}),
    );
    let fake = Fake::start(st);
    let dir = TempDir::new();
    let r = run(
        &fake,
        &dir,
        &Options {
            domain: Some("blog.example.com".into()),
            ..Options::default()
        },
    );
    let e = r.result.unwrap_err();
    assert_eq!(e.code, Code::DomainTaken);
    assert!(e.message.contains("other"), "{}", e.message);
    assert_eq!(fake.state().domains[0]["service"], "other");
}

fn removing(aliases: &[&str]) -> Options {
    Options {
        remove_aliases: aliases.iter().map(|a| (*a).to_string()).collect(),
        ..Options::default()
    }
}

fn detaches(fake: &Fake) -> Vec<String> {
    fake.requests()
        .iter()
        .filter(|q| q.method == "DELETE" && q.path.contains("/workers/domains/"))
        .map(|q| q.path.clone())
        .collect()
}

#[test]
fn a_failed_alias_attach_is_not_stored_and_a_later_plain_setup_succeeds() {
    let mut st = site(ALL);
    st.domains.push(
        json!({"id": "d1", "hostname": "www.example.com", "service": "other",
               "zone_id": "zone-1"}),
    );
    let fake = Fake::start(st);
    let dir = TempDir::new();
    let r = run(
        &fake,
        &dir,
        &with_aliases(Some("example.com"), &["www.example.com"]),
    );
    assert_eq!(r.result.unwrap_err().code, Code::DomainTaken);
    assert!(state::load(&dir.0).unwrap().unwrap().aliases.is_empty());
    ok(&run(&fake, &dir, &Options::default()));
}

#[test]
fn an_alias_is_stored_once_attached_and_a_stored_one_survives_a_later_failure() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    ok(&run(
        &fake,
        &dir,
        &with_aliases(Some("example.com"), &["www.example.com"]),
    ));
    // A second alias is taken: the first stays stored, the failed one does not.
    fake.state().domains.push(
        json!({"id": "d9", "hostname": "blog.example.com", "service": "other",
               "zone_id": "zone-1"}),
    );
    let r = run(&fake, &dir, &with_aliases(None, &["blog.example.com"]));
    assert_eq!(r.result.unwrap_err().code, Code::DomainTaken);
    let st = state::load(&dir.0).unwrap().unwrap();
    assert_eq!(st.aliases, ["www.example.com"]);
}

#[test]
fn remove_alias_detaches_it_and_drops_it_from_state() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    ok(&run(
        &fake,
        &dir,
        &with_aliases(
            Some("example.com"),
            &["www.example.com", "blog.example.com"],
        ),
    ));
    let r = run(&fake, &dir, &removing(&["WWW.example.com"]));
    ok(&r);
    assert_eq!(detaches(&fake).len(), 1);
    let hosts: Vec<String> = (fake.state().domains.iter())
        .map(|d| d["hostname"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(hosts, ["example.com", "blog.example.com"]);
    let st = state::load(&dir.0).unwrap().unwrap();
    assert_eq!(st.aliases, ["blog.example.com"]);
    let line = en().t(
        key!("cli.setup.alias_removed"),
        &[
            ("host", "www.example.com".to_string()),
            ("status", en().t(key!("cli.setup.status_detached"), &[])),
        ],
    );
    assert!(r.out.contains(&line), "{}", r.out);
    // Removing it again: nothing attached, nothing detached, still fine.
    ok(&run(&fake, &dir, &removing(&["www.example.com"])));
    assert_eq!(detaches(&fake).len(), 1);
}

#[test]
fn remove_alias_leaves_a_domain_of_another_worker_alone() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    ok(&run(
        &fake,
        &dir,
        &with_aliases(Some("example.com"), &["www.example.com"]),
    ));
    fake.state().domains[1]["service"] = json!("other");
    let r = run(&fake, &dir, &removing(&["www.example.com"]));
    ok(&r);
    assert!(detaches(&fake).is_empty());
    assert!(r.out.contains("another Worker (other)"), "{}", r.out);
    assert!(state::load(&dir.0).unwrap().unwrap().aliases.is_empty());
}

#[test]
fn remove_alias_refuses_the_main_domain_and_a_host_also_added() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    ok(&run(
        &fake,
        &dir,
        &with_aliases(Some("example.com"), &["www.example.com"]),
    ));
    let e = run(&fake, &dir, &removing(&["Example.com"]))
        .result
        .unwrap_err();
    assert_eq!(e.code, Code::AliasRemoveMain);
    let mut both = removing(&["www.example.com"]);
    both.aliases = vec!["www.example.com".into()];
    let e = run(&fake, &dir, &both).result.unwrap_err();
    assert_eq!(e.code, Code::AliasAddAndRemove);
    assert!(detaches(&fake).is_empty());
    assert_eq!(
        state::load(&dir.0).unwrap().unwrap().aliases,
        ["www.example.com"]
    );
}

fn with_aliases(domain: Option<&str>, aliases: &[&str]) -> Options {
    Options {
        domain: domain.map(str::to_string),
        aliases: aliases.iter().map(|a| (*a).to_string()).collect(),
        ..Options::default()
    }
}

/// `(hostname, zone_id)` of every domain attach the fake received.
fn attached(fake: &Fake) -> Vec<(String, String)> {
    fake.requests()
        .iter()
        .filter(|q| q.method == "PUT" && q.path.ends_with("/workers/domains"))
        .map(|q| {
            let b: Value = serde_json::from_str(&q.body).unwrap();
            (
                b["hostname"].as_str().unwrap().to_string(),
                b["zone_id"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn a_domain_and_its_alias_are_both_attached_in_either_direction() {
    for (main, alias) in [
        ("example.com", "www.example.com"),
        ("www.example.com", "example.com"),
    ] {
        let fake = Fake::start(site(ALL));
        let dir = TempDir::new();
        let r = run(&fake, &dir, &with_aliases(Some(main), &[alias]));
        ok(&r);
        assert_eq!(
            attached(&fake),
            [
                (main.to_string(), "zone-1".to_string()),
                (alias.to_string(), "zone-1".to_string())
            ]
        );
        assert_eq!(
            setting(&fake, "origin").unwrap(),
            format!("\"https://{main}\"")
        );
        let st = state::load(&dir.0).unwrap().unwrap();
        assert_eq!(st.domain.as_deref(), Some(main));
        assert_eq!(st.aliases, [alias]);
    }
}

#[test]
fn rerunning_setup_keeps_aliases_and_reuses_every_attachment() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    ok(&run(
        &fake,
        &dir,
        &with_aliases(Some("example.com"), &["WWW.example.com"]),
    ));
    let again = run(&fake, &dir, &Options::default());
    ok(&again);
    let reused = en().t(key!("cli.setup.status_reused"), &[]);
    let lines = |h: &str| {
        again
            .out
            .lines()
            .any(|l| l.contains(h) && l.contains(&reused))
    };
    assert!(
        lines("example.com") && lines("www.example.com"),
        "{}",
        again.out
    );
    assert_eq!(
        attached(&fake).len(),
        2,
        "the second run attached nothing new"
    );
    // Same alias given again, plus a new one: stored set is the sorted union.
    ok(&run(
        &fake,
        &dir,
        &with_aliases(None, &["www.example.com", "blog.example.com"]),
    ));
    let st = state::load(&dir.0).unwrap().unwrap();
    assert_eq!(st.aliases, ["blog.example.com", "www.example.com"]);
}

#[test]
fn an_alias_without_a_zone_stops_before_any_attach() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let r = run(
        &fake,
        &dir,
        &with_aliases(Some("example.com"), &["www.unknown.org"]),
    );
    let e = r.result.unwrap_err();
    assert_eq!(e.code, Code::ZoneNotFound);
    assert!(e.message.contains("www.unknown.org"), "{}", e.message);
    assert_eq!(writes(&fake.requests()), Vec::<String>::new());
    assert!(attached(&fake).is_empty());
}

#[test]
fn an_alias_on_another_worker_is_not_taken_over() {
    let mut st = site(ALL);
    st.domains.push(
        json!({"id": "d1", "hostname": "www.example.com", "service": "other",
               "zone_id": "zone-1"}),
    );
    let fake = Fake::start(st);
    let dir = TempDir::new();
    let r = run(
        &fake,
        &dir,
        &with_aliases(Some("example.com"), &["www.example.com"]),
    );
    let e = r.result.unwrap_err();
    assert_eq!(e.code, Code::DomainTaken);
    assert!(e.message.contains("www.example.com") && e.message.contains("other"));
    assert_eq!(fake.state().domains[0]["service"], "other");
}

#[test]
fn a_bad_alias_is_refused_with_a_plain_message() {
    // No domain, given or stored.
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let e = run(&fake, &dir, &with_aliases(None, &["www.example.com"]))
        .result
        .unwrap_err();
    assert_eq!(e.code, Code::AliasNeedsDomain);
    assert!(e.message.contains("--domain"), "{}", e.message);
    assert!(writes(&fake.requests()).is_empty());
    // Same as the domain, whatever its case.
    let e = run(
        &fake,
        &dir,
        &with_aliases(Some("example.com"), &["Example.COM"]),
    )
    .result
    .unwrap_err();
    assert_eq!(e.code, Code::AliasSameAsDomain);
    // Not a host.
    let fake = Fake::start(site(ALL));
    let e = run(
        &fake,
        &dir,
        &with_aliases(Some("example.com"), &["https://www.example.com/"]),
    )
    .result
    .unwrap_err();
    assert_eq!(e.code, Code::DomainInvalid);
    assert!(fake.requests().is_empty());
}

#[test]
fn keep_workers_dev_is_stored_and_survives_a_later_run() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    ok(&run(
        &fake,
        &dir,
        &Options {
            workers_dev: setup::WorkersDev::Keep,
            ..Options::default()
        },
    ));
    assert!(state::load(&dir.0).unwrap().unwrap().keep_workers_dev);
    ok(&run(&fake, &dir, &Options::default()));
    assert!(state::load(&dir.0).unwrap().unwrap().keep_workers_dev);
}

#[test]
fn a_zone_error_tells_a_wordpress_owner_to_move_dns_to_this_account() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let e = run(&fake, &dir, &with_aliases(Some("blog.unknown.org"), &[]))
        .result
        .unwrap_err();
    for part in [
        "nameservers",
        "another Cloudflare account",
        "Zone Resources",
        "blog.unknown.org",
    ] {
        assert!(e.message.contains(part), "{part}: {}", e.message);
    }
}

#[test]
fn a_missing_permission_mid_setup_names_it() {
    let perms: Vec<&'static str> = ALL
        .iter()
        .copied()
        .filter(|p| !p.contains("Turnstile"))
        .collect();
    let fake = Fake::start(site(&perms));
    let dir = TempDir::new();
    let r = run(&fake, &dir, &Options::default());
    let e = r.result.unwrap_err();
    assert_eq!(e.code, Code::PermissionMissing);
    assert!(
        e.message.contains("\"Account | Turnstile | Edit\""),
        "{}",
        e.message
    );
    // Earlier steps are done and recorded; no settings were written yet.
    let st = state::load(&dir.0).unwrap().unwrap();
    assert!(st.d1.is_some() && st.r2.is_some() && st.turnstile_site_key.is_none());
    assert_eq!(setting(&fake, "origin"), None);
}

#[test]
fn a_migration_failing_halfway_reports_it_and_writes_no_settings() {
    let mut migs = migrations::bundled();
    migs.push(Migration {
        name: "0099_bad.sql".into(),
        sql: "CREATE TABLE half_done (x INTEGER);\nINSERT INTO no_such_table VALUES (1);".into(),
    });

    // A new database: the bookmark is the clean state before 0001.
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let r = run_with(&fake, &dir, &Options::default(), &migs, &en());
    let e = r.result.unwrap_err();
    assert_eq!(e.code, Code::MigrationFailed);
    for part in [
        "0099_bad.sql",
        "no such table",
        "bm-db-1-1",
        "`blog rollback --db bm-db-1-1 --yes`",
    ] {
        assert!(e.message.contains(part), "{part}: {}", e.message);
    }
    // Not atomic: the first statement stayed. The failed one is not recorded.
    assert_eq!(fake.sql("db-1", "SELECT * FROM half_done").len(), 0);
    let recorded = fake.sql("db-1", "SELECT name FROM d1_migrations ORDER BY id");
    assert_eq!(recorded.len(), migs.len() - 1);
    assert_eq!(fake.sql("db-1", "SELECT * FROM settings").len(), 0);
    let st = state::load(&dir.0).unwrap().unwrap();
    assert_eq!(st.migrations.last_bookmark.as_deref(), Some("bm-db-1-1"));
    assert_eq!(st.migrations.applied.len(), migs.len() - 1);
    assert!(
        fake.state().scripts.is_empty(),
        "no step after the migration ran"
    );

    // A database with tables and settings: a new bookmark, and nothing written after.
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    ok(&run(&fake, &dir, &Options::default()));
    let before = fake.sql(
        "db-1",
        "SELECT key, value_json, updated_at FROM settings ORDER BY key",
    );
    let n = fake.requests().len();
    let r = run_with(&fake, &dir, &Options::default(), &migs, &Text::new("vi"));
    let e = r.result.unwrap_err();
    assert_eq!(e.code, Code::MigrationFailed);
    assert!(e.message.contains("0099_bad.sql") && e.message.contains("bm-db-1-2"));
    assert!(
        e.message.contains("blog rollback --db bm-db-1-2 --yes"),
        "{}",
        e.message
    );
    let after = &fake.requests()[n..];
    let failed_at = after
        .iter()
        .position(|q| q.body.contains("no_such_table"))
        .unwrap();
    assert_eq!(
        after.len(),
        failed_at + 1,
        "no request after the failed migration"
    );
    assert_eq!(
        fake.sql(
            "db-1",
            "SELECT key, value_json, updated_at FROM settings ORDER BY key"
        ),
        before
    );
}

#[test]
fn the_database_is_found_on_a_later_page() {
    let mut st = site(ALL);
    for i in 0..150 {
        st.d1
            .push(json!({"uuid": format!("other-{i}"), "name": format!("other-{i}")}));
    }
    st.d1.push(json!({"uuid": "db-1", "name": "plumblog"}));
    st.sqlite.insert(
        "db-1".into(),
        rusqlite::Connection::open_in_memory().unwrap(),
    );
    let fake = Fake::start(st);
    let dir = TempDir::new();
    ok(&run(&fake, &dir, &Options::default()));
    // The plugin Worker's D1 is the one added.
    assert_eq!(fake.state().d1.len(), 152);
    let pages: Vec<String> = fake
        .requests()
        .iter()
        .filter(|q| q.path == "/accounts/acc1/d1/database" && q.method == "GET")
        .map(|q| q.query.clone())
        .collect();
    // Every page once for the blog's D1, then once for the plugin Worker's.
    assert_eq!(
        pages,
        [
            "per_page=100&page=1",
            "per_page=100&page=2",
            "per_page=100&page=1",
            "per_page=100&page=2"
        ]
    );
    assert_eq!(state::load(&dir.0).unwrap().unwrap().d1.unwrap().id, "db-1");
}

#[test]
fn a_folder_belongs_to_one_site() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    ok(&run(&fake, &dir, &Options::default()));
    let n = fake.requests().len();
    let r = run(
        &fake,
        &dir,
        &Options {
            name: Some("other".into()),
            ..Options::default()
        },
    );
    let e = r.result.unwrap_err();
    assert_eq!(e.code, Code::StateMismatch);
    assert!(e.message.contains("--name") && e.message.contains("plumblog"));
    assert_eq!(writes(&fake.requests()[n..]), Vec::<String>::new());
    let bad = run(
        &fake,
        &dir,
        &Options {
            name: Some("Bad_Name".into()),
            ..Options::default()
        },
    );
    assert_eq!(bad.result.unwrap_err().code, Code::NameInvalid);
}

fn blog_setup(dir: &TempDir, base: &str, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_blog"))
        .args(args)
        .current_dir(&dir.0)
        .env_remove("CLOUDFLARE_API_TOKEN")
        .env_remove("CLOUDFLARE_ACCOUNT_ID")
        .env("PLUMBLOG_CF_API_BASE", base)
        .output()
        .unwrap()
}

/// The binary end to end, in Vietnamese: the code is printed once, nothing secret is
/// written; `--no-turnstile` alone is refused with its code before any call.
#[test]
fn binary_sets_up_in_vietnamese_and_refuses_no_turnstile_alone() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    dir.write_env(GOOD);
    let out = blog_setup(
        &dir,
        &fake.base,
        &["--lang", "vi", "setup", "--no-turnstile"],
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(
        stderr.contains("[setup.no_turnstile_unconfirmed]"),
        "{stderr}"
    );
    assert!(fake.requests().is_empty());

    let out = blog_setup(&dir, &fake.base, &["--lang", "vi", "setup"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    if std::env::var_os("PLUMBLOG_SHOW_SETUP").is_some() {
        eprintln!("{stdout}");
    }
    let vi = Text::new("vi");
    let code_prefix = vi.t(key!("cli.setup.code"), &[("code", String::new())]);
    let done = vi.t(key!("cli.setup.done"), &[("origin", ORIGIN.to_string())]);
    assert!(stdout.contains(&done), "{stdout}");
    let code = stdout
        .lines()
        .find_map(|l| l.strip_prefix(code_prefix.as_str()))
        .map_or_else(|| panic!("no code in {stdout}"), str::to_string);
    assert_eq!(
        setting(&fake, "setup_code_hash").unwrap(),
        setup_hash_json(&code_hash(&code))
    );
    let key = secret(&fake, "WEBHOOK_KEY").unwrap();
    let tsecret = secret(&fake, "TURNSTILE_SECRET").unwrap();
    assert_not_in_files(&dir, &[GOOD, &key, &tsecret, &code]);
    for v in [GOOD, key.as_str(), tsecret.as_str()] {
        assert!(!stdout.contains(v) && !String::from_utf8_lossy(&out.stderr).contains(v));
    }
}

#[test]
fn a_lost_state_file_does_not_move_the_site() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let with_domain = Options {
        domain: Some("blog.example.com".into()),
        ..Options::default()
    };
    ok(&run(&fake, &dir, &with_domain));
    std::fs::remove_file(state::path(&dir.0)).unwrap();
    let n = fake.requests().len();
    let r = run(&fake, &dir, &Options::default());
    let e = r.result.unwrap_err();
    assert_eq!(e.code, Code::OriginChangeUnconfirmed);
    assert!(
        e.message.contains("https://blog.example.com") && e.message.contains(ORIGIN),
        "{}",
        e.message
    );
    assert_eq!(changes(&fake.requests()[n..]), Vec::<String>::new());
    assert_eq!(
        setting(&fake, "origin").unwrap(),
        "\"https://blog.example.com\""
    );
    // Explicitly: the same domain resumes; --change-origin really moves the site.
    ok(&run(&fake, &dir, &with_domain));
    std::fs::remove_file(state::path(&dir.0)).unwrap();
    let moved = run(
        &fake,
        &dir,
        &Options {
            change_origin: true,
            ..Options::default()
        },
    );
    ok(&moved);
    assert_eq!(setting(&fake, "origin").unwrap(), format!("\"{ORIGIN}\""));
}

#[test]
fn after_a_failed_migration_nothing_migrates_until_restored() {
    let mut migs = migrations::bundled();
    let last = migs.last_mut().unwrap();
    last.sql.push_str("\nINSERT INTO no_such_table VALUES (1);");
    let failing = last.name.clone();
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let r = run_with(&fake, &dir, &Options::default(), &migs, &en());
    let e = r.result.unwrap_err();
    assert_eq!(e.code, Code::MigrationFailed);
    assert!(e.message.contains("change nothing else"), "{}", e.message);
    let st = state::load(&dir.0).unwrap().unwrap();
    let failed = st.migrations.failed.clone().unwrap();
    assert_eq!(
        (failed.name.as_str(), failed.bookmark.as_str()),
        (failing.as_str(), "bm-db-1-1")
    );

    let n = fake.requests().len();
    let again = run(&fake, &dir, &Options::default());
    let e = again.result.unwrap_err();
    assert_eq!(e.code, Code::MigrationRestorePending);
    for part in [
        failing.as_str(),
        "bm-db-1-1",
        "blog rollback --db bm-db-1-1 --yes",
        "--clear-failed-migration",
    ] {
        assert!(e.message.contains(part), "{part}: {}", e.message);
    }
    assert_eq!(
        fake.state().bookmarks.len(),
        1,
        "no new bookmark of the half-migrated database"
    );
    assert_eq!(changes(&fake.requests()[n..]), Vec::<String>::new());
    let st = state::load(&dir.0).unwrap().unwrap();
    assert_eq!(st.migrations.last_bookmark.as_deref(), Some("bm-db-1-1"));
    assert_eq!(st.migrations.failed, Some(failed));
}

#[test]
fn a_database_blog_did_not_make_is_left_alone() {
    let mut st = site(ALL);
    st.d1.push(json!({"uuid": "db-1", "name": "plumblog"}));
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE orders (id INTEGER PRIMARY KEY);")
        .unwrap();
    st.sqlite.insert("db-1".into(), conn);
    let fake = Fake::start(st);
    let dir = TempDir::new();
    let r = run(&fake, &dir, &Options::default());
    let e = r.result.unwrap_err();
    assert_eq!(e.code, Code::DatabaseForeign);
    assert!(e.message.contains("orders"), "{}", e.message);
    assert_eq!(changes(&fake.requests()), Vec::<String>::new());
    let tables = fake.sql(
        "db-1",
        "SELECT name FROM sqlite_master WHERE type = 'table'",
    );
    assert_eq!(tables.len(), 1);
    assert!(fake.state().r2.is_empty());
}

#[test]
fn only_script_not_found_uploads_the_placeholder() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    fake.fail_on(
        "GET /accounts/acc1/workers/scripts/plumblog/secrets",
        Failure::Status(404),
    );
    let r = run(&fake, &dir, &Options::default());
    let e = r.result.unwrap_err();
    assert_eq!(e.code, Code::HttpFailed, "{}", e.message);
    assert!(
        fake.requests()
            .iter()
            .all(|q| !(q.method == "PUT" && q.path == "/accounts/acc1/workers/scripts/plumblog"))
    );
    assert!(fake.state().scripts.is_empty());
}

#[test]
fn two_widgets_with_the_site_name_change_nothing() {
    let mut st = site(ALL);
    for n in 1..=2 {
        st.widgets.push(crate::fake_cf::Widget {
            sitekey: format!("0x4AAAAAAAdup{n}"),
            secret: format!("dup-secret-{n}"),
            name: "plumblog-plumblog".into(),
            domains: vec!["plumblog.steven.workers.dev".into()],
            mode: "managed".into(),
        });
    }
    let fake = Fake::start(st);
    let dir = TempDir::new();
    let e = run(&fake, &dir, &Options::default()).result.unwrap_err();
    assert_eq!(e.code, Code::TurnstileAmbiguous);
    assert!(
        e.message.contains("0x4AAAAAAAdup1") && e.message.contains("0x4AAAAAAAdup2"),
        "{}",
        e.message
    );
    assert_eq!(fake.state().widgets.len(), 2);
    assert_eq!(secret(&fake, "TURNSTILE_SECRET"), None);
    assert!(
        fake.requests()
            .iter()
            .all(|q| !q.path.ends_with("/challenges/widgets/0x4AAAAAAAdup1"))
    );
}

#[test]
fn a_domain_on_page_two_attached_elsewhere_is_found() {
    let mut st = site(ALL);
    for i in 0..120 {
        st.domains.push(
            json!({"id": format!("d{i}"), "hostname": format!("x{i}.example.com"),
                               "service": "other", "zone_id": "zone-1"}),
        );
    }
    st.domains.push(
        json!({"id": "dz", "hostname": "blog.example.com", "service": "other",
                           "zone_id": "zone-1"}),
    );
    let fake = Fake::start(st);
    let dir = TempDir::new();
    let r = run(
        &fake,
        &dir,
        &Options {
            domain: Some("blog.example.com".into()),
            ..Options::default()
        },
    );
    assert_eq!(r.result.unwrap_err().code, Code::DomainTaken);
    let pages = fake
        .requests()
        .iter()
        .filter(|q| q.method == "GET" && q.path == "/accounts/acc1/workers/domains")
        .count();
    assert_eq!(pages, 2);
    assert!(
        fake.requests()
            .iter()
            .all(|q| q.method != "PUT" || !q.path.ends_with("/domains"))
    );
}

#[test]
fn an_owner_created_during_setup_gets_no_code() {
    let mut st = site(ALL);
    st.after_query.push((
        "SELECT 1 AS x FROM users LIMIT 1".into(),
        "INSERT INTO users (login, slug, display_name, role, password_hash, created_at, \
         updated_at) VALUES ('racer', 'racer', 'Racer', 'owner', 'x', 1, 1)"
            .into(),
    ));
    let fake = Fake::start(st);
    let dir = TempDir::new();
    let r = run(&fake, &dir, &Options::default());
    ok(&r);
    assert!(code_in(&r.out).is_none(), "{}", r.out);
    assert!(
        r.out.contains(&en().t(key!("cli.setup.owner_exists"), &[])),
        "{}",
        r.out
    );
    assert_eq!(
        fake.sql(
            "db-1",
            "SELECT key FROM settings WHERE key LIKE 'setup_code%'"
        )
        .len(),
        0
    );
}

/// A Worker `plumblog` someone else deployed: a version without our marker, workers.dev off.
fn foreign_script(st: &mut State, marker: Option<&str>) {
    let id = "11111111-0000-4000-8000-000000000001".to_string();
    let mut bindings = vec![json!({"type": "plain_text", "name": "API_URL", "text": "x"})];
    if let Some(m) = marker {
        bindings.push(json!({"type": "plain_text", "name": "PLUMBLOG_SITE_ID", "text": m}));
    }
    st.versions.push(crate::fake_cf::Version {
        id: id.clone(),
        metadata: json!({"main_module": "app.js", "bindings": bindings}),
        modules: vec!["app.js".into()],
    });
    let mut s = crate::fake_cf::Script::default();
    s.secrets.insert("THEIR_KEY".into(), "theirs".into());
    s.versions.push(id.clone());
    s.deployments.push(id);
    st.scripts.insert("plumblog".into(), s);
}

#[test]
fn a_worker_blog_did_not_make_is_refused() {
    // No marker; or another site's marker while this folder recorded its own.
    for marker in [None, Some("their-marker")] {
        let mut st = site(ALL);
        foreign_script(&mut st, marker);
        let fake = Fake::start(st);
        let dir = TempDir::new();
        if marker.is_some() {
            state::save(
                &dir.0,
                &state::SiteState {
                    script_marker: Some("my-marker".into()),
                    ..state::SiteState::default()
                },
                &[],
            )
            .unwrap();
        }
        let r = run(&fake, &dir, &Options::default());
        let e = r.result.unwrap_err();
        assert_eq!(e.code, Code::ScriptForeign, "{}", e.message);
        assert!(
            e.message.contains("plumblog") && e.message.contains("--name"),
            "{}",
            e.message
        );
        assert_eq!(changes(&fake.requests()), Vec::<String>::new());
        let st = fake.state();
        let s = &st.scripts["plumblog"];
        assert!(!s.workers_dev, "workers.dev untouched");
        assert_eq!(s.uploads, 0, "no upload");
        assert_eq!(s.secrets.len(), 1, "no secret added");
        assert!(st.d1.is_empty() && st.r2.is_empty(), "nothing created");
    }
}

#[test]
fn our_script_resumes_and_an_older_setup_gets_its_marker() {
    // Ours by marker, with a fresh folder (lost state): adopted, marker recorded.
    let (fake, dir, _) = fresh();
    let marker = state::load(&dir.0).unwrap().unwrap().script_marker.unwrap();
    std::fs::remove_file(state::path(&dir.0)).unwrap();
    ok(&run(&fake, &dir, &Options::default()));
    let st = state::load(&dir.0).unwrap().unwrap();
    assert_eq!(st.script_marker.as_deref(), Some(marker.as_str()));
    assert_eq!(fake.state().scripts["plumblog"].uploads, 1);

    // Made by an older setup (no marker), ours by its recorded placeholder: resumes and
    // records a marker for the next deploy to add.
    let mut st = site(ALL);
    foreign_script(&mut st, None);
    let fake = Fake::start(st);
    let dir = TempDir::new();
    state::save(
        &dir.0,
        &state::SiteState {
            worker: Some("plumblog".into()),
            placeholder_version: Some("11111111-0000-4000-8000-000000000001".into()),
            ..state::SiteState::default()
        },
        &[],
    )
    .unwrap();
    let r = run(&fake, &dir, &Options::default());
    ok(&r);
    assert!(r.out.contains("PLUMBLOG_SITE_ID"), "{}", r.out);
    let st = state::load(&dir.0).unwrap().unwrap();
    assert_eq!(st.script_marker.map(|m| m.len()), Some(32));
    assert_eq!(fake.state().scripts["plumblog"].uploads, 0);
    assert!(fake.state().scripts["plumblog"].workers_dev);
}

#[test]
fn setup_waits_for_a_running_deploy() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let lock = dir.0.join(plumblog_cli::deploy::LOCK_FILE);
    // Another process holding the lock, as a running deploy does.
    let holder = super::HeldLock::start(&dir.0);
    let r = run(&fake, &dir, &Options::default());
    let pid = holder.pid();
    drop(holder);
    let e = r.result.unwrap_err();
    assert_eq!(e.code, Code::DeployLocked);
    assert!(super::names_holder(&e.message, pid), "{}", e.message);
    let after = std::fs::read_to_string(&lock).unwrap();
    assert!(
        after.starts_with(&format!("pid={pid}\n")),
        "untouched: {after}"
    );
    assert!(fake.requests().is_empty(), "nothing sent while locked");
    assert!(!state::path(&dir.0).exists());
    // The holder was killed: the OS released its lock, so setup goes ahead. A pid-only
    // file (before #200) that no process holds is free too: no one deletes it.
    std::fs::write(&lock, "123\n").unwrap();
    ok(&run(&fake, &dir, &Options::default()));
    let after = std::fs::read_to_string(&lock).unwrap();
    assert!(
        after.starts_with(&format!("pid={}\n", std::process::id())),
        "rewritten by the run: {after}"
    );
    assert!(super::lock_is_free(&dir.0), "the run released the lock");
}

#[test]
fn a_state_edit_between_two_steps_is_kept() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    // Someone edits site.local.toml while setup runs (after the D1 step saved it).
    let path = dir.0.clone();
    fake.on_request("POST /accounts/acc1/r2/buckets", move || {
        let mut st = state::load(&path).unwrap().unwrap();
        st.rollbacks.push(state::RollbackRecord {
            at: "2026-11-01T00:00:00Z".into(),
            kind: "version".into(),
            to: "edited-meanwhile".into(),
            ..state::RollbackRecord::default()
        });
        state::save(&path, &st, &[]).unwrap();
    });
    ok(&run(&fake, &dir, &Options::default()));
    let st = state::load(&dir.0).unwrap().unwrap();
    assert_eq!(st.rollbacks.len(), 1, "the edit made meanwhile survives");
    assert_eq!(st.rollbacks[0].to, "edited-meanwhile");
    // And so does everything setup recorded after it.
    assert!(st.r2.is_some() && st.turnstile_site_key.is_some() && st.placeholder_version.is_some());
}

#[test]
fn no_turnstile_on_a_site_that_has_it_really_turns_it_off() {
    let (fake, dir, _) = fresh();
    let sitekey = state::load(&dir.0)
        .unwrap()
        .unwrap()
        .turnstile_site_key
        .unwrap();
    assert_eq!(
        setting(&fake, "turnstile_site_key"),
        Some(format!("\"{sitekey}\""))
    );
    let version =
        |f: &Fake| f.sql("db-1", "SELECT content_version FROM site")[0]["content_version"].clone();
    let before = version(&fake);
    let off = Options {
        turnstile: Turnstile::Off,
        ..Options::default()
    };
    let r = run(&fake, &dir, &off);
    ok(&r);
    assert_eq!(setting(&fake, "turnstile_site_key"), None);
    assert!(
        version(&fake).as_i64().unwrap() > before.as_i64().unwrap(),
        "cache keys move on"
    );
    assert_eq!(secret(&fake, "TURNSTILE_SECRET"), None);
    assert!(secret(&fake, "WEBHOOK_KEY").is_some(), "other secrets stay");
    assert_eq!(
        state::load(&dir.0).unwrap().unwrap().turnstile_site_key,
        None
    );
    assert_eq!(fake.state().widgets.len(), 1, "the widget is kept");
    assert!(
        r.out.contains("plumblog-plumblog") && r.out.contains("Turnstile is off"),
        "{}",
        r.out
    );
    // Again: already off, nothing deleted.
    let n = fake.requests().len();
    let again = run(&fake, &dir, &off);
    ok(&again);
    assert!(!again.out.contains("plumblog-plumblog"), "{}", again.out);
    assert!(
        fake.requests()[n..]
            .iter()
            .all(|q| q.method != "DELETE" && !q.body.contains("DELETE FROM settings"))
    );
}

#[test]
fn a_migration_whose_record_fails_is_unrecorded_and_blocks_the_next_run() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    // 0001's SQL succeeds, then its d1_migrations row cannot be written.
    fake.fail_body("INSERT INTO \\\"d1_migrations\\\"", Failure::Status(400));
    let r = run(&fake, &dir, &Options::default());
    let e = r.result.unwrap_err();
    assert_eq!(e.code, Code::MigrationUnrecorded, "{}", e.message);
    let first = migrations::bundled()[0].name.clone();
    assert!(
        e.message.contains(&first) && e.message.contains("bm-db-1-1"),
        "{}",
        e.message
    );
    assert_eq!(
        fake.sql("db-1", "SELECT * FROM site").len(),
        1,
        "its SQL ran"
    );
    assert_eq!(fake.sql("db-1", "SELECT * FROM d1_migrations").len(), 0);
    let st = state::load(&dir.0).unwrap().unwrap();
    let failed = st.migrations.failed.clone().unwrap();
    assert_eq!(
        (failed.name.as_str(), failed.bookmark.as_str()),
        (first.as_str(), "bm-db-1-1")
    );
    assert!(st.migrations.applied.is_empty());
    assert!(fake.state().scripts.is_empty(), "no step after it ran");
    let n = fake.requests().len();
    let again = run(&fake, &dir, &Options::default());
    assert_eq!(
        again.result.unwrap_err().code,
        Code::MigrationRestorePending
    );
    assert_eq!(changes(&fake.requests()[n..]), Vec::<String>::new());
}

#[test]
fn setup_tells_the_owner_the_exact_setup_page() {
    let (_, _, r) = fresh();
    assert!(
        r.out.contains(&format!("{ORIGIN}/admin/setup")),
        "{}",
        r.out
    );
    let vi = Text::new("vi");
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let r = run_with(
        &fake,
        &dir,
        &Options::default(),
        &migrations::bundled(),
        &vi,
    );
    ok(&r);
    assert!(
        r.out.contains(&format!("{ORIGIN}/admin/setup")),
        "{}",
        r.out
    );
}

fn fresh_in(lang: &str) -> (Fake, TempDir, Ran) {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let r = run_with(
        &fake,
        &dir,
        &Options::default(),
        &migrations::bundled(),
        &Text::new(lang),
    );
    ok(&r);
    (fake, dir, r)
}

#[test]
fn setup_writes_the_site_language_once_and_a_rerun_keeps_it() {
    let (fake, dir, _) = fresh_in("vi");
    assert_eq!(setting(&fake, "site_lang").unwrap(), "\"vi\"");
    // A later choice (here set directly) is never overridden by another run.
    fake.sql(
        "db-1",
        "UPDATE settings SET value_json = '\"fr\"' WHERE key = 'site_lang'",
    );
    ok(&run_with(
        &fake,
        &dir,
        &Options::default(),
        &migrations::bundled(),
        &en(),
    ));
    assert_eq!(setting(&fake, "site_lang").unwrap(), "\"fr\"");
    // Same without a manual edit: vi first, then en.
    let (fake, dir, _) = fresh_in("vi");
    ok(&run(&fake, &dir, &Options::default()));
    assert_eq!(setting(&fake, "site_lang").unwrap(), "\"vi\"");
}

/// The binary resolves the language in the documented order and setup stores that one.
#[test]
fn the_site_language_follows_flag_then_env_then_os_locale_then_english() {
    // (arguments, environment, expected language)
    type Case = (
        &'static [&'static str],
        &'static [(&'static str, &'static str)],
        &'static str,
    );
    let cases: [Case; 5] = [
        (&["--lang", "vi", "setup"], &[("PLUMBLOG_LANG", "en")], "vi"),
        (
            &["setup"],
            &[("PLUMBLOG_LANG", "vi"), ("LANG", "en_US.UTF-8")],
            "vi",
        ),
        (&["setup"], &[("LANG", "vi_VN.UTF-8")], "vi"),
        (&["setup"], &[("LANG", "fr_FR.UTF-8")], "en"),
        (&["setup"], &[], "en"),
    ];
    for (args, env, want) in cases {
        let fake = Fake::start(site(ALL));
        let dir = TempDir::new();
        dir.write_env(GOOD);
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_blog"))
            .args(args)
            .current_dir(&dir.0)
            .env_remove("CLOUDFLARE_API_TOKEN")
            .env_remove("CLOUDFLARE_ACCOUNT_ID")
            .env_remove("PLUMBLOG_LANG")
            .env_remove("LC_ALL")
            .env_remove("LC_MESSAGES")
            .env_remove("LANG")
            .env("PLUMBLOG_CF_API_BASE", &fake.base)
            .envs(env.iter().copied())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?} {env:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            setting(&fake, "site_lang").unwrap(),
            format!("\"{want}\""),
            "{args:?} {env:?}"
        );
    }
}

/// `site_lang` decides post URLs, so a site that already has users (an older one with no stored
/// value) is never given one by a re-run.
#[test]
fn a_rerun_on_a_site_with_users_does_not_set_the_site_language() {
    let (fake, dir, _) = fresh_in("en");
    fake.sql("db-1", "DELETE FROM settings WHERE key = 'site_lang'");
    add_owner(&fake);
    ok(&run_with(
        &fake,
        &dir,
        &Options::default(),
        &migrations::bundled(),
        &Text::new("vi"),
    ));
    assert_eq!(setting(&fake, "site_lang"), None);
}

#[test]
fn a_site_set_up_before_gets_its_limit_key_from_the_next_setup() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    ok(&run(&fake, &dir, &Options::default()));
    // As a site set up before LIMIT_KEY existed.
    fake.state()
        .scripts
        .get_mut("plumblog")
        .unwrap()
        .secrets
        .remove("LIMIT_KEY");
    let key = secret(&fake, "WEBHOOK_KEY");
    let r = run(&fake, &dir, &Options::default());
    ok(&r);
    assert!(r.out.contains("Worker secret LIMIT_KEY: set"), "{}", r.out);
    assert_eq!(secret(&fake, "LIMIT_KEY").unwrap().len(), 64);
    assert_eq!(
        secret(&fake, "WEBHOOK_KEY"),
        key,
        "WEBHOOK_KEY is untouched"
    );
}

#[test]
fn rotating_the_limit_key_moves_the_epoch_and_never_touches_the_secret() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    ok(&run(&fake, &dir, &Options::default()));
    let limit = secret(&fake, "LIMIT_KEY");
    assert_eq!(setting(&fake, "limit_key_epoch"), None, "epoch 0 is absent");
    let rotate = Options {
        rotate_limit_key: true,
        ..Options::default()
    };
    let r = run(&fake, &dir, &rotate);
    ok(&r);
    assert!(r.out.contains("now epoch 1"), "{}", r.out);
    let epoch: Value = serde_json::from_str(&setting(&fake, "limit_key_epoch").unwrap()).unwrap();
    assert_eq!(
        (epoch["epoch"].as_u64(), epoch["at"].as_i64()),
        (Some(1), Some(NOW))
    );
    // Again within 20 minutes: epoch 2, and it says what that costs.
    let r = run(&fake, &dir, &rotate);
    ok(&r);
    assert!(
        r.out.contains("now epoch 2") && r.out.contains("Rotated again"),
        "{}",
        r.out
    );
    assert_eq!(
        secret(&fake, "LIMIT_KEY"),
        limit,
        "the secret is never rotated here"
    );
}

fn workers_paid() -> Value {
    json!({"state": "Paid", "rate_plan": {"id": "workers_paid", "public_name": "Workers Paid"}})
}

fn workers_free() -> Value {
    json!({"state": "Provisioned", "rate_plan": {"id": "workers_free", "public_name": "Workers Free"}})
}

#[test]
fn a_known_free_subscription_is_stored_as_free() {
    let mut st = site(ALL);
    st.subscriptions.push(workers_free());
    let fake = Fake::start(st);
    let dir = TempDir::new();
    let r = run(&fake, &dir, &Options::default());
    ok(&r);
    assert!(r.out.contains("Cloudflare plan: free"), "{}", r.out);
    assert_eq!(
        setting(&fake, "cloudflare_plan").as_deref(),
        Some("\"free\"")
    );
    assert_eq!(
        setting(&fake, "cloudflare_plan_detected").as_deref(),
        Some("\"free\"")
    );
}

#[test]
fn an_empty_list_or_an_unknown_shape_is_not_a_guess() {
    // Empty: nothing stored, one plain line, the free limits.
    let (fake, _dir, r) = fresh();
    assert!(r.out.contains("could not be detected"), "{}", r.out);
    assert!(r.out.contains("free limits"), "{}", r.out);
    assert!(!r.out.contains("not recognised"), "{}", r.out);
    assert_eq!(setting(&fake, "cloudflare_plan"), None);
    assert_eq!(setting(&fake, "cloudflare_plan_detected"), None);
    // A shape we do not know: the same, and the rate plan ids it saw are printed.
    let mut st = site(ALL);
    st.subscriptions
        .push(json!({"state": "Paid", "rate_plan": {"id": "workers_standard"}}));
    let fake = Fake::start(st);
    let dir = TempDir::new();
    let r = run(&fake, &dir, &Options::default());
    ok(&r);
    assert!(r.out.contains("not recognised"), "{}", r.out);
    assert!(r.out.contains("workers_standard"), "{}", r.out);
    assert_eq!(setting(&fake, "cloudflare_plan"), None);
}

#[test]
fn a_paid_account_is_stored_as_paid_and_the_owner_may_stay_lower() {
    let mut st = site(ALL);
    st.subscriptions.push(workers_paid());
    let fake = Fake::start(st);
    let dir = TempDir::new();
    let r = run(&fake, &dir, &Options::default());
    ok(&r);
    assert!(r.out.contains("Cloudflare plan: paid"), "{}", r.out);
    assert_eq!(
        setting(&fake, "cloudflare_plan").as_deref(),
        Some("\"paid\"")
    );
    // The owner chose free on purpose; a rerun that sees the same account keeps it.
    fake.sql(
        "db-1",
        "UPDATE settings SET value_json = '\"free\"' WHERE key = 'cloudflare_plan'",
    );
    let r = run(&fake, &dir, &Options::default());
    ok(&r);
    assert!(r.out.contains("stays on free"), "{}", r.out);
    assert_eq!(
        setting(&fake, "cloudflare_plan").as_deref(),
        Some("\"free\"")
    );
}

#[test]
fn an_account_that_dropped_to_free_cannot_keep_paid() {
    let mut st = site(ALL);
    st.subscriptions.push(workers_paid());
    let fake = Fake::start(st);
    let dir = TempDir::new();
    ok(&run(&fake, &dir, &Options::default()));
    fake.state().subscriptions.clear();
    fake.state().subscriptions.push(workers_free());
    ok(&run(&fake, &dir, &Options::default()));
    assert_eq!(
        setting(&fake, "cloudflare_plan").as_deref(),
        Some("\"free\"")
    );
    assert_eq!(
        setting(&fake, "cloudflare_plan_detected").as_deref(),
        Some("\"free\"")
    );
}

#[test]
fn a_token_without_billing_says_so_and_keeps_the_plan() {
    let no_billing: Vec<&'static str> = ALL
        .iter()
        .copied()
        .filter(|p| !p.contains("Billing"))
        .collect();
    let mut st = site(&no_billing);
    st.subscriptions.push(workers_paid());
    let fake = Fake::start(st);
    let dir = TempDir::new();
    let r = run(&fake, &dir, &Options::default());
    ok(&r);
    assert!(r.out.contains("could not be detected"), "{}", r.out);
    assert!(r.out.contains("the token cannot read billing"), "{}", r.out);
    assert!(r.out.contains("Account | Billing | Read"), "{}", r.out);
    assert!(r.out.contains("free limits"), "{}", r.out);
    assert_eq!(setting(&fake, "cloudflare_plan"), None);
    assert_eq!(setting(&fake, "cloudflare_plan_detected"), None);
}

fn in_region(region: &str) -> Options {
    Options {
        region: Some(region.into()),
        ..Options::default()
    }
}

/// The JSON body of the one create call on `path`.
fn created_with(fake: &Fake, path: &str) -> Value {
    let reqs = fake.requests();
    let mut made = reqs.iter().filter(|r| r.method == "POST" && r.path == path);
    let body = serde_json::from_str(&made.next().unwrap().body).unwrap();
    assert!(made.next().is_none());
    body
}

const D1_PATH: &str = "/accounts/acc1/d1/database";
const R2_PATH: &str = "/accounts/acc1/r2/buckets";

fn saved_region(dir: &TempDir) -> Option<String> {
    plumblog_cli::state::load(&dir.0).unwrap().unwrap().region
}

#[test]
fn a_region_goes_into_both_create_calls_is_saved_and_read_back() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let r = run(&fake, &dir, &in_region("asia"));
    ok(&r);
    let d1: Vec<Value> = fake
        .requests()
        .iter()
        .filter(|r| r.method == "POST" && r.path == D1_PATH)
        .map(|r| serde_json::from_str(&r.body).unwrap())
        .collect();
    assert_eq!(
        d1,
        [
            json!({"name": "plumblog", "primary_location_hint": "apac"}),
            json!({"name": "plumblog-jobs", "primary_location_hint": "apac"}),
        ]
    );
    assert_eq!(
        created_with(&fake, R2_PATH),
        json!({"name": "plumblog-media", "locationHint": "apac"})
    );
    assert_eq!(saved_region(&dir).as_deref(), Some("asia"));
    for line in [
        "D1 database plumblog is in asia (APAC).",
        "R2 bucket plumblog-media is in asia (APAC).",
    ] {
        assert!(r.out.contains(line), "{line}\n{}", r.out);
    }
    assert!(!r.out.contains("Warning: D1") && !r.out.contains("never moves"));
}

#[test]
fn an_existing_site_is_never_moved_only_reported() {
    let (fake, dir, _) = fresh();
    let before = fake.requests().len();
    let r = run(&fake, &dir, &in_region("asia"));
    ok(&r);
    let again = fake.requests().split_off(before);
    assert!(
        !writes(&again)
            .iter()
            .any(|w| w == &format!("POST {D1_PATH}") || w == &format!("POST {R2_PATH}"))
    );
    for line in [
        "D1 database plumblog is in america-west (WNAM).",
        "Warning: D1 database plumblog is in america-west (WNAM), not asia.",
        "Warning: R2 bucket plumblog-media is in america-west (WNAM), not asia.",
        "Setup never moves",
    ] {
        assert!(r.out.contains(line), "{line}\n{}", r.out);
    }
    // What the folder records stays what was used to create it.
    assert_eq!(saved_region(&dir).as_deref(), Some("auto"));
}

#[test]
fn a_bad_region_lists_the_names_and_calls_nothing() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let r = run(&fake, &dir, &in_region("apac"));
    let e = r.result.unwrap_err();
    assert_eq!(e.code, Code::RegionInvalid);
    assert!(
        e.message
            .contains("auto, asia, oceania, europe-west, europe-east, america-east, america-west")
    );
    assert!(fake.requests().is_empty());
}

#[test]
fn the_person_is_asked_once_and_a_rerun_after_a_failure_keeps_the_answer() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    fake.fail_on("POST /accounts/acc1/r2/buckets", Failure::Status(400));
    let asked = Options {
        ask: Some(|_, _| Some(Region::Asia)),
        ..Options::default()
    };
    let r = run(&fake, &dir, &asked);
    // Cloudflare's refusal is what the owner reads.
    assert!(r.result.unwrap_err().message.contains("400"));
    assert_eq!(saved_region(&dir).as_deref(), Some("asia"));
    // Even a different --region now: the bucket stays with its database.
    let again = Options {
        ask: Some(|_, _| panic!("asked twice")),
        ..in_region("europe-west")
    };
    let r = run(&fake, &dir, &again);
    ok(&r);
    let bodies: Vec<String> = fake
        .requests()
        .iter()
        .filter(|r| r.method == "POST" && r.path == R2_PATH)
        .map(|r| r.body.clone())
        .collect();
    // The screen says why, and blames Cloudflare for nothing.
    for line in [
        "--region europe-west is not used for the bucket: the database already exists, so the \
         bucket goes to asia",
        "R2 bucket plumblog-media is in asia (APAC).",
        "Warning: D1 database plumblog is in asia (APAC), not europe-west. It stays there.",
    ] {
        assert!(r.out.contains(line), "{line}\n{}", r.out);
    }
    assert!(!r.out.contains("Warning: R2") && !r.out.contains("Cloudflare put it"));
    assert_eq!(bodies.len(), 2);
    assert!(
        bodies
            .iter()
            .all(|b| b.contains("\"locationHint\":\"apac\""))
    );
    assert_eq!(saved_region(&dir).as_deref(), Some("asia"));
}

#[test]
fn no_answer_creates_nothing() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let opts = Options {
        ask: Some(|_, _| None),
        ..Options::default()
    };
    let r = run(&fake, &dir, &opts);
    assert_eq!(r.result.unwrap_err().code, Code::RegionInvalid);
    assert!(writes(&fake.requests()).is_empty());
}

/// A folder whose database was made in Asia and whose bucket was not.
fn database_without_bucket() -> (Fake, TempDir) {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    fake.fail_on("POST /accounts/acc1/r2/buckets", Failure::Status(400));
    assert!(run(&fake, &dir, &in_region("asia")).result.is_err());
    (fake, dir)
}

/// Replaces the saved region line, as a person editing the file would.
fn edit_region(dir: &TempDir, line: &str) {
    let path = plumblog_cli::state::path(&dir.0);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("region = "));
    let edited: Vec<&str> = text
        .lines()
        .map(|l| if l.starts_with("region = ") { line } else { l })
        .collect();
    std::fs::write(&path, edited.join("\n")).unwrap();
}

#[test]
fn without_a_saved_region_the_bucket_follows_the_database() {
    let (fake, dir) = database_without_bucket();
    edit_region(&dir, "");
    let opts = Options {
        ask: Some(|_, _| panic!("asked although the database says where")),
        ..Options::default()
    };
    ok(&run(&fake, &dir, &opts));
    let last = fake
        .requests()
        .iter()
        .rfind(|r| r.method == "POST" && r.path == R2_PATH)
        .map(|r| r.body.clone())
        .unwrap();
    assert!(last.contains("\"locationHint\":\"apac\""), "{last}");
}

#[test]
fn a_bad_saved_region_names_the_file_and_stops_only_a_create() {
    // Needed for the missing bucket: stop, and say where the value is.
    let (fake, dir) = database_without_bucket();
    edit_region(&dir, "region = \"apac\"");
    let e = run(&fake, &dir, &Options::default()).result.unwrap_err();
    assert_eq!(e.code, Code::RegionInvalid);
    assert!(
        e.message.contains("site.local.toml") && e.message.contains("region = \"apac\""),
        "{}",
        e.message
    );

    // Nothing to create: setup finishes and only warns.
    let (fake, dir, _) = fresh();
    edit_region(&dir, "region = \"apac\"");
    let r = run(&fake, &dir, &Options::default());
    ok(&r);
    assert!(
        r.out.contains("site.local.toml says region = \"apac\""),
        "{}",
        r.out
    );
}

/// The widget's hostnames as the fake account holds them.
fn widget_domains(fake: &Fake) -> Vec<String> {
    fake.state().widgets[0].domains.clone()
}

fn widget_updates(fake: &Fake) -> usize {
    let put = |r: &crate::fake_cf::Recorded| r.method == "PUT" && r.path.contains("/widgets/");
    fake.requests().iter().filter(|r| put(r)).count()
}

fn with_domain() -> Options {
    Options {
        domain: Some("blog.example.com".into()),
        ..Options::default()
    }
}

#[test]
fn a_domain_added_later_joins_the_widget_and_the_owners_hosts_stay() {
    let (fake, dir, _r) = fresh();
    let dev = widget_domains(&fake)[0].clone();
    fake.state().widgets[0]
        .domains
        .push("mine.example.net".into());
    let r = run(&fake, &dir, &with_domain());
    ok(&r);
    assert_eq!(
        widget_domains(&fake),
        [dev.as_str(), "mine.example.net", "blog.example.com"]
    );
    assert_eq!(fake.state().widgets[0].mode, "managed");
    assert!(r.out.contains("added blog.example.com"), "{}", r.out);
    assert!(!r.out.contains("does not list"), "{}", r.out);
    ok(&run(&fake, &dir, &with_domain()));
    assert_eq!(widget_updates(&fake), 1, "nothing to add the second time");
}

#[test]
fn a_full_widget_is_left_as_it_is_and_the_owner_is_told() {
    let (fake, dir, _r) = fresh();
    let full: Vec<String> = (0..10).map(|i| format!("h{i}.example.net")).collect();
    fake.state().widgets[0].domains.clone_from(&full);
    let r = run(&fake, &dir, &with_domain());
    ok(&r);
    assert_eq!(widget_domains(&fake), full);
    assert!(
        r.out.contains("does not list blog.example.com"),
        "{}",
        r.out
    );
    assert!(r.out.contains("1 to 10"), "Cloudflare's words: {}", r.out);
}

#[test]
fn a_kept_workers_dev_address_is_listed_beside_the_domain() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let opts = Options {
        workers_dev: setup::WorkersDev::Keep,
        ..with_domain()
    };
    ok(&run(&fake, &dir, &opts));
    let domains = widget_domains(&fake);
    assert_eq!(domains[0], "blog.example.com");
    assert!(domains[1].ends_with(".workers.dev"), "{domains:?}");
}
