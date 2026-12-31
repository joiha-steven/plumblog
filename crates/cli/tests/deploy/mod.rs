//! `blog deploy` and `blog rollback` against the fake API: real migrations in SQLite, a fake
//! site answering `/healthz` with the active version, and a virtual clock (no real waits).

mod anonymity;
mod foreign;
mod interrupted;
mod jobs;
mod keys;
mod known;
mod move_site;
mod package;
mod plugins;
mod release;
mod secrets;
mod theme;

use super::{GOOD, TempDir, client};
use crate::fake_cf::{CpuLimits, Failure, Fake, Recorded};
use crate::setup::{ALL, Ran as SetupRan, ok as setup_ok, run_with as setup_with, secret, site};
use plumblog_cli::deploy::{self, Clock, Options, RollbackOptions, Runtime};
use plumblog_cli::migrations::{self, Migration};
use plumblog_cli::setup::{Context, Failure as RunFailure, Options as SetupOptions};
use plumblog_cli::state::{self, SiteState};
use plumblog_cli::text::{Code, Text};
use serde_json::{Value, json};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const NOW: i64 = 1_790_000_000_000;
/// In every query that reads a page of the dump (crates/cli/src/dump.rs).
const DUMP_MARK: &str = "_pb_s";
/// Version ids the fake hands out, in order: setup's placeholder, then each upload.
const V1: &str = "00000000-0000-4000-8000-000000000001";
const V2: &str = "00000000-0000-4000-8000-000000000002";
const WORKERS: &str = "/accounts/acc1/workers/scripts/plumblog";
/// The test smoke URL is `<fake>/<host><path>`.
const HOST: &str = "/plumblog.steven.workers.dev";

/// Real time plus virtual waits: `sleep` moves time without waiting, slow calls still count.
pub(crate) struct FakeClock(std::time::Instant, Cell<Duration>);

impl Default for FakeClock {
    fn default() -> Self {
        Self(std::time::Instant::now(), Cell::new(Duration::ZERO))
    }
}

impl FakeClock {
    /// The virtual waits alone: unlike `elapsed`, it does not grow with how busy the machine is.
    pub(crate) fn waited(&self) -> Duration {
        self.1.get()
    }
}

impl Clock for FakeClock {
    fn elapsed(&self) -> Duration {
        self.0.elapsed() + self.1.get()
    }
    fn sleep(&self, d: Duration) {
        self.1.set(self.1.get() + d);
    }
}

const V3: &str = "00000000-0000-4000-8000-000000000003";
/// What serves after setup: the placeholder's code again, made by the third secret put
/// (`WEBHOOK_KEY`, `LIMIT_KEY`, then `TURNSTILE_SECRET`), as Cloudflare makes a version per
/// secret change.
const P: &str = "00000000-0000-4000-9000-000000000003";
/// The plugin Worker's first version.
const J: &str = "00000000-0000-4000-7000-000000000001";

/// Replaces the bundle's migrations/ with `migs`.
pub(crate) fn write_migrations(bundle: &Path, migs: &[Migration]) {
    let d = bundle.join("migrations");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    for m in migs {
        std::fs::write(d.join(&m.name), &m.sql).unwrap();
    }
}

struct Ran {
    result: Result<(), RunFailure>,
    out: String,
    clock: Duration,
    waited: Duration,
}

fn en() -> Text {
    Text::new("en")
}

fn assets() -> Vec<(&'static str, &'static [u8])> {
    vec![
        ("theme/spring/site.css", b"body{margin:0}".as_slice()),
        ("theme/spring/font.woff2", b"wOF2fake".as_slice()),
        ("admin/app.js", b"console.log(1)".as_slice()),
        ("admin/index.html", b"<!doctype html>".as_slice()),
        ("plugin/toc/toc.js", b"toc()".as_slice()),
    ]
}

/// A release bundle as scripts/build-bundle lays it out.
pub(crate) fn make_bundle(dir: &TempDir) -> PathBuf {
    let b = dir.0.join("bundle");
    let w = b.join("worker");
    std::fs::create_dir_all(w.join("worker")).unwrap();
    std::fs::write(w.join("package.json"), r#"{"main": "index.js"}"#).unwrap();
    std::fs::write(
        w.join("index.js"),
        "import source wasm from \"./index_bg.wasm\";\nexport default {};\n",
    )
    .unwrap();
    std::fs::write(w.join("index_bg.wasm"), b"\0asm\x01\0\0\0").unwrap();
    std::fs::write(w.join("worker/shim.mjs"), "export * from '../index.js';").unwrap();
    for (p, bytes) in assets() {
        let f = b.join("assets").join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, bytes).unwrap();
    }
    std::fs::write(
        b.join("assets/_headers"),
        "/admin/*\n  Cache-Control: no-cache\n",
    )
    .unwrap();
    write_migrations(&b, &migrations::bundled());
    b
}

/// A site made by `blog setup` with `migs` applied, and its bundle.
fn set_up(migs: &[Migration]) -> (Fake, TempDir, PathBuf) {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let r: SetupRan = setup_with(&fake, &dir, &SetupOptions::default(), migs, &en());
    setup_ok(&r);
    fake.state().site.script = "plumblog".into();
    let bundle = make_bundle(&dir);
    (fake, dir, bundle)
}

fn all_but_last() -> Vec<Migration> {
    let mut m = migrations::bundled();
    m.pop();
    m
}

fn deploy_with(fake: &Fake, dir: &TempDir, opts: &Options, migs: &[Migration], text: &Text) -> Ran {
    deploy_budget(fake, dir, opts, migs, text, deploy::SMOKE_BUDGET)
}

/// `migs` are written into the bundle: deploy takes migrations from it.
fn deploy_budget(
    fake: &Fake,
    dir: &TempDir,
    opts: &Options,
    migs: &[Migration],
    text: &Text,
    budget: Duration,
) -> Ran {
    if let Some(b) = &opts.bundle {
        write_migrations(b, migs);
    }
    let mut c = client(fake, GOOD);
    let cx = Context {
        dir: &dir.0,
        migrations: migs,
        now_ms: NOW,
        text,
    };
    let clock = FakeClock::default();
    let rt = Runtime {
        clock: &clock,
        smoke_base: Some(fake.base.clone()),
        smoke_budget: budget,
        site: plumblog_cli::theme::install::Env::default(),
    };
    let mut buf = Vec::new();
    let result = deploy::run(&mut c, None, opts, &cx, &rt, &mut buf);
    Ran {
        result,
        out: String::from_utf8(buf).unwrap(),
        clock: clock.elapsed(),
        waited: clock.waited(),
    }
}

fn deploy(fake: &Fake, dir: &TempDir, bundle: &Path) -> Ran {
    let opts = Options {
        bundle: Some(bundle.to_path_buf()),
        ..Options::default()
    };
    deploy_with(fake, dir, &opts, &migrations::bundled(), &en())
}

fn rollback(fake: &Fake, dir: &TempDir, opts: &RollbackOptions) -> Ran {
    let mut c = client(fake, GOOD);
    let migs = migrations::bundled();
    let text = en();
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: NOW + 60_000,
        text: &text,
    };
    let clock = FakeClock::default();
    let rt = Runtime {
        clock: &clock,
        smoke_base: Some(fake.base.clone()),
        smoke_budget: deploy::SMOKE_BUDGET,
        site: plumblog_cli::theme::install::Env::default(),
    };
    let mut buf = Vec::new();
    let result = deploy::rollback(&mut c, None, opts, &cx, &rt, &mut buf);
    Ran {
        result,
        out: String::from_utf8(buf).unwrap(),
        clock: clock.elapsed(),
        waited: clock.waited(),
    }
}

fn ok(r: &Ran) {
    if let Err(e) = &r.result {
        panic!("{:?}: {}\n{}", e.code, e.message, r.out);
    }
}

fn code(r: &Ran) -> Code {
    match &r.result {
        Ok(()) => panic!("expected a failure\n{}", r.out),
        Err(e) => e.code,
    }
}

fn load(dir: &TempDir) -> SiteState {
    state::load(&dir.0).unwrap().unwrap()
}

/// `METHOD /path` of every request after the first `skip`, D1 queries left out.
fn calls(reqs: &[Recorded], skip: usize) -> Vec<String> {
    reqs[skip..]
        .iter()
        .filter(|r| !r.path.ends_with("/query"))
        .map(|r| format!("{} {}", r.method, r.path))
        .collect()
}

fn body_json(r: &Recorded) -> Value {
    serde_json::from_str(&r.body).unwrap()
}

fn metadata(fake: &Fake, id: &str) -> Value {
    fake.state()
        .versions
        .iter()
        .find(|v| v.id == id)
        .unwrap()
        .metadata
        .clone()
}

fn active(fake: &Fake) -> String {
    fake.state().scripts["plumblog"].deployments[0].clone()
}

fn log_rows(fake: &Fake, kind: &str) -> Vec<String> {
    fake.sql(
        "db-1",
        &format!("SELECT detail FROM system_log WHERE kind = '{kind}' ORDER BY id"),
    )
    .iter()
    .map(|r| r["detail"].as_str().unwrap().to_string())
    .collect()
}

/// The version: modules, bindings, date, secrets kept, assets completion JWT and _headers.
fn check_version(fake: &Fake, reqs: &[Recorded], marker: &str) {
    let meta = metadata(fake, V2);
    assert_eq!(meta["main_module"], "index.js");
    assert_eq!(meta["compatibility_date"], deploy::COMPATIBILITY_DATE);
    let mut want = vec![
        json!({"type": "d1", "name": "DB", "id": "db-1"}),
        json!({"type": "r2_bucket", "name": "MEDIA", "bucket_name": "plumblog-media"}),
        json!({"type": "assets", "name": "ASSETS"}),
        json!({"type": "version_metadata", "name": "CF_VERSION_METADATA"}),
        json!({"type": "plain_text", "name": "PLUMBLOG_SITE_ID", "text": marker}),
        json!({"type": "service", "name": "JOBS", "service": "plumblog-jobs"}),
        json!({"type": "plain_text", "name": "CF_ACCOUNT_ID", "text": "acc1"}),
        json!({"type": "plain_text", "name": "CF_SCRIPT_NAME", "text": "plumblog"}),
    ];
    for l in plumblog_model::api::RateLimit::declared() {
        want.push(json!({"type": "ratelimit", "name": l.binding,
            "namespace_id": deploy::ratelimit_namespace(marker, l.binding),
            "simple": {"limit": l.limit, "period": l.period}}));
    }
    want.push(json!({"type": "inherit", "name": "WEBHOOK_KEY"}));
    want.push(json!({"type": "inherit", "name": "TURNSTILE_SECRET"}));
    assert_eq!(meta["bindings"], Value::Array(want));
    // send_email: a hand-added Email binding (mail.md) survives the deploy.
    assert_eq!(
        meta["keep_bindings"],
        json!(["secret_text", "secret_key", "send_email"])
    );
    assert!(
        meta["assets"]["jwt"]
            .as_str()
            .unwrap()
            .starts_with("completionJWT")
    );
    assert!(
        meta["assets"]["config"]["_headers"]
            .as_str()
            .unwrap()
            .contains("Cache-Control")
    );
    let version = fake
        .state()
        .versions
        .iter()
        .find(|v| v.id == V2)
        .unwrap()
        .clone();
    assert_eq!(version.modules, ["index.js", "index_bg.wasm"]);
    let vreq = (reqs.iter())
        .find(|r| r.method == "POST" && r.path.ends_with("/versions"))
        .unwrap();
    assert!(
        vreq.body
            .contains("Content-Type: application/javascript+module")
    );
    assert!(vreq.body.contains("Content-Type: application/wasm"));
}

