//! The server part of a plugin (decision 2026-12-13-plugin-worker): the `[server]` table of
//! `plugin.toml`, and the wire types the blog Worker and the plugin Worker exchange. Pure data:
//! the CLI and both Workers share these, so the contract has one definition.
//!
//! Versioning: [`SERVER_API`] numbers this contract, apart from the template contract
//! (`plumblog_render::API`). Adding an optional field or a new event kind a plugin did not ask
//! for is not a break; removing or changing a field is, and bumps the number.

mod api;
mod event;

pub use api::{ApiError, ApiErrorCode, ApiRequest, ApiResponse, Comment, LogLevel, Post};
pub use event::{
    BundledPlugin, CommentRef, DispatchOutcome, DispatchReport, Event, EventBody, PostRef,
    RuntimeInfo, SiteRef,
};

use serde::{Deserialize, Serialize};

/// The server contract's version: events, API requests and answers, the `[server]` table.
pub const SERVER_API: u32 = 1;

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
/// The largest result value, as JSON bytes.
pub const MAX_RESULT_BYTES: usize = 16 * 1024;
/// The most result rows one plugin may keep.
pub const MAX_RESULT_ROWS: u32 = 10_000;
/// The most posts or comments one list call answers.
pub const MAX_PAGE: u32 = 50;
/// The longest log `code` and `detail`, in characters.
pub const MAX_LOG_CODE: usize = 64;
pub const MAX_LOG_DETAIL: usize = 500;
/// The most hosts a server part may declare (the same cap as `[capabilities] hosts`).
pub const MAX_SERVER_HOSTS: usize = 16;

/// Where a server part's code lives inside the plugin folder.
pub const SERVER_DIR: &str = "server/";

/// The `[server]` table of `plugin.toml`. Its presence is what makes a plugin have a server part.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerManifest {
    /// The module the plugin Worker imports, under `server/`, ending `.mjs`.
    pub entry: String,
    /// The server contract numbers it runs on (inclusive), checked against [`SERVER_API`].
    pub api: ServerApi,
    /// The Workers plan it needs; a `paid` part cannot be installed on a Free account.
    #[serde(default)]
    pub plan: PluginPlan,
    /// The events it wants beside `install` and `uninstall`, which every server part gets.
    #[serde(default)]
    pub events: Vec<EventKind>,
    /// What it may read from the blog. Writing its own results and logging need none.
    #[serde(default)]
    pub permissions: Vec<ServerPermission>,
    /// The outside hosts its server code fetches (lowercase DNS names, each once).
    #[serde(default)]
    pub hosts: Vec<String>,
}

/// `api = { min, max }` of the `[server]` table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerApi {
    pub min: u32,
    pub max: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginPlan {
    #[default]
    Free,
    Paid,
}

/// Every event kind of the v1 contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EventKind {
    #[serde(rename = "install")]
    Install,
    #[serde(rename = "uninstall")]
    Uninstall,
    #[serde(rename = "hourly")]
    Hourly,
    #[serde(rename = "daily")]
    Daily,
    #[serde(rename = "post.published")]
    PostPublished,
    #[serde(rename = "post.updated")]
    PostUpdated,
    #[serde(rename = "comment.created")]
    CommentCreated,
}

impl EventKind {
    /// Sent to every server part whatever its `events` say.
    #[must_use]
    pub const fn always_sent(self) -> bool {
        matches!(self, Self::Install | Self::Uninstall)
    }
}

/// What a server part may read from the blog; the owner sees the list before install.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ServerPermission {
    /// Published posts and pages: their public fields and Markdown source.
    #[serde(rename = "posts.read")]
    PostsRead,
    /// Approved comments, as a reader page shows them.
    #[serde(rename = "comments.read")]
    CommentsRead,
}

/// One thing wrong with a `[server]` table (hosts are checked by `plumblog_render::check_hosts`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerProblem {
    /// `entry` is not a `.mjs` path under `server/`, or climbs out of it.
    Entry,
    /// `api` has a bound below 1 or `min` above `max`.
    ApiRange,
    /// `api` does not include this core's [`SERVER_API`].
    ApiUnsupported,
    /// `install` or `uninstall` listed in `events` (they are always sent).
    EventAlwaysSent(EventKind),
    EventTwice(EventKind),
    PermissionTwice(ServerPermission),
    HostsTooMany,
}

impl ServerManifest {
    /// Every structural problem, in field order; empty when the table is sound.
    #[must_use]
    pub fn problems(&self) -> Vec<ServerProblem> {
        let mut out = Vec::new();
        if !entry_ok(&self.entry) {
            out.push(ServerProblem::Entry);
        }
        let ServerApi { min, max } = self.api;
        if min < 1 || min > max {
            out.push(ServerProblem::ApiRange);
        } else if !(min..=max).contains(&SERVER_API) {
            out.push(ServerProblem::ApiUnsupported);
        }
        for (i, e) in self.events.iter().enumerate() {
            if e.always_sent() {
                out.push(ServerProblem::EventAlwaysSent(*e));
            } else if self.events[..i].contains(e) {
                out.push(ServerProblem::EventTwice(*e));
            }
        }
        for (i, p) in self.permissions.iter().enumerate() {
            if self.permissions[..i].contains(p) {
                out.push(ServerProblem::PermissionTwice(*p));
            }
        }
        if self.hosts.len() > MAX_SERVER_HOSTS {
            out.push(ServerProblem::HostsTooMany);
        }
        out
    }

    /// Whether this part receives `kind`.
    #[must_use]
    pub fn wants(&self, kind: EventKind) -> bool {
        kind.always_sent() || self.events.contains(&kind)
    }
}

fn entry_ok(entry: &str) -> bool {
    let Some(rest) = entry.strip_prefix(SERVER_DIR) else {
        return false;
    };
    // Segments are lowercase only (below), so an exact suffix is the whole rule.
    rest.strip_suffix(".mjs")
        .is_some_and(|stem| !stem.is_empty() && !stem.ends_with('/'))
        && rest.split('/').all(|seg| {
            !seg.is_empty()
                && seg != "."
                && seg != ".."
                && seg
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_.".contains(&b))
        })
}

/// The prefix every table of plugin `name` carries in the plugin Worker's own D1
/// (`<blog>-plugins`): `p_` plus the name with `-` written `_`, plus `_`. Plugin names are
/// lowercase letters, digits and `-`, and two active plugins never share a name, so no two
/// plugins share a prefix.
#[must_use]
pub fn table_prefix(name: &str) -> String {
    format!("p_{}_", name.replace('-', "_"))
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
