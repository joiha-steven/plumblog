//! `blog media clean`: strips the pictures uploaded before anonymity mode
//! (docs/decisions/2026-12-09-media-clean-cli.md, which moved it here from the Worker's routes;
//! the rules are those of docs/decisions/2026-12-06-clean-existing-media.md). Everything runs
//! from this machine through Cloudflare's API, as every other `blog` command does: R2 for the
//! files, D1's REST API for the rows. No site token is minted and no Worker route is called.
//!
//! The run is in [`crate::media_clean_run`]; the SQL in [`sql`]; staging one item's cleaned
//! copies in [`stage`], the commit batch in [`commit`], deleting old files and spare copies in
//! [`sweep`].

pub(crate) mod commit;
pub(crate) mod r2;
pub(crate) mod sql;
pub(crate) mod stage;
pub(crate) mod sweep;

use crate::cloudflare::{ApiError, Client};
use crate::d1::{Database, StatementResult};
use crate::deploy::Site;
use crate::setup::Failure;
use crate::text::{Code, Text};
use plumblog_i18n::key;
use serde_json::{Map, Value};
use std::fmt;

/// What a run is given besides the site folder.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// The owner the run's log rows name; default the only active owner.
    pub login: Option<String>,
    /// `--yes`: clean after the estimate instead of stopping there.
    pub yes: bool,
}

/// Why a step of the run did not finish.
#[derive(Debug)]
pub enum CleanError {
    /// Cloudflare's API (D1 or R2) failed.
    Api(ApiError),
    /// D1's Free plan daily row limit is used up until `resets_at` (ms, the next 00:00 UTC).
    D1DailyLimit { resets_at: i64 },
    /// Today's upload cap is used up (the cleaned copies count against it as uploads do).
    DailyQuota,
    /// The item changed since it was read, or another clean committed it first; nothing of it
    /// changed. The run drops it and a re-run tries again.
    Conflict { media_id: i64 },
    /// The picture's metadata cannot be read, so it cannot be cleaned.
    Unreadable { media_id: i64 },
    /// A cleaned copy was missing or not what was written when the commit checked it.
    CopyMismatch { media_id: i64, key: String },
    /// Files items use now are missing (`media {id}: {key}` each), so no old file was deleted.
    Missing(Vec<String>),
    /// A batch stopped partway and could not be put back: the run, rows, old keys and error.
    Unrecovered {
        run: String,
        ids: Vec<i64>,
        old_keys: Vec<String>,
        error: String,
    },
    /// A row's stored sizes cannot be read.
    RowInvalid { media_id: i64, reason: String },
    /// Something that cannot happen with data the server wrote.
    Internal(String),
}

impl fmt::Display for CleanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Api(e) => write!(f, "{e:?}"),
            Self::D1DailyLimit { resets_at } => write!(f, "D1 daily limit (resets {resets_at})"),
            Self::DailyQuota => f.write_str("daily upload cap"),
            Self::Conflict { media_id } => write!(f, "media {media_id}: conflict"),
            Self::Unreadable { media_id } => write!(f, "media {media_id}: metadata unreadable"),
            Self::CopyMismatch { media_id, key } => write!(f, "media {media_id}: copy {key}"),
            Self::Missing(list) => write!(f, "missing: {}", list.join(", ")),
            Self::Unrecovered { run, error, .. } => write!(f, "run {run} not recovered: {error}"),
            Self::RowInvalid { media_id, reason } => write!(f, "media {media_id}: {reason}"),
            Self::Internal(d) => f.write_str(d),
        }
    }
}

/// D1's error for its Free plan daily row limit. Cloudflare documents only the text
/// (<https://developers.cloudflare.com/d1/observability/debug-d1/>, "Your account has exceeded
/// D1's free tier daily row read limit ..."), so the stable part is matched, ignoring case, as
/// the Worker does (crates/worker/src/d1/mod.rs, `daily_limit`).
fn is_d1_daily_limit(e: &ApiError) -> bool {
    let hit = |s: &str| s.to_lowercase().contains("free tier daily row ");
    hit(&e.detail) || e.errors.iter().any(|m| hit(&m.message))
}

pub(crate) const DAY_MS: i64 = 86_400_000;

/// The next 00:00 UTC after `now` (ms): when the Free plan's daily limits start over.
#[must_use]
pub fn next_utc_midnight(now: i64) -> i64 {
    (now.div_euclid(DAY_MS) + 1).saturating_mul(DAY_MS)
}

/// What every step needs: the API, the site, its database, the clock, the daily upload cap and
/// the owner its log rows name.
pub(crate) struct Ctx<'a> {
    pub client: &'a Client,
    pub site: &'a Site,
    pub db: &'a Database<'a>,
    pub now_ms: &'a dyn Fn() -> i64,
    pub cap: i64,
    pub owner: i64,
}

