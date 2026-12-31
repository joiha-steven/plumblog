//! `blog setup` and `blog deploy` keep the token they run with in the Worker secret
//! `CLOUDFLARE_TOKEN`, as the admin's Replace does (decision 2026-12-14-one-token-stored,
//! `crates/worker/js/update-token.mjs`): checked with reads first, nothing minted, and the
//! statistics token `blog` minted before revoked by its recorded id under its minted name only.

use crate::admin;
use crate::cloudflare::token::TokenError;
use crate::cloudflare::token::narrow::{self, Analytics, Revoke};
use crate::cloudflare::{ApiError, Client, Permission};
use crate::d1::Database;
use crate::deploy::{self, Lock, Site};
use crate::names::Names;
use crate::setup::{self, Context, Failure, Run};
use crate::text::Code;
use plumblog_i18n::key;
use plumblog_model::{CLOUDFLARE_TOKEN, STATS_ACCOUNT_ID, STATS_PLUGIN, STATS_READ_TOKEN};
use serde_json::Value;
use std::io::Write;

/// The setting that names the stats token `blog` minted before #908.
const STATS_MARKER: &str = "stats_token_id";

/// The secret of the admin's updater token `blog` minted before #908.
pub const UPDATE_SECRET: &str = "UPDATE_TOKEN";

/// Stores the token. Never stops a deploy: a failure is one warning line that says why. A
/// folder with no site, or a blog that lost a resource, is left to the command that follows.
pub fn sync(client: &mut Client, account_id: Option<&str>, cx: &Context, out: &mut dyn Write) {
    if let Stored::AfterDeploy(line) = store(client, account_id, cx, out) {
        let _ = writeln!(out, "{line}");
    }
}

/// [`sync`] around `deploy`, which runs once whatever the token's step says. Before the upload,
/// which keeps the secrets: after it is one more version. But a Worker with no marker (just
/// taken over, or deployed again by the button's copy) gets no secret until the deploy has
/// marked it and the version is live, so there it comes after; likewise while the newest upload
/// is not live (after a rollback), when Cloudflare refuses secrets. A failed deploy stores nothing.
///
/// # Errors
/// `deploy`'s own.
pub fn around(
    client: &mut Client,
    account_id: Option<&str>,
    cx: &Context,
    out: &mut dyn Write,
    deploy: impl FnOnce(&mut Client, &mut dyn Write) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let first = store(client, account_id, cx, out);
    deploy(client, out)?;
    if matches!(first, Stored::AfterDeploy(_)) {
        sync(client, account_id, cx, out);
    }
    Ok(())
}

enum Stored {
    /// Only a deploy makes it possible: the Worker has no marker, so nothing proves yet that the
    /// token may go there, or its newest upload is not live. With the line that says so.
    AfterDeploy(String),
    /// Stored, or the reason it was not is said.
    Said,
}

fn store(
    client: &mut Client,
    account_id: Option<&str>,
    cx: &Context,
    out: &mut dyn Write,
) -> Stored {
    let started =
        Lock::take(cx).and_then(|lock| Ok((lock, deploy::start(client, account_id, cx)?)));
    let (_lock, (state, site)) = match started {
        Ok(s) => s,
        Err(f) if left_to_the_next(&f) => return Stored::Said,
        Err(f) => {
            // `out` is the terminal: a failed write has nowhere better to go.
            let line = cx
                .text
                .t(key!("cli.one_token.skipped"), &[("reason", f.message)]);
            let _ = writeln!(out, "{line}");
            return Stored::Said;
        }
    };
    let mut run = Run {
        client,
        cx,
        out,
        state,
        secrets: Vec::new(),
    };
    // `blog deploy` stops for this too, saying that nothing was changed: so nothing may be.
    let kept = match setup::settle_jobs(&mut run, &Names::of(&site.worker)) {
        Ok(()) => keep(&mut run, &site, false),
        Err(f) if left_to_the_next(&f) => return Stored::Said,
        Err(f) => Err(f),
    };
    match kept {
        Ok(None) => {}
        Ok(Some(p)) => run.line(key!("cli.one_token.needs"), &[("permission", p.label())]),
        Err(f) if f.code == Code::AdminResetUnmarked => {
            return Stored::AfterDeploy(cx.text.t(key!("cli.one_token.unmarked"), &[]));
        }
        Err(f) if f.code == Code::SecretNotLive => {
            let why = [("reason", f.message)];
            return Stored::AfterDeploy(cx.text.t(key!("cli.one_token.skipped"), &why));
        }
        Err(f) => run.line(key!("cli.one_token.skipped"), &[("reason", f.message)]),
    }
    Stored::Said
}

