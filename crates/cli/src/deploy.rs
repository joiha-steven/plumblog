//! `blog deploy` and `blog rollback` (issue #7): the REST calls wrangler's `deploy` and
//! `d1 time-travel restore` make, in the order docs/ARCHITECTURE.md (Site-specific state)
//! gives, with a deploy record in `site.local.toml` written before each step changes anything.
//!
//! Request shapes not spelled out in the API docs come from wrangler 4.160.0
//! (`wrangler-dist/cli.js`), named at each call.

use crate::bundle::{self, Bundle, Part};
use crate::cloudflare::{ApiError, ApiErrorKind, ApiToken, Call, Client, Endpoint, token};
use crate::setup::{self, Context, Failure, Run, printable, same_or_mismatch, state_failure};
use crate::smoke_theme::ThemeWant;
use crate::state::{self, DeployRecord, RollbackRecord, SiteState, ThemeRecord, push_capped};
use crate::text::{Code, Text};
use crate::theme::store;
use crate::{d1::Database, migrations};
use plumblog_i18n::key;
use plumblog_model::RequestId;
use plumblog_syslog::{Event, EventKind};
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

pub(crate) mod jobs;
mod plugins;
mod rollback;
mod smoke;
mod stages;
mod theme;
mod upload;
pub use self::rollback::rollback;
use self::rollback::version_bindings;
pub(crate) use self::rollback::{CURRENT_OUTCOMES, refuse_placeholder, rollback_to};
use self::smoke::{Seen, smoke, smoke_once, smoke_url, warn_beacon};
pub(crate) use self::stages::{Targets, at_ms, log_events, request_id, targets};
use self::stages::{check_domain, check_not_older, cron, log_run, settle, ship, switch};
use self::theme::carry_theme;
pub(crate) use self::theme::{attach_theme, theme_binding, theme_unwritable};
pub(crate) use self::upload::active_version;
pub use self::upload::ratelimit_namespace;
use self::upload::{deploy_version, upload_assets, upload_version};
#[cfg(test)]
use self::upload::{ratelimit_refused, uploaded_theme_tag};

/// The Workers runtime date every upload uses; tools/wrangler.dev.toml has the same (a test
/// checks).
pub const COMPATIBILITY_DATE: &str = "2026-11-01";
/// The one cron trigger (docs/ARCHITECTURE.md Platform, tools/wrangler.dev.toml; a test
/// checks both).
pub const CRON: &str = "*/10 * * * *";
/// Sent by the Worker on `/healthz` with the running version's id (crates/worker lib.rs).
pub const VERSION_HEADER: &str = "x-plumblog-version";
/// The version metadata binding the Worker reads its id from.
pub const VERSION_BINDING: &str = "CF_VERSION_METADATA";
/// Plain-text binding naming the active pushed theme (crates/worker `theme_runtime`).
pub const THEME_BINDING: &str = "PLUMBLOG_THEME";
/// `x-plumblog-theme` of the pushed theme, for the Worker's JS cache fast path.
pub const THEME_TAG_BINDING: &str = "PLUMBLOG_THEME_TAG";
/// Test-only smoke target instead of the site's origin; loopback only, like the API base.
/// Requests go to `<base>/<host><path>`, so a test server tells the hosts apart.
pub const SMOKE_BASE_ENV: &str = "PLUMBLOG_SMOKE_BASE";
/// Where `blog deploy` builds the bundle in the repo.
pub const BUILD_DIR: &str = "target/deploy-bundle";
/// The build script, relative to the repo root.
pub const BUILD_SCRIPT: &str = "scripts/build-bundle";
/// Exports, relative to the site folder; git-ignored.
pub const BACKUP_DIR: &str = "backups";
/// The whole smoke check, retries included: a fresh workers.dev route can take a moment.
pub const SMOKE_BUDGET: Duration = Duration::from_secs(60);
/// Set by the Worker's JS entry (`crates/worker/js/entry.mjs`) on what it serves itself.
const ENTRY_HEADER: &str = "x-plumblog-entry";
/// Extra `/` requests looking for a JS cache hit after the main check passed.
const HIT_PROBES: usize = 4;
const SMOKE_FIRST_WAIT: Duration = Duration::from_secs(1);
const SMOKE_MAX_WAIT: Duration = Duration::from_secs(15);
const SMOKE_CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// wrangler `versions upload` / `deploy` keep secrets with `keepSecrets: true`, sent as
/// `keep_bindings: ["secret_text", "secret_key"]` (`createWorkerUploadForm`): secret bindings
/// absent from the metadata are inherited from the previous version. `send_email` too: the owner
/// adds the Email binding by hand (docs/architecture/mail.md), and a binding by type is kept only
/// if the live version has one, so a deploy never adds it to a site that did not.
const KEEP_BINDINGS: &[&str] = &["secret_text", "secret_key", "send_email"];

