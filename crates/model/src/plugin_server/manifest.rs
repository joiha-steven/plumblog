//! The `[server]` table of `plugin.toml`.
//!
//! Read leniently so a plugin written for a newer core still loads on an older one: unknown
//! keys, events and permissions are kept as names and reported, never a read error. Only the
//! problems [`ServerProblem::fatal`] names stop the server part; none ever stops the browser part.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{SERVER_API, SERVER_API_MIN};

/// The most hosts a server part may declare (the same cap as `[capabilities] hosts`).
pub const MAX_SERVER_HOSTS: usize = 16;
/// Where a server part's code lives inside the plugin folder.
pub const SERVER_DIR: &str = "server/";

/// The `[server]` table. Its presence is what makes a plugin have a server part.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerManifest {
    /// The module the plugin Worker imports, under `server/`, ending `.mjs`.
    pub entry: String,
    /// The server contract numbers it runs on (inclusive).
    pub api: ServerApi,
    /// The Workers plan it needs; a `paid` part cannot be installed on a Free account.
    #[serde(default)]
    pub plan: PluginPlan,
    /// Event names it wants beside `install` and `uninstall`, which every part gets. Read
    /// through [`Self::events`]; a name this core does not know is a [`ServerProblem`].
    #[serde(default)]
    pub events: Vec<String>,
    /// Permission names; read through [`Self::permissions`].
    #[serde(default)]
    pub permissions: Vec<String>,
    /// The outside hosts its server code fetches (lowercase DNS names, each once; the rules
    /// are `plumblog_render::check_hosts`).
    #[serde(default)]
    pub hosts: Vec<String>,
    /// Keys a later core may define; reported, otherwise ignored.
    #[serde(flatten, default, skip_serializing_if = "BTreeMap::is_empty")]
    pub unknown: BTreeMap<String, serde_json::Value>,
}

/// `api = { min, max }`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerApi {
    pub min: u32,
    pub max: u32,
}

/// The plan a part needs. A name this core does not know fails the `[server]` read, so the part
/// does not run (the safe side: it may need more than the account has).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginPlan {
    #[default]
    Free,
    Paid,
}

/// The event kinds of this contract version.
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
    #[serde(rename = "comment.approved")]
    CommentApproved,
}

const KINDS: [EventKind; 7] = [
    EventKind::Install,
    EventKind::Uninstall,
    EventKind::Hourly,
    EventKind::Daily,
    EventKind::PostPublished,
    EventKind::PostUpdated,
    EventKind::CommentApproved,
];

impl EventKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Uninstall => "uninstall",
            Self::Hourly => "hourly",
            Self::Daily => "daily",
            Self::PostPublished => "post.published",
            Self::PostUpdated => "post.updated",
            Self::CommentApproved => "comment.approved",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        KINDS.into_iter().find(|k| k.as_str() == name)
    }

    /// Sent to every server part whatever its `events` say.
    #[must_use]
    pub const fn always_sent(self) -> bool {
        matches!(self, Self::Install | Self::Uninstall)
    }

    /// The permission a part must hold to be sent this kind.
    #[must_use]
    pub const fn needs(self) -> Option<ServerPermission> {
        match self {
            Self::CommentApproved => Some(ServerPermission::CommentsRead),
            _ => None,
        }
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

impl ServerPermission {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PostsRead => "posts.read",
            Self::CommentsRead => "comments.read",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        [Self::PostsRead, Self::CommentsRead]
            .into_iter()
            .find(|p| p.as_str() == name)
    }
}

