//! Plugin Worker to blog Worker: the permissioned API. Each event comes with a handle bound to
//! one plugin; every call on it is one [`ApiRequest`] answered by one [`ApiResponse`]. The blog
//! checks the plugin's permissions and allowances on every call, never the plugin Worker.

use serde::{Deserialize, Serialize};

use super::{PostRef, ResultKey, ServerPermission};

/// `{"op": "posts.list", ...}`. Unknown fields are ignored; an unknown `op` is answered
/// `plugin.unsupported`, so a plugin written for a newer core can tell and carry on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum ApiRequest {
    /// Published posts, newest update first. Needs `posts.read`.
    #[serde(rename = "posts.list")]
    PostsList {
        /// The `next` of the previous page.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cursor: Option<String>,
        /// At most [`super::MAX_PAGE`]; absent means that.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
        /// Only posts updated at or after this time (ms).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        updated_since: Option<i64>,
    },
    /// One published post with its Markdown source. Needs `posts.read`.
    #[serde(rename = "posts.get")]
    PostsGet { id: i64 },
    /// Approved comments of one published post, oldest first. Needs `comments.read`.
    #[serde(rename = "comments.list")]
    CommentsList {
        post_id: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cursor: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
    },
    /// Store what pages show. An unchanged value writes nothing.
    #[serde(rename = "results.put")]
    ResultsPut {
        key: ResultKey,
        value: serde_json::Value,
    },
    #[serde(rename = "results.delete")]
    ResultsDelete { key: ResultKey },
    /// One System log line under the plugin's name (`plugin.log`).
    #[serde(rename = "log")]
    Log {
        level: LogLevel,
        /// A short stable code of the plugin's own, `[a-z0-9._-]`.
        code: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
}

/// Every `op` this blog answers; one outside it is `plugin.unsupported`, never `bad_request`.
pub const KNOWN_OPS: [&str; 6] = [
    "posts.list",
    "posts.get",
    "comments.list",
    "results.put",
    "results.delete",
    "log",
];

impl ApiRequest {
    /// Read one call. A missing or unknown `op` is [`ApiErrorCode::Unsupported`]; a known `op`
    /// with missing or wrong fields is [`ApiErrorCode::BadRequest`].
    ///
    /// # Errors
    /// The code to answer the plugin with.
    pub fn parse(value: serde_json::Value) -> Result<Self, ApiErrorCode> {
        let known = value
            .get("op")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|op| KNOWN_OPS.contains(&op));
        if !known {
            return Err(ApiErrorCode::Unsupported);
        }
        serde_json::from_value(value).map_err(|_| ApiErrorCode::BadRequest)
    }

    /// The permission the call needs; `None` for the plugin's own results and log.
    #[must_use]
    pub const fn needs(&self) -> Option<ServerPermission> {
        match self {
            Self::PostsList { .. } | Self::PostsGet { .. } => Some(ServerPermission::PostsRead),
            Self::CommentsList { .. } => Some(ServerPermission::CommentsRead),
            Self::ResultsPut { .. } | Self::ResultsDelete { .. } | Self::Log { .. } => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

/// `{"result": "posts", ...}`; a refused call is `{"result": "error", "code": ..., ...}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum ApiResponse {
    Posts {
        posts: Vec<PostRef>,
        /// Absent on the last page.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next: Option<String>,
    },
    Post(Post),
    Comments {
        comments: Vec<Comment>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next: Option<String>,
    },
    /// A write or log call that was done.
    Done,
    Error(ApiError),
}

/// `posts.get`'s answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Post {
    #[serde(flatten)]
    pub post: PostRef,
    pub markdown: String,
}

/// An approved comment as its reader page shows it: no email, address or browser data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    pub id: i64,
    pub post_id: i64,
    /// The name it is shown under.
    pub author: String,
    /// The sanitized HTML the page prints.
    pub html: String,
    pub created_at: i64,
    /// The comment it answers, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiError {
    pub code: ApiErrorCode,
    /// For logs and the plugin's author, never shown to the owner as is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApiErrorCode {
    /// The manifest does not grant what the call needs.
    #[serde(rename = "plugin.permission_denied")]
    PermissionDenied,
    /// No such published post or approved comment thread.
    #[serde(rename = "plugin.not_found")]
    NotFound,
    /// A request the contract does not allow (bad cursor, limit, code).
    #[serde(rename = "plugin.bad_request")]
    BadRequest,
    /// A value over [`super::MAX_RESULT_BYTES`], or rows over [`super::MAX_RESULT_ROWS`].
    #[serde(rename = "plugin.too_large")]
    TooLarge,
    /// Past [`super::MAX_CALLS_PER_EVENT`] or the event's time.
    #[serde(rename = "plugin.over_budget")]
    OverBudget,
    /// The blog could not answer now (storage failed); worth trying on a later event.
    #[serde(rename = "plugin.unavailable")]
    Unavailable,
    /// An `op` this blog does not know (written for a newer core).
    #[serde(rename = "plugin.unsupported")]
    Unsupported,
}

impl ApiErrorCode {
    /// The code as the wire and the System log write it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PermissionDenied => "plugin.permission_denied",
            Self::NotFound => "plugin.not_found",
            Self::BadRequest => "plugin.bad_request",
            Self::TooLarge => "plugin.too_large",
            Self::OverBudget => "plugin.over_budget",
            Self::Unavailable => "plugin.unavailable",
            Self::Unsupported => "plugin.unsupported",
        }
    }
}