/// The shape scripts/worker-entry gives a real bundle: entry.mjs is the main module and the
/// analytics module it `import()`s, stats.mjs, must be uploaded as an ES module part too.
#[test]
fn deploy_uploads_the_entry_and_the_stats_module_as_es_module_parts() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let w = bundle.join("worker");
    std::fs::write(w.join("package.json"), r#"{"main": "entry.mjs"}"#).unwrap();
    std::fs::write(
        w.join("entry.mjs"),
        "export default { fetch: async () => (await import(\"./stats.mjs\")).hit() };\n",
    )
    .unwrap();
    std::fs::write(
        w.join("stats.mjs"),
        "export const hit = () => new Response(null, { status: 204 });\n",
    )
    .unwrap();
    let skip = fake.requests().len();
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(metadata(&fake, V2)["main_module"], "entry.mjs");
    let version = fake
        .state()
        .versions
        .iter()
        .find(|v| v.id == V2)
        .unwrap()
        .clone();
    assert_eq!(
        version.modules,
        ["entry.mjs", "index.js", "index_bg.wasm", "stats.mjs"]
    );
    let reqs = fake.requests();
    let vreq = reqs[skip..]
        .iter()
        .find(|r| r.path.ends_with("/versions") && r.method == "POST")
        .unwrap();
    assert!(
        vreq.body.contains(
            "name=\"stats.mjs\"; filename=\"stats.mjs\"\r\nContent-Type: application/javascript+module\r\n"
        ),
        "stats.mjs is not an ES module part"
    );
}

fn manifest_paths(reqs: &[Recorded]) -> Vec<String> {
    let session = (reqs.iter())
        .find(|r| r.path.ends_with("/assets-upload-session"))
        .unwrap();
    let manifest = body_json(session)["manifest"].as_object().unwrap().clone();
    let mut paths: Vec<String> = manifest.keys().cloned().collect();
    paths.sort_unstable();
    paths
}

#[test]
fn happy_deploy_runs_the_steps_in_order_with_the_documented_shapes() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    // A paid account takes the upload's CPU limit, so no second upload for that.
    fake.state().cpu_limits = CpuLimits::Paid;
    let skip = fake.requests().len();
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    let reqs = fake.requests();
    assert_eq!(
        calls(&reqs, skip),
        [
            "GET /user/tokens/verify".to_string(),
            "GET /accounts".into(),
            // What the Worker is bound to exists, and the plugin Worker's database too, before
            // anything is written.
            format!("GET {WORKERS}/deployments"),
            format!("GET {WORKERS}/versions/{P}"),
            "GET /accounts/acc1/r2/buckets/plumblog-media".into(),
            "GET /accounts/acc1/d1/database/db-1".into(),
            format!("GET {WORKERS}-jobs/deployments"),
            format!("GET {WORKERS}-jobs/versions/{J}"),
            format!("GET {WORKERS}-jobs/settings"),
            "GET /accounts/acc1/d1/database/db-2".into(),
            "GET /accounts/acc1/d1/database/db-1/time_travel/bookmark".into(),
            // The serving version's pushed theme, if any (none here).
            format!("GET {WORKERS}/deployments"),
            format!("GET {WORKERS}/versions/{P}"),
            // Cloudflare takes a secret only while the newest upload is live.
            format!("GET {WORKERS}/deployments"),
            format!("GET {WORKERS}/versions"),
            // The key secrets the upload inherits exist (a button install may lack them).
            format!("GET {WORKERS}/secrets"),
            // Plugin markers reconciled from D1: only `embeds` and `lightbox` are on
            // (migrations 0051, 0055), none to delete.
            "GET /accounts/acc1/r2/buckets/plumblog-media/objects".into(),
            "PUT /accounts/acc1/r2/buckets/plumblog-media/objects/plugins/on/embeds".into(),
            "PUT /accounts/acc1/r2/buckets/plumblog-media/objects/plugins/on/lightbox".into(),
            // The plugin Worker and its D1 exist (setup made them) and are left as they are;
            // the blog Worker already has its tag.
            format!("GET {WORKERS}-jobs/secrets"),
            // Its tag.
            format!("GET {WORKERS}-jobs/settings"),
            format!("GET {WORKERS}-jobs/subdomain"),
            format!("GET {WORKERS}/settings"),
            format!("POST {WORKERS}/assets-upload-session"),
            "POST /accounts/acc1/workers/assets/upload".into(),
            "POST /accounts/acc1/workers/assets/upload".into(),
            "POST /accounts/acc1/workers/assets/upload".into(),
            format!("POST {WORKERS}/versions"),
            format!("GET {WORKERS}/deployments"),
            format!("POST {WORKERS}/deployments"),
            format!("GET {HOST}/healthz"),
            format!("GET {HOST}/"),
            // The second `/` checks the cache-hit theme.
            format!("GET {HOST}/"),
            format!("PUT {WORKERS}/schedules"),
        ]
    );
    // Manifest: every asset but the root _headers, 32-hex hashes.
    assert_eq!(
        manifest_paths(&reqs),
        [
            "/admin/app.js",
            "/admin/index.html",
            "/plugin/toc/toc.js",
            "/theme/spring/font.woff2",
            "/theme/spring/site.css"
        ]
    );
    let marker = load(&dir).script_marker.unwrap();
    assert_eq!(marker.len(), 32);
    check_version(&fake, &reqs, &marker);
    // Deployment at 100% and the cron.
    let dep = reqs
        .iter()
        .rfind(|r| r.method == "POST" && r.path.ends_with("/deployments"))
        .unwrap();
    assert_eq!(
        body_json(dep),
        json!({"strategy": "percentage", "versions": [{"version_id": V2, "percentage": 100}]})
    );
    assert_eq!(active(&fake), V2);
    assert_eq!(
        fake.state().scripts["plumblog"].schedules,
        Some(json!([{"cron": "*/10 * * * *"}]))
    );
    // Smoke target got no token.
    for r in reqs.iter().filter(|r| r.path.starts_with(HOST)) {
        assert_eq!(r.header("authorization"), None);
    }
    // Record and system log.
    let rec = load(&dir).deploys.last().unwrap().clone();
    assert_eq!(rec.outcome, "deployed");
    assert_eq!(rec.version.as_deref(), Some(V2));
    assert_eq!(rec.previous.as_deref(), Some(P));
    assert_eq!(rec.smoke.as_deref(), Some("passed"));
    assert_eq!(rec.at, "2026-09-21T14:13:20Z");
    assert!(rec.bookmark.is_some() && rec.export.is_none() && rec.migrations.is_empty());
    assert!(!rec.rate_limits_off);
    let log = log_rows(&fake, "system.deploy");
    assert_eq!(log.len(), 1);
    assert!(!log[0].contains("rate_limits"), "{}", log[0]);
    assert!(
        log[0].starts_with(&format!("deploy {V2} deployed (previous {P})")),
        "{}",
        log[0]
    );
    assert!(
        r.out.contains(&format!("Deployed version {V2}")),
        "{}",
        r.out
    );
}

/// A post row, stored by an older renderer (`stale`) or as this one stores it.
fn add_post(fake: &Fake, id: i64, stale: bool) {
    let md = "# Hi\n\n```rust\nfn main() {}\n```\n";
    let s = plumblog_markdown::stored::stored(md);
    let html = if stale { "<p>old</p>" } else { &s.html };
    fake.exec(
        "db-1",
        &format!(
            "INSERT OR IGNORE INTO users (id, login, slug, display_name, role, created_at, \
             updated_at) VALUES (1, 'u', 'u', 'U', 'owner', 0, 0); \
             INSERT INTO posts (id, kind, translation_group, lang, slug, status, author_id, \
             title, markdown, html, toc_json, excerpt, excerpt_auto, word_count, \
             reading_minutes, created_at, updated_at, version) VALUES ({id}, 'post', {id}, \
             'en', 's{id}', 'draft', 1, 't', '{}', '{}', '{}', '', 0, {}, {}, 1, 7, 3);",
            md.replace('\'', "''"),
            html.replace('\'', "''"),
            s.toc_json.replace('\'', "''"),
            s.word_count,
            s.reading_minutes,
        ),
    );
}

/// After a deploy, saved posts that this release stores differently are named once, with the
/// command that brings them up to date (0.1.2 upgrade drill: nothing said so before).
#[test]
fn deploy_names_blog_posts_rerender_when_saved_posts_look_different() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    add_post(&fake, 1, true);
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(r.out.contains("`blog posts rerender`"), "{}", r.out);
    assert!(r.out.contains("1 of the 1 saved posts"), "{}", r.out);
}

#[test]
fn deploy_says_nothing_of_rerender_when_posts_are_current_or_absent() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(!r.out.contains("rerender"), "{}", r.out);
    add_post(&fake, 1, false);
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(!r.out.contains("rerender"), "{}", r.out);
}

#[test]
fn no_pending_migration_takes_a_bookmark_but_no_export() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    let reqs = fake.requests();
    assert!(!reqs.iter().any(|r| r.body.contains(DUMP_MARK)));
    assert!(!dir.0.join("backups").exists());
    assert!(load(&dir).deploys[0].bookmark.is_some());
}