/// Time, so tests can run a 60 s smoke budget without waiting.
pub trait Clock {
    /// Time since an arbitrary start.
    fn elapsed(&self) -> Duration;
    fn sleep(&self, d: Duration);
}

pub struct RealClock(Instant);

impl RealClock {
    #[must_use]
    pub fn new() -> Self {
        Self(Instant::now())
    }
}

impl Default for RealClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for RealClock {
    fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }
    fn sleep(&self, d: Duration) {
        std::thread::sleep(d);
    }
}

/// What the owner asked for.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Export the database even with no pending migration.
    pub export: bool,
    /// A release bundle folder (`--bundle`).
    pub bundle: Option<PathBuf>,
    /// Build the bundle in the repo (`--build`, for contributors).
    pub build: bool,
    /// The release this binary was made for (default when neither of the above): downloaded,
    /// checked against the baked hash and cached. `None` in a dev build.
    pub release: Option<crate::release::Release>,
    /// Deploy a bundle that lacks migrations the database already has.
    pub allow_older: bool,
    /// What happens to the serving version's pushed theme.
    pub theme: ThemeCarry,
}

/// `blog deploy`'s choice for the pushed theme the site serves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThemeCarry {
    /// Upload it again with the new version (refuse if it cannot be recovered).
    #[default]
    Keep,
    /// `--theme-default`: the new version uses the embedded default theme.
    Drop,
}

/// `blog rollback`.
#[derive(Clone, Debug, Default)]
pub struct RollbackOptions {
    pub to: Option<String>,
    pub db: Option<String>,
    pub yes: bool,
    /// With `--db`: forget the recorded failed migration although `db` is not its bookmark.
    pub clear_failed_migration: bool,
    /// Go back to a version that lacks migrations the database ran, or whose migrations are
    /// unknown (not deployed by `blog` from this folder).
    pub allow_older: bool,
}

/// What deploy needs besides the API and the setup context.
pub struct Runtime<'a> {
    pub clock: &'a dyn Clock,
    /// [`SMOKE_BASE_ENV`], if set.
    pub smoke_base: Option<String>,
    /// [`SMOKE_BUDGET`] outside tests.
    pub smoke_budget: Duration,
    /// The owner token and API address `blog deploy` uses for the plugin Worker, last.
    pub site: crate::theme::install::Env,
}

/// `2026-11-28T10:15:00Z` and `20261128T101500Z` for Unix milliseconds.
#[must_use]
pub fn utc(ms: i64) -> (String, String) {
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (hour, min, sec) = (rem / 3600, rem % 3600 / 60, rem % 60);
    // Howard Hinnant's civil_from_days.
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let doe = shifted.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (
        format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}Z"),
        format!("{year:04}{month:02}{day:02}T{hour:02}{min:02}{sec:02}Z"),
    )
}

fn malformed(endpoint: Endpoint, detail: &str) -> ApiError {
    ApiError {
        kind: ApiErrorKind::Malformed,
        endpoint: Some(endpoint),
        status: None,
        errors: Vec::new(),
        detail: detail.to_string(),
        tries: 1,
    }
}

