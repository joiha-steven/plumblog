//! `blog media clean`, the token part (docs/decisions/2026-12-06-clean-existing-media.md): each
//! run mints its own `media_clean` token through `blog token`'s code (one hour, reaching only the
//! media-clean routes), calls the site with it ([`SiteApi`]) and revokes it when the run ends,
//! whichever way: done, error, a panic (from the panic hook, since release builds abort and run
//! no destructor), Ctrl-C, or SIGTERM/SIGHUP (a closed terminal tab). Only SIGKILL, a power cut or
//! a Ctrl-C during the mint request itself leave it live, until it expires within the hour. The secret lives in memory only: never printed,
//! logged or written to a file. A revoke that fails prints the exact command, with the id only.

use crate::admin;
use crate::cloudflare::Client;
use crate::d1::Database;
use crate::deploy::{self, Lock};
use crate::setup::{Context, Failure, Run};
use crate::site_api::{CleanStatus, SiteApi, SiteError};
use crate::text::{Code, Text};
use crate::token;
use plumblog_i18n::key;
use std::io::Write;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

/// What a run is given besides the site folder.
#[derive(Clone, Debug)]
pub struct Options {
    /// The owner the token belongs to; default the only active owner.
    pub login: Option<String>,
    /// [`crate::site_api::BASE_ENV`]: a loopback address in tests, else `None` (the site's origin).
    pub site_base: Option<String>,
    /// Per call to the site.
    pub timeout: Duration,
    /// Install the Ctrl-C handler (the command does; tests simulate it with [`Revoker::interrupt`]).
    pub handle_ctrl_c: bool,
    /// `--yes`: clean after the estimate instead of stopping there.
    pub yes: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            login: None,
            site_base: None,
            timeout: crate::site_api::CALL_TIMEOUT,
            handle_ctrl_c: false,
            yes: false,
        }
    }
}

/// What a revoke did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Revoked {
    /// This call revoked the token.
    Now,
    /// Revoked already (by the other path: the run's end or Ctrl-C).
    Already,
    /// The D1 request failed: the line to show the owner (id and command, never the secret).
    Failed(String),
}

struct Pending {
    client: Client,
    db_id: String,
    id: i64,
    user: i64,
    lang: String,
}

/// The run's token, revoked exactly once by whichever path gets there first. The lock is held
/// through the D1 request, so a Ctrl-C during the run's own revoke waits for it to finish.
#[derive(Clone)]
pub struct Revoker(Arc<Mutex<Option<Pending>>>);

impl Revoker {
    /// The token's row id while it is not revoked yet.
    #[must_use]
    pub fn id(&self) -> Option<i64> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|p| p.id)
    }

    /// Revokes the token unless that was done already.
    #[must_use]
    pub fn revoke(&self) -> Revoked {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(p) = slot.take() else {
            return Revoked::Already;
        };
        match token::revoke_media_clean(&p.client, &p.db_id, p.id, p.user, now_ms()) {
            Ok(()) => Revoked::Now,
            Err(e) => Revoked::Failed(revoke_failed(&Text::new(&p.lang), p.id, &e.to_string())),
        }
    }

    /// What Ctrl-C runs (before the process exits 130): the revoke, with a failure on stderr.
    #[must_use = "say whether the token is still live"]
    pub fn interrupt(&self) -> Revoked {
        let r = self.revoke();
        if let Revoked::Failed(line) = &r {
            eprintln!("{line}");
        }
        r
    }
}

/// The owner's line for a failed revoke: the id and the exact command, never the secret.
#[must_use]
pub fn revoke_failed(text: &Text, id: i64, error: &str) -> String {
    text.error_line(
        Code::MediaCleanRevokeFailed,
        &text.t(
            key!("cli.error.media_clean_revoke_failed"),
            &[
                ("id", id.to_string()),
                ("error", error.to_string()),
                ("command", format!("blog token revoke {id} --yes")),
            ],
        ),
    )
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// Tokens of runs still going, for the Ctrl-C handler (one process may in theory hold several).
static LIVE: Mutex<Vec<Revoker>> = Mutex::new(Vec::new());

/// Revokes every live run's token: what Ctrl-C, SIGTERM/SIGHUP and the panic hook run. `try_lock`,
/// so a panic raised while this thread holds the list cannot deadlock the hook.
fn revoke_all_live() {
    let live: Vec<Revoker> = match LIVE.try_lock() {
        Ok(mut l) => l.drain(..).collect(),
        Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner().drain(..).collect(),
        Err(std::sync::TryLockError::WouldBlock) => return,
    };
    for r in &live {
        let _ = r.interrupt();
    }
}

/// Installs the panic hook once per process, ahead of the default one. Release builds set
/// `panic = "abort"`, so [`Live`]'s `Drop` never runs on a panic there; hooks still do.
fn revoke_on_panic() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            revoke_all_live();
            previous(info);
        }));
    });
}

/// Installs the signal handler once per process (Ctrl-C, and with ctrlc's `termination` feature
/// SIGTERM and SIGHUP): it revokes every live run's token, then exits 130 as a shell expects of an
/// interrupted command.
fn handle_ctrl_c() -> Result<(), String> {
    static INSTALLED: OnceLock<Result<(), String>> = OnceLock::new();
    INSTALLED
        .get_or_init(|| {
            ctrlc::set_handler(|| {
                revoke_all_live();
                std::process::exit(130);
            })
            .map_err(|e| e.to_string())
        })
        .clone()
}