#[test]
fn pending_migrations_export_first_into_a_private_file() {
    let (fake, dir, bundle) = set_up(&all_but_last());
    let skip = fake.requests().len();
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    let reqs = fake.requests();
    let bm = skip
        + reqs[skip..]
            .iter()
            .position(|r| r.path.ends_with("/time_travel/bookmark"))
            .unwrap();
    let pages: Vec<usize> = (skip..reqs.len())
        .filter(|i| reqs[*i].path.ends_with("/query") && reqs[*i].body.contains(DUMP_MARK))
        .collect();
    assert!(
        pages.len() > 10,
        "a page per table at least: {}",
        pages.len()
    );
    // The dump is read after the bookmark and before the migration runs.
    let last = migrations::bundled().pop().unwrap().name;
    let first_migration = reqs
        .iter()
        .position(|r| r.path.ends_with("/query") && r.body.contains(&last))
        .unwrap();
    assert!(bm < pages[0] && pages[pages.len() - 1] < first_migration);
    // The file: backups/<utc>-<db>.sql, 0600, holding the dump.
    let rec = load(&dir).deploys[0].clone();
    assert_eq!(
        rec.export.as_deref(),
        Some("backups/20260921T141320Z-plumblog.sql")
    );
    assert_eq!(rec.migrations, std::slice::from_ref(&last));
    let file = dir.0.join(rec.export.unwrap());
    let text = std::fs::read_to_string(&file).unwrap();
    let mark = rec.bookmark.unwrap();
    assert!(text.contains(&format!("bookmark taken just before: {mark}\n")));
    assert!(text.contains("\nCREATE VIRTUAL TABLE posts_fts USING fts5"));
    assert!(text.ends_with("-- end of plumblog dump\n"));
    assert!(!dir.0.join("backups").read_dir().unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".blog-part")
    }));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert_eq!(log_rows(&fake, "system.migration"), [last]);
}

#[test]
fn export_flag_exports_without_pending_migrations() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let opts = Options {
        export: true,
        bundle: Some(bundle),
        ..Options::default()
    };
    let r = deploy_with(&fake, &dir, &opts, &migrations::bundled(), &en());
    ok(&r);
    assert!(load(&dir).deploys[0].export.is_some());
}

/// With a backup key, deploy's own copy is sealed like `blog backup`'s; a broken key stops the
/// deploy before any change rather than write it plain.
#[test]
fn deploys_own_copy_is_encrypted_when_a_backup_key_is_set() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let opts = Options {
        export: true,
        bundle: Some(bundle),
        ..Options::default()
    };
    plumblog_cli::state::update(&dir.0, &[], |s| {
        s.backup_recipient = Some("plumblog-backup-public-1:xx".into());
    })
    .unwrap();
    let r = deploy_with(&fake, &dir, &opts, &migrations::bundled(), &en());
    assert_eq!(code(&r), Code::BackupKeyInvalid, "{}", r.out);
    assert!(
        !dir.0.join("backups").exists()
            || std::fs::read_dir(dir.0.join("backups"))
                .unwrap()
                .next()
                .is_none()
    );

    let key = crate::seal::test_key();
    plumblog_cli::state::update(&dir.0, &[], |s| {
        s.backup_recipient = Some(key.public().text());
    })
    .unwrap();
    let r = deploy_with(&fake, &dir, &opts, &migrations::bundled(), &en());
    ok(&r);
    let file = load(&dir)
        .deploys
        .iter()
        .find_map(|d| d.export.clone())
        .unwrap();
    let name = format!(".{}.sql.enc", key.public().fingerprint());
    assert!(file.ends_with(&name), "{file}");
    assert!(r.out.contains("encrypted for backup key"), "{}", r.out);
    let bytes = std::fs::read(dir.0.join(&file)).unwrap();
    let text = plumblog_cli::seal::open(&bytes, &key).unwrap();
    assert!(
        String::from_utf8(text)
            .unwrap()
            .ends_with("-- end of plumblog dump\n")
    );
}

#[test]
fn a_migration_error_uploads_nothing_and_blocks_the_next_deploy() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let mut migs = migrations::bundled();
    migs.push(Migration {
        name: "9999_broken.sql".into(),
        sql: "CREATE TABLE posts (x);".into(),
    });
    let opts = Options {
        bundle: Some(bundle.clone()),
        ..Options::default()
    };
    let skip0 = fake.requests().len();
    let r = deploy_with(&fake, &dir, &opts, &migs, &en());
    assert_eq!(code(&r), Code::MigrationFailed);
    let msg = &r.result.as_ref().unwrap_err().message;
    assert!(msg.contains("blog rollback --db bm-db-1-"), "{msg}");
    // The failure is in the system log too.
    let log = log_rows(&fake, "system.migration");
    assert!(
        log.iter().any(|l| l.starts_with("9999_broken.sql failed")),
        "{log:?}"
    );
    assert!(log_rows(&fake, "system.deploy")[0].contains("migration_failed"));
    for r in &fake.requests()[skip0..] {
        assert!(
            !(r.path.contains("assets")
                || r.path.ends_with("/versions")
                || (r.method == "POST" && r.path.ends_with("/deployments"))),
            "{} {}",
            r.method,
            r.path
        );
    }
    let st = load(&dir);
    assert_eq!(
        st.migrations.failed.as_ref().unwrap().name,
        "9999_broken.sql"
    );
    assert_eq!(st.deploys[0].outcome, "migration_failed");
    // The next deploy stops before taking a bookmark or exporting.
    let skip = fake.requests().len();
    let again = deploy_with(&fake, &dir, &opts, &migs, &en());
    assert_eq!(code(&again), Code::MigrationRestorePending);
    assert_eq!(
        calls(&fake.requests(), skip),
        [
            "GET /user/tokens/verify",
            "GET /accounts",
            // What the blog uses is looked up by every command.
            "GET /accounts/acc1/workers/scripts/plumblog/deployments",
            &format!("GET {WORKERS}/versions/{P}"),
            "GET /accounts/acc1/r2/buckets/plumblog-media",
            "GET /accounts/acc1/d1/database/db-1",
        ]
    );
}

#[test]
fn only_missing_buckets_are_uploaded_with_the_session_jwt() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    // Cloudflare already has two of the five files.
    for (path, bytes) in &assets()[..2] {
        fake.state()
            .assets
            .insert(plumblog_cli::bundle::asset_hash(bytes, path));
    }
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    let uploads: Vec<Recorded> = fake
        .requests()
        .into_iter()
        .filter(|r| r.path.ends_with("/workers/assets/upload"))
        .collect();
    assert_eq!(uploads.len(), 2, "3 missing files, 2 per bucket");
    let mut sent = 0;
    for u in &uploads {
        assert_eq!(u.header("authorization"), Some("Bearer sessionJWT1"));
        assert!(!u.body.contains(GOOD) && !u.headers.iter().any(|(_, v)| v.contains(GOOD)));
        assert_eq!(u.query, "base64=true");
        for (path, bytes) in &assets()[..2] {
            assert!(
                !u.body
                    .contains(&plumblog_cli::bundle::asset_hash(bytes, path))
            );
        }
        sent += u.body.matches("filename=").count();
    }
    assert_eq!(sent, 3);
    assert!(
        r.out.contains("3 uploaded, 2 already on Cloudflare"),
        "{}",
        r.out
    );
    // A second deploy uploads nothing: the session JWT is the completion token.
    let again = deploy(&fake, &dir, &bundle);
    ok(&again);
    let uploads = fake
        .requests()
        .iter()
        .filter(|r| r.path.ends_with("/assets/upload"))
        .count();
    assert_eq!(uploads, 2);
    let meta = metadata(&fake, "00000000-0000-4000-8000-000000000003");
    assert_eq!(meta["assets"]["jwt"], "sessionJWT2");
}

#[test]
fn secrets_survive_the_new_version() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let webhook = secret(&fake, "WEBHOOK_KEY").unwrap();
    let turnstile = secret(&fake, "TURNSTILE_SECRET").unwrap();
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert_eq!(
        secret(&fake, "WEBHOOK_KEY").as_deref(),
        Some(webhook.as_str())
    );
    assert_eq!(
        secret(&fake, "TURNSTILE_SECRET").as_deref(),
        Some(turnstile.as_str())
    );
    // Kept by keep_bindings, never re-sent.
    for r in fake.requests().iter().skip(1) {
        if r.path.ends_with("/versions") {
            assert!(!r.body.contains(&webhook) && !r.body.contains(&turnstile));
        }
    }
}

/// The `STATS` bindings of a version's metadata.
pub(super) fn stats_bindings(meta: &Value) -> Vec<Value> {
    meta["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["name"] == "STATS")
        .cloned()
        .collect()
}

/// Turns the stats plugin on in the site's D1, as the admin's plugin page does.
pub(super) fn stats_on(fake: &Fake) {
    fake.exec(
        "db-1",
        "INSERT INTO plugins (id, enabled, updated_at) VALUES ('stats', 1, 1)",
    );
}

/// A site with the stats plugin off deploys as before Analytics Engine existed: no
/// `analytics_engine` binding, so an account that never used it is never asked for it.
#[test]
fn a_site_with_stats_off_gets_no_stats_binding() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    ok(&deploy(&fake, &dir, &bundle));
    // Off after having been on is off too.
    fake.exec(
        "db-1",
        "INSERT INTO plugins (id, enabled, updated_at) VALUES ('stats', 0, 1)",
    );
    ok(&deploy(&fake, &dir, &bundle));
    for id in [V2, "00000000-0000-4000-8000-000000000003"] {
        let meta = metadata(&fake, id);
        assert_eq!(stats_bindings(&meta), Vec::<Value>::new(), "{id}");
        assert!(
            !meta["bindings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|b| b["type"] == "analytics_engine"),
            "{id}: {meta}"
        );
    }
}

/// With the stats plugin on (its manifest requires `STATS`), every deploy binds it to the
/// site's own dataset, the same each time.
#[test]
fn a_site_with_stats_on_binds_stats_to_its_own_dataset() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    stats_on(&fake);
    let stats_token = "tok_STATS_read_only_0123456789";
    fake.state()
        .scripts
        .get_mut("plumblog")
        .unwrap()
        .secrets
        .insert("STATS_READ_TOKEN".into(), stats_token.into());
    ok(&deploy(&fake, &dir, &bundle));
    ok(&deploy(&fake, &dir, &bundle));
    let marker = load(&dir).script_marker.unwrap();
    let want = vec![json!({"type": "analytics_engine", "name": "STATS",
        "dataset": format!("plumblog_{marker}")})];
    // Once per version, the same each time: a redeploy changes nothing.
    assert_eq!(stats_bindings(&metadata(&fake, V2)), want);
    assert_eq!(
        stats_bindings(&metadata(&fake, "00000000-0000-4000-8000-000000000003")),
        want
    );
    // The read token set by `blog stats connect` is kept by keep_bindings, never re-sent.
    assert_eq!(
        secret(&fake, "STATS_READ_TOKEN").as_deref(),
        Some(stats_token)
    );
    assert!(
        !fake
            .requests()
            .iter()
            .any(|r| r.path.ends_with("/versions") && r.body.contains(stats_token))
    );

    // Another site (another folder, so another marker) gets another dataset.
    let (fake2, dir2, bundle2) = set_up(&migrations::bundled());
    stats_on(&fake2);
    ok(&deploy(&fake2, &dir2, &bundle2));
    let other = load(&dir2).script_marker.unwrap();
    assert_ne!(other, marker);
    assert_eq!(
        stats_bindings(&metadata(&fake2, V2))[0]["dataset"],
        format!("plumblog_{other}")
    );
}