pub(crate) fn str_at<'v>(v: &'v Value, key: &str) -> Option<&'v str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// The site as `blog setup` left it.
pub(crate) struct Site {
    pub(crate) account: String,
    pub(crate) worker: String,
    pub(crate) origin: String,
    pub(crate) db_name: String,
    pub(crate) db_id: String,
    pub(crate) bucket: String,
    pub(crate) turnstile: bool,
    /// Custom domain host, if any.
    pub(crate) domain: Option<String>,
}

pub(crate) fn site(state: Option<&SiteState>, cx: &Context) -> Result<Site, Failure> {
    let not_set_up = || {
        Failure::new(
            Code::NotSetUp,
            cx.text,
            key!("cli.error.not_set_up"),
            &[("path", state::path(cx.dir).display().to_string())],
        )
    };
    let st = state.ok_or_else(not_set_up)?;
    let (Some(account), Some(worker), Some(origin), Some(d1), Some(r2)) =
        (&st.account_id, &st.worker, &st.origin, &st.d1, &st.r2)
    else {
        return Err(not_set_up());
    };
    Ok(Site {
        account: account.clone(),
        worker: worker.clone(),
        origin: origin.clone(),
        db_name: d1.name.clone(),
        db_id: d1.id.clone(),
        bucket: r2.bucket.clone(),
        turnstile: st.turnstile_site_key.is_some(),
        domain: st.domain.clone(),
    })
}

/// Loads the state, verifies the token and checks the account is the site's.
pub(crate) fn start(
    client: &mut Client,
    account_id: Option<&str>,
    cx: &Context,
) -> Result<(SiteState, Site), Failure> {
    let saved = state::load(cx.dir).map_err(|e| state_failure(&e, cx.text))?;
    let site = site(saved.as_ref(), cx)?;
    let st = saved.unwrap_or_default();
    let verified = token::verify(client, account_id.or(Some(site.account.as_str())))
        .map_err(|e| Failure::token(&e, cx.text))?;
    same_or_mismatch(
        Some(&site.account),
        Some(&verified.account.id),
        token::ACCOUNT_VAR,
        cx,
    )?;
    Ok((st, site))
}

fn restore_pending(st: &SiteState, cx: &Context) -> Result<(), Failure> {
    if let Some(f) = &st.migrations.failed {
        let restore = setup::ROLLBACK_COMMAND.replace("{bookmark}", &f.bookmark);
        return Err(Failure::new(
            Code::MigrationRestorePending,
            cx.text,
            key!("cli.error.migration_restore_pending"),
            &[
                ("name", f.name.clone()),
                ("bookmark", f.bookmark.clone()),
                ("restore", restore),
                ("path", state::path(cx.dir).display().to_string()),
            ],
        ));
    }
    Ok(())
}

/// A dev build has no release to download: it deploys only what the owner names.
pub(crate) fn check_source(opts: &Options, text: &Text) -> Result<(), Failure> {
    if opts.bundle.is_none() && !opts.build && opts.release.is_none() {
        return Err(Failure::new(
            Code::ReleaseDevBuild,
            text,
            key!("cli.error.release_dev_build"),
            &[("page", crate::release::fetch::RELEASES_PAGE.into())],
        ));
    }
    Ok(())
}