impl Ctx<'_> {
    /// A Cloudflare error as the run reports it: D1's daily limit by name.
    pub(crate) fn api(&self, e: ApiError) -> CleanError {
        if is_d1_daily_limit(&e) {
            CleanError::D1DailyLimit {
                resets_at: next_utc_midnight((self.now_ms)()),
            }
        } else {
            CleanError::Api(e)
        }
    }

    /// Runs statements as one request; the results in order.
    pub(crate) fn batch(&self, stmts: &[sql::Sql]) -> Result<Vec<StatementResult>, CleanError> {
        let views: Vec<(&str, Vec<&str>)> = stmts
            .iter()
            .map(|(s, p)| (s.as_str(), p.iter().map(String::as_str).collect()))
            .collect();
        let views: Vec<(&str, &[&str])> = views.iter().map(|(s, p)| (*s, &p[..])).collect();
        self.db.batch(&views).map_err(|e| self.api(e))
    }

    /// Rows of one read.
    pub(crate) fn rows(
        &self,
        sql: &str,
        params: &[&str],
    ) -> Result<Vec<Map<String, Value>>, CleanError> {
        self.db.rows(sql, params).map_err(|e| self.api(e))
    }
}

/// One `variants_json` entry, as `POST /api/v1/media/{id}/variants` writes it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Variant {
    pub key: String,
    pub mime: String,
    pub width: i64,
    /// 0 when absent.
    pub height: i64,
}

/// An item's stored sizes, or why `variants_json` is unreadable: each entry needs `key`, `mime`
/// and `width`, as the Worker reads them (crates/worker/src/media.rs). `{}` is what older rows
/// and fixtures hold: no sizes.
///
/// # Errors
/// Why the text is not a list of sizes.
pub fn variants(text: &str) -> Result<Vec<Variant>, String> {
    let items = match serde_json::from_str::<Value>(text) {
        Ok(Value::Array(items)) => items,
        Ok(Value::Object(o)) if o.is_empty() => return Ok(Vec::new()),
        Ok(_) => return Err("variants_json is not an array".into()),
        Err(_) => return Err("variants_json is not JSON".into()),
    };
    items
        .iter()
        .map(|item| {
            let s = |k: &str| item.get(k).and_then(Value::as_str).map(str::to_string);
            let i = |k: &str| item.get(k).and_then(Value::as_i64);
            match (s("key"), s("mime"), i("width")) {
                (Some(key), Some(mime), Some(width)) => Ok(Variant {
                    key,
                    mime,
                    width,
                    height: i("height").unwrap_or(0),
                }),
                _ => Err(format!("a size has no key, mime or width: {item}")),
            }
        })
        .collect()
}

/// A media row as the clean reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: i64,
    pub r2_key: String,
    pub mime: String,
    pub bytes: i64,
    pub variants_json: String,
    pub sha256: Option<String>,
    pub stripped: bool,
    pub clean_run: Option<String>,
    pub picture: bool,
}

impl Row {
    /// A row of [`sql::ROWS_SQL`]; `None` when a column is missing.
    #[must_use]
    pub fn of(r: &Map<String, Value>) -> Option<Self> {
        let s = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_string);
        Some(Self {
            id: r.get("id")?.as_i64()?,
            r2_key: s("r2_key")?,
            mime: s("mime")?,
            bytes: r.get("bytes")?.as_i64()?,
            variants_json: s("variants_json")?,
            sha256: s("sha256"),
            stripped: r.get("stripped")?.as_i64()? != 0,
            clean_run: s("clean_run"),
            picture: s("kind").as_deref() == Some("picture"),
        })
    }
}

/// The rows of `ids`, by primary key in one read.
///
/// # Errors
/// D1's error; `Internal` for a row missing a column.
pub(crate) fn read_rows(cx: &Ctx, ids: &[i64]) -> Result<Vec<Row>, CleanError> {
    cx.rows(sql::ROWS_SQL, &[&sql::id_list(ids)])?
        .iter()
        .map(|r| Row::of(r).ok_or_else(|| CleanError::Internal(format!("media row {r:?}"))))
        .collect()
}

/// The file name of a key (after its last `/`).
#[must_use]
pub fn last_segment(key: &str) -> &str {
    key.rsplit('/').next().unwrap_or_default()
}

/// `N` random bytes.
pub(crate) fn random<const N: usize>() -> Result<[u8; N], CleanError> {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).map_err(|e| CleanError::Internal(format!("random bytes: {e}")))?;
    Ok(b)
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

pub(crate) fn internal(text: &Text, detail: &str) -> Failure {
    Failure::new(
        Code::Internal,
        text,
        key!("cli.error.internal"),
        &[("detail", detail.to_string())],
    )
}