/// When the enabled plugins cannot be read, deploy cannot tell whether `STATS` must stay
/// bound. Shipping without it would silently stop a live site's counting, so it stops before
/// anything changes: no migration, no upload, no version, no switch, no deploy record.
#[test]
fn an_unreadable_plugin_list_stops_the_deploy_before_any_change() {
    let (fake, dir, bundle) = set_up(&all_but_last());
    stats_on(&fake);
    let deploys = load(&dir).deploys.len();
    let applied = load(&dir).migrations.applied.clone();
    let skip = fake.requests().len();
    fake.fail_body("FROM plugins WHERE enabled = 1", Failure::Status(400));
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::PluginsUnreadable, "{}", r.out);
    let msg = &r.result.as_ref().unwrap_err().message;
    assert!(msg.starts_with("Nothing was changed"), "{msg}");
    for q in &fake.requests()[skip..] {
        assert!(
            !(q.path.contains("assets")
                || q.path.ends_with("/versions")
                || q.path.contains("/objects/")
                || q.method == "POST" && q.path.ends_with("/deployments")),
            "{} {}",
            q.method,
            q.path
        );
    }
    let st = load(&dir);
    assert_eq!(st.deploys.len(), deploys);
    assert_eq!(
        st.migrations.applied, applied,
        "the pending migration waits"
    );
    // Once D1 answers again, the same deploy goes through and binds STATS.
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(stats_bindings(&metadata(&fake, V2)).len(), 1);
}

#[test]
fn a_slow_site_within_the_budget_passes() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state().site.ready_after = 4;
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    // Waited 1 + 2 + 4 + 8 s, plus 1 s before the JS-hit probe. Only the virtual waits are
    // compared: the real milliseconds of the calls depend on the machine's load (#271).
    assert_eq!(r.waited, Duration::from_secs(16));
    assert_eq!(
        fake.requests()
            .iter()
            .filter(|r| r.path.ends_with("/healthz"))
            .count(),
        5
    );
}

#[test]
fn an_injected_analytics_beacon_is_warned_about_once_and_the_deploy_stands() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let quiet = deploy(&fake, &dir, &bundle);
    ok(&quiet);
    assert!(
        !quiet.out.contains("deploy.analytics_beacon"),
        "{}",
        quiet.out
    );
    fake.state().site.beacon = true;
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert_eq!(
        r.out.matches("deploy.analytics_beacon").count(),
        1,
        "{}",
        r.out
    );
    assert!(
        !r.out.contains("deploy.analytics_beacon_anonymity"),
        "{}",
        r.out
    );
}

#[test]
fn a_wrong_version_header_rolls_back() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state().site.version_override = Some("old-version".into());
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::SmokeFailed);
    assert!(r.clock <= deploy::SMOKE_BUDGET, "{:?}", r.clock);
    assert!(r.clock >= Duration::from_secs(30), "{:?}", r.clock);
    assert_eq!(active(&fake), P);
    let msg = &r.result.as_ref().unwrap_err().message;
    assert!(msg.contains("old-version") && msg.contains(P), "{msg}");
    let rec = load(&dir).deploys[0].clone();
    assert_eq!(rec.outcome, "rolled_back");
    assert_eq!(rec.smoke.as_deref(), Some("/healthz version old-version"));
    assert!(log_rows(&fake, "system.deploy")[0].contains("rolled_back"));
}

#[test]
fn a_5xx_home_page_rolls_back() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state().site.home_status = Some((V2.into(), 503));
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::SmokeFailed);
    assert_eq!(active(&fake), P);
    let rec = load(&dir).deploys[0].clone();
    assert_eq!(rec.outcome, "rolled_back");
    assert_eq!(rec.smoke.as_deref(), Some("/ http-503"));
    // Rolling back to the version that worked never retries the migrations.
    assert!(rec.migrations.is_empty());
}

#[test]
fn rollback_without_a_record_or_to_says_so() {
    let (fake, dir, _) = set_up(&migrations::bundled());
    let r = rollback(&fake, &dir, &RollbackOptions::default());
    assert_eq!(code(&r), Code::RollbackNoRecord);
    assert!(r.result.unwrap_err().message.contains("--to"));
}

#[test]
fn rollback_goes_to_the_previous_version_and_checks_it() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    ok(&deploy(&fake, &dir, &bundle));
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(active(&fake), V3);
    let r = rollback(&fake, &dir, &RollbackOptions::default());
    ok(&r);
    assert_eq!(active(&fake), V2);
    let rb = load(&dir).rollbacks[0].clone();
    assert_eq!((rb.kind.as_str(), rb.to.as_str()), ("version", V2));
    assert_eq!(rb.previous.as_deref(), Some(V3));
    assert_eq!(rb.smoke.as_deref(), Some("passed"));
    // --to must be one of the script's versions.
    let bad = rollback(
        &fake,
        &dir,
        &RollbackOptions {
            to: Some("not-a-version".into()),
            ..RollbackOptions::default()
        },
    );
    assert_eq!(code(&bad), Code::RollbackVersionUnknown);
    let to = rollback(
        &fake,
        &dir,
        &RollbackOptions {
            to: Some(V3.into()),
            ..RollbackOptions::default()
        },
    );
    ok(&to);
    assert_eq!(active(&fake), V3);
}

#[test]
fn rollback_db_needs_yes_then_restores_and_clears_the_failure() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let mut migs = migrations::bundled();
    migs.push(Migration {
        name: "9999_broken.sql".into(),
        sql: "CREATE TABLE posts (x);".into(),
    });
    let opts = Options {
        bundle: Some(bundle.clone()),
        ..Options::default()
    };
    assert_eq!(
        code(&deploy_with(&fake, &dir, &opts, &migs, &en())),
        Code::MigrationFailed
    );
    let bm = load(&dir).migrations.failed.unwrap().bookmark;
    let skip = fake.requests().len();
    let no = rollback(
        &fake,
        &dir,
        &RollbackOptions {
            db: Some(bm.clone()),
            ..RollbackOptions::default()
        },
    );
    assert_eq!(code(&no), Code::RollbackDbUnconfirmed);
    let msg = no.result.unwrap_err().message;
    assert!(
        msg.contains("overwrites the whole database") && msg.contains("cancelled"),
        "{msg}"
    );
    assert_eq!(fake.requests().len(), skip, "nothing sent without --yes");
    let yes = rollback(
        &fake,
        &dir,
        &RollbackOptions {
            db: Some(bm.clone()),
            yes: true,
            ..RollbackOptions::default()
        },
    );
    ok(&yes);
    let restore = fake
        .requests()
        .into_iter()
        .find(|r| r.path.ends_with("/restore"))
        .unwrap();
    assert_eq!(restore.method, "POST");
    assert_eq!(restore.query, format!("bookmark={bm}"));
    assert!(
        yes.out
            .contains("blog rollback --db bm-db-1-before-restore-1 --yes"),
        "{}",
        yes.out
    );
    let st = load(&dir);
    assert!(st.migrations.failed.is_none());
    assert_eq!(st.rollbacks[0].kind, "database");
    assert_eq!(
        st.rollbacks[0].previous.as_deref(),
        Some("bm-db-1-before-restore-1")
    );
    // Deploying works again.
    ok(&deploy(&fake, &dir, &bundle));
}

#[test]
fn a_missing_permission_on_versions_names_it() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.fail_on(&format!("POST {WORKERS}/versions"), Failure::Status(403));
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::PermissionMissing);
    let msg = r.result.unwrap_err().message;
    assert!(msg.contains("Account | Workers Scripts | Edit"), "{msg}");
    assert_eq!(load(&dir).deploys[0].outcome, "failed");
}

#[test]
fn a_dropped_deployment_create_may_have_happened() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    // The switch happened but its reply was lost: the active version says so, and the
    // deploy goes on with the check.
    fake.fail_on(&format!("POST {WORKERS}/deployments"), Failure::DropAfter);
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(r.out.contains("reply to the switch was lost"), "{}", r.out);
    assert_eq!(
        fake.requests()
            .iter()
            .filter(|r| r.path.ends_with("/healthz"))
            .count(),
        1
    );
    assert_eq!(load(&dir).deploys[0].outcome, "deployed");
    // The switch never happened: nothing serves the new version, the run says so.
    fake.fail_on(&format!("POST {WORKERS}/deployments"), Failure::Drop);
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::NetworkWriteUncertain);
    assert_eq!(active(&fake), V2);
    let rec = load(&dir).deploys.last().unwrap().clone();
    assert_eq!(
        (rec.outcome.as_str(), rec.version.as_deref()),
        ("failed", Some(V3))
    );
    // Neither the switch nor the read-back answered: uncertain, and rollback treats it as
    // what serves now.
    fake.fail_on(&format!("POST {WORKERS}/deployments"), Failure::DropAfter);
    let n = fake.requests().len();
    fake.state().blind_after_switch = Some(n);
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::NetworkWriteUncertain);
    let rec = load(&dir).deploys.last().unwrap().clone();
    assert_eq!(rec.outcome, "deploy_uncertain");
    assert_eq!(rec.previous.as_deref(), Some(V2));
    fake.state().blind_after_switch = None;
    ok(&rollback(&fake, &dir, &RollbackOptions::default()));
    assert_eq!(active(&fake), V2);
}

#[test]
fn a_cron_failure_keeps_the_deploy_and_rollback_still_finds_its_target() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    ok(&deploy(&fake, &dir, &bundle));
    fake.fail_on(&format!("PUT {WORKERS}/schedules"), Failure::Status(500));
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::CronFailed);
    assert!(r.result.unwrap_err().message.contains("blog deploy"));
    assert_eq!(active(&fake), V3);
    let rec = load(&dir).deploys.last().unwrap().clone();
    assert_eq!(rec.outcome, "deployed_cron_failed");
    assert_eq!(rec.smoke.as_deref(), Some("passed"));
    ok(&rollback(&fake, &dir, &RollbackOptions::default()));
    assert_eq!(active(&fake), V2);
}

#[test]
fn a_malformed_deployments_list_stops_before_switching() {
    for bad in [
        json!({}),
        json!({"deployments": []}),
        json!({"deployments": [{"versions": [{"percentage": 100}]}]}),
    ] {
        let (fake, dir, bundle) = set_up(&migrations::bundled());
        fake.state().deployments_override = Some(bad.clone());
        let r = deploy(&fake, &dir, &bundle);
        assert_eq!(code(&r), Code::ReplyMalformed, "{bad}");
        assert!(
            !fake
                .requests()
                .iter()
                .any(|r| r.method == "POST" && r.path.ends_with("/deployments")),
            "{bad}"
        );
        // The first thing asked, so nothing was started.
        assert!(load(&dir).deploys.is_empty(), "{bad}");
    }
}