/// The bundle: `--bundle`, else built in the repo with [`BUILD_SCRIPT`] (`--build`), else
/// this binary's release bundle.
pub(crate) fn bundle(run: &mut Run, opts: &Options) -> Result<(PathBuf, Bundle), Failure> {
    let text = run.cx.text;
    let dir = if let Some(b) = &opts.bundle {
        b.clone()
    } else if let (false, Some(r)) = (opts.build, &opts.release) {
        crate::release::bundle(r, run)?
    } else {
        let script = run.cx.dir.join(BUILD_SCRIPT);
        if !script.is_file() {
            return Err(Failure::new(
                Code::BundleMissing,
                text,
                key!("cli.error.bundle_missing"),
                &[],
            ));
        }
        run.line(
            key!("cli.deploy.building"),
            &[("command", format!("{BUILD_SCRIPT} {BUILD_DIR}"))],
        );
        let status = Command::new(&script)
            .arg(BUILD_DIR)
            .current_dir(run.cx.dir)
            .status();
        let failed = match status {
            Ok(s) if s.success() => None,
            Ok(s) => Some(s.to_string()),
            Err(e) => Some(e.to_string()),
        };
        if let Some(detail) = failed {
            return Err(Failure::new(
                Code::BuildFailed,
                text,
                key!("cli.error.build_failed"),
                &[("detail", detail)],
            ));
        }
        run.cx.dir.join(BUILD_DIR)
    };
    let b = bundle::load(&dir).map_err(|e| {
        let (code, k) = if e.symlink {
            (Code::BundleSymlink, key!("cli.error.bundle_symlink"))
        } else {
            (Code::BundleInvalid, key!("cli.error.bundle_invalid"))
        };
        Failure::new(code, text, k, &[("path", e.path), ("reason", e.reason)])
    })?;
    run.line(
        key!("cli.deploy.bundle"),
        &[
            ("dir", dir.display().to_string()),
            ("modules", b.modules.len().to_string()),
            ("assets", b.assets.len().to_string()),
        ],
    );
    Ok((dir, b))
}

/// Replaces this run's deploy record (the newest one with its time, pushed by [`run`]) in
/// the file as it is now, and saves.
fn put_record(run: &mut Run, rec: &DeployRecord) -> Result<(), Failure> {
    run.update(
        |s| match s.deploys.iter_mut().rev().find(|d| d.at == rec.at) {
            Some(mine) => *mine = rec.clone(),
            None => push_capped(&mut s.deploys, rec.clone()),
        },
    )
}

pub use crate::lock::LOCK_FILE;
pub(crate) use crate::lock::Lock;

/// What the export is for: only the wording of its failures differs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    Deploy,
    Backup,
}

/// No token, ever: these go to the site and to presigned URLs. One agent per setting for the
/// whole run, so keep-alive connections are reused: a new socket per call exhausts the
/// ephemeral ports on Windows (`TIME_WAIT`) on a big site.
pub(crate) fn plain_agent(local: bool, timeout: Duration, redirects: u32) -> ureq::Agent {
    type Key = (bool, Duration, u32);
    static AGENTS: Mutex<Vec<(Key, ureq::Agent)>> = Mutex::new(Vec::new());
    let key: Key = (local, timeout, redirects);
    let mut agents = AGENTS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, a)) = agents.iter().find(|(k, _)| *k == key) {
        return a.clone();
    }
    let mut config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(redirects)
        .timeout_global(Some(timeout))
        .user_agent(concat!("plumblog-cli/", env!("CARGO_PKG_VERSION")))
        .https_only(!local);
    if local {
        config = config.proxy(None);
    }
    let agent: ureq::Agent = config.build().into();
    agents.push((key, agent.clone()));
    agent
}

/// Everything after the deploy record exists. Sets `rec.outcome` on every path.
fn steps(
    run: &mut Run,
    site: &Site,
    db: &Database,
    b: &Bundle,
    rec: &mut DeployRecord,
    flow: &Flow,
) -> Result<(), Failure> {
    if flow.pending || flow.export {
        let mark = rec.bookmark.clone().unwrap_or_default();
        rec.export = Some(crate::dump::export(
            run,
            site,
            db,
            &mark,
            &flow.stamp,
            BACKUP_DIR,
            Purpose::Deploy,
        )?);
        put_record(run, rec)?;
    }
    // Migrations; a failure stops before any code is uploaded.
    let migrated = setup::apply_migrations(run, db, false);
    rec.migrations = run
        .state
        .migrations
        .applied
        .iter()
        .filter(|m| !flow.before.contains(m))
        .cloned()
        .collect();
    migrated.inspect_err(|_| rec.outcome = "migration_failed".into())?;
    put_record(run, rec)?;
    crate::generated_keys::for_deploy(run, &site.worker, db)?;
    crate::markers::reconcile_with(run, site, &flow.plugins_on);
    release(run, site, b, rec, flow)?;
    // After the site is switched, so the hint is the last thing the owner reads.
    crate::rerender::hint(run, db);
    Ok(())
}