/// The `blog deploy` that follows meets the same and says it: not told twice.
fn left_to_the_next(f: &Failure) -> bool {
    matches!(
        f.code,
        Code::NotSetUp
            | Code::ResourceMissing
            | Code::ScriptForeign
            | Code::VersionsDisagree
            | Code::JobsTaken
            | Code::BucketJurisdiction
    )
}

/// `blog stats connect` with no token of the owner's: the run token, stored, with Analytics.
///
/// # Errors
/// [`Failure`] with a plain message; no token appears in it.
pub fn connect_stats(
    client: &mut Client,
    account_id: Option<&str>,
    cx: &Context,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let _lock = Lock::take(cx)?;
    let (state, site) = deploy::open(client, account_id, cx, out)?;
    let mut run = Run {
        client,
        cx,
        out,
        state,
        secrets: Vec::new(),
    };
    match keep(&mut run, &site, true)? {
        None => Ok(()),
        Some(p) => Err(Failure::new(
            Code::PermissionMissing,
            cx.text,
            key!("cli.one_token.needs"),
            &[("permission", p.label())],
        )),
    }
}

/// Checks, then stores; `Some` is the permission the token lacks (nothing stored, nothing
/// revoked). `stats`: the caller connects statistics, so Analytics is needed whatever the site.
fn keep(run: &mut Run, site: &Site, stats: bool) -> Result<Option<Permission>, Failure> {
    let api = |run: &Run, e: &ApiError| run.api(e);
    let names = setup::script_secrets(run.client, &site.worker)
        .map_err(|e| api(run, &e))?
        .unwrap_or_default();
    let has = |name: &str| names.iter().any(|s| s == name);
    if narrow::lacks_d1(run.client).map_err(|e| api(run, &e))? {
        return Ok(Some(Permission::D1Edit));
    }
    // The save's `statsUsed`: connected before, or the plugin on (D1, which its marker mirrors).
    let stats = stats || has(STATS_ACCOUNT_ID) || has(STATS_READ_TOKEN) || stats_on(run, site)?;
    let analytics = if stats {
        narrow::analytics(run.client)
    } else {
        Analytics::Allowed
    };
    match analytics {
        Analytics::Refused => return Ok(Some(Permission::AccountAnalyticsRead)),
        // As the admin's Replace (`lacking`): the Worker reads statistics with the one token
        // first, so a token that may not read them is not stored, and nothing is revoked.
        Analytics::Unknown => {
            return Err(Failure::new(
                Code::Network,
                run.cx.text,
                key!("cli.one_token.stats_unconfirmed"),
                &[],
            ));
        }
        Analytics::Allowed => {}
    }
    check_ours(run, site)?;
    let Some(own) = narrow::own_id(run.client).map_err(|e| api(run, &e))? else {
        return Err(Failure::token(&TokenError::Invalid, run.cx.text));
    };
    // The account id before the token, and both before any revoke: a failed write leaves
    // every old token as it was.
    if stats && !has(STATS_ACCOUNT_ID) {
        setup::put_secret(run, &site.worker, STATS_ACCOUNT_ID, &site.account)?;
    }
    setup::put_secret(
        run,
        &site.worker,
        CLOUDFLARE_TOKEN,
        narrow::value(run.client),
    )?;
    run.line(
        key!("cli.one_token.stored"),
        &[("name", CLOUDFLARE_TOKEN.to_string())],
    );
    let mut tokens_refused = false;
    if let Err(f) = clean_stats(run, site, &own, has(STATS_READ_TOKEN)) {
        tokens_refused = matches!(
            f.code,
            Code::PermissionMissing | Code::AccessDenied | Code::TokenInvalid
        );
        run.line(key!("cli.one_token.stats_kept"), &[("reason", f.message)]);
    }
    if has(UPDATE_SECRET) {
        // Its id is known only to that token: the Worker's cron asks it, `blog` cannot read it back.
        // The cron reads and revokes it with this token, so only a token that may is promised. Asked
        // here whatever the stats part did: a site without stats never reaches a token read there.
        let secret = ("secret", UPDATE_SECRET.to_string());
        let revoke = if tokens_refused {
            Revoke::No
        } else {
            narrow::revokes_tokens(run.client, &own, &site.account)
        };
        let name = ("name", format!("plumblog {} updater", site.worker));
        let permission = ("permission", Permission::ApiTokensEdit.label());
        match revoke {
            Revoke::Yes => run.line(key!("cli.one_token.updater_left"), &[secret]),
            Revoke::No => run.line(
                key!("cli.one_token.updater_by_hand"),
                &[secret, name, permission],
            ),
            Revoke::Unknown(why) => {
                let why = match why {
                    Some(e) => api(run, &e).message,
                    None => run.cx.text.t(key!("cli.one_token.unread"), &[]),
                };
                run.line(
                    key!("cli.one_token.updater_unchecked"),
                    &[secret, name, permission, ("why", why)],
                );
            }
        }
    }
    Ok(None)
}