/// `WEBHOOK_KEY` and `LIMIT_KEY` are made when missing (tests/deploy/keys.rs); any other
/// inherited secret that is gone still fails the upload instead of shipping without it.
#[test]
fn a_missing_secret_fails_the_version_upload() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state()
        .scripts
        .get_mut("plumblog")
        .unwrap()
        .secrets
        .remove("TURNSTILE_SECRET");
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::HttpFailed);
    assert!(r.result.unwrap_err().message.contains("TURNSTILE_SECRET"));
    assert_eq!(active(&fake), P);
    let v = fake
        .requests()
        .into_iter()
        .find(|r| r.method == "POST" && r.path.ends_with("/versions"))
        .unwrap();
    assert_eq!(v.query, "bindings_inherit=strict");
}

/// Every `POST .../versions` sent, as its metadata.
fn uploads(fake: &Fake) -> Vec<Value> {
    fake.requests()
        .iter()
        .filter(|r| r.method == "POST" && r.path.ends_with("/versions"))
        .map(|r| {
            let start = r.body.find("{\"").unwrap();
            let end = r.body[start..].find("\r\n").unwrap();
            serde_json::from_str(&r.body[start..start + end]).unwrap()
        })
        .collect()
}

fn has_ratelimit(meta: &Value) -> bool {
    meta["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|b| b["type"] == "ratelimit")
}

#[test]
fn refused_ratelimit_bindings_ship_the_version_without_them_once() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    // A paid account takes the upload's CPU limit, so no second upload for that.
    fake.state().cpu_limits = CpuLimits::Paid;
    fake.state().refuse_ratelimit = true;
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    let sent = uploads(&fake);
    assert_eq!(sent.len(), 2, "{}", r.out);
    assert!(has_ratelimit(&sent[0]));
    assert!(!has_ratelimit(&sent[1]));
    // Everything else is the same upload.
    let mut first = sent[0].clone();
    first["bindings"]
        .as_array_mut()
        .unwrap()
        .retain(|b| b["type"] != "ratelimit");
    assert_eq!(first, sent[1]);
    assert_eq!(active(&fake), V2);
    assert!(
        r.out.contains("search and API write limits are off"),
        "{}",
        r.out
    );
    let rec = load(&dir).deploys.last().unwrap().clone();
    assert_eq!(rec.outcome, "deployed");
    assert!(rec.rate_limits_off);
    // Cloudflare's own words are kept everywhere, never a secret.
    let said =
        "HTTP 400: 10021 binding SEARCH_LIMIT of type ratelimit is not available for this account";
    assert_eq!(rec.rate_limits_refusal.as_deref(), Some(said));
    assert!(r.out.contains(said), "{}", r.out);
    let log = log_rows(&fake, "system.deploy");
    assert_eq!(log.len(), 1);
    assert!(log[0].contains("rate_limits\toff"), "{}", log[0]);
    assert!(log[0].contains("10021 binding SEARCH_LIMIT"), "{}", log[0]);
    assert!(!r.out.contains(GOOD) && !log[0].contains(GOOD));
}

#[test]
fn an_unrelated_upload_refusal_is_not_retried() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.fail_on(&format!("POST {WORKERS}/versions"), Failure::Status(400));
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::HttpFailed);
    assert_eq!(uploads(&fake).len(), 1);
    assert_eq!(active(&fake), P);
    let rec = load(&dir).deploys.last().unwrap().clone();
    assert_eq!(rec.outcome, "failed");
    assert!(!rec.rate_limits_off);
    assert_eq!(rec.rate_limits_refusal, None);
}

#[test]
fn a_failed_retry_without_ratelimits_fails_the_deploy() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    // A paid account takes the upload's CPU limit, so no second upload for that.
    fake.state().cpu_limits = CpuLimits::Paid;
    fake.state().refuse_ratelimit = true;
    fake.state()
        .scripts
        .get_mut("plumblog")
        .unwrap()
        .secrets
        .remove("TURNSTILE_SECRET");
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::HttpFailed);
    assert!(
        r.result
            .as_ref()
            .unwrap_err()
            .message
            .contains("TURNSTILE_SECRET")
    );
    let sent = uploads(&fake);
    assert_eq!(sent.len(), 2);
    assert!(!has_ratelimit(&sent[1]));
    assert_eq!(active(&fake), P);
    assert_eq!(load(&dir).deploys.last().unwrap().outcome, "failed");
}

#[test]
fn slow_calls_count_against_the_smoke_budget() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state().site.delay = Duration::from_secs(3);
    let opts = Options {
        bundle: Some(bundle),
        ..Options::default()
    };
    let started = std::time::Instant::now();
    let r = deploy_budget(
        &fake,
        &dir,
        &opts,
        &migrations::bundled(),
        &en(),
        Duration::from_secs(1),
    );
    assert_eq!(code(&r), Code::SmokeFailed);
    // One call, cut at the 1 s left, and no retry after the budget is spent.
    assert!(
        started.elapsed() < Duration::from_millis(2500),
        "{:?}",
        started.elapsed()
    );
    assert!(r.clock < Duration::from_millis(2500), "{:?}", r.clock);
    assert_eq!(active(&fake), P, "rolled back");
}

#[test]
fn rollback_never_lands_on_the_placeholder_and_undoes_a_bad_target() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    assert_eq!(load(&dir).placeholder_version.as_deref(), Some(V1));
    ok(&deploy(&fake, &dir, &bundle));
    // The last deploy's previous is the placeholder: refused, nothing sent.
    let skip = fake.requests().len();
    let r = rollback(&fake, &dir, &RollbackOptions::default());
    assert_eq!(code(&r), Code::RollbackPlaceholder);
    assert!(
        calls(&fake.requests(), skip)
            .iter()
            .all(|c| c.starts_with("GET"))
    );
    let to = RollbackOptions {
        to: Some(V1.into()),
        ..RollbackOptions::default()
    };
    assert_eq!(code(&rollback(&fake, &dir, &to)), Code::RollbackPlaceholder);
    // A target that fails its check: the version from before comes back.
    ok(&deploy(&fake, &dir, &bundle));
    fake.state().site.home_status = Some((V2.into(), 503));
    let r = rollback(&fake, &dir, &RollbackOptions::default());
    assert_eq!(code(&r), Code::SmokeFailed);
    let msg = r.result.unwrap_err().message;
    assert!(msg.contains(V2) && msg.contains(V3), "{msg}");
    assert_eq!(active(&fake), V3);
}

#[test]
fn bundles_bring_their_migrations_and_older_ones_are_refused() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    // No migrations/ at all.
    std::fs::remove_dir_all(bundle.join("migrations")).unwrap();
    let opts = Options {
        bundle: Some(bundle.clone()),
        ..Options::default()
    };
    let mut c = client(&fake, GOOD);
    let migs = migrations::bundled();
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
        site: plumblog_cli::theme::install::Env::default(),
    };
    let mut out = Vec::new();
    let e = deploy::run(&mut c, None, &opts, &cx, &rt, &mut out).unwrap_err();
    assert_eq!(e.code, Code::BundleInvalid);
    assert!(e.message.contains("migrations"), "{}", e.message);
    // A bundle older than the database.
    let skip = fake.requests().len();
    let r = deploy_with(&fake, &dir, &opts, &all_but_last(), &en());
    assert_eq!(code(&r), Code::BundleOlder);
    assert!(r.result.unwrap_err().message.contains("--allow-older"));
    assert!(
        calls(&fake.requests(), skip)
            .iter()
            .all(|c| c.starts_with("GET"))
    );
    let allow = Options {
        allow_older: true,
        ..opts.clone()
    };
    ok(&deploy_with(&fake, &dir, &allow, &all_but_last(), &en()));
}

#[test]
fn bundle_files_hash_with_their_type_and_symlinks_are_refused() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    std::fs::write(bundle.join("assets/a.css"), b"").unwrap();
    std::fs::write(bundle.join("assets/b.js"), b"").unwrap();
    ok(&deploy(&fake, &dir, &bundle));
    let session = fake
        .requests()
        .into_iter()
        .find(|r| r.path.ends_with("/assets-upload-session"))
        .unwrap();
    let m = body_json(&session)["manifest"].clone();
    assert_ne!(m["/a.css"]["hash"], m["/b.js"]["hash"]);
    assert!(
        fake.state()
            .assets
            .contains(m["/a.css"]["hash"].as_str().unwrap())
    );
    assert!(
        fake.state()
            .assets
            .contains(m["/b.js"]["hash"].as_str().unwrap())
    );
    #[cfg(unix)]
    {
        let w = bundle.join("worker");
        std::fs::rename(w.join("index_bg.wasm"), dir.0.join("real.wasm")).unwrap();
        std::os::unix::fs::symlink(dir.0.join("real.wasm"), w.join("index_bg.wasm")).unwrap();
        let skip = fake.requests().len();
        assert_eq!(code(&deploy(&fake, &dir, &bundle)), Code::BundleSymlink);
        assert!(
            calls(&fake.requests(), skip)
                .iter()
                .all(|c| c.starts_with("GET"))
        );
    }
}

#[test]
fn needs_setup_and_a_valid_bundle() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    let bundle = make_bundle(&dir);
    assert_eq!(code(&deploy(&fake, &dir, &bundle)), Code::NotSetUp);
    assert!(fake.requests().is_empty());

    let (fake, dir, bundle) = set_up(&migrations::bundled());
    std::fs::remove_file(bundle.join("worker/index_bg.wasm")).unwrap();
    let skip = fake.requests().len();
    assert_eq!(code(&deploy(&fake, &dir, &bundle)), Code::BundleInvalid);
    assert!(fake.requests()[skip..].iter().all(|r| r.method == "GET"));
}

#[test]
fn no_token_or_secret_in_output_state_or_backups() {
    let (fake, dir, bundle) = set_up(&all_but_last());
    fake.state().site.version_override = Some("x".into());
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::SmokeFailed);
    let secrets = [
        GOOD.to_string(),
        secret(&fake, "WEBHOOK_KEY").unwrap(),
        secret(&fake, "TURNSTILE_SECRET").unwrap(),
        "sessionJWT".into(),
        "completionJWT".into(),
    ];
    // Each marker must be one this run really handled, and long enough that random text (a site
    // id, a hash) never holds it by chance: a stale three-letter "s1g" (the signature of a
    // removed export flow) once failed this test when a random site id contained it.
    let sent: Vec<String> = fake
        .requests()
        .iter()
        .map(|q| format!("{} {} {:?} {}", q.path, q.query, q.headers, q.body))
        .collect();
    let sent = sent.join("\n");
    for s in &secrets {
        assert!(
            s.len() >= 10,
            "marker {s:?} is short enough to occur by chance"
        );
    }
    for s in [GOOD, "sessionJWT", "completionJWT"] {
        assert!(
            sent.contains(s),
            "marker {s:?} was never sent: stale, drop it"
        );
    }
    let mut texts = vec![r.out.clone(), r.result.unwrap_err().message];
    texts.push(std::fs::read_to_string(state::path(&dir.0)).unwrap());
    for e in std::fs::read_dir(dir.0.join("backups")).unwrap() {
        texts.push(e.unwrap().file_name().to_string_lossy().into_owned());
    }
    for t in &texts {
        for s in &secrets {
            assert!(!t.contains(s.as_str()), "{s} in {t}");
        }
    }
}

