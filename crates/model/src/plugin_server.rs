//! The server part of a plugin (decision 2026-12-13-plugin-worker): the `[server]` table of
//! `plugin.toml`, and the wire types the blog Worker and the plugin Worker (`<name>-jobs`)
//! exchange. Pure data: the CLI and both Workers share these, so the contract has one definition.
//!
//! Growth rule: every reader ignores what it does not know (keys, fields, event and permission
//! names) and reports it, so adding one never breaks an older blog or plugin. Removing or
//! changing a field bumps [`SERVER_API`]; the blog keeps speaking every number from
//! [`SERVER_API_MIN`] up, and each event says which one it speaks (`Event::v`).

mod api;
mod event;
mod manifest;

pub use api::{
    ApiError, ApiErrorCode, ApiRequest, ApiResponse, Comment, KNOWN_OPS, LogLevel, Post,
};
pub use event::{
    BundledPlugin, CommentRef, DispatchOutcome, DispatchReport, Event, EventBody, PostRef,
    RuntimeInfo, SiteRef, StalePlugin,
};
pub use manifest::{
    EventKind, MAX_SERVER_HOSTS, PluginPlan, SERVER_DIR, ServerApi, ServerManifest,
    ServerPermission, ServerProblem,
};

use serde::{Deserialize, Serialize};

/// The newest server contract this core speaks: events, API requests and answers, `[server]`.
pub const SERVER_API: u32 = 1;
/// The oldest one it still speaks. A bump of [`SERVER_API`] leaves this behind for one release.
pub const SERVER_API_MIN: u32 = 1;

/// Outside fetches one plugin may make while handling one event.
pub const MAX_FETCHES_PER_EVENT: u32 = 20;
/// API calls one plugin may make back to the blog while handling one event.
pub const MAX_CALLS_PER_EVENT: u32 = 20;
/// Log lines one plugin may write while handling one event (more are dropped, one line says so).
pub const MAX_LOGS_PER_EVENT: u32 = 10;
/// How long the blog waits for one plugin's answer to one event, wall time.
pub const EVENT_TIMEOUT_MS: u32 = 15_000;
/// Events the blog sends in one cron run, over all plugins; the rest wait for the next run.
pub const MAX_DISPATCHES_PER_RUN: u32 = 8;
/// Of those, at most this many retry a failed `install`, so stuck installs never starve
/// `hourly` and `daily`.
pub const MAX_INSTALL_RETRIES_PER_RUN: u32 = 2;
/// Waits before retrying a failed `install`, by failures so far (the last one repeats).
pub const INSTALL_BACKOFF_MS: [i64; 3] = [3_600_000, 6 * 3_600_000, 24 * 3_600_000];
/// The largest result value, as JSON bytes.
pub const MAX_RESULT_BYTES: usize = 16 * 1024;
/// The most result rows one plugin may keep.
pub const MAX_RESULT_ROWS: u32 = 10_000;
/// The most posts or comments one list call answers.
pub const MAX_PAGE: u32 = 50;
/// The longest log `code` and `detail`, in characters.
pub const MAX_LOG_CODE: usize = 64;
pub const MAX_LOG_DETAIL: usize = 500;

/// The prefix every table of plugin `name` carries in the plugin Worker's own D1
/// (`<blog>-jobs`): `p`, the name's length, `_`, the name with `-` written `_`, `_`.
/// Plugin names are `a-z 0-9 -`, so the mapping is one to one, and the length makes the set
/// prefix-free: no plugin's prefix starts another's (`a` is `p1_a_`, `a-b` is `p3_a_b_`).
/// Tables are matched with a plain string prefix on `sqlite_master` names, never `LIKE`
/// (where `_` is a wildcard).
#[must_use]
pub fn table_prefix(name: &str) -> String {
    format!("p{}_{}_", name.len(), name.replace('-', "_"))
}

/// Which page data a result feeds: `site` reaches every page as `plugins.<name>.site`; `post:<id>`
/// reaches that post's page as `plugins.<name>.post`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum ResultKey {
    Site,
    Post(i64),
}

impl TryFrom<String> for ResultKey {
    type Error = String;

    fn try_from(s: String) -> Result<Self, String> {
        if s == "site" {
            return Ok(Self::Site);
        }
        // Digits only, no sign or leading zero: one key per post, written one way.
        match s.strip_prefix("post:") {
            Some(id) if !id.starts_with('0') && id.bytes().all(|b| b.is_ascii_digit()) => id
                .parse::<i64>()
                .map(Self::Post)
                .map_err(|_| format!("bad post id in result key `{s}`")),
            _ => Err(format!(
                "result key must be `site` or `post:<id>`, got `{s}`"
            )),
        }
    }
}

impl From<ResultKey> for String {
    fn from(k: ResultKey) -> Self {
        match k {
            ResultKey::Site => "site".to_owned(),
            ResultKey::Post(id) => format!("post:{id}"),
        }
    }
}

#[cfg(test)]
mod tests;