/// One thing wrong with a `[server]` table. `blog plugin check` refuses every one; the Worker
/// runs a part whose problems are all non-fatal and logs them once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerProblem {
    /// `entry` is not a `.mjs` path under `server/`, or climbs out of it.
    Entry,
    /// `api` has a bound below 1 or `min` above `max`.
    ApiRange,
    /// `api` shares no number with what this core speaks (`SERVER_API_MIN..=SERVER_API`).
    ApiUnsupported,
    HostsTooMany,
    /// An event listed without the permission it needs (`comment.approved` without `comments.read`).
    EventNeedsPermission(EventKind),
    /// A key, event or permission this core does not know: ignored.
    UnknownKey(String),
    UnknownEvent(String),
    UnknownPermission(String),
    /// `install` or `uninstall` listed (they are always sent), or a name listed twice: harmless.
    EventAlwaysSent(EventKind),
    EventTwice(EventKind),
    PermissionTwice(ServerPermission),
}

impl ServerProblem {
    /// Whether the part cannot run with it.
    #[must_use]
    pub const fn fatal(&self) -> bool {
        matches!(
            self,
            Self::Entry
                | Self::ApiRange
                | Self::ApiUnsupported
                | Self::HostsTooMany
                | Self::EventNeedsPermission(_)
        )
    }
}

impl ServerManifest {
    /// The known events it listed, each once, `install`/`uninstall` left out.
    #[must_use]
    pub fn events(&self) -> Vec<EventKind> {
        let mut out: Vec<EventKind> = Vec::new();
        for k in self.events.iter().filter_map(|n| EventKind::parse(n)) {
            if !k.always_sent() && !out.contains(&k) {
                out.push(k);
            }
        }
        out
    }

    /// The known permissions it listed, each once.
    #[must_use]
    pub fn permissions(&self) -> Vec<ServerPermission> {
        let mut out: Vec<ServerPermission> = Vec::new();
        for p in self
            .permissions
            .iter()
            .filter_map(|n| ServerPermission::parse(n))
        {
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }

    /// The contract number the blog speaks to this part: the highest both support, or `None`.
    #[must_use]
    pub fn speaks(&self) -> Option<u32> {
        let ServerApi { min, max } = self.api;
        let top = max.min(SERVER_API);
        (min >= 1 && min <= max && min.max(SERVER_API_MIN) <= top).then_some(top)
    }

    /// Whether this part is sent `kind`.
    #[must_use]
    pub fn wants(&self, kind: EventKind) -> bool {
        let listed = kind.always_sent() || self.events().contains(&kind);
        listed && kind.needs().is_none_or(|p| self.permissions().contains(&p))
    }

    /// Every problem, in field order; empty when the table is sound.
    #[must_use]
    pub fn problems(&self) -> Vec<ServerProblem> {
        let mut out = Vec::new();
        if !entry_ok(&self.entry) {
            out.push(ServerProblem::Entry);
        }
        let ServerApi { min, max } = self.api;
        if min < 1 || min > max {
            out.push(ServerProblem::ApiRange);
        } else if self.speaks().is_none() {
            out.push(ServerProblem::ApiUnsupported);
        }
        if self.hosts.len() > MAX_SERVER_HOSTS {
            out.push(ServerProblem::HostsTooMany);
        }
        let perms = self.permissions();
        for (i, name) in self.events.iter().enumerate() {
            let twice = self.events[..i].contains(name);
            out.extend(match EventKind::parse(name) {
                None if !twice => Some(ServerProblem::UnknownEvent(name.clone())),
                None => None,
                Some(k) if k.always_sent() => Some(ServerProblem::EventAlwaysSent(k)),
                Some(k) if twice => Some(ServerProblem::EventTwice(k)),
                Some(k) => k
                    .needs()
                    .filter(|p| !perms.contains(p))
                    .map(|_| ServerProblem::EventNeedsPermission(k)),
            });
        }
        for (i, name) in self.permissions.iter().enumerate() {
            let twice = self.permissions[..i].contains(name);
            out.extend(match ServerPermission::parse(name) {
                None if !twice => Some(ServerProblem::UnknownPermission(name.clone())),
                Some(p) if twice => Some(ServerProblem::PermissionTwice(p)),
                _ => None,
            });
        }
        out.extend(
            self.unknown
                .keys()
                .map(|k| ServerProblem::UnknownKey(k.clone())),
        );
        out
    }
}

pub(super) fn entry_ok(entry: &str) -> bool {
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