/// Every Vietnamese line comes from a key (no raw `cli.` key, no English fallback).
#[test]
fn vietnamese_output() {
    let (fake, dir, bundle) = set_up(&all_but_last());
    let opts = Options {
        bundle: Some(bundle),
        ..Options::default()
    };
    let r = deploy_with(&fake, &dir, &opts, &migrations::bundled(), &Text::new("vi"));
    ok(&r);
    assert!(!r.out.contains("cli."), "{}", r.out);
    let vi_done = Text::new("vi").t(
        plumblog_i18n::key!("cli.deploy.done"),
        &[("version", V2.into()), ("origin", String::new())],
    );
    assert!(r.out.contains(vi_done.trim_end_matches('.')), "{}", r.out);
    assert!(!r.out.contains("Deployed version"), "{}", r.out);
    eprintln!("{}", r.out);
}

#[test]
fn the_binary_refuses_a_db_restore_without_yes_before_any_call() {
    let dir = TempDir::new();
    dir.write_env(GOOD);
    let out = Command::new(env!("CARGO_BIN_EXE_blog"))
        .args(["--lang", "en", "rollback", "--db", "bm-1"])
        .current_dir(&dir.0)
        .env("PLUMBLOG_CF_API_BASE", "http://127.0.0.1:9")
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("[rollback.db_unconfirmed]") && err.contains("--yes"),
        "{err}"
    );
    // A dev build (tests never bake a bundle hash) deploys only with --build or --bundle.
    let out = Command::new(env!("CARGO_BIN_EXE_blog"))
        .args(["--lang", "en", "deploy"])
        .current_dir(&dir.0)
        .env("PLUMBLOG_CF_API_BASE", "http://127.0.0.1:9")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("[release.dev_build]") && err.contains("--build"),
        "{err}"
    );
    let out = Command::new(env!("CARGO_BIN_EXE_blog"))
        .args(["--lang", "en", "deploy", "--build"])
        .current_dir(&dir.0)
        .env("PLUMBLOG_CF_API_BASE", "http://127.0.0.1:9")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("[deploy.not_set_up]") && err.contains("blog setup"),
        "{err}"
    );
}

#[test]
fn a_second_run_in_the_same_folder_waits_its_turn() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let lock = dir.0.join(deploy::LOCK_FILE);
    let skip = fake.requests().len();
    // Another process holding the lock, as a running blog does.
    let holder = super::HeldLock::start(&dir.0);
    let r = deploy(&fake, &dir, &bundle);
    let roll = rollback(&fake, &dir, &RollbackOptions::default());
    let pid = holder.pid();
    drop(holder);
    assert_eq!(code(&r), Code::DeployLocked);
    let msg = &r.result.as_ref().unwrap_err().message;
    assert!(super::names_holder(msg, pid), "{msg}");
    assert_eq!(code(&roll), Code::DeployLocked);
    assert_eq!(fake.requests().len(), skip, "nothing sent while locked");
    let text = std::fs::read_to_string(&lock).unwrap();
    assert!(
        text.starts_with(&format!("pid={pid}\n")),
        "untouched: {text}"
    );
    // The holder was killed: the OS released its lock, so the next run goes ahead. A
    // pid-only file (before #200) that no process holds is free too: no one deletes it.
    std::fs::write(&lock, "123\n").unwrap();
    ok(&deploy(&fake, &dir, &bundle));
    let text = std::fs::read_to_string(&lock).unwrap();
    assert!(
        text.starts_with(&format!("pid={}\n", std::process::id())),
        "rewritten by the run: {text}"
    );
    assert!(super::lock_is_free(&dir.0), "the run released the lock");
}

#[test]
fn restoring_another_bookmark_keeps_the_failed_marker_unless_told() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let mut migs = migrations::bundled();
    migs.push(Migration {
        name: "9999_broken.sql".into(),
        sql: "CREATE TABLE posts (x);".into(),
    });
    let opts = Options {
        bundle: Some(bundle),
        ..Options::default()
    };
    assert_eq!(
        code(&deploy_with(&fake, &dir, &opts, &migs, &en())),
        Code::MigrationFailed
    );
    let st = load(&dir);
    let failed_bm = st.migrations.failed.clone().unwrap().bookmark;
    let other = st.deploys[0].bookmark.clone().unwrap();
    assert_ne!(other, failed_bm);
    let db = |clear| RollbackOptions {
        db: Some(other.clone()),
        yes: true,
        clear_failed_migration: clear,
        ..RollbackOptions::default()
    };
    let r = rollback(&fake, &dir, &db(false));
    ok(&r);
    assert!(load(&dir).migrations.failed.is_some());
    assert!(
        r.out.contains(&failed_bm) && r.out.contains("--clear-failed-migration"),
        "{}",
        r.out
    );
    // Restored and undo come first: they stay true whatever happens after.
    let restored = r.out.find("Database restored").unwrap();
    let undo = r.out.find("To undo this restore").unwrap();
    let kept = r.out.find("stays recorded").unwrap();
    assert!(restored < undo && undo < kept, "{}", r.out);
    ok(&rollback(&fake, &dir, &db(true)));
    assert!(load(&dir).migrations.failed.is_none());
}

#[test]
fn a_lost_placeholder_reply_still_keeps_rollback_off_the_placeholder() {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    fake.fail_on(
        "PUT /accounts/acc1/workers/scripts/plumblog",
        Failure::DropAfter,
    );
    let first = setup_with(
        &fake,
        &dir,
        &SetupOptions::default(),
        &migrations::bundled(),
        &en(),
    );
    assert!(first.result.is_err());
    assert_eq!(load(&dir).placeholder_version, None, "the reply never came");
    // The re-run adopts the script (its marker was saved before the upload) and records
    // what serves now, never deployed by blog, as the placeholder.
    setup_ok(&setup_with(
        &fake,
        &dir,
        &SetupOptions::default(),
        &migrations::bundled(),
        &en(),
    ));
    assert_eq!(load(&dir).placeholder_version.as_deref(), Some(V1));
    assert_eq!(fake.state().scripts["plumblog"].uploads, 1);
    fake.state().site.script = "plumblog".into();
    let bundle = make_bundle(&dir);
    ok(&deploy(&fake, &dir, &bundle));
    let skip = fake.requests().len();
    assert_eq!(
        code(&rollback(&fake, &dir, &RollbackOptions::default())),
        Code::RollbackPlaceholder
    );
    assert!(
        calls(&fake.requests(), skip)
            .iter()
            .all(|c| c.starts_with("GET"))
    );
    assert_eq!(active(&fake), V2);
}

#[test]
fn an_unrecorded_migration_in_a_deploy_blocks_the_next_one() {
    let (fake, dir, bundle) = set_up(&all_but_last());
    let last = migrations::bundled().pop().unwrap().name;
    fake.fail_body(&format!("\"params\":[\"{last}\"]"), Failure::Status(400));
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::MigrationUnrecorded);
    let st = load(&dir);
    let failed = st.migrations.failed.clone().unwrap();
    assert_eq!(failed.name, last);
    assert_eq!(Some(failed.bookmark), st.migrations.last_bookmark);
    assert_eq!(st.deploys.last().unwrap().outcome, "migration_failed");
    assert!(
        calls(&fake.requests(), 0)
            .iter()
            .all(|c| !c.ends_with("/versions")),
        "no code uploaded"
    );
    let skip = fake.requests().len();
    assert_eq!(
        code(&deploy(&fake, &dir, &bundle)),
        Code::MigrationRestorePending
    );
    let reqs = fake.requests();
    assert_eq!(reqs.len(), skip + 6, "token verify and look-ups only");
    assert!(reqs[skip..].iter().all(|r| r.method == "GET"));
}

/// A site set up with `--domain blog.example.com`; `workers_dev`: the account has a
/// workers.dev subdomain.
pub(super) fn set_up_domain(workers_dev: bool) -> (Fake, TempDir, PathBuf) {
    let mut st = site(ALL);
    if !workers_dev {
        st.subdomain = None;
    }
    let fake = Fake::start(st);
    let dir = TempDir::new();
    let opts = SetupOptions {
        domain: Some("blog.example.com".into()),
        ..SetupOptions::default()
    };
    setup_ok(&setup_with(
        &fake,
        &dir,
        &opts,
        &migrations::bundled(),
        &en(),
    ));
    fake.state().site.script = "plumblog".into();
    let bundle = make_bundle(&dir);
    (fake, dir, bundle)
}

fn smoke_hosts(fake: &Fake, from: usize) -> Vec<String> {
    fake.state().site.hosts[from..].to_vec()
}

#[test]
fn a_new_custom_domain_is_checked_on_workers_dev_and_only_warned_about() {
    let (fake, dir, bundle) = set_up_domain(true);
    fake.state().site.down_hosts = vec!["blog.example.com".into()];
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert_eq!(
        active(&fake),
        V2,
        "no rollback for a certificate still on its way"
    );
    assert!(
        r.out
            .contains("Warning: https://blog.example.com does not serve the new version yet"),
        "{}",
        r.out
    );
    assert_eq!(
        smoke_hosts(&fake, 0),
        [
            "plumblog.steven.workers.dev",
            "plumblog.steven.workers.dev",
            "plumblog.steven.workers.dev",
            "blog.example.com"
        ]
    );
    assert!(!load(&dir).domain_smoke_passed);
    // The certificate arrived: workers.dev decides once more, and the domain passes.
    fake.state().site.down_hosts.clear();
    let n = fake.state().site.hosts.len();
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(
        r.out
            .contains("https://blog.example.com serves the new version too"),
        "{}",
        r.out
    );
    assert_eq!(smoke_hosts(&fake, n)[0], "plumblog.steven.workers.dev");
    assert!(load(&dir).domain_smoke_passed);
    // From now on the domain is the target, and its failure rolls back.
    let n = fake.state().site.hosts.len();
    ok(&deploy(&fake, &dir, &bundle));
    assert!(
        smoke_hosts(&fake, n)
            .iter()
            .all(|h| h == "blog.example.com")
    );
    fake.state().site.down_hosts = vec!["blog.example.com".into()];
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::SmokeFailed);
}