/// Revokes on drop, so an early return (or a panic in a build that unwinds) cannot leave the token
/// working; the panic hook covers aborting builds. The normal
/// end calls [`Live::finish`] instead, to print a failure where the run's output goes.
struct Live(Revoker);

impl Live {
    fn new(r: Revoker) -> Self {
        revoke_on_panic();
        LIVE.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(r.clone());
        Self(r)
    }

    fn finish(self, out: &mut dyn Write) -> Revoked {
        let r = self.0.revoke();
        if let Revoked::Failed(line) = &r {
            let _ = writeln!(out, "{line}");
        }
        r
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        LIVE.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|r| !Arc::ptr_eq(&r.0, &self.0.0));
        // A no-op after `finish`.
        let _ = self.0.interrupt();
    }
}

pub(crate) fn site_failure(text: &Text, e: &SiteError) -> Failure {
    Failure::new(
        Code::SiteApi,
        text,
        key!("cli.error.site_api"),
        &[("detail", e.to_string())],
    )
}

/// The smallest run: mint the token, ask the site what is left to clean, revoke. `after_mint`
/// runs once the token exists (tests use it to simulate Ctrl-C with [`Revoker::interrupt`]).
/// The revoke's outcome is returned with the answer, so a caller knows a failed revoke was
/// already shown.
///
/// # Errors
/// [`Failure`] with a stable code; the token is revoked on every path that minted one.
pub fn status(
    client: &mut Client,
    account_id: Option<&str>,
    cx: &Context,
    out: &mut dyn Write,
    opts: &Options,
    after_mint: &dyn Fn(&Revoker),
) -> Result<(CleanStatus, Revoked), Failure> {
    let _lock = Lock::take(cx)?;
    let (st, site) = deploy::start(client, account_id, cx)?;
    let client: &Client = client;
    let run = Run {
        client,
        cx,
        out,
        state: st,
        secrets: Vec::new(),
    };
    let db = Database::new(client, site.db_id.clone());
    admin::check_ours(&run, &site.worker, &db)?;
    if opts.handle_ctrl_c {
        install_ctrl_c(cx.text)?;
    }
    let session = Session::open(&run, &site, &db, opts, cx.now_ms)?;
    let Run { out, .. } = run;
    after_mint(&session.revoker);
    let answer = session.api.clean_status(false);
    let outcome = session.finish(out);
    answer
        .map(|s| (s, outcome))
        .map_err(|e| site_failure(cx.text, &e))
}

pub(crate) fn install_ctrl_c(text: &Text) -> Result<(), Failure> {
    handle_ctrl_c().map_err(|e| internal(text, &format!("Ctrl-C handler: {e}")))
}

/// One minted token and the site client that sends it; the token is revoked when the session
/// ends ([`Session::finish`]) or is dropped (early return, panic).
pub(crate) struct Session {
    live: Live,
    pub(crate) revoker: Revoker,
    pub(crate) api: SiteApi,
    /// When it was minted (ms), so a long run can swap it before its hour is up.
    pub(crate) minted_at: i64,
}

impl Session {
    /// Mints a token for `now` (its hour counts from there) and opens the site client.
    pub(crate) fn open(
        run: &Run,
        site: &deploy::Site,
        db: &Database,
        opts: &Options,
        now: i64,
    ) -> Result<Self, Failure> {
        let cx = run.cx;
        // A second client for the revoke, so the Ctrl-C thread owns what it needs; made before
        // the mint, so nothing can fail between the mint and the guard.
        let revoke_client = run
            .client
            .duplicate()
            .ok_or_else(|| internal(cx.text, "Cloudflare client copy"))?;
        let at = Context {
            dir: cx.dir,
            migrations: cx.migrations,
            now_ms: now,
            text: cx.text,
        };
        let mut sink = Vec::new();
        let minting = Run {
            client: run.client,
            cx: &at,
            out: &mut sink,
            state: run.state.clone(),
            secrets: Vec::new(),
        };
        let (minted, user) = token::mint_media_clean(&minting, db, opts.login.as_deref())?;
        let revoker = Revoker(Arc::new(Mutex::new(Some(Pending {
            client: revoke_client,
            db_id: site.db_id.clone(),
            id: minted.id,
            user,
            lang: cx.text.lang().to_string(),
        }))));
        let live = Live::new(revoker.clone());
        let api = SiteApi::new(
            &site.origin,
            opts.site_base.as_deref(),
            minted.secret,
            opts.timeout,
        )
        .map_err(|e| site_failure(cx.text, &e))?;
        Ok(Self {
            live,
            revoker,
            api,
            minted_at: now,
        })
    }

    /// Revokes the token; a failure is printed to `out` (id and command, never the secret).
    pub(crate) fn finish(self, out: &mut dyn Write) -> Revoked {
        self.live.finish(out)
    }
}

pub(crate) fn internal(text: &Text, detail: &str) -> Failure {
    Failure::new(
        Code::Internal,
        text,
        key!("cli.error.internal"),
        &[("detail", detail.to_string())],
    )
}