/// Upload, switch, smoke check (rolling back on failure), cron: what every new version goes
/// through, from `blog deploy` and `blog theme push` alike.
pub(crate) fn release(
    run: &mut Run,
    site: &Site,
    b: &Bundle,
    rec: &mut DeployRecord,
    flow: &Flow,
) -> Result<(), Failure> {
    let stats = flow
        .plugins_on
        .iter()
        .any(|p| p == plumblog_model::STATS_PLUGIN);
    let optional = upload::Optional {
        stats,
        jobs: flow.jobs != PluginWorker::BindOnly,
        quiet_logs: flow.jobs == PluginWorker::MakeQuiet,
    };
    let (version, previous, plan) = ship(run, site, b, rec, optional)?;
    // Before the switch: the new version reads the plan from its first request.
    let client = run.client;
    let db = Database::new(client, site.db_id.clone());
    crate::plan::record(run, &db, &plan);
    switch(run, site, rec, &version)?;
    // The theme on record is the one this version must serve: a push's, the one a deploy
    // carries, or none (the default).
    let theme = rec.theme.clone();
    let active = crate::smoke_theme::active(run, site);
    let want = ThemeWant::of(theme.as_ref(), &active);
    let smoked = smoke(run, &flow.targets, &version, want, flow.rt);
    let beacon = matches!(smoked, Ok(true));
    let pooled = theme.as_ref().is_some_and(|t| {
        store::load(run.cx.dir, &t.name, &t.hash)
            .is_ok_and(|b| b.doc.api > plumblog_render::THEME_API)
    });
    settle(
        run,
        site,
        rec,
        smoked.map(drop),
        &version,
        &previous,
        pooled,
    )?;
    crate::smoke_theme::warn_fallback(run, &active);
    let on_domain = check_domain(run, &flow.targets, &version, want, flow.rt)?;
    cron(run, site, rec)?;
    if beacon || on_domain {
        warn_beacon(run, &db);
    }
    run.line(
        key!("cli.deploy.done"),
        &[("version", version), ("origin", site.origin.clone())],
    );
    Ok(())
}

/// What [`steps`] needs beyond the run.
pub(crate) struct Flow<'a> {
    pub(crate) rt: &'a Runtime<'a>,
    pub(crate) targets: Targets,
    pub(crate) stamp: String,
    pub(crate) before: Vec<String>,
    pub(crate) pending: bool,
    pub(crate) export: bool,
    /// Plugins enabled in D1, read once before anything changed ([`Ready::plugins_on`]).
    pub(crate) plugins_on: Vec<String>,
    /// What happens to the plugin Worker before the new version.
    pub(crate) jobs: PluginWorker,
}

/// `blog deploy` makes the plugin Worker and its D1 when missing; `blog theme push` only binds
/// one that exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PluginWorker {
    BindOnly,
    Make,
    /// Anonymity mode was on before this run ([`crate::anonymity::on`]): one made now keeps no
    /// log from its first request.
    MakeQuiet,
}

/// What a new version is made from, read once the folder is locked.
pub(crate) struct Ready<'r> {
    pub(crate) site: Site,
    pub(crate) db: Database<'r>,
    pub(crate) b: Bundle,
    /// Migrations the database recorded before this run.
    pub(crate) before: Vec<String>,
    /// The bundle has migrations the database has not run.
    pub(crate) pending: bool,
    /// Plugins enabled in D1: they decide the `STATS` binding and the R2 plugin markers.
    pub(crate) plugins_on: Vec<String>,
}