/// The `plain_text` binding `name` of the active version, if set. Tests spell binding names out:
/// `crates/worker/js/entry.mjs` reads them by these literal names.
fn active_binding(fake: &Fake, name: &str) -> Option<String> {
    metadata(fake, &active(fake))["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["name"] == name)
        .map(|b| b["text"].as_str().unwrap().to_string())
}

#[test]
fn a_custom_domain_binds_its_host_and_workers_dev_redirects_only_once_it_served() {
    let (fake, dir, bundle) = set_up_domain(true);
    ok(&deploy(&fake, &dir, &bundle));
    assert!(load(&dir).domain_smoke_passed);
    // Aliases go to the domain from the first version; workers.dev was the smoke target.
    assert_eq!(
        active_binding(&fake, "PLUMBLOG_ORIGIN_HOST").as_deref(),
        Some("blog.example.com")
    );
    assert_eq!(active_binding(&fake, "PLUMBLOG_DEV_NAME"), None);
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(
        active_binding(&fake, "PLUMBLOG_DEV_NAME").as_deref(),
        Some("plumblog")
    );
    // `blog setup --keep-workers-dev`: workers.dev serves the site again from the next version.
    let mut st = load(&dir);
    st.keep_workers_dev = true;
    state::save(&dir.0, &st, &[]).unwrap();
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(active_binding(&fake, "PLUMBLOG_DEV_NAME"), None);
    assert!(active_binding(&fake, "PLUMBLOG_ORIGIN_HOST").is_some());
}

#[test]
fn a_dead_domain_is_recovered_with_keep_workers_dev() {
    let (fake, dir, bundle) = set_up_domain(true);
    ok(&deploy(&fake, &dir, &bundle));
    ok(&deploy(&fake, &dir, &bundle));
    assert!(load(&dir).domain_smoke_passed);
    assert!(active_binding(&fake, "PLUMBLOG_DEV_NAME").is_some());
    // The domain dies: workers.dev redirects to it, and deploys smoke only the domain.
    fake.state().site.down_hosts = vec!["blog.example.com".into()];
    assert_eq!(code(&deploy(&fake, &dir, &bundle)), Code::SmokeFailed);
    // `setup --keep-workers-dev` makes the next deploy check workers.dev again.
    let opts = SetupOptions {
        workers_dev: plumblog_cli::setup::WorkersDev::Keep,
        ..SetupOptions::default()
    };
    setup_ok(&setup_with(
        &fake,
        &dir,
        &opts,
        &migrations::bundled(),
        &en(),
    ));
    assert!(!load(&dir).domain_smoke_passed);
    let n = fake.state().site.hosts.len();
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(smoke_hosts(&fake, n)[0], "plumblog.steven.workers.dev");
    assert_eq!(active_binding(&fake, "PLUMBLOG_DEV_NAME"), None);
    // `--no-keep-workers-dev` only flips the flag.
    let opts = SetupOptions {
        workers_dev: plumblog_cli::setup::WorkersDev::Redirect,
        ..SetupOptions::default()
    };
    setup_ok(&setup_with(
        &fake,
        &dir,
        &opts,
        &migrations::bundled(),
        &en(),
    ));
    assert!(!load(&dir).keep_workers_dev);
}

#[test]
fn a_site_without_a_custom_domain_has_no_redirect_bindings() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(active_binding(&fake, "PLUMBLOG_ORIGIN_HOST"), None);
    assert_eq!(active_binding(&fake, "PLUMBLOG_DEV_NAME"), None);
}

#[test]
fn without_workers_dev_a_new_domain_decides_with_a_warning() {
    let (fake, dir, bundle) = set_up_domain(false);
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(r.out.contains("certificate may need a moment"), "{}", r.out);
    assert!(
        smoke_hosts(&fake, 0)
            .iter()
            .all(|h| h == "blog.example.com")
    );
    assert!(load(&dir).domain_smoke_passed);
    // A domain that never answers: the 60 s bound, then the previous version again.
    let (fake, dir, bundle) = set_up_domain(false);
    fake.state().site.down_hosts = vec!["blog.example.com".into()];
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::SmokeFailed);
    assert!(r.out.contains("certificate may need a moment"), "{}", r.out);
    assert!(
        r.clock < deploy::SMOKE_BUDGET + Duration::from_secs(5),
        "{:?}",
        r.clock
    );
    assert_eq!(active(&fake), P);
    assert!(!load(&dir).domain_smoke_passed);
}

#[test]
fn rollback_to_a_version_older_than_the_database_needs_allow_older() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(
        load(&dir).deploys[0].bundle_migrations,
        Some(migrations::bundled().into_iter().map(|m| m.name).collect())
    );
    let mut migs = migrations::bundled();
    migs.push(Migration {
        name: "0099_extra.sql".into(),
        sql: "CREATE TABLE extra (x INTEGER);".into(),
    });
    let opts = Options {
        bundle: Some(bundle.clone()),
        ..Options::default()
    };
    ok(&deploy_with(&fake, &dir, &opts, &migs, &en()));
    assert_eq!(active(&fake), V3);
    let to = |v: &str, allow| RollbackOptions {
        to: Some(v.into()),
        allow_older: allow,
        ..RollbackOptions::default()
    };
    let skip = fake.requests().len();
    for r in [
        rollback(&fake, &dir, &to(V2, false)),
        rollback(&fake, &dir, &RollbackOptions::default()),
    ] {
        assert_eq!(code(&r), Code::RollbackOlder);
        let msg = r.result.unwrap_err().message;
        assert!(
            msg.contains("0099_extra.sql") && msg.contains("--allow-older"),
            "{msg}"
        );
    }
    assert!(
        calls(&fake.requests(), skip)
            .iter()
            .all(|c| c.starts_with("GET"))
    );
    assert_eq!(active(&fake), V3);
    let r = rollback(&fake, &dir, &to(V2, true));
    ok(&r);
    assert!(
        r.out.contains("Warning") && r.out.contains("0099_extra.sql"),
        "{}",
        r.out
    );
    assert_eq!(active(&fake), V2);

    // A version blog did not deploy: its migrations are unknown.
    {
        let mut st = fake.state();
        st.versions.push(crate::fake_cf::Version {
            id: "by-hand".into(),
            metadata: json!({"bindings": [{"type": "d1", "name": "DB", "id": "db-1"}]}),
            modules: vec![],
        });
        st.scripts
            .get_mut("plumblog")
            .unwrap()
            .versions
            .push("by-hand".into());
    }
    let r = rollback(&fake, &dir, &to("by-hand", false));
    assert_eq!(code(&r), Code::RollbackOlder);
    assert!(r.result.unwrap_err().message.contains("no record"));
    assert_eq!(active(&fake), V2);
    ok(&rollback(&fake, &dir, &to("by-hand", true)));
    assert_eq!(active(&fake), "by-hand");
}

#[test]
fn versions_made_by_secret_changes_are_placeholders_too() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    // Setup's upload, then one version per secret, the last one serving.
    assert_eq!(
        fake.state().scripts["plumblog"].versions,
        [
            V1,
            "00000000-0000-4000-9000-000000000001",
            "00000000-0000-4000-9000-000000000002",
            P
        ]
    );
    assert_eq!(active(&fake), P);
    assert_eq!(load(&dir).placeholder_version.as_deref(), Some(V1));
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(load(&dir).deploys[0].previous.as_deref(), Some(P));
    // The previous version is the placeholder's code with a secret: refused, nothing sent.
    let skip = fake.requests().len();
    let r = rollback(&fake, &dir, &RollbackOptions::default());
    assert_eq!(code(&r), Code::RollbackPlaceholder);
    assert!(
        calls(&fake.requests(), skip)
            .iter()
            .all(|c| c.starts_with("GET"))
    );
    for v in [V1, "00000000-0000-4000-9000-000000000001", P] {
        let to = RollbackOptions {
            to: Some(v.into()),
            ..RollbackOptions::default()
        };
        assert_eq!(
            code(&rollback(&fake, &dir, &to)),
            Code::RollbackPlaceholder,
            "{v}"
        );
    }
    assert_eq!(active(&fake), V2);
    // After a second deploy, rollback goes to the first real version.
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(active(&fake), V3);
    ok(&rollback(&fake, &dir, &RollbackOptions::default()));
    assert_eq!(active(&fake), V2);
}

/// Tags with no sort key (from before migration 0015) or a wrong one (renamed by an older
/// Worker) get the key of their name in the migration step of the next deploy, reported; the
/// deploy after that has nothing to write and says nothing about it.
#[test]
fn deploy_fixes_missing_and_wrong_tag_sort_keys() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.exec(
        "db-1",
        "INSERT INTO tags (slug, name) VALUES ('a', '\u{110}\u{e0} L\u{1ea1}t'), ('b', 'Th\u{1ebb} 10'), ('c', 'Zebra'); \
         INSERT INTO tags (slug, name, sort_key) VALUES ('d', 'Renamed', 'stale');",
    );
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(r.out.contains("Tag sort keys updated: 4"), "{}", r.out);
    let rows = fake.sql("db-1", "SELECT name, sort_key FROM tags ORDER BY id");
    let keys: Vec<(&str, &str)> = rows
        .iter()
        .map(|r| (r["name"].as_str().unwrap(), r["sort_key"].as_str().unwrap()))
        .collect();
    let want = [
        (
            "\u{110}\u{e0} L\u{1ea1}t",
            plumblog_model::sort_key::tag_sort_key("\u{110}\u{e0} L\u{1ea1}t"),
        ),
        (
            "Th\u{1ebb} 10",
            plumblog_model::sort_key::tag_sort_key("Th\u{1ebb} 10"),
        ),
        ("Zebra", plumblog_model::sort_key::tag_sort_key("Zebra")),
        ("Renamed", plumblog_model::sort_key::tag_sort_key("Renamed")),
    ];
    assert_eq!(
        keys,
        want.iter()
            .map(|(n, k)| (*n, k.as_str()))
            .collect::<Vec<_>>()
    );
    let again = deploy(&fake, &dir, &bundle);
    ok(&again);
    assert!(!again.out.contains("Tag sort keys"), "{}", again.out);
}

