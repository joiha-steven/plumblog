//! The route table's vocabulary: methods, access, field types, body kinds and the `Route` record.

use super::{MAX_MEDIA_BODY, MAX_VARIANT_BODY, Permission};

impl Route {
    /// The body cap the reference states: what every site takes. The media routes accept more
    /// on a paid plan (`plan::Limits`), so their route cap is the largest plan's and the
    /// reference says the free plan's.
    #[must_use]
    pub fn documented_max_body(&self) -> usize {
        let free = &crate::plan::FREE;
        if self.max_body == MAX_MEDIA_BODY {
            free.media_body_max
        } else if self.max_body == MAX_VARIANT_BODY {
            free.variant_body_max
        } else {
            self.max_body
        }
    }
}

/// A Cloudflare Workers rate limiting binding: at most `limit` calls per key in `period`
/// seconds, counted per data centre and approximately (docs/ARCHITECTURE.md, Rate limits).
/// A binding's numbers are fixed at deploy, so `blog deploy` and tools/wrangler.dev.toml declare
/// each of [`RateLimit::declared`] on every plan, and a plan with more counts a caller over
/// [`RateLimit::buckets`] keys: the admin's plan choice applies at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RateLimit {
    pub binding: &'static str,
    pub limit: u32,
    pub period: u32,
}

/// Anonymous searches the cache did not answer, per client address.
pub const SEARCH_LIMIT_BINDING: &str = "SEARCH_LIMIT";
/// API and MCP writes, uploads included, per user (all its tokens and sessions).
pub const WRITE_LIMIT_BINDING: &str = "WRITE_LIMIT";

impl RateLimit {
    /// The search binding with the numbers of `plan`'s limits table.
    #[must_use]
    pub fn search(plan: crate::plan::Plan) -> Self {
        let r = plan.limits().search_rate;
        Self {
            binding: SEARCH_LIMIT_BINDING,
            limit: r.limit,
            period: r.period,
        }
    }

    /// The write binding with the numbers of `plan`'s limits table.
    #[must_use]
    pub fn write(plan: crate::plan::Plan) -> Self {
        let r = plan.limits().write_rate;
        Self {
            binding: WRITE_LIMIT_BINDING,
            limit: r.limit,
            period: r.period,
        }
    }

    /// Both bindings, as every deploy declares them: the free plan's numbers.
    #[must_use]
    pub fn declared() -> [Self; 2] {
        let free = crate::plan::Plan::Free;
        [Self::search(free), Self::write(free)]
    }

    /// How many keys of its binding one caller has: these numbers over the declared ones.
    #[must_use]
    pub fn buckets(self) -> u32 {
        let [search, write] = Self::declared();
        let declared = if self.binding == SEARCH_LIMIT_BINDING {
            search
        } else {
            write
        };
        self.limit / declared.limit
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}

/// Who may call a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Any signed-in user or token, a `read` token included.
    Read,
    /// The role or the token's effective scope must hold it.
    Require(Permission),
}

/// JSON type of a field. Query and path values arrive as text and are parsed to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Str,
    /// An integer in the i64 range; never a float.
    Int,
    Bool,
    /// An integer or `null` (clears the value).
    IntOrNull,
    /// An array of integers.
    IntList,
    /// Any JSON value (setting and option values), stored as sent after a strict parse.
    Json,
}