/// The part `blog deploy` and `blog theme push` share before anything changes: lock, token,
/// state, the bundle, and the guards on the database's migrations. Then `body`.
pub(crate) fn prepared(
    client: &mut Client,
    account_id: Option<&str>,
    opts: &Options,
    cx: &Context,
    rt: &Runtime,
    out: &mut dyn Write,
    body: &mut dyn FnMut(&mut Run, Ready) -> Result<(), Failure>,
) -> Result<(), Failure> {
    check_source(opts, cx.text)?;
    let _lock = Lock::take(cx)?;
    let (st, site) = start(client, account_id, cx)?;
    let client: &Client = client;
    let mut first = Run {
        client,
        cx,
        out,
        state: st,
        secrets: Vec::new(),
    };
    crate::restore::remind_reset(&mut first);
    restore_pending(&first.state, cx)?;
    // Refuses a bad test override before anything is built.
    smoke_url(&site.origin, rt, cx.text)?;
    let (_, b) = bundle(&mut first, opts)?;
    // The migrations come with the code they belong to.
    let bcx = Context {
        dir: cx.dir,
        migrations: &b.migrations,
        now_ms: cx.now_ms,
        text: cx.text,
    };
    let Run { out, state, .. } = first;
    let mut run = Run {
        client,
        cx: &bcx,
        out,
        state,
        secrets: Vec::new(),
    };
    let db = Database::new(client, site.db_id.clone());
    migrations::check_ours(&db).map_err(|e| setup::migration_error(&run, e))?;
    let before = migrations::recorded(&db).map_err(|e| run.api(&e))?;
    check_not_older(&run, &b, &before, opts.allow_older)?;
    let pending = b.migrations.iter().any(|m| !before.contains(&m.name));
    let plugins_on = plugins_on(&run, &db, &before)?;
    let b = b.clone();
    body(
        &mut run,
        Ready {
            site,
            db,
            b,
            before,
            pending,
            plugins_on,
        },
    )
}

/// The enabled plugins, read before anything changes. A new version binds `STATS` only while
/// the stats plugin is on, so a failed read stops the run: shipping without the binding would
/// silently stop a live site's counting. A database with no migration run has no plugins
/// table, so nothing is on.
fn plugins_on(run: &Run, db: &Database, before: &[String]) -> Result<Vec<String>, Failure> {
    if before.is_empty() {
        return Ok(Vec::new());
    }
    crate::markers::enabled(db).map_err(|e| {
        Failure::new(
            Code::PluginsUnreadable,
            run.cx.text,
            key!("cli.error.plugins_unreadable"),
            &[("error", e.message(run.cx.text))],
        )
    })
}

/// The record's final outcome, saved, and the system log rows; `result` is the run's.
pub(crate) fn finish(
    run: &mut Run,
    db: &Database,
    rec: &mut DeployRecord,
    result: Result<(), Failure>,
) -> Result<(), Failure> {
    if result.is_err() && rec.outcome == "started" {
        rec.outcome = "failed".into();
    }
    let saved = put_record(run, rec);
    log_run(run, db, rec);
    result?;
    saved
}