fn stats_on(run: &Run, site: &Site) -> Result<bool, Failure> {
    let db = Database::new(run.client, site.db_id.clone());
    Ok(db
        .rows("SELECT enabled FROM plugins WHERE id = ?", &[STATS_PLUGIN])
        .map_err(|e| run.api(&e))?
        .first()
        .is_some_and(|r| r.get("enabled").and_then(Value::as_i64) == Some(1)))
}

/// The update-token-cleanup.mjs stats part: the recorded id only, revoked only under the name
/// `blog` gave it for this Worker and never when it is the new token's own; then the secret and
/// the setting go. A failure keeps both, so the next run tries again.
fn clean_stats(run: &mut Run, site: &Site, own: &str, had_secret: bool) -> Result<(), Failure> {
    let db = Database::new(run.client, site.db_id.clone());
    let id = made_stats_id(&db).map_err(|e| run.api(&e))?;
    let minted = format!("plumblog {} stats", site.worker);
    let name = match id.as_deref() {
        Some(id) if id != own => narrow::name_of(run.client, id).map_err(|e| run.api(&e))?,
        _ => None,
    };
    if let (Some(id), Some(true)) = (&id, name.as_ref().map(|n| *n == minted)) {
        narrow::revoke(run.client, id).map_err(|e| run.api(&e))?;
        run.line(
            key!("cli.one_token.stats_revoked"),
            &[("name", minted.clone())],
        );
    }
    if had_secret {
        setup::delete_secret(run, &site.worker, STATS_READ_TOKEN)?;
    }
    if id.is_some() {
        forget_made_stats_token(&db).map_err(|e| run.api(&e))?;
    }
    if let Some(other) = name.filter(|n| *n != minted) {
        let other = run.client.scrub(&other, &[]);
        run.line(key!("cli.one_token.stats_left"), &[("name", other)]);
    }
    Ok(())
}

fn made_stats_id(db: &Database) -> Result<Option<String>, ApiError> {
    let rows = db.rows(
        "SELECT value_json FROM settings WHERE key = ?",
        &[STATS_MARKER],
    )?;
    Ok(rows
        .first()
        .and_then(|r| r.get("value_json").and_then(Value::as_str))
        .and_then(|v| serde_json::from_str::<String>(v).ok())
        .filter(|id| !id.is_empty()))
}

/// Forgets which stats token `blog` minted: the secret now holds the owner's own.
///
/// # Errors
/// The API's.
pub(crate) fn forget_made_stats_token(db: &Database) -> Result<(), ApiError> {
    db.rows("DELETE FROM settings WHERE key = ?", &[STATS_MARKER])
        .map(drop)
}

/// Never put a secret on a Worker of the same name that is not this folder's site.
fn check_ours(run: &Run, site: &Site) -> Result<(), Failure> {
    let db = Database::new(run.client, site.db_id.clone());
    admin::check_ours(run, &site.worker, &db)
}