impl Type {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Str => "string",
            Self::Int => "integer",
            Self::Bool => "boolean",
            Self::IntOrNull => "integer|null",
            Self::IntList => "integer[]",
            Self::Json => "json",
        }
    }

    /// JSON Schema of a value of this type, for MCP tool input schemas.
    #[must_use]
    pub const fn json_schema(self) -> &'static str {
        match self {
            Self::Str => r#"{"type":"string"}"#,
            Self::Int => r#"{"type":"integer"}"#,
            Self::Bool => r#"{"type":"boolean"}"#,
            Self::IntOrNull => r#"{"type":["integer","null"]}"#,
            Self::IntList => r#"{"type":"array","items":{"type":"integer"}}"#,
            // Any JSON value: the empty schema.
            Self::Json => "{}",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum In {
    Path,
    Query,
    Body,
}

impl In {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Path => "path",
            Self::Query => "query",
            Self::Body => "body",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field {
    pub name: &'static str,
    pub ty: Type,
    pub at: In,
    pub required: bool,
}

pub(super) const fn path(name: &'static str) -> Field {
    Field {
        name,
        ty: Type::Int,
        at: In::Path,
        required: true,
    }
}
/// A path segment that is a name (setting key, theme or plugin), not an id.
pub(super) const fn path_name(name: &'static str) -> Field {
    Field {
        name,
        ty: Type::Str,
        at: In::Path,
        required: true,
    }
}
pub(super) const fn query_req(name: &'static str, ty: Type) -> Field {
    Field {
        name,
        ty,
        at: In::Query,
        required: true,
    }
}
pub(super) const fn query(name: &'static str, ty: Type) -> Field {
    Field {
        name,
        ty,
        at: In::Query,
        required: false,
    }
}
pub(super) const fn req(name: &'static str, ty: Type) -> Field {
    Field {
        name,
        ty,
        at: In::Body,
        required: true,
    }
}
pub(super) const fn opt(name: &'static str, ty: Type) -> Field {
    Field {
        name,
        ty,
        at: In::Body,
        required: false,
    }
}

/// Every route, so the router's `match` is exhaustive: a route in the table without a
/// handler does not compile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RouteId {
    Reference,
    Me,
    PostList,
    PostGet,
    PostCreate,
    PostUpdate,
    PostTrash,
    PostRestore,
    PostDelete,
    TagList,
    TagTop,
    TagSections,
    TagSectionsSet,
    TagGet,
    TagCreate,
    TagUpdate,
    TagDelete,
    TagUsage,
    TagMerge,
    SeriesList,
    SeriesGet,
    SeriesCreate,
    SeriesUpdate,
    SeriesDelete,
    SeriesUsage,
    SeriesMerge,
    MediaList,
    MediaGet,
    MediaUsage,
    MediaUncleaned,
    MediaUpload,
    MediaUploadStart,
    MediaUploadGet,
    MediaUploadPart,
    MediaUploadComplete,
    MediaUploadAbort,
    MediaUpdate,
    MediaDelete,
    MediaOriginal,
    MediaVariant,
    CommentList,
    CommentQueue,
    CommentCounts,
    CommentReply,
    CommentSetup,
    CommenterShow,
    CommenterSetStatus,
    CommentModerate,
    CommentDelete,
    WebhookList,
    WebhookCreate,
    WebhookUpdate,
    WebhookDelete,
    WebhookRotateSecret,
    UserList,
    LogList,
    StatsGet,
    StatsPost,
    UserRole,
    UserDisabled,
    UserDelete,
    InviteList,
    InviteCreate,
    InviteRevoke,
    RedirectList,
    RedirectPut,
    RedirectDelete,
    SettingList,
    SettingPut,
    SettingDelete,
    TimezoneList,
    SiteIcons,
    SiteIconPut,
    ThemeList,
    ThemeDeclarations,
    ThemeOptions,
    ThemeOptionPut,
    ThemeOptionsDelete,
    PluginList,
    PluginPut,
    PluginUninstall,
    PluginDeclarations,
    PluginOptions,
    PluginOptionPut,
    PluginOptionsDelete,
    PackageList,
    PackageBlobPut,
    PackageThemeInstall,
    PackageZipInstall,
    PackageUpdateInstall,
    PackageThemeActivate,
    PackagePluginActivate,
    PackageThemeRemove,
    PackagePluginRemove,
    PackagePluginRemoveAll,
    PackagePluginRemoveWithToken,
    PluginJobsDeploy,
    UpdateStatus,
    UpdateToken,
    UpdateTokenView,
    UpdateTurnstile,
    UpdateRun,
    UpdateProbe,
    BackupStatus,
}

/// What a request body is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Body {
    /// A strict JSON object of the body fields.
    Json,
    /// The raw bytes of an original image; its metadata comes in query fields.
    Original,
    /// One part of an upload in parts, streamed to R2 unread; `Content-Length` must be the
    /// part's exact size.
    Part,
    /// Raw bytes handed on as a stream the wasm never reads; `Content-Length` must be declared
    /// and within the cap.
    Stream,
}

impl Body {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Original => "original",
            Self::Part => "part",
            Self::Stream => "stream",
        }
    }
}

/// Who makes a resource's derived files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variants {
    /// The admin's in-browser AVIF encoder (issue #13); the API stores the original only.
    AdminEncoder,
}

impl Variants {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AdminEncoder => "admin_encoder",
        }
    }
}

/// A create that may answer an item that already exists instead of making a second one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dedupe {
    /// The caller's item with the same `sha256` query field (lowercase hex SHA-256 of the
    /// body, which R2 verifies on the put): answered unchanged with [`Self::status`], nothing
    /// written. Another uploader's identical bytes make their own item; no `sha256`, no dedupe.
    /// While anonymity mode is on only an item the server stripped answers; one stored while
    /// it was off is skipped and the upload is stripped into a new item.
    UploaderSha256,
}

impl Dedupe {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UploaderSha256 => "uploader_sha256",
        }
    }

    /// The optional field the match is on; R2 verifies it against the body on the put.
    #[must_use]
    pub const fn field(self) -> &'static str {
        match self {
            Self::UploaderSha256 => "sha256",
        }
    }

    /// The status of an answer that found the existing item (the route's own `status` is
    /// the one for a new item).
    #[must_use]
    pub const fn status(self) -> u16 {
        match self {
            Self::UploaderSha256 => 200,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    pub id: RouteId,
    pub method: Method,
    /// `{name}` segments are path fields.
    pub path: &'static str,
    pub access: Access,
    /// Checked too when the input calls for them (publishing, another author's post).
    pub also: &'static [Permission],
    /// Values of the `key` path field only a session may use (see [`SESSION_ONLY_SETTINGS`]).
    pub session_only_keys: &'static [&'static str],
    /// Only a signed-in session may call it: an API token, even an owner one, gets 403
    /// `auth.forbidden` (user admin: a leaked token must not mint owners or lock them out).
    pub session_only: bool,
    pub fields: &'static [Field],
    pub max_body: usize,
    pub body: Body,
    /// Set where derived files (image sizes) are not made by the API.
    pub variants: Option<Variants>,
    /// Set where an existing item may be answered instead of a new one.
    pub dedupe: Option<Dedupe>,
    pub status: u16,
    /// A sentence the reference shows for a behaviour the table cannot express (empty: none).
    pub note: &'static str,
    /// Name of the response shape; `none` for an empty 204; [`ORIGINAL`] for the stored bytes
    /// themselves.
    pub response: &'static str,
}