/// `blog deploy`. Progress goes to `out` as each step finishes.
///
/// # Errors
/// [`Failure`] with a stable code; the deploy record in `site.local.toml` says how far it
/// got.
pub fn run(
    client: &mut Client,
    account_id: Option<&str>,
    opts: &Options,
    cx: &Context,
    rt: &Runtime,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    prepared(client, account_id, opts, cx, rt, out, &mut |run, r| {
        let Ready {
            site,
            db,
            mut b,
            before,
            pending,
            plugins_on,
        } = r;
        // Read before anything changes, like the plugins: a deploy that cannot tell must not
        // leave a site in anonymity mode with its logs and workers.dev on.
        let anonymous = !before.is_empty()
            && crate::anonymity::on(&db).map_err(|e| {
                Failure::new(
                    Code::AnonymityUnreadable,
                    run.cx.text,
                    key!("cli.error.anonymity_unreadable"),
                    &[("error", e.message(run.cx.text))],
                )
            })?;
        let targets = targets(run, &site, rt)?;

        // Backup, recorded before anything changes.
        let (at, stamp) = utc(cx.now_ms);
        let mut rec = DeployRecord {
            at,
            outcome: "started".into(),
            bundle_migrations: Some(b.migrations.iter().map(|m| m.name.clone()).collect()),
            release: Some(crate::release::VERSION.into()),
            ..DeployRecord::default()
        };
        let mark = migrations::bookmark(&db, run.client).map_err(|e| run.api(&e))?;
        rec.bookmark = Some(mark.clone());
        run.update(|s| push_capped(&mut s.deploys, rec.clone()))?;
        run.line(key!("cli.deploy.bookmark"), &[("bookmark", mark)]);
        let flow = Flow {
            rt,
            targets,
            stamp,
            before,
            pending,
            export: opts.export,
            plugins_on,
            jobs: if anonymous {
                PluginWorker::MakeQuiet
            } else {
                PluginWorker::Make
            },
        };
        // Every version uploads all its static files: the pushed theme must come along,
        // found before the database or anything on Cloudflare changes.
        let result = carry_theme(run, &site, &flow.targets.main, opts.theme, rt)
            .and_then(|t| t.map(|t| attach_theme(run, &mut b, &t)).transpose())
            .and_then(|theme| {
                rec.theme = theme;
                put_record(run, &rec)?;
                steps(run, &site, &db, &b, &mut rec, &flow)
            })
            // After the checks: workers.dev goes only once the domain has served this
            // version. The deploy stands either way; a failure here fails the command.
            .and_then(|()| {
                if anonymous {
                    crate::anonymity::enforce(run, &site)
                } else {
                    Ok(())
                }
            });
        finish(run, &db, &mut rec, result)?;
        // Only `blog deploy`, once the deploy stands and is recorded: `blog theme push` shares
        // `release` and never makes parts. A failure here fails the command, nothing rolled back.
        plugins::deploy(run, &site, &rt.site, &flow.plugins_on)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Separate calls (smoke, theme fetch, each restore upload) share one pool, so many
    /// calls make few sockets (#383: a socket per call ran Windows out of ports).
    #[test]
    fn plain_agent_calls_reuse_one_connection() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let accepted = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&accepted);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                count.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(&stream);
                    loop {
                        let mut line = String::new();
                        // Skip the request head, then answer; ends when the client closes.
                        loop {
                            line.clear();
                            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                                return;
                            }
                            if line == "\r\n" {
                                break;
                            }
                        }
                        let _ = (&stream).write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: keep-alive\r\n\r\nok",
                        );
                    }
                });
            }
        });
        for _ in 0..30 {
            let mut resp = plain_agent(true, Duration::from_secs(10), 3)
                .get(&url)
                .call()
                .unwrap();
            assert_eq!(resp.body_mut().read_to_string().unwrap(), "ok");
        }
        assert_eq!(accepted.load(Ordering::SeqCst), 1);
    }

    fn refusal(kind: ApiErrorKind, status: u16, message: &str) -> ApiError {
        ApiError {
            kind,
            endpoint: Some(Endpoint::VersionUpload),
            status: Some(status),
            errors: vec![crate::cloudflare::CloudflareMessage {
                code: 10021,
                message: message.into(),
            }],
            detail: String::new(),
            tries: 1,
        }
    }

    /// Only a 4xx about the ratelimit bindings is retried without them.
    #[test]
    fn only_a_ratelimit_refusal_is_retried() {
        let http = ApiErrorKind::Http;
        let name = plumblog_model::api::SEARCH_LIMIT_BINDING;
        for yes in [
            "Unknown binding type 'ratelimit'",
            "Rate Limit bindings are not available on your plan",
            &format!("binding {name} is invalid"),
        ] {
            assert!(ratelimit_refused(&refusal(http, 400, yes)), "{yes}");
        }
        for (kind, status, msg) in [
            (http, 400, "binding WEBHOOK_KEY could not be inherited"),
            (http, 429, "rate limit exceeded"),
            (http, 500, "ratelimit backend unavailable"),
            (ApiErrorKind::InvalidToken, 401, "ratelimit"),
            (ApiErrorKind::MissingPermission(None), 403, "ratelimit"),
            (ApiErrorKind::Network, 400, "ratelimit"),
        ] {
            assert!(
                !ratelimit_refused(&refusal(kind, status, msg)),
                "{status} {msg}"
            );
        }
    }

    /// Stable per (site, binding), different across both, always a positive i32 as text.
    #[test]
    fn ratelimit_namespaces_are_stable_distinct_and_in_range() {
        let a = ratelimit_namespace("marker-a", "SEARCH_LIMIT");
        assert_eq!(a, ratelimit_namespace("marker-a", "SEARCH_LIMIT"));
        assert_ne!(a, ratelimit_namespace("marker-a", "WRITE_LIMIT"));
        assert_ne!(a, ratelimit_namespace("marker-b", "SEARCH_LIMIT"));
        // The separator keeps ("ab", "C") apart from ("a", "bC").
        assert_ne!(
            ratelimit_namespace("ab", "C"),
            ratelimit_namespace("a", "bC")
        );
        for i in 0..2000 {
            let n: i64 = ratelimit_namespace(&format!("m{i}"), "WRITE_LIMIT")
                .parse()
                .unwrap();
            assert!((1..=i64::from(i32::MAX)).contains(&n), "{n}");
        }
    }

    /// The tag follows the uploaded `theme.json`, whatever a record says; a file changed after
    /// listing, or a missing one, is refused.
    #[test]
    fn theme_tag_comes_from_the_uploaded_bytes() {
        let dir = std::env::temp_dir().join(format!("plumblog-tag-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let text = Text::new("en");
        let hash = "ab".repeat(32);
        let doc = format!(
            r#"{{"api":{},"name":"paper","version":"1","hash":"{hash}","files":{{}},"assets":{{}}}}"#,
            plumblog_render::THEME_API
        );
        let file = dir.join("theme.json");
        fs::write(&file, &doc).unwrap();
        let path = plumblog_render::pushed::document_path("paper");
        let asset = bundle::Asset {
            hash: bundle::asset_hash(doc.as_bytes(), &path),
            size: doc.len() as u64,
            path,
            file: file.clone(),
        };
        // A stale record would hold another hash; the tag is the uploaded document's.
        let stale = ThemeRecord {
            name: "paper".into(),
            version: "1".into(),
            hash: "cd".repeat(32),
        };
        let got = uploaded_theme_tag(std::slice::from_ref(&asset), &stale.name, &text).unwrap();
        assert_eq!(got, hash[..16]);
        assert_ne!(got, stale.hash[..16]);
        assert!(uploaded_theme_tag(&[], "paper", &text).is_err());
        fs::write(&file, doc.replace("\"1\"", "\"2\"")).unwrap();
        assert!(uploaded_theme_tag(&[asset], "paper", &text).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn utc_formats() {
        assert_eq!(utc(0).0, "1970-01-01T00:00:00Z");
        assert_eq!(
            utc(1_790_000_000_000),
            (
                "2026-09-21T14:13:20Z".to_string(),
                "20260921T141320Z".to_string()
            )
        );
        assert_eq!(utc(951_782_400_000).0, "2000-02-29T00:00:00Z");
    }

    /// One value, three places: the code, the dev config and the architecture doc.
    #[test]
    fn cron_and_date_match_the_dev_config_and_docs() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let dev = fs::read_to_string(root.join("tools/wrangler.dev.toml")).unwrap();
        assert!(dev.contains(&format!("compatibility_date = \"{COMPATIBILITY_DATE}\"")));
        assert!(dev.contains(&format!("crons = [\"{CRON}\"]")));
        assert!(dev.contains(&format!("binding = \"{VERSION_BINDING}\"")));
        // The admin updater refuses a version without it (plumblog_release::update::REQUIRED).
        assert!(
            plumblog_release::update::REQUIRED.contains(&("version_metadata", VERSION_BINDING))
        );
        for name in [
            plumblog_release::update::ACCOUNT_BINDING,
            plumblog_release::update::SCRIPT_BINDING,
        ] {
            assert!(dev.contains(&format!("\n{name} = \"")), "{name} in [vars]");
        }
        let arch = fs::read_to_string(root.join("docs/architecture/overview.md")).unwrap();
        assert!(
            arch.lines()
                .any(|l| l.starts_with("| Scheduled jobs |") && l.contains(&format!("`{CRON}`"))),
            "architecture/overview.md Platform row must name {CRON}"
        );
    }
}
