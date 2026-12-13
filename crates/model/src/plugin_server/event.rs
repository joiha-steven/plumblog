//! Blog Worker to plugin Worker: the event envelope, its payloads, and the runtime's answers.
//! Payloads carry public post fields and ids only: no reader, commenter or visitor data.

use serde::{Deserialize, Serialize};

use super::EventKind;

/// One event for one plugin. Unknown fields are ignored on read, so a later core may add some.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// The contract number the blog speaks to this plugin (`ServerManifest::speaks`).
    pub v: u32,
    /// Stable per event: a resent event has the same id, so a plugin can skip a repeat.
    pub id: String,
    /// The plugin's name (its folder name, the `name` part of its id).
    pub plugin: String,
    /// When the blog sent it, ms since the epoch (UTC).
    pub at: i64,
    pub site: SiteRef,
    #[serde(flatten)]
    pub body: EventBody,
}

/// The blog, as any reader sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteRef {
    /// The public origin, `https://...` with no trailing slash.
    pub url: String,
    /// The site's language (BCP 47).
    pub lang: String,
}

/// `kind` and its `data`, adjacently tagged: `{"kind": "post.published", "data": {...}}`;
/// a kind with no payload has no `data`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data")]
pub enum EventBody {
    /// The plugin's server part was switched on, or updated to `version`. Sent before any other
    /// event, and again until it succeeds: the place to create tables.
    #[serde(rename = "install")]
    Install { version: String },
    /// Its server part is about to be removed; its results are deleted after this.
    #[serde(rename = "uninstall")]
    Uninstall,
    #[serde(rename = "hourly")]
    Hourly,
    #[serde(rename = "daily")]
    Daily,
    #[serde(rename = "post.published")]
    PostPublished { post: PostRef },
    #[serde(rename = "post.updated")]
    PostUpdated { post: PostRef },
    /// A comment became visible on its page (approved on arrival or by moderation). Sent only
    /// to parts holding `comments.read`.
    #[serde(rename = "comment.approved")]
    CommentApproved { comment: CommentRef },
}

impl EventBody {
    #[must_use]
    pub const fn kind(&self) -> EventKind {
        match self {
            Self::Install { .. } => EventKind::Install,
            Self::Uninstall => EventKind::Uninstall,
            Self::Hourly => EventKind::Hourly,
            Self::Daily => EventKind::Daily,
            Self::PostPublished { .. } => EventKind::PostPublished,
            Self::PostUpdated { .. } => EventKind::PostUpdated,
            Self::CommentApproved { .. } => EventKind::CommentApproved,
        }
    }
}

/// A published post's public fields, as its page shows them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostRef {
    pub id: i64,
    pub slug: String,
    /// The post's full public address.
    pub url: String,
    pub title: String,
    /// ms since the epoch (UTC).
    pub published_at: i64,
    pub updated_at: i64,
    /// Tag names.
    #[serde(default)]
    pub tags: Vec<String>,
}

/// A newly visible comment: ids and time only. Its text and shown name are read with
/// `comments.list`; nothing that names or locates the commenter is ever sent in an event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentRef {
    pub id: i64,
    pub post_id: i64,
    pub created_at: i64,
}

/// The plugin Worker's answer to one event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispatchReport {
    pub outcome: DispatchOutcome,
    /// Outside fetches and API calls it used.
    pub fetches: u32,
    pub calls: u32,
    /// A code for the System log when the outcome is not `ok` (the plugin's error name, or the
    /// runtime's: `plugin.not_bundled`, `plugin.api_unsupported`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchOutcome {
    Ok,
    /// The plugin threw or rejected.
    Failed,
    /// It went past a per-event allowance; the runtime stopped what it could.
    OverBudget,
    /// The deployed plugin Worker does not carry this plugin (installed, not yet deployed).
    NotBundled,
}

/// What the deployed plugin Worker carries, for the admin's "not deployed yet" line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeInfo {
    /// The newest contract number its runtime speaks.
    pub api: u32,
    pub plugins: Vec<BundledPlugin>,
    /// Parts installed in this D1 that this Worker no longer carries; the reconcile after a
    /// restore or rollback sends each `uninstall`. Absent from an older runtime: read as none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stale: Vec<StalePlugin>,
}

/// A part with install state in the plugin Worker's D1 but no code in the Worker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StalePlugin {
    pub name: String,
    /// The version whose `install` succeeded.
    pub installed: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundledPlugin {
    pub name: String,
    pub version: String,
    /// The version whose `install` succeeded in this plugin Worker's D1, if any. Kept in that
    /// D1, so a restored or emptied one asks for `install` again on its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed: Option<String>,
}