/// Tags, series and posts of a site from before migration 0016: two published posts in `vi`,
/// one in `en`, a draft and a page, tagged and in series.
const TAXON_SITE: &str = "\
    INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) \
      VALUES (900, 'w', 'w', 'W', 'writer', 0, 0); \
    INSERT INTO tags (id, slug, name) VALUES (1, 'a', 'A'), (2, 'b', 'B'); \
    INSERT INTO series (id, slug, title) VALUES (1, 's', 'S'); \
    INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, \
      title, markdown, html, created_at, updated_at, series_id) VALUES \
      (1, 'post', 1, 'vi', 'p1', 'published', 1, 900, 't', 'm', 'h', 1, 1, 1), \
      (2, 'post', 2, 'vi', 'p2', 'published', 1, 900, 't', 'm', 'h', 1, 1, 1), \
      (3, 'post', 3, 'en', 'p3', 'published', 1, 900, 't', 'm', 'h', 1, 1, NULL), \
      (4, 'post', 4, 'vi', 'p4', 'draft', NULL, 900, 't', 'm', 'h', 1, 1, 1), \
      (5, 'page', 5, 'vi', 'p5', 'published', 1, 900, 't', 'm', 'h', 1, 1, 1); \
    INSERT INTO post_tags (post_id, tag_id) VALUES (1, 1), (1, 2), (2, 1), (3, 1), (4, 1), (5, 1);";

fn taxon_counts(fake: &Fake) -> Vec<String> {
    fake.sql(
        "db-1",
        "SELECT 't' || tag_id || lang || posts AS r FROM tag_counts WHERE posts <> 0 \
         UNION ALL SELECT 's' || series_id || lang || posts FROM series_counts WHERE posts <> 0 \
         ORDER BY 1",
    )
    .iter()
    .map(|r| r["r"].as_str().unwrap().to_owned())
    .collect()
}

/// Migration 0016 backfills the counters of an existing site; later drift (here written by
/// hand) is corrected in the migration step of the next deploy, reported; the deploy after
/// that writes nothing and says nothing about it.
#[test]
fn deploy_backfills_then_corrects_tag_and_series_counts() {
    let before_0016: Vec<Migration> = migrations::bundled()
        .into_iter()
        .filter(|m| m.name.as_str() < "0016")
        .collect();
    let (fake, dir, bundle) = set_up(&before_0016);
    fake.exec("db-1", TAXON_SITE);
    let want = ["s1vi2", "t1en1", "t1vi2", "t2vi1"]
        .map(str::to_owned)
        .to_vec();
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(r.out.contains("0016_taxon_counts.sql"), "{}", r.out);
    assert!(!r.out.contains("post counts corrected"), "{}", r.out);
    assert_eq!(taxon_counts(&fake), want);

    fake.exec(
        "db-1",
        "UPDATE tag_counts SET posts = 7 WHERE tag_id = 1 AND lang = 'vi'; \
         DELETE FROM series_counts; INSERT INTO tag_counts VALUES (2, 'en', 3);",
    );
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(
        r.out
            .contains("Tag and series post counts corrected: 3 rows"),
        "{}",
        r.out
    );
    assert_eq!(taxon_counts(&fake), want);
    let again = deploy(&fake, &dir, &bundle);
    ok(&again);
    assert!(!again.out.contains("post counts"), "{}", again.out);
}

/// A database without the counter triggers (restored from a hand-edited dump) stops the deploy
/// in its migration step, with the names, before any code is uploaded.
#[test]
fn deploy_stops_when_count_triggers_are_missing() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.exec("db-1", "DROP TRIGGER posts_count_update;");
    let skip = fake.requests().len();
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::CountTriggersMissing);
    let e = r.result.as_ref().unwrap_err();
    assert!(e.message.contains("posts_count_update"), "{}", e.message);
    assert!(
        calls(&fake.requests(), skip)
            .iter()
            .all(|c| !c.ends_with("/versions")),
        "no code uploaded"
    );
}

/// Same for the reader listing triggers of migration 0019.
#[test]
fn deploy_stops_when_listing_triggers_are_missing() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.exec("db-1", "DROP TRIGGER listing_row_update;");
    let skip = fake.requests().len();
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::ListingTriggersMissing);
    let e = r.result.as_ref().unwrap_err();
    assert!(e.message.contains("listing_row_update"), "{}", e.message);
    assert!(
        calls(&fake.requests(), skip)
            .iter()
            .all(|c| !c.ends_with("/versions")),
        "no code uploaded"
    );
}

/// Keys under `plugins/on/` in the site's bucket.
pub(crate) fn plugin_markers(fake: &Fake) -> Vec<String> {
    let prefix = format!("{}/plugins/on/", crate::backup::BUCKET);
    let mut keys: Vec<String> = fake
        .state()
        .objects
        .keys()
        .filter_map(|k| k.strip_prefix(&prefix).map(str::to_owned))
        .collect();
    keys.sort();
    keys
}

/// The R2 markers `plugins/on/<id>` (docs/ARCHITECTURE.md, Plugins) follow D1 both ways on
/// every deploy: one for each enabled plugin, and none left for a plugin that is off or gone.
#[test]
fn deploy_reconciles_the_plugin_markers_from_d1() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.exec(
        "db-1",
        "INSERT INTO plugins (id, enabled, updated_at) VALUES ('stats', 1, 1), ('reading-time', 0, 1)",
    );
    for stray in ["reading-time", "gone"] {
        crate::backup::put_object(&fake, &format!("plugins/on/{stray}"), "", None);
    }
    crate::backup::put_object(&fake, "media/aaa/one.png", "ONE", None);
    ok(&deploy(&fake, &dir, &bundle));
    // `embeds` and `lightbox` are on from migrations 0051 and 0055.
    assert_eq!(plugin_markers(&fake), ["embeds", "lightbox", "stats"]);
    assert!(
        fake.state()
            .objects
            .contains_key(&format!("{}/media/aaa/one.png", crate::backup::BUCKET)),
        "only plugins/on/ is touched"
    );
}

/// A marker call that fails never fails the deploy: one plain line says to run it again.
#[test]
fn a_failed_marker_reconcile_is_reported_and_the_deploy_goes_on() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.exec(
        "db-1",
        "INSERT INTO plugins (id, enabled, updated_at) VALUES ('stats', 1, 1)",
    );
    fake.fail_on("/objects/plugins/on/stats", Failure::Status(500));
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(
        r.out
            .contains("Could not update which plugins the site marks as on"),
        "{}",
        r.out
    );
}

/// A put that fails must not stop the delete of a stray marker (the direction that keeps an
/// off plugin from counting): the stray goes, and the failure is still one plain line.
#[test]
fn a_failed_marker_put_still_deletes_a_stray_marker() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.exec(
        "db-1",
        "INSERT INTO plugins (id, enabled, updated_at) VALUES ('reading-time', 1, 1), ('stats', 0, 1)",
    );
    crate::backup::put_object(&fake, "plugins/on/stats", "", None);
    fake.fail_on("/objects/plugins/on/reading-time", Failure::Status(500));
    // `reading-time` is not bundled, so it may have a server part: an owner token and a blog
    // that deploys it keep this test on the markers (no token: tests/deploy/plugins.rs).
    let done = r#"{"parts":[],"skipped":[],"created":false}"#;
    fake.state().site.jobs_deploy = Some((200, done.into()));
    let r = plugins::run(&fake, &dir, &bundle, plugins::env(&fake), false);
    ok(&r);
    assert_eq!(
        plugin_markers(&fake),
        ["embeds", "lightbox"],
        "the stray is gone (embeds and lightbox are on from migrations 0051, 0055)"
    );
    assert!(
        r.out
            .contains("Could not update which plugins the site marks as on"),
        "{}",
        r.out
    );
}

/// More markers than one list page holds (R2 lists at most 1000 a page): every page is read,
/// and a listing that sends a cursor on its last page too ends on `is_truncated`.
#[test]
fn deploy_reconciles_markers_over_more_than_one_list_page() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.exec(
        "db-1",
        "INSERT INTO plugins (id, enabled, updated_at) VALUES ('stats', 1, 1)",
    );
    fake.state().last_list_page = crate::fake_cf::LastPage::WithCursor;
    for i in 0..1001 {
        crate::backup::put_object(&fake, &format!("plugins/on/gone-{i:04}"), "", None);
    }
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(
        !r.out.contains("Could not update which plugins"),
        "{}",
        r.out
    );
    // `embeds` and `lightbox` are on from migrations 0051 and 0055.
    assert_eq!(plugin_markers(&fake), ["embeds", "lightbox", "stats"]);
    let lists = fake
        .requests()
        .iter()
        .filter(|q| {
            q.method == "GET" && q.path.ends_with("/objects") && q.query.contains("prefix=plugins")
        })
        .count();
    assert_eq!(lists, 2, "two pages, then stop");
}

/// Posts from before migration 0017 (`excerpt_auto` NULL) are decided in the migration step of
/// the next deploy, reported; the deploy after that reads no row and says nothing about it.
#[test]
fn deploy_decides_undecided_excerpts() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.exec(
        "db-1",
        "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) \
         VALUES (1, 'u', 'u', 'U', 'owner', 0, 0); \
         INSERT INTO posts (kind, translation_group, lang, slug, status, author_id, title, \
         markdown, html, excerpt, created_at, updated_at) VALUES \
         ('post', 1, 'en', 'a', 'draft', 1, 't', 'Plain body.', 'h', 'Plain body.', 0, 0), \
         ('post', 2, 'en', 'b', 'draft', 1, 't', 'Plain body.', 'h', 'Written by hand.', 0, 0);",
    );
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert!(
        r.out
            .contains("Post excerpts marked as written or automatic: 2"),
        "{}",
        r.out
    );
    let rows = fake.sql("db-1", "SELECT slug, excerpt_auto FROM posts ORDER BY id");
    let got: Vec<(&str, i64)> = rows
        .iter()
        .map(|r| {
            (
                r["slug"].as_str().unwrap(),
                r["excerpt_auto"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(got, [("a", 1), ("b", 0)]);
    let again = deploy(&fake, &dir, &bundle);
    ok(&again);
    assert!(!again.out.contains("Post excerpts"), "{}", again.out);
}

#[test]
fn a_deploy_keeps_the_limit_key_the_worker_reads() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    let before = secret(&fake, "LIMIT_KEY").expect("setup made LIMIT_KEY");
    assert_eq!(before.len(), 64);
    ok(&deploy(&fake, &dir, &bundle));
    // Not listed among the inherited bindings: carried over by keep_bindings, as every secret
    // not named in the upload is, and not replaced.
    assert_eq!(secret(&fake, "LIMIT_KEY").as_deref(), Some(&*before));
    let version = fake
        .requests()
        .into_iter()
        .rev()
        .find(|r| r.path.ends_with("/versions") && r.method == "POST")
        .unwrap();
    assert!(
        version.body.contains("secret_text"),
        "keep_bindings names secrets"
    );
    assert!(
        !version.body.contains(&before),
        "the secret never travels in an upload"
    );
}

mod plan;

#[test]
fn an_injected_bot_script_is_warned_about_and_the_beacon_line_stays_away() {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    fake.state().site.jsd = true;
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    assert_eq!(r.out.matches("(deploy.bot_script)").count(), 1, "{}", r.out);
    assert!(!r.out.contains("deploy.analytics_beacon"), "{}", r.out);
}
