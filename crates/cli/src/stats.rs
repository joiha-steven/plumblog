//! `blog stats connect`: checks a read-only analytics token and stores it as the Worker secret
//! `STATS_READ_TOKEN`, which the Worker's stats routes send to the Analytics Engine SQL API
//! (docs/ARCHITECTURE.md, Analytics).
//!
//! The token comes from the environment or `.env`, never from the command line (shell history,
//! process lists). It is never printed, logged or written to `site.local.toml`; every API error
//! hides it.

use crate::admin;
use crate::cloudflare::endpoint::TOKENS_PAGE;
use crate::cloudflare::token::parse_dotenv;
use crate::cloudflare::{ApiErrorKind, ApiToken, Call, Client, Endpoint, TokenError};
use crate::d1::Database;
use crate::deploy::{self, Lock};
use crate::setup::{self, Context, Failure, Run};
use crate::text::Code;
use plumblog_i18n::{Key, key};
use plumblog_model::STATS_READ_TOKEN;
use std::io::Write;
use std::path::Path;

/// Where the owner puts the token for `blog stats connect`: same name as the Worker secret.
pub const TOKEN_VAR: &str = STATS_READ_TOKEN;
/// The check: any SQL the token may run; this one reads no rows of any dataset.
const CHECK_SQL: &str = "SHOW TABLES";

fn fail(text: &crate::text::Text, code: Code, k: Key, args: &[(&str, String)]) -> Failure {
    Failure::new(code, text, k, args)
}

/// The last non-empty `STATS_READ_TOKEN` line of `.env` in `dir`, if the file exists.
fn from_dotenv(dir: &Path, cx: &Context) -> Result<Option<String>, Failure> {
    let path = dir.join(".env");
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(parse_dotenv(&text)
            .map_err(|line| Failure::token(&TokenError::DotEnvLine(line), cx.text))?
            .into_iter()
            .rev()
            .find(|(k, v)| k == TOKEN_VAR && !v.trim().is_empty())
            .map(|(_, v)| v)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Failure::token(
            &TokenError::DotEnvUnreadable(path.display().to_string(), e.to_string()),
            cx.text,
        )),
    }
}

/// The token from the environment, else `.env` in `dir` (empty counts as unset).
///
/// # Errors
/// `stats.token_missing`, `stats.token_malformed`, or the `.env` errors of the API token.
pub fn read_token(
    dir: &Path,
    env: &dyn Fn(&str) -> Option<String>,
    cx: &Context,
) -> Result<ApiToken, Failure> {
    let args = [
        ("var", TOKEN_VAR.to_string()),
        ("page", TOKENS_PAGE.to_string()),
    ];
    let value = if let Some(v) = env(TOKEN_VAR).filter(|v| !v.trim().is_empty()) {
        Some(v)
    } else {
        from_dotenv(dir, cx)?
    };
    let value = value.ok_or_else(|| {
        fail(
            cx.text,
            Code::StatsTokenMissing,
            key!("cli.error.stats_token_missing"),
            &args,
        )
    })?;
    ApiToken::new(value).map_err(|_| {
        fail(
            cx.text,
            Code::StatsTokenMalformed,
            key!("cli.error.stats_token_malformed"),
            &args,
        )
    })
}

/// Checks `token` with one SQL API request, then stores it as the Worker secret. Nothing is
/// stored unless Cloudflare answered the check with 2xx. Safe to run again: a put replaces it.
///
/// # Errors
/// [`Failure`] with a plain message; the token never appears in it.
pub fn connect(
    client: &mut Client,
    account_id: Option<&str>,
    token: &ApiToken,
    cx: &Context,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let args = |extra: &[(&'static str, String)]| {
        let mut a = vec![
            ("var", TOKEN_VAR.to_string()),
            ("page", TOKENS_PAGE.to_string()),
        ];
        a.extend_from_slice(extra);
        a
    };
    // The Worker would hold a token that can change the whole account.
    if client.is_own_token(token) {
        return Err(fail(
            cx.text,
            Code::StatsTokenIsApiToken,
            key!("cli.error.stats_token_is_api_token"),
            &args(&[]),
        ));
    }
    // Same lock as deploy and setup, so a secret put never races a version upload.
    let _lock = Lock::take(cx)?;
    let (st, site) = deploy::start(client, account_id, cx)?;
    let client: &Client = client;
    let mut run = Run {
        client,
        cx,
        out,
        state: st,
        secrets: Vec::new(),
    };
    // Never put a secret on a Worker of the same name that is not this folder's site.
    let db = Database::new(client, site.db_id.clone());
    admin::check_ours(&run, &site.worker, &db)?;

    let check = Call::new(Endpoint::AnalyticsSql)
        .raw("text/plain", CHECK_SQL.as_bytes().to_vec())
        .stats_token(copy(token, cx)?);
    if let Err(e) = client.status_only(&check) {
        let account = ("account", site.account.clone());
        return Err(match e.kind {
            ApiErrorKind::InvalidToken => fail(
                cx.text,
                Code::StatsTokenInvalid,
                key!("cli.error.stats_token_invalid"),
                &args(&[]),
            ),
            ApiErrorKind::MissingPermission(_) => fail(
                cx.text,
                Code::StatsTokenNoPermission,
                key!("cli.error.stats_token_no_permission"),
                &args(&[account]),
            ),
            ApiErrorKind::Network => fail(
                cx.text,
                Code::StatsTokenUnchecked,
                key!("cli.error.stats_token_unchecked"),
                &args(&[("detail", e.detail.clone())]),
            ),
            _ => run.api(&e),
        });
    }
    run.line(key!("cli.stats.checked"), &[("var", TOKEN_VAR.to_string())]);

    setup::put_secret(&mut run, &site.worker, STATS_READ_TOKEN, token.expose())?;
    run.line(
        key!("cli.stats.connected"),
        &[
            ("name", STATS_READ_TOKEN.to_string()),
            ("worker", site.worker.clone()),
        ],
    );
    run.line(
        key!("cli.stats.remove_hint"),
        &[("var", TOKEN_VAR.to_string())],
    );
    Ok(())
}

/// A second handle on the same value (calls take their secrets by value).
fn copy(token: &ApiToken, cx: &Context) -> Result<ApiToken, Failure> {
    ApiToken::new(token.expose()).map_err(|_| {
        fail(
            cx.text,
            Code::Internal,
            key!("cli.error.internal"),
            &[("detail", format!("{TOKEN_VAR} could not be copied"))],
        )
    })
}
