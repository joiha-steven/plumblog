//! The `/api/v1` route table: the one source for the Worker's router, `GET /api/v1/reference`
//! and `blog guide api`, so the reference cannot drift from what is served. Pure data, no
//! prose: user-facing text belongs to locales and guides.

use crate::Permission;

/// Request body cap for most routes; auth and taxonomy bodies are a few hundred bytes.
pub const MAX_BODY: usize = 8 * 1024;
/// Request body cap for post routes: room for a ~20k-word post with code, math and images
/// (docs/ARCHITECTURE.md, Budgets).
pub const MAX_POST_BODY: usize = 160 * 1024;
/// Request body cap for a media upload (the original image bytes), the largest any plan takes
/// (`plan::PAID`); the Worker narrows it to the site's plan (`Limits::media_body_max`) before it
/// reads the body. Under the Workers request-body limit of every plan (100 MB on Free) and
/// well inside the 128 MB isolate memory, since the Worker holds the whole body to check its
/// header (docs/ARCHITECTURE.md, Budgets).
pub const MAX_MEDIA_BODY: usize = crate::plan::PAID.media_body_max;

/// Staged files (originals and sizes, over all items) one media clean commit may name. The
/// Worker HEADs each before its D1 batch and again after it, and the Free plan allows a request
/// 50 subrequests: 18 files are 36 HEADs, plus about 10 more (principal, write counter, the
/// mode, row and in-use reads, the batch, the log entry, a possible undo batch). Worst case,
/// items with an original and all 8 sizes, that is 2 items a commit; originals alone are held
/// to [`MAX_CLEAN_COMMIT_ITEMS`].
pub const MAX_CLEAN_COMMIT_OBJECTS: usize = 18;
/// Items one media clean commit may name. Each item adds one `instr`/REPLACE per text in every
/// full scan, so time grows with items while rows read do not: 18 originals at 15k posts of 6 KB
/// took 25 s natively, next to D1's 30 s query limit. 6 leaves the margin.
pub const MAX_CLEAN_COMMIT_ITEMS: usize = 6;
/// Where cleaned copies of media live, and stay (R2 cannot rename): the Worker writes under it,
/// `blog media clean` lists it for leftover copies to discard.
pub const MEDIA_CLEAN_PREFIX: &str = "media-clean/";
/// Keys one media clean discard may name: the Worker HEADs each (its upload time), so 30 keep
/// the request near 36 subrequests with the principal, under the Free plan's 50.
pub const MAX_CLEAN_DISCARD_KEYS: usize = 30;
/// HEADs one media clean trash call may make before deleting: the current files of the items it
/// deletes old keys of. 36 keep it near 42 subrequests with the principal, under the Free plan's
/// 50. `blog media clean` uses it to estimate how many trash calls a run makes.
pub const MAX_CLEAN_TRASH_HEADS: usize = 36;
/// A media clean discard keeps copies younger than this (ms). A commit sees its copies before
/// its batch and again after it (undoing itself when one went), so a discard racing it cannot
/// break the item; this only keeps a run's copies safe while that run is plausibly still going
/// (a commit takes seconds; five minutes leaves room for a slow client between its stages).
pub const CLEAN_DISCARD_MIN_AGE_MS: u64 = 5 * 60 * 1000;
/// The media clean trash keeps old keys queued less than this ago (ms, the unit of
/// `media_trash.at`). A discard that read the references before a commit's batch may delete
/// that commit's new copies after it; the commit's own HEADs after the batch catch that and undo
/// it, but only while it still runs. Trash HEADs the current files and then deletes the old
/// ones, so if it ran inside that window both could go. Waiting longer than a commit or discard
/// request can live (a D1 query stops at 30 s; each has a few dozen subrequests more) means the
/// discard's delete has landed and the commit has looked again before trash looks, so trash sees
/// a missing file and keeps the old one.
pub const CLEAN_TRASH_MIN_AGE_MS: i64 = 2 * 60 * 1000;
/// Request body cap for one size of an item (`POST /api/v1/media/{id}/variants`): an AVIF or
/// WebP of at most 2400 px wide, or the original's width, stays far under it. The largest any
/// plan takes; narrowed to the site's plan like [`MAX_MEDIA_BODY`].
pub const MAX_VARIANT_BODY: usize = crate::plan::PAID.variant_body_max;
/// `PUT /api/v1/plugins/{name}/options/{key}`: a code option holds up to 65,536 characters
/// (`plumblog_render::options::CODE_MAX`), and JSON may spend up to six bytes on one (`\u001f`),
/// so any value its field accepts fits. Every other option is held to [`MAX_BODY`] by the
/// handler once it knows the field.
pub const MAX_CODE_OPTION_BODY: usize = 6 * 65_536 + 1024;
/// Request body cap for `POST /mcp`: the largest JSON route body (a code plugin option,
/// [`MAX_CODE_OPTION_BODY`]) plus the JSON-RPC envelope around it (`jsonrpc`, `id`, `method`,
/// `params.name`, `_meta`), about 150 bytes from real clients; 4 KiB leaves room for any sane id
/// or progress token. The tool's own body is checked again against its route's cap once it is
/// split out of the message, so every other tool keeps its own limit.
pub const MCP_MAX_BODY: usize = MAX_CODE_OPTION_BODY + 4 * 1024;
/// Image types a media upload accepts (the upload's `mime` field).
pub const MEDIA_MIMES: &[&str] = &[
    "image/avif",
    "image/webp",
    "image/jpeg",
    "image/png",
    "image/gif",
];
/// The `response` of a route that answers with a media item's stored original: the raw
/// bytes, `Content-Type` the item's `mime`, not JSON (errors are JSON as everywhere).
pub const ORIGINAL: &str = "original";
/// Largest `limit` a list accepts.
pub const MAX_LIMIT: u32 = 100;
/// `limit` when none is given.
pub const DEFAULT_LIMIT: u32 = 20;
/// Most characters of `q` on `GET /api/v1/posts`; the search keeps at most eight words of it.
pub const MAX_POST_SEARCH: usize = 100;
/// Settings only a signed-in session may write or clear; an API token gets 403
/// `auth.forbidden`. The origin is what browser writes and passkeys are checked against, so
/// changing it can lock the owner out, like the `/api/auth` routes tokens may not use. The
/// Turnstile site key guards sign-in: a leaked owner token must not be able to turn it off.
/// The daily upload cap joins them: a leaked owner token must not lift it and fill R2; so
/// does the daily write budget: a leaked token must not lift it and spend D1's day.
/// The anonymity switch joins them: a leaked owner token must not turn it off and start
/// collecting again.
pub const SESSION_ONLY_SETTINGS: &[&str] = &[
    "origin",
    ANONYMITY_SETTING,
    "turnstile_site_key",
    UPLOAD_DAILY_BYTES_SETTING,
    WRITE_DAILY_ROWS_SETTING,
    crate::plan::PLAN_SETTING,
];

/// The only routes a [`crate::TokenScope::MediaClean`] token reaches (an owner's, as a session
/// with `settings.manage` does); every other route, reads included, answers it 403.
pub const MEDIA_CLEAN_ROUTES: &[RouteId] = &[
    RouteId::MediaCleanStage,
    RouteId::MediaCleanCommit,
    RouteId::MediaCleanDiscard,
    RouteId::MediaCleanTrash,
    RouteId::MediaCleanStatus,
];

/// Sizes of the PNG renderings of the site icon the admin uploads (`PUT /api/v1/site/icons/{size}`):
/// 180 is the iOS `apple-touch-icon`, 192 and 512 the manifest's PNG icons.
pub const ICON_PNG_SIZES: [u16; 3] = [180, 192, 512];
/// The setting that records which inputs each size was drawn from (the hash `GET
/// /api/v1/site/icons` gives), in [`ICON_PNG_SIZES`] order. Only an upload writes them: the
/// generic settings routes refuse these keys, so a hash can never point at bytes it did not draw.
pub const ICON_PNG_SETTINGS: [&str; 3] = [
    "site_icon_png_180",
    "site_icon_png_192",
    "site_icon_png_512",
];
/// Body cap for one icon PNG. A 512x512 RGBA canvas export of a flat icon is tens of
/// KiB, and of a photo-like owner icon a few hundred at most; 512 KiB keeps that and stays far
/// below what a Worker can hold, so a wrong upload fails as 413 instead of filling R2.
pub const MAX_ICON_PNG_BODY: usize = 512 * 1024;

/// Setting: most bytes the API stores in a UTC day, originals and sizes together.
pub const UPLOAD_DAILY_BYTES_SETTING: &str = "upload_daily_bytes";

/// Setting: the largest file uploaded in parts (decision 2026-12-07-chunked-upload). Not
/// session only: the daily upload cap, which is, still bounds what a leaked token can store.
pub const FILE_UPLOAD_MAX_SETTING: &str = "media_file_max_bytes";
/// Bytes of every part of an upload in parts but the last: R2 needs equal parts of at least
/// 5 MiB, and the Worker streams each to R2 without holding it.
pub const UPLOAD_PART_BYTES: usize = 10 * 1024 * 1024;
/// The largest object the library stores: the top of [`FILE_UPLOAD_MAX_SETTING`]. Paths that
/// serve or read an original refuse a row past it (it was not written by this API); pictures
/// alone (sizes, media clean) stay at [`MAX_MEDIA_BODY`].
pub const MAX_STORED_OBJECT: i64 = 5 * 1024 * 1024 * 1024;
/// How long an upload in parts may stay unfinished (ms) before the cron aborts it.
pub const UPLOAD_PARTS_TTL_MS: i64 = 24 * 60 * 60 * 1000;

/// Setting: most D1 rows the writes of one user (all its API tokens and, but for the owner,
/// its sessions) may write in a UTC day (the owner's own session is not capped). The default is
/// a quarter of the plan's day (`plan::Limits::write_daily_rows`): one leaked token cannot spend
/// more, leaving the owner and readers' comments room, while thousands of agent saves still fit.
pub const WRITE_DAILY_ROWS_SETTING: &str = "write_daily_rows";
/// D1 rows a `site_lang`/`site_languages` change (not a `multilang` flip) may read in its one
/// settings statement (the listing rebuild, `crates/worker/src/api/v1/lang_budget.rs`): about
/// 0.6 s of SQLite at the rate measured in decision 2026-12-01-language-change-budget, far
/// below D1's 30 s per statement. A bound on one statement's time, so the same on every plan
/// (the plan's day is not what limits it). Its writes have no per-save cap, only the plan's day
/// (`plan::Limits::d1_daily_rows`) and the caller's: adding a language must keep working up to
/// about 18,000 posts in pairs.
pub const LANGUAGE_CHANGE_MAX_READS: i64 = 1_000_000;
/// D1 rows one `multilang` flip may read in its one settings statement
/// (`crates/worker/src/api/v1/lang_budget.rs`): turning multilang on lists every frozen language
/// again in one statement, so a site with several frozen languages could spend most of the Free
/// day in one save. 2,000,000 reads are about 1.2 s of SQLite at the rate measured in decision
/// 2026-12-01-language-change-budget; a bound on one statement's time, the same on every plan.
pub const MULTILANG_FLIP_MAX_READS: i64 = 2_000_000;
/// D1 rows one `multilang` flip may write: 40,000, two fifths of the Free day, on every plan
/// (the statement's time bounds it, as for reads).
pub const MULTILANG_FLIP_MAX_ROWS: i64 = 40_000;
/// D1 rows a write under `write_daily_rows` reserves in its day before it runs, replaced by
/// its real count after. About one draft save (26 to 42 rows measured, 2026-11-30): writes in
/// flight together cannot all pass just under the cap, and a typical one passes it by a row or
/// two at most.
pub const WRITE_ROWS_ESTIMATE: i64 = 40;

/// Setting: how the site uses its languages (decision 2026-12-01-multilang-switch), a JSON
/// string. `by_lang`: every language of `site_languages` is listed on its own. `off`, or no
/// row (a new site): the whole site is in `site_lang` and `site_languages` is only kept, so
/// turning `by_lang` back on restores it. Migration 0021 reads it the same way.
pub const MULTILANG_SETTING: &str = "multilang";

/// Setting: anonymity mode (docs/decisions/2026-12-05-anonymity-mode.md), JSON `true` or
/// `false`; no row is off. While on, the store keeps no sign-in log entries, passkey names or
/// last-used times, revoked tokens, used invites or time zone; the log keeps
/// [`ANONYMITY_LOG_DAYS`]; public dates carry the day only; uploads lose every metadata block.
pub const ANONYMITY_SETTING: &str = "anonymity";
/// Days of system log kept while anonymity mode is on (90 otherwise).
pub const ANONYMITY_LOG_DAYS: u32 = 7;

/// Setting: the reader's main menu (docs/decisions/2026-12-07-menu-tags.md), a JSON array of
/// distinct positive tag ids in menu order, at most [`MAX_MENU_TAGS`]; `[]` or no row is no menu.
pub const SITE_MENU_TAGS_SETTING: &str = "site_menu_tags";
/// Most tags the main menu holds.
pub const MAX_MENU_TAGS: usize = 6;

/// The two values of [`MULTILANG_SETTING`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Multilang {
    #[default]
    Off,
    ByLang,
}

impl Multilang {
    pub const ALL: [Self; 2] = [Self::Off, Self::ByLang];

    /// The stored word, never renamed once shipped (D1 rows and migration 0021 hold it).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::ByLang => "by_lang",
        }
    }

    /// Exactly one of the stored words.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.as_str() == s)
    }
}

/// A setting whose value the API checks: an integer in `min..=max`, `default` while unset.
/// The declaration holds the Free plan's default and the largest plan's range; the Worker
/// swaps in the site's plan with [`IntSetting::for_plan`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IntSetting {
    pub key: &'static str,
    pub min: i64,
    pub max: i64,
    pub default: i64,
}

impl IntSetting {
    /// The same setting with the default of `plan`'s limits table (the range is the table's
    /// too): what a site on that plan reads while the setting is unset.
    #[must_use]
    pub fn for_plan(self, plan: crate::plan::Plan) -> Self {
        let l = plan.limits();
        match self.key {
            UPLOAD_DAILY_BYTES_SETTING => Self {
                default: l.upload_daily_bytes,
                ..self
            },
            FILE_UPLOAD_MAX_SETTING => Self {
                default: l.file_upload_max,
                ..self
            },
            WRITE_DAILY_ROWS_SETTING => Self {
                default: l.write_daily_rows,
                max: l.write_daily_rows_max,
                ..self
            },
            _ => self,
        }
    }
}

/// Every setting with a checked value; any other key takes any JSON value.
pub const INT_SETTINGS: &[IntSetting] = &[
    IntSetting {
        key: UPLOAD_DAILY_BYTES_SETTING,
        // 0 stops uploads.
        min: 0,
        max: crate::plan::UPLOAD_DAILY_BYTES_MAX,
        default: crate::plan::FREE.upload_daily_bytes,
    },
    IntSetting {
        key: WRITE_DAILY_ROWS_SETTING,
        // 0 stops writes by tokens and non-owner sessions; the range is the largest plan's:
        // ten times its day.
        min: 0,
        max: crate::plan::PAID.write_daily_rows_max,
        default: crate::plan::FREE.write_daily_rows,
    },
    IntSetting {
        key: FILE_UPLOAD_MAX_SETTING,
        // The single upload's cap (`plan::Limits::media_body_max`, pinned by a test): a file up
        // to it goes in one request.
        min: 20 * 1024 * 1024,
        max: MAX_STORED_OBJECT,
        default: crate::plan::FREE.file_upload_max,
    },
];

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
/// `blog deploy` and tools/wrangler.dev.toml declare each of [`RateLimit::all`].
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

    /// Both bindings, as `blog deploy` declares them.
    #[must_use]
    pub fn all(plan: crate::plan::Plan) -> [Self; 2] {
        [Self::search(plan), Self::write(plan)]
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

const fn path(name: &'static str) -> Field {
    Field {
        name,
        ty: Type::Int,
        at: In::Path,
        required: true,
    }
}
/// A path segment that is a name (setting key, theme or plugin), not an id.
const fn path_name(name: &'static str) -> Field {
    Field {
        name,
        ty: Type::Str,
        at: In::Path,
        required: true,
    }
}
const fn query_req(name: &'static str, ty: Type) -> Field {
    Field {
        name,
        ty,
        at: In::Query,
        required: true,
    }
}
const fn query(name: &'static str, ty: Type) -> Field {
    Field {
        name,
        ty,
        at: In::Query,
        required: false,
    }
}
const fn req(name: &'static str, ty: Type) -> Field {
    Field {
        name,
        ty,
        at: In::Body,
        required: true,
    }
}
const fn opt(name: &'static str, ty: Type) -> Field {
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
    MediaCleanStage,
    MediaCleanCommit,
    MediaCleanDiscard,
    MediaCleanTrash,
    MediaCleanStatus,
    CommentList,
    CommentQueue,
    CommentCounts,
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
    PluginDeclarations,
    PluginOptions,
    PluginOptionPut,
    PluginOptionsDelete,
    UpdateStatus,
    UpdateToken,
    UpdateRun,
    UpdateProbe,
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
}

impl Body {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Original => "original",
            Self::Part => "part",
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

/// `{name}` may be `_active` on the two theme read routes: the theme that renders (never a real
/// name: those start with a letter). The router serves it through `{name}`; writes refuse it.
const ACTIVE_THEME_NOTE: &str = "`{name}` may be `_active`: the theme that renders now (read only; PUT and DELETE refuse it, 400 `input.invalid`)";

/// Search on the posts list (decision 2026-12-03-admin-post-search): what the table cannot say.
const POST_LIST_NOTE: &str = "`q` (1-100 characters) searches title and body of every status, drafts and trash included, with the other filters and the same order and paging: each word (at most eight; accents and case ignored) must start a word of the post. Punctuation and search operators are plain text, and `q` without a letter or digit matches nothing. A word of one or two letters starts so many words that it is slow on a large site (near a second at 15,000 posts): send three or more where you can. `counts` ignore `q`. Outside the trash a translation group is one row (its version with the smallest id that passes the filters), `langs` lists every version of the group (`id`, `lang`, `status`), and the `counts` of the live statuses count rows as shown; the trash lists and counts every version, each restorable on its own";

/// The language rules of a post save (decision 2026-12-01-multilang-switch, "Off: writing
/// posts"): what an AI client must know before it picks `lang`.
const POST_CREATE_NOTE: &str = "`lang` is optional: without it the post is in the site's main language (`site_lang`). Any `lang` is allowed while `multilang` is off too: a translation (`translation_of`) is read at `/<lang>/<slug>` and keeps its own slug, while a post that is its group's own (no other live version in the main language or with a smaller id) is served at `/<slug>`, so publishing one at a `/<slug>` another listed post or page already has is refused with 409 `store.conflict`, `field` `slug` and the other post's `post_id`. A group has one version per language: a second one in the same `lang` is refused with 409 `store.conflict`, `field` `lang` and the existing version's `post_id`";

const POST_UPDATE_NOTE: &str = "Without `lang` the post keeps its language. Any `lang` is allowed while `multilang` is off; publishing, or changing the slug, language or kind of a live post, so that it is its group's own post at a `/<slug>` another listed post or page has is refused with 409 `store.conflict`, `field` `slug` and the other post's `post_id`; moving it to a `lang` its group already has is refused with 409 `store.conflict`, `field` `lang` and that version's `post_id`";

const ICON_PUT_NOTE: &str = "`{size}` is 180, 192 or 512; the body is a PNG (`Content-Type: image/png`) of exactly that many pixels square; `hash` is the `hash` of `GET /api/v1/site/icons` the PNG was drawn from. A re-upload replaces the size; the reader links it only while `hash` is current";

const MEDIA_CLEAN_STAGE_NOTE: &str = "Only while anonymity mode is on (409 `media.anonymity_off` otherwise). Copies one part of the item, stripped of every metadata block, to a new key under `media-clean/`; the item itself is unchanged. `part` `\"original\"` picks a new random `stem`; a variant (`part` = its index in `variants`) needs that `stem`. An item marked stripped (see the status route) answers `clean` true and copies nothing; any other item is copied, even with no metadata left, since the copy also drops the file name. A variant's answer has its `sha256`; the original's has `sha256` null (it is not hashed) and the `etag` to send back in the commit. A copy counts against the daily upload cap (429 `media.daily_quota`)";

const MEDIA_CLEAN_COMMIT_NOTE: &str = "Commits one or more staged items in one transaction: `items` is a list of {id, stem, `original` {key, bytes, etag}, `variants` (one entry per variant {index, key, bytes, sha256}, in order)}. Each item points at its staged copies and its old file names are rewritten in posts, their revisions and search text, comments, bios, series, pending webhook payloads, `site_icon`, `site_image` and extension options; posts' versions move, so an open editor gets the usual conflict. At most 6 items and 18 files (originals plus variants, over all items) a call, else 413 `media.clean_too_many` (`limit_items`, `items`, `limit_objects`, `objects`), nothing changed: an item with 8 variants is 9 files, so 2 such items fit. All or nothing: when any item fails (bad body, a staged copy missing, another clean committed first: 409 `media.clean_conflict`), nothing in the call changes and the error's `media_id` names that item. Deletes nothing: `old_keys_left` lists the old objects it queued; call `POST /api/v1/media/clean/trash` after. `d1_rows_read` and `d1_rows_written` are what D1 counted for the commit's batch (0 when nothing was committed). The same call sent again after it landed answers 200; items already on their copies are skipped and list nothing";

const MEDIA_CLEAN_DISCARD_NOTE: &str = "Deletes staged copies no item uses: every key must start with `media-clean/` (else 400, nothing deleted); a key an item uses, or whose stem an item uses, is kept and listed in `in_use`, a copy younger than 5 minutes in `young` (send it again later); at most 30 keys. Send only the keys of your own run, after its commit answered: never those of a commit still running";

const MEDIA_CLEAN_STATUS_NOTE: &str = "What is left to clean, for an estimate and to resume: `left` items the server has not marked stripped (an upload made while the mode is on and a committed clean mark an item; a size added while the mode is off clears the mark; the file name never counts), `objects_left` their files (originals plus variants), `trash_queued` old keys waiting for the trash route, `files_kept` the files and videos, which are never cleaned (a PDF, Office file or video carries names or places that cannot be removed; `stage` and `commit` refuse them with 415 `media.type_refused`) and are not in `left`. Cheap by default (one pass over the media table and the trash queue), `rows_per_batch` null. With `cost=true` it also gives `rows_per_batch`, the D1 rows one typical commit reads: every row of posts, revisions, search text, comments, users, series, extension options and pending webhook deliveries, plus a fixed part and parts per item, per post showing the item and per file of a batch filled to the item and file caps (measured against D1's own `d1_rows_read`; never below it, up to about 1.5x above; a post that only links an item is not counted); each of those counts reads its whole table, so that call reads about as many rows as one commit: ask once per run";
const MEDIA_CLEAN_TRASH_NOTE: &str = "Deletes old objects commits queued, a few items per call; `more` says whether to call again. Keys queued less than 2 minutes ago are kept and listed in `young`: call again after that. It first checks every file those items use now exists: one missing deletes nothing (409 `media.clean_missing`). A key any item still uses is never deleted";

const MEDIA_UPLOAD_START_NOTE: &str = "For a file over the single upload's cap (`POST /api/v1/media` takes up to 20 MiB; `bytes` at or under it is 400 `input.invalid`). `bytes` is the exact file size, at most `file_max_bytes` of `GET /api/v1/media/usage` (else 413 `api.body_too_large` with `limit_bytes`); the whole size counts against the daily upload cap now (429 `media.daily_quota`). Refused while anonymity mode is on (409 `media.anonymity_files`) and for a type with a lower cap of its own (text). A picture over 20 MiB is stored as `application/octet-stream`, a file with no sizes; video keeps its type. Location is always removed from pictures and the Worker cannot read a file this large, so a picture goes in parts only from the admin in a signed-in browser, which removes location before splitting and says `scrubbed: true`: a token gets 403 `auth.forbidden`, a session without the flag 400 `input.invalid` (field `scrubbed`). Other types take no flag. Send `parts` parts of `part_bytes` each (the last one the rest) to the part route, then complete. An upload not completed within 24 hours (`expires_at`) is aborted";
const MEDIA_UPLOAD_PART_NOTE: &str = "The raw bytes of part `n` (1 to `parts`); `Content-Length` must be exactly `part_bytes`, or the rest for the last part, else 400 `input.invalid` before the body is read. Sending a part again replaces it. Refused with 409 `media.anonymity_files` (the upload aborted) once anonymity mode is on, and 404 after `expires_at`. Answers the upload: `done` lists the parts stored";
const MEDIA_UPLOAD_COMPLETE_NOTE: &str = "Every part must be stored, else 409 `store.conflict` with `missing`, a list of [first, last] ranges of part numbers. Checks the size and sniffs the type from the file's first and last 64 KiB: bytes that are not the declared type delete the upload and are 415 `media.type_refused`. Calling it again answers the same item with 200. Anonymity mode turned on since the start aborts the upload (409 `media.anonymity_files`); past `expires_at` it is 404";
const MEDIA_UPLOAD_ABORT_NOTE: &str = "Deletes the upload and its stored parts; the reserved bytes of parts never sent are given back to today's cap. A completed upload's item is kept";

const WRITE: Access = Access::Require(Permission::WritePost);
const PUBLISH_OR_ANY: &[Permission] = &[Permission::PublishPost, Permission::EditAnyPost];
const DELETE_ANY: &[Permission] = &[Permission::DeleteAnyPost];

const MEDIA_UPLOAD_START: &[Field] = &[
    req("mime", Type::Str),
    req("name", Type::Str),
    opt("alt", Type::Str),
    req("bytes", Type::Int),
    // A picture: the admin removed its location in the browser (see the start note).
    opt("scrubbed", Type::Bool),
];

const POST_FILTERS: &[Field] = &[
    query("kind", Type::Str),
    query("status", Type::Str),
    query("lang", Type::Str),
    query("tag", Type::Int),
    query("series", Type::Int),
    query("author", Type::Int),
    // Words matched in title and body (the reader's search index), with the other filters.
    query("q", Type::Str),
    query("order", Type::Str),
    query("cursor", Type::Str),
    query("limit", Type::Int),
];

const PAGE_FILTERS: &[Field] = &[query("cursor", Type::Str), query("limit", Type::Int)];

/// Tag and series lists: `sort` is `name` (default) or `posts` (most used first, offset cursor).
const TAXON_LIST_FILTERS: &[Field] = &[
    query("sort", Type::Str),
    query("cursor", Type::Str),
    query("limit", Type::Int),
];

const POST_CREATE: &[Field] = &[
    opt("lang", Type::Str),
    req("slug", Type::Str),
    req("title", Type::Str),
    req("markdown", Type::Str),
    opt("kind", Type::Str),
    opt("status", Type::Str),
    opt("published_at", Type::IntOrNull),
    opt("excerpt", Type::Str),
    opt("pinned", Type::Bool),
    opt("comments_enabled", Type::Bool),
    opt("cover_media_id", Type::IntOrNull),
    opt("series_id", Type::IntOrNull),
    opt("series_position", Type::IntOrNull),
    opt("word_goal", Type::IntOrNull),
    opt("tags", Type::IntList),
    opt("translation_of", Type::Int),
    opt("client_id", Type::Str),
];

const POST_UPDATE: &[Field] = &[
    path("id"),
    req("expected_version", Type::Int),
    opt("lang", Type::Str),
    opt("slug", Type::Str),
    opt("title", Type::Str),
    opt("markdown", Type::Str),
    opt("kind", Type::Str),
    opt("status", Type::Str),
    opt("published_at", Type::IntOrNull),
    opt("excerpt", Type::Str),
    opt("pinned", Type::Bool),
    opt("comments_enabled", Type::Bool),
    opt("cover_media_id", Type::IntOrNull),
    opt("series_id", Type::IntOrNull),
    opt("series_position", Type::IntOrNull),
    opt("word_goal", Type::IntOrNull),
    opt("tags", Type::IntList),
];

const ID: &[Field] = &[path("id")];
const MERGE: &[Field] = &[path("id"), req("into", Type::Int)];

const MEDIA: Access = Access::Require(Permission::UploadMedia);
const SETTINGS: Access = Access::Require(Permission::ManageSettings);
const THEMES: Access = Access::Require(Permission::ManageThemes);
const PLUGINS: Access = Access::Require(Permission::ManagePlugins);

const MEDIA_FILTERS: &[Field] = &[
    query("missing_alt", Type::Bool),
    query("unused", Type::Bool),
    query("missing_sizes", Type::Bool),
    query("kind", Type::Str),
    query("cursor", Type::Str),
    query("limit", Type::Int),
];
const MEDIA_UPLOAD: &[Field] = &[
    query_req("name", Type::Str),
    query_req("mime", Type::Str),
    // Pictures only (required then, refused when 0 or off the header); a file or video has none.
    query("width", Type::Int),
    query("height", Type::Int),
    query("alt", Type::Str),
    query("sha256", Type::Str),
    // `true`: the body was scrubbed in the browser; the Worker streams it to R2 unread (`sha256`
    // then required). Browser session only, never with anonymity mode on.
    query("scrubbed", Type::Bool),
];
/// One size the admin encoder made (issue #13). `sha256` is required: R2 verifies it, and a
/// repeat of the same (mime, width) is told apart from a different encoding by it.
const MEDIA_VARIANT: &[Field] = &[
    path("id"),
    query_req("mime", Type::Str),
    query_req("width", Type::Int),
    query_req("height", Type::Int),
    query_req("sha256", Type::Str),
];
/// Cleaning an existing item for anonymity mode (docs/ARCHITECTURE.md, Anonymity mode):
/// `part` is `"original"` or a variant index; `stem` is the one staging the original picked.
const MEDIA_CLEAN_STAGE: &[Field] = &[path("id"), req("part", Type::Json), opt("stem", Type::Str)];
const MEDIA_CLEAN_COMMIT: &[Field] = &[req("items", Type::Json)];
const MEDIA_CLEAN_KEYS: &[Field] = &[req("keys", Type::Json)];
const MODERATE: Access = Access::Require(Permission::ModerateComments);
const COMMENT_QUEUE: &[Field] = &[
    query("status", Type::Str),
    query("cursor", Type::Str),
    query("limit", Type::Int),
];
/// An id-ordered listing: `cursor` is the last id of the previous page.
const BY_ID: &[Field] = &[query("cursor", Type::Str), query("limit", Type::Int)];
const LOG: &[Field] = &[
    query("kind", Type::Str),
    query("level", Type::Str),
    query("code", Type::Str),
    query("actor", Type::Int),
    query("from", Type::Int),
    query("to", Type::Int),
    query("q", Type::Str),
    query("cursor", Type::Str),
    query("limit", Type::Int),
];
/// Analytics reads: an inclusive UTC day range, `YYYY-MM-DD`; default the last 7 days.
const STATS_RANGE: &[Field] = &[query("from", Type::Str), query("to", Type::Str)];
const STATS_POST: &[Field] = &[path("id"), query("from", Type::Str), query("to", Type::Str)];
const VALUE: &[Field] = &[path_name("key"), req("value", Type::Json)];
const USERS: Access = Access::Require(Permission::ManageUsers);
const USER_ROLE: &[Field] = &[path("id"), req("role", Type::Str)];
const USER_DISABLED: &[Field] = &[path("id"), req("disabled", Type::Bool)];
/// `expires_at`: UTC ms; absent = [`INVITE_TTL_MS`] from now, at most [`INVITE_MAX_TTL_MS`].
const INVITE_CREATE: &[Field] = &[req("role", Type::Str), opt("expires_at", Type::Int)];
/// How long an invite stays usable when the owner names no expiry.
pub const INVITE_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// The longest expiry an invite may have: an unused link is a standing way in.
pub const INVITE_MAX_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// The most unused invites `GET /api/v1/invites` answers (the newest): far more than an owner
/// keeps pending, and a bound on one answer however many accumulate.
pub const INVITE_LIST_MAX: u32 = 500;

/// A user-admin route: owner only and session only.
const fn user_admin(
    id: RouteId,
    method: Method,
    path: &'static str,
    fields: &'static [Field],
    status: u16,
    response: &'static str,
) -> Route {
    Route {
        session_only: true,
        ..route(id, method, path, USERS, fields, status, response)
    }
}
const OWNER: &[Field] = &[path_name("name")];
/// `lang`: the language of descriptions (`vi`, `vi-VN`); English when absent or unknown.
const LIST_LANG: &[Field] = &[query("lang", Type::Str)];
/// `GET /api/v1/timezones?resolve=<name>`: also answer the canonical name of one zone or alias.
const TZ_RESOLVE: &[Field] = &[query("resolve", Type::Str)];
/// `lang`: the language of labels and help (`vi`, `vi-VN`); English when absent or unknown.
const DECLARATIONS: &[Field] = &[path_name("name"), query("lang", Type::Str)];
const OWNER_VALUE: &[Field] = &[
    path_name("name"),
    path_name("key"),
    req("value", Type::Json),
];

const fn route(
    id: RouteId,
    method: Method,
    path: &'static str,
    access: Access,
    fields: &'static [Field],
    status: u16,
    response: &'static str,
) -> Route {
    Route {
        id,
        method,
        path,
        access,
        also: &[],
        session_only_keys: &[],
        session_only: false,
        fields,
        max_body: MAX_BODY,
        body: Body::Json,
        variants: None,
        dedupe: None,
        status,
        note: "",
        response,
    }
}

/// The whole `/api/v1` surface.
pub const ROUTES: &[Route] = &[
    route(
        RouteId::Reference,
        Method::Get,
        "/api/v1/reference",
        Access::Read,
        &[],
        200,
        "reference",
    ),
    route(
        RouteId::Me,
        Method::Get,
        "/api/v1/me",
        Access::Read,
        &[],
        200,
        "me",
    ),
    Route {
        note: POST_LIST_NOTE,
        ..route(
            RouteId::PostList,
            Method::Get,
            "/api/v1/posts",
            Access::Read,
            POST_FILTERS,
            200,
            "post_page",
        )
    },
    route(
        RouteId::PostGet,
        Method::Get,
        "/api/v1/posts/{id}",
        Access::Read,
        ID,
        200,
        "post_read",
    ),
    Route {
        also: PUBLISH_OR_ANY,
        max_body: MAX_POST_BODY,
        note: POST_CREATE_NOTE,
        ..route(
            RouteId::PostCreate,
            Method::Post,
            "/api/v1/posts",
            WRITE,
            POST_CREATE,
            201,
            "post_saved",
        )
    },
    Route {
        also: PUBLISH_OR_ANY,
        max_body: MAX_POST_BODY,
        note: POST_UPDATE_NOTE,
        ..route(
            RouteId::PostUpdate,
            Method::Patch,
            "/api/v1/posts/{id}",
            WRITE,
            POST_UPDATE,
            200,
            "post_saved",
        )
    },
    Route {
        also: DELETE_ANY,
        ..route(
            RouteId::PostTrash,
            Method::Post,
            "/api/v1/posts/{id}/trash",
            WRITE,
            ID,
            200,
            "post",
        )
    },
    Route {
        also: DELETE_ANY,
        ..route(
            RouteId::PostRestore,
            Method::Post,
            "/api/v1/posts/{id}/restore",
            WRITE,
            ID,
            200,
            "post",
        )
    },
    Route {
        also: DELETE_ANY,
        ..route(
            RouteId::PostDelete,
            Method::Delete,
            "/api/v1/posts/{id}",
            WRITE,
            ID,
            204,
            "none",
        )
    },
    route(
        RouteId::TagList,
        Method::Get,
        "/api/v1/tags",
        Access::Read,
        TAXON_LIST_FILTERS,
        200,
        "tag_list",
    ),
    // Before `/api/v1/tags/{id}`: the first route whose path matches wins.
    route(
        RouteId::TagTop,
        Method::Get,
        "/api/v1/tags/top",
        Access::Read,
        &[],
        200,
        "tag_top",
    ),
    route(
        RouteId::TagGet,
        Method::Get,
        "/api/v1/tags/{id}",
        Access::Read,
        ID,
        200,
        "tag",
    ),
    route(
        RouteId::TagCreate,
        Method::Post,
        "/api/v1/tags",
        WRITE,
        &[req("slug", Type::Str), req("name", Type::Str)],
        201,
        "tag",
    ),
    route(
        RouteId::TagUpdate,
        Method::Patch,
        "/api/v1/tags/{id}",
        WRITE,
        &[path("id"), opt("slug", Type::Str), opt("name", Type::Str)],
        200,
        "tag",
    ),
    route(
        RouteId::TagDelete,
        Method::Delete,
        "/api/v1/tags/{id}",
        WRITE,
        ID,
        204,
        "none",
    ),
    route(
        RouteId::TagUsage,
        Method::Get,
        "/api/v1/tags/{id}/usage",
        Access::Read,
        ID,
        200,
        "taxon_usage",
    ),
    route(
        RouteId::TagMerge,
        Method::Post,
        "/api/v1/tags/{id}/merge",
        WRITE,
        MERGE,
        200,
        "tag",
    ),
    route(
        RouteId::SeriesList,
        Method::Get,
        "/api/v1/series",
        Access::Read,
        TAXON_LIST_FILTERS,
        200,
        "series_list",
    ),
    route(
        RouteId::SeriesGet,
        Method::Get,
        "/api/v1/series/{id}",
        Access::Read,
        ID,
        200,
        "series",
    ),
    route(
        RouteId::SeriesCreate,
        Method::Post,
        "/api/v1/series",
        WRITE,
        &[
            req("slug", Type::Str),
            req("title", Type::Str),
            opt("description", Type::Str),
        ],
        201,
        "series",
    ),
    route(
        RouteId::SeriesUpdate,
        Method::Patch,
        "/api/v1/series/{id}",
        WRITE,
        &[
            path("id"),
            opt("slug", Type::Str),
            opt("title", Type::Str),
            opt("description", Type::Str),
        ],
        200,
        "series",
    ),
    route(
        RouteId::SeriesDelete,
        Method::Delete,
        "/api/v1/series/{id}",
        WRITE,
        ID,
        204,
        "none",
    ),
    route(
        RouteId::SeriesUsage,
        Method::Get,
        "/api/v1/series/{id}/usage",
        Access::Read,
        ID,
        200,
        "taxon_usage",
    ),
    route(
        RouteId::SeriesMerge,
        Method::Post,
        "/api/v1/series/{id}/merge",
        WRITE,
        MERGE,
        200,
        "series",
    ),
    route(
        RouteId::MediaList,
        Method::Get,
        "/api/v1/media",
        Access::Read,
        MEDIA_FILTERS,
        200,
        "media_page",
    ),
    // Before `{id}`, which would take "usage". Today's upload cap and use. Whoever may upload may see how much room is left (the admin
    // shows it next to the setting); a read token has no use for it.
    route(
        RouteId::MediaUsage,
        Method::Get,
        "/api/v1/media/usage",
        MEDIA,
        &[],
        200,
        "upload_usage",
    ),
    // A file over the single upload's cap, in parts (decision 2026-12-07-chunked-upload). Only
    // the uploader sees or touches its upload: anyone else gets 404.
    Route {
        note: MEDIA_UPLOAD_START_NOTE,
        ..route(
            RouteId::MediaUploadStart,
            Method::Post,
            "/api/v1/media/uploads",
            MEDIA,
            MEDIA_UPLOAD_START,
            201,
            "media_upload",
        )
    },
    route(
        RouteId::MediaUploadGet,
        Method::Get,
        "/api/v1/media/uploads/{id}",
        MEDIA,
        ID,
        200,
        "media_upload",
    ),
    Route {
        max_body: UPLOAD_PART_BYTES,
        body: Body::Part,
        note: MEDIA_UPLOAD_PART_NOTE,
        ..route(
            RouteId::MediaUploadPart,
            Method::Put,
            "/api/v1/media/uploads/{id}/parts/{n}",
            MEDIA,
            &[path("id"), path("n")],
            200,
            "media_upload",
        )
    },
    Route {
        note: MEDIA_UPLOAD_COMPLETE_NOTE,
        ..route(
            RouteId::MediaUploadComplete,
            Method::Post,
            "/api/v1/media/uploads/{id}/complete",
            MEDIA,
            ID,
            201,
            "media",
        )
    },
    Route {
        note: MEDIA_UPLOAD_ABORT_NOTE,
        ..route(
            RouteId::MediaUploadAbort,
            Method::Delete,
            "/api/v1/media/uploads/{id}",
            MEDIA,
            ID,
            204,
            "none",
        )
    },
    route(
        RouteId::MediaGet,
        Method::Get,
        "/api/v1/media/{id}",
        Access::Read,
        ID,
        200,
        "media",
    ),
    Route {
        max_body: MAX_MEDIA_BODY,
        body: Body::Original,
        variants: Some(Variants::AdminEncoder),
        dedupe: Some(Dedupe::UploaderSha256),
        ..route(
            RouteId::MediaUpload,
            Method::Post,
            "/api/v1/media",
            MEDIA,
            MEDIA_UPLOAD,
            201,
            "media",
        )
    },
    route(
        RouteId::MediaUpdate,
        Method::Patch,
        "/api/v1/media/{id}",
        MEDIA,
        &[path("id"), req("alt", Type::Str)],
        200,
        "media",
    ),
    Route {
        also: &[Permission::DeleteAnyMedia],
        ..route(
            RouteId::MediaDelete,
            Method::Delete,
            "/api/v1/media/{id}",
            MEDIA,
            ID,
            204,
            "none",
        )
    },
    // A read token sees drafts and the media list already, so it may read originals too.
    route(
        RouteId::MediaOriginal,
        Method::Get,
        "/api/v1/media/{id}/original",
        Access::Read,
        ID,
        200,
        ORIGINAL,
    ),
    // Same ownership rule as delete: the caller's own upload, else `media.delete_any`.
    Route {
        also: &[Permission::DeleteAnyMedia],
        max_body: MAX_VARIANT_BODY,
        body: Body::Original,
        ..route(
            RouteId::MediaVariant,
            Method::Post,
            "/api/v1/media/{id}/variants",
            MEDIA,
            MEDIA_VARIANT,
            201,
            "media",
        )
    },
    // Anonymity mode only (409 `media.anonymity_off` otherwise); owner only, since a cleaned
    // copy replaces the name in every post, setting and option that uses the item.
    Route {
        note: MEDIA_CLEAN_STAGE_NOTE,
        ..route(
            RouteId::MediaCleanStage,
            Method::Post,
            "/api/v1/media/{id}/clean/stage",
            SETTINGS,
            MEDIA_CLEAN_STAGE,
            200,
            "media_clean_stage",
        )
    },
    Route {
        note: MEDIA_CLEAN_COMMIT_NOTE,
        ..route(
            RouteId::MediaCleanCommit,
            Method::Post,
            "/api/v1/media/clean/commit",
            SETTINGS,
            MEDIA_CLEAN_COMMIT,
            200,
            "media_clean_commit",
        )
    },
    Route {
        note: MEDIA_CLEAN_DISCARD_NOTE,
        ..route(
            RouteId::MediaCleanDiscard,
            Method::Post,
            "/api/v1/media/clean/discard",
            SETTINGS,
            MEDIA_CLEAN_KEYS,
            200,
            "media_clean_discard",
        )
    },
    Route {
        note: MEDIA_CLEAN_TRASH_NOTE,
        ..route(
            RouteId::MediaCleanTrash,
            Method::Post,
            "/api/v1/media/clean/trash",
            SETTINGS,
            &[],
            200,
            "media_clean_trash",
        )
    },
    Route {
        note: MEDIA_CLEAN_STATUS_NOTE,
        ..route(
            RouteId::MediaCleanStatus,
            Method::Get,
            "/api/v1/media/clean/status",
            SETTINGS,
            &[query("cost", Type::Bool)],
            200,
            "media_clean_status",
        )
    },
    // Every status, so spam and trash included: moderation data, not for a read token.
    route(
        RouteId::CommentList,
        Method::Get,
        "/api/v1/comments",
        Access::Require(Permission::ModerateComments),
        BY_ID,
        200,
        "comment_page",
    ),
    // The moderation queue: one status (`pending` when absent), oldest first, paged by
    // (created_at, id); each item names its post's title and public URL.
    route(
        RouteId::CommentQueue,
        Method::Get,
        "/api/v1/comments/queue",
        MODERATE,
        COMMENT_QUEUE,
        200,
        "comment_queue_page",
    ),
    // Comments per status (the admin's pending badge).
    route(
        RouteId::CommentCounts,
        Method::Get,
        "/api/v1/comments/counts",
        MODERATE,
        &[],
        200,
        "comment_counts",
    ),
    // `status`: `approved`, `spam` or `trashed`. Approving shows it on the post page at once.
    route(
        RouteId::CommentModerate,
        Method::Put,
        "/api/v1/comments/{id}/status",
        MODERATE,
        &[path("id"), req("status", Type::Str)],
        204,
        "none",
    ),
    // For good: replies to it go too.
    route(
        RouteId::CommentDelete,
        Method::Delete,
        "/api/v1/comments/{id}",
        MODERATE,
        ID,
        204,
        "none",
    ),
    // Never the signing secret.
    route(
        RouteId::WebhookList,
        Method::Get,
        "/api/v1/webhooks",
        SETTINGS,
        &[],
        200,
        "webhook_list",
    ),
    // `url`: https and a public host (as checked again before every send). `events`: a
    // non-empty array of webhook event codes. The answer holds the `whsec_` secret, once.
    route(
        RouteId::WebhookCreate,
        Method::Post,
        "/api/v1/webhooks",
        SETTINGS,
        &[req("url", Type::Str), req("events", Type::Json)],
        201,
        "webhook_created",
    ),
    route(
        RouteId::WebhookUpdate,
        Method::Patch,
        "/api/v1/webhooks/{id}",
        SETTINGS,
        &[path("id"), req("enabled", Type::Bool)],
        200,
        "webhook",
    ),
    // Its queued deliveries go too.
    route(
        RouteId::WebhookDelete,
        Method::Delete,
        "/api/v1/webhooks/{id}",
        SETTINGS,
        ID,
        204,
        "none",
    ),
    // A new `whsec_` secret, in the answer once; the old one stops working at once (no
    // overlap: a leaked secret must). Answer: the webhook as written, plus the secret.
    route(
        RouteId::WebhookRotateSecret,
        Method::Post,
        "/api/v1/webhooks/{id}/secret",
        SETTINGS,
        ID,
        200,
        "webhook_created",
    ),
    route(
        RouteId::UserList,
        Method::Get,
        "/api/v1/users",
        Access::Require(Permission::ManageUsers),
        BY_ID,
        200,
        "user_page",
    ),
    // Newest first. `level` is a minimum (`warning` or `error`; `info` is no filter); `q`
    // matches a request id exactly or text of the entry's subject and fields.
    route(
        RouteId::LogList,
        Method::Get,
        "/api/v1/log",
        Access::Require(Permission::ViewSystemLog),
        LOG,
        200,
        "log_page",
    ),
    // Site analytics for a day range (default the last 7 days, at most 400): totals, the
    // previous period, days, top posts and breakdowns. Any signed-in caller (a read token
    // too) may read. `plugin_on` / `connected` say why there are no numbers; `error` that the
    // live part (today, the last 5 minutes) failed while the stored days still answered.
    route(
        RouteId::StatsGet,
        Method::Get,
        "/api/v1/stats",
        Access::Read,
        STATS_RANGE,
        200,
        "stats_report",
    ),
    // The same range for one post, with where its readers came from (last 90 days only).
    route(
        RouteId::StatsPost,
        Method::Get,
        "/api/v1/stats/posts/{id}",
        Access::Read,
        STATS_POST,
        200,
        "stats_post_report",
    ),
    user_admin(
        RouteId::UserRole,
        Method::Put,
        "/api/v1/users/{id}/role",
        USER_ROLE,
        200,
        "user",
    ),
    user_admin(
        RouteId::UserDisabled,
        Method::Put,
        "/api/v1/users/{id}/disabled",
        USER_DISABLED,
        200,
        "user",
    ),
    user_admin(
        RouteId::UserDelete,
        Method::Delete,
        "/api/v1/users/{id}",
        ID,
        204,
        "none",
    ),
    user_admin(
        RouteId::InviteList,
        Method::Get,
        "/api/v1/invites",
        &[],
        200,
        "invite_list",
    ),
    user_admin(
        RouteId::InviteCreate,
        Method::Post,
        "/api/v1/invites",
        INVITE_CREATE,
        201,
        "invite_created",
    ),
    user_admin(
        RouteId::InviteRevoke,
        Method::Delete,
        "/api/v1/invites/{id}",
        ID,
        204,
        "none",
    ),
    route(
        RouteId::RedirectList,
        Method::Get,
        "/api/v1/redirects",
        Access::Read,
        PAGE_FILTERS,
        200,
        "redirect_list",
    ),
    route(
        RouteId::RedirectPut,
        Method::Put,
        "/api/v1/redirects",
        SETTINGS,
        &[
            req("from", Type::Str),
            req("to", Type::Str),
            opt("replaces", Type::Str),
        ],
        204,
        "none",
    ),
    route(
        RouteId::RedirectDelete,
        Method::Delete,
        "/api/v1/redirects",
        SETTINGS,
        &[query_req("from", Type::Str)],
        204,
        "none",
    ),
    route(
        RouteId::SettingList,
        Method::Get,
        "/api/v1/settings",
        Access::Read,
        &[],
        200,
        "values",
    ),
    // The one list of site time zones the admin offers: what `site_timezone` accepts.
    route(
        RouteId::TimezoneList,
        Method::Get,
        "/api/v1/timezones",
        Access::Read,
        TZ_RESOLVE,
        200,
        "timezone_list",
    ),
    Route {
        session_only_keys: SESSION_ONLY_SETTINGS,
        ..route(
            RouteId::SettingPut,
            Method::Put,
            "/api/v1/settings/{key}",
            SETTINGS,
            VALUE,
            204,
            "none",
        )
    },
    Route {
        session_only_keys: SESSION_ONLY_SETTINGS,
        ..route(
            RouteId::SettingDelete,
            Method::Delete,
            "/api/v1/settings/{key}",
            SETTINGS,
            &[path_name("key")],
            204,
            "none",
        )
    },
    // The admin draws the PNG icons (the Worker has no font or rasterizer) and uploads them;
    // the status says what to draw and which sizes are stale.
    route(
        RouteId::SiteIcons,
        Method::Get,
        "/api/v1/site/icons",
        SETTINGS,
        &[],
        200,
        "site_icons",
    ),
    Route {
        max_body: MAX_ICON_PNG_BODY,
        body: Body::Original,
        note: ICON_PUT_NOTE,
        ..route(
            RouteId::SiteIconPut,
            Method::Put,
            "/api/v1/site/icons/{size}",
            SETTINGS,
            &[path("size"), query_req("hash", Type::Str)],
            204,
            "none",
        )
    },
    route(
        RouteId::ThemeList,
        Method::Get,
        "/api/v1/themes",
        Access::Read,
        LIST_LANG,
        200,
        "theme_list",
    ),
    // Read like theme option values: what a theme declares shows on reader pages anyway.
    Route {
        note: ACTIVE_THEME_NOTE,
        ..route(
            RouteId::ThemeDeclarations,
            Method::Get,
            "/api/v1/themes/{name}/declarations",
            Access::Read,
            DECLARATIONS,
            200,
            "option_declarations",
        )
    },
    Route {
        note: ACTIVE_THEME_NOTE,
        ..route(
            RouteId::ThemeOptions,
            Method::Get,
            "/api/v1/themes/{name}/options",
            Access::Read,
            OWNER,
            200,
            "values",
        )
    },
    route(
        RouteId::ThemeOptionPut,
        Method::Put,
        "/api/v1/themes/{name}/options/{key}",
        THEMES,
        OWNER_VALUE,
        204,
        "none",
    ),
    route(
        RouteId::ThemeOptionsDelete,
        Method::Delete,
        "/api/v1/themes/{name}/options",
        THEMES,
        OWNER,
        204,
        "none",
    ),
    route(
        RouteId::PluginList,
        Method::Get,
        "/api/v1/plugins",
        Access::Read,
        LIST_LANG,
        200,
        "plugin_list",
    ),
    route(
        RouteId::PluginPut,
        Method::Put,
        "/api/v1/plugins/{name}",
        PLUGINS,
        &[path_name("name"), req("enabled", Type::Bool)],
        204,
        "none",
    ),
    // Gated like the plugin's option values, which only the same callers may read or write:
    // the declarations are the form for them.
    route(
        RouteId::PluginDeclarations,
        Method::Get,
        "/api/v1/plugins/{name}/declarations",
        PLUGINS,
        DECLARATIONS,
        200,
        "option_declarations",
    ),
    // Plugin options may hold a plugin's secrets: read like they are written.
    route(
        RouteId::PluginOptions,
        Method::Get,
        "/api/v1/plugins/{name}/options",
        PLUGINS,
        OWNER,
        200,
        "values",
    ),
    Route {
        max_body: MAX_CODE_OPTION_BODY,
        ..route(
            RouteId::PluginOptionPut,
            Method::Put,
            "/api/v1/plugins/{name}/options/{key}",
            PLUGINS,
            OWNER_VALUE,
            204,
            "none",
        )
    },
    route(
        RouteId::PluginOptionsDelete,
        Method::Delete,
        "/api/v1/plugins/{name}/options",
        PLUGINS,
        OWNER,
        204,
        "none",
    ),
    // The admin updater (decision 2026-12-07-admin-update): owner and session only, so a leaked
    // token can neither install a release nor read or store the Cloudflare token. `refresh`
    // asks GitHub again instead of the 15-minute copy.
    Route {
        session_only: true,
        ..route(
            RouteId::UpdateStatus,
            Method::Get,
            "/api/v1/update",
            SETTINGS,
            &[query("refresh", Type::Bool)],
            200,
            "update_status",
        )
    },
    // `remember: true` stores `token` as the Worker secret `UPDATE_TOKEN` (a new deployment of
    // the running version); `false` deletes it, with `token` or the stored one. Refused while
    // an update runs. Answer: `{"remember_token": bool}`.
    Route {
        session_only: true,
        ..route(
            RouteId::UpdateToken,
            Method::Put,
            "/api/v1/update/token",
            SETTINGS,
            &[opt("token", Type::Str), req("remember", Type::Bool)],
            200,
            "update_token",
        )
    },
    // One step of an update per call: `action` is `start` (with `version`), `next`,
    // `rollback`, `cancel` or `dismiss` (no token); `token` unless one is remembered, never echoed or logged.
    // Answer: the run (at `health`, with `probe`: the path, header and value to call this
    // route's sibling below with). `cancel` only while D1 is untouched (`update.cannot_cancel`);
    // `rollback` needs a deployed canary (`update.cannot_rollback`). `seen`: at `health`, the
    // status and version the admin's probe got back, trusted only to fail the run.
    Route {
        session_only: true,
        ..route(
            RouteId::UpdateRun,
            Method::Post,
            "/api/v1/update/run",
            SETTINGS,
            &[
                req("action", Type::Str),
                opt("version", Type::Str),
                opt("token", Type::Str),
                opt("seen", Type::Json),
            ],
            200,
            "update_run",
        )
    },
    // The health probe: the admin calls it with the run's `probe` override header, so it runs
    // on the new version at 0%. It records a proof (this version's id and the run's `nonce`)
    // only when it is that version and the run waits at `health`; `next` promotes on the
    // proof, never on the browser's word. Answer: `{"ok": true}`; else `update.probe_refused`.
    Route {
        session_only: true,
        ..route(
            RouteId::UpdateProbe,
            Method::Post,
            "/api/v1/update/probe",
            SETTINGS,
            &[req("nonce", Type::Str)],
            200,
            "update_probe",
        )
    },
];

/// The MCP tool name of a route, or `None` when the route is not a tool (docs/ARCHITECTURE.md,
/// MCP). Exhaustive on purpose: a route added to the table without this decision does not
/// compile. Names are the id in snake case.
#[must_use]
pub const fn tool_name(id: RouteId) -> Option<&'static str> {
    match id {
        // Reference: `tools/list` already is the schema. MediaUpload: the body is raw image
        // bytes, which a JSON-RPC message cannot carry.
        // MediaOriginal: the answer is raw image bytes, not JSON. MediaVariant: raw image
        // bytes in the body, like MediaUpload. SiteIconPut: a raw PNG body.
        // The upload in parts: a part's body is raw bytes, and a JSON-RPC message cannot carry
        // them, so the routes around it are no use to MCP either.
        // User admin and the updater are session only, and MCP is token only: no tool could
        // ever be allowed.
        RouteId::Reference
        | RouteId::MediaUpload
        | RouteId::MediaUploadStart
        | RouteId::MediaUploadGet
        | RouteId::MediaUploadPart
        | RouteId::MediaUploadComplete
        | RouteId::MediaUploadAbort
        | RouteId::MediaOriginal
        | RouteId::MediaVariant
        | RouteId::SiteIconPut
        | RouteId::UserRole
        | RouteId::UserDisabled
        | RouteId::UserDelete
        | RouteId::InviteList
        | RouteId::InviteCreate
        | RouteId::InviteRevoke
        | RouteId::UpdateStatus
        | RouteId::UpdateToken
        | RouteId::UpdateRun
        | RouteId::UpdateProbe => None,
        RouteId::Me => Some("me"),
        RouteId::MediaCleanStage => Some("media_clean_stage"),
        RouteId::MediaCleanCommit => Some("media_clean_commit"),
        RouteId::MediaCleanDiscard => Some("media_clean_discard"),
        RouteId::MediaCleanTrash => Some("media_clean_trash"),
        RouteId::MediaCleanStatus => Some("media_clean_status"),
        RouteId::CommentList => Some("comment_list"),
        RouteId::CommentQueue => Some("comment_queue"),
        RouteId::CommentCounts => Some("comment_counts"),
        RouteId::CommentModerate => Some("comment_moderate"),
        RouteId::CommentDelete => Some("comment_delete"),
        RouteId::WebhookList => Some("webhook_list"),
        RouteId::WebhookCreate => Some("webhook_create"),
        RouteId::WebhookUpdate => Some("webhook_update"),
        RouteId::WebhookDelete => Some("webhook_delete"),
        RouteId::WebhookRotateSecret => Some("webhook_rotate_secret"),
        RouteId::UserList => Some("user_list"),
        RouteId::LogList => Some("log_list"),
        RouteId::StatsGet => Some("stats_get"),
        RouteId::StatsPost => Some("stats_post"),
        RouteId::PostList => Some("post_list"),
        RouteId::PostGet => Some("post_get"),
        RouteId::PostCreate => Some("post_create"),
        RouteId::PostUpdate => Some("post_update"),
        RouteId::PostTrash => Some("post_trash"),
        RouteId::PostRestore => Some("post_restore"),
        RouteId::PostDelete => Some("post_delete"),
        RouteId::TagList => Some("tag_list"),
        RouteId::TagTop => Some("tag_top"),
        RouteId::TagGet => Some("tag_get"),
        RouteId::TagCreate => Some("tag_create"),
        RouteId::TagUpdate => Some("tag_update"),
        RouteId::TagDelete => Some("tag_delete"),
        RouteId::TagUsage => Some("tag_usage"),
        RouteId::TagMerge => Some("tag_merge"),
        RouteId::SeriesList => Some("series_list"),
        RouteId::SeriesGet => Some("series_get"),
        RouteId::SeriesCreate => Some("series_create"),
        RouteId::SeriesUpdate => Some("series_update"),
        RouteId::SeriesDelete => Some("series_delete"),
        RouteId::SeriesUsage => Some("series_usage"),
        RouteId::SeriesMerge => Some("series_merge"),
        RouteId::MediaList => Some("media_list"),
        RouteId::MediaGet => Some("media_get"),
        RouteId::MediaUsage => Some("media_usage"),
        RouteId::MediaUpdate => Some("media_update"),
        RouteId::MediaDelete => Some("media_delete"),
        RouteId::RedirectList => Some("redirect_list"),
        RouteId::RedirectPut => Some("redirect_put"),
        RouteId::RedirectDelete => Some("redirect_delete"),
        RouteId::SettingList => Some("setting_list"),
        RouteId::SettingPut => Some("setting_put"),
        RouteId::SettingDelete => Some("setting_delete"),
        RouteId::TimezoneList => Some("timezone_list"),
        RouteId::SiteIcons => Some("site_icons"),
        RouteId::ThemeList => Some("theme_list"),
        RouteId::ThemeDeclarations => Some("theme_declarations"),
        RouteId::ThemeOptions => Some("theme_options"),
        RouteId::ThemeOptionPut => Some("theme_option_put"),
        RouteId::ThemeOptionsDelete => Some("theme_options_delete"),
        RouteId::PluginList => Some("plugin_list"),
        RouteId::PluginPut => Some("plugin_put"),
        RouteId::PluginDeclarations => Some("plugin_declarations"),
        RouteId::PluginOptions => Some("plugin_options"),
        RouteId::PluginOptionPut => Some("plugin_option_put"),
        RouteId::PluginOptionsDelete => Some("plugin_options_delete"),
    }
}

/// Path field values of a matched route, in pattern order.
pub type PathValues<'a> = Vec<(&'static str, &'a str)>;

/// The values of `pattern`'s `{name}` segments in `path`, if it matches. A path value is one
/// non-empty segment.
#[must_use]
pub fn match_path<'a>(pattern: &'static str, path: &'a str) -> Option<PathValues<'a>> {
    let mut values = Vec::new();
    let mut want = pattern.split('/');
    let mut got = path.split('/');
    loop {
        match (want.next(), got.next()) {
            (None, None) => return Some(values),
            (Some(w), Some(g)) => {
                if let Some(name) = w.strip_prefix('{').and_then(|w| w.strip_suffix('}')) {
                    if g.is_empty() {
                        return None;
                    }
                    values.push((name, g));
                } else if w != g {
                    return None;
                }
            }
            _ => return None,
        }
    }
}

/// What a request to `method path` is: its route and path values; `Err(true)` when the path
/// exists with other methods, `Err(false)` when it does not exist at all.
///
/// # Errors
///
/// As above.
pub fn find(method: Method, path: &str) -> Result<(&'static Route, PathValues<'_>), bool> {
    let mut path_known = false;
    for r in ROUTES {
        if let Some(v) = match_path(r.path, path) {
            if r.method == method {
                return Ok((r, v));
            }
            path_known = true;
        }
    }
    Err(path_known)
}

#[cfg(test)]
mod tests {
    use super::{
        Access, Body, In, MAX_POST_BODY, Method, ORIGINAL, ROUTES, RouteId, Type, find, match_path,
        tool_name,
    };

    /// The media-clean token's routes are exactly the media-clean routes, all owner only: a
    /// new route never joins by accident, and none of them is a plain read.
    #[test]
    fn media_clean_scope_reaches_only_the_clean_routes() {
        let clean: Vec<RouteId> = ROUTES
            .iter()
            .filter(|r| r.path.contains("/clean/"))
            .map(|r| r.id)
            .collect();
        assert_eq!(clean, super::MEDIA_CLEAN_ROUTES);
        for id in super::MEDIA_CLEAN_ROUTES {
            let r = ROUTES.iter().find(|r| r.id == *id).expect("in the table");
            assert_eq!(
                r.access,
                Access::Require(crate::Permission::ManageSettings),
                "{id:?}"
            );
        }
    }

    /// The commit route's note states the limit the Worker enforces.
    #[test]
    fn clean_commit_note_states_the_object_limit() {
        let limit = format!(
            "At most {} items and {} files",
            super::MAX_CLEAN_COMMIT_ITEMS,
            super::MAX_CLEAN_COMMIT_OBJECTS
        );
        assert!(super::MEDIA_CLEAN_COMMIT_NOTE.contains(&limit), "{limit}");
    }

    /// The discard and trash notes state the limits the Worker enforces.
    #[test]
    fn clean_discard_and_trash_notes_state_their_limits() {
        let discard = [
            format!(
                "younger than {} minutes",
                super::CLEAN_DISCARD_MIN_AGE_MS / 60_000
            ),
            format!("at most {} keys", super::MAX_CLEAN_DISCARD_KEYS),
        ];
        for want in &discard {
            assert!(super::MEDIA_CLEAN_DISCARD_NOTE.contains(want), "{want}");
        }
        let trash = format!(
            "queued less than {} minutes ago",
            super::CLEAN_TRASH_MIN_AGE_MS / 60_000
        );
        assert!(super::MEDIA_CLEAN_TRASH_NOTE.contains(&trash), "{trash}");
    }

    #[test]
    fn table_is_consistent() {
        for (i, r) in ROUTES.iter().enumerate() {
            assert!(r.path.starts_with("/api/v1/"), "{}", r.path);
            // No two routes answer the same request.
            for other in &ROUTES[i + 1..] {
                assert!(
                    !(r.method == other.method && r.path == other.path),
                    "{:?} {}",
                    r.method,
                    r.path
                );
                assert_ne!(r.id, other.id);
            }
            // Path fields are exactly the pattern's segments; reads take no body.
            let segs: Vec<_> = r
                .path
                .split('/')
                .filter_map(|s| s.strip_prefix('{').and_then(|s| s.strip_suffix('}')))
                .collect();
            let fields: Vec<_> = r
                .fields
                .iter()
                .filter(|f| f.at == In::Path)
                .map(|f| f.name)
                .collect();
            assert_eq!(segs, fields, "{}", r.path);
            if matches!(r.method, Method::Get | Method::Delete) {
                assert!(r.fields.iter().all(|f| f.at != In::Body), "{}", r.path);
            } else if r.body == Body::Json {
                assert!(r.fields.iter().all(|f| f.at != In::Query), "{}", r.path);
            } else {
                // A raw body carries no JSON fields; its metadata is in the query.
                assert!(r.fields.iter().all(|f| f.at != In::Body), "{}", r.path);
            }
            // Only media bytes (upload, variants) take more than the post cap, and only raw; and
            // the plugin option write, whose code fields hold 65,536 characters of any kind (its
            // handler keeps every other field at `MAX_BODY`).
            assert!(
                r.max_body <= MAX_POST_BODY
                    || r.body == Body::Original
                    || r.body == Body::Part
                    || (r.id == RouteId::PluginOptionPut
                        && r.max_body == super::MAX_CODE_OPTION_BODY),
                "{}",
                r.path
            );
            if r.access == Access::Read || r.response == ORIGINAL {
                assert_eq!(r.method, Method::Get, "{}", r.path);
            }
            let names: Vec<_> = r.fields.iter().map(|f| f.name).collect();
            let mut dedup = names.clone();
            dedup.sort_unstable();
            dedup.dedup();
            assert_eq!(dedup.len(), names.len(), "{}", r.path);
            // Every user-admin write is session only (a leaked token must not mint owners
            // or lock them out); the user list stays readable by an owner token for export.
            if r.access == Access::Require(crate::Permission::ManageUsers) {
                assert!(r.session_only || r.id == RouteId::UserList, "{}", r.path);
            }
            // Session-only keys name values of a `key` path field.
            assert!(
                r.session_only_keys.is_empty() || segs.contains(&"key"),
                "{}",
                r.path
            );
        }
    }

    /// The upload in parts: its setting starts where the single upload stops, a part fits under
    /// the setting's floor, and the stored-object ceiling is the setting's top.
    #[test]
    fn file_upload_setting_and_parts() {
        let s = super::INT_SETTINGS
            .iter()
            .find(|s| s.key == super::FILE_UPLOAD_MAX_SETTING)
            .expect("declared");
        for plan in crate::plan::Plan::ALL {
            let l = plan.limits();
            assert_eq!(s.min, i64::try_from(l.media_body_max).expect("fits"));
            let s = s.for_plan(plan);
            assert_eq!(s.default, l.file_upload_max);
            assert!((s.min..=s.max).contains(&s.default));
        }
        assert_eq!(s.max, super::MAX_STORED_OBJECT);
        const {
            assert!(
                super::UPLOAD_PART_BYTES >= 5 * 1024 * 1024,
                "R2's smallest part"
            );
        };
        // R2 takes at most 10,000 parts.
        let part = i64::try_from(super::UPLOAD_PART_BYTES).expect("fits");
        assert!((super::MAX_STORED_OBJECT + part - 1) / part <= 10_000);
        assert!(!super::SESSION_ONLY_SETTINGS.contains(&super::FILE_UPLOAD_MAX_SETTING));
        let part_route = ROUTES
            .iter()
            .find(|r| r.id == RouteId::MediaUploadPart)
            .expect("in the table");
        assert_eq!(
            (part_route.body, part_route.max_body),
            (Body::Part, super::UPLOAD_PART_BYTES)
        );
        // The upload routes come before `/api/v1/media/{id}`, which would otherwise take them.
        assert!(find(Method::Post, "/api/v1/media/uploads").is_ok());
        assert_eq!(
            find(Method::Get, "/api/v1/media/uploads/3").map(|(r, _)| r.id),
            Ok(RouteId::MediaUploadGet)
        );
        assert_eq!(
            find(Method::Delete, "/api/v1/media/uploads/3").map(|(r, _)| r.id),
            Ok(RouteId::MediaUploadAbort)
        );
    }

    #[test]
    fn matching() {
        assert_eq!(
            match_path("/api/v1/posts/{id}/trash", "/api/v1/posts/7/trash"),
            Some(vec![("id", "7")])
        );
        assert_eq!(match_path("/api/v1/posts/{id}", "/api/v1/posts/"), None);
        assert_eq!(match_path("/api/v1/posts/{id}", "/api/v1/posts/7/x"), None);
        assert_eq!(match_path("/api/v1/posts", "/api/v1/posts/"), None);
        assert!(find(Method::Get, "/api/v1/posts/3").is_ok());
        assert_eq!(find(Method::Post, "/api/v1/posts/3").err(), Some(true));
        assert_eq!(find(Method::Get, "/api/v1/nope").err(), Some(false));
    }

    /// Every route is a tool but the decided exclusions (raw bytes either way, and the
    /// reference); names are the id in snake case, unique, and valid MCP tool names.
    #[test]
    fn tool_names() {
        let mut names = Vec::new();
        for r in ROUTES {
            // A JSON tool result cannot carry bytes.
            assert!(
                !(r.response == ORIGINAL && tool_name(r.id).is_some()),
                "{:?} answers raw bytes",
                r.id
            );
            // MCP is token only, so a session-only route can never be a tool.
            assert!(
                !(r.session_only && tool_name(r.id).is_some()),
                "{:?} is session only",
                r.id
            );
            let Some(name) = tool_name(r.id) else {
                assert!(
                    r.session_only
                        || matches!(
                            r.id,
                            RouteId::Reference
                                | RouteId::MediaUpload
                                | RouteId::MediaUploadStart
                                | RouteId::MediaUploadGet
                                | RouteId::MediaUploadPart
                                | RouteId::MediaUploadComplete
                                | RouteId::MediaUploadAbort
                                | RouteId::MediaOriginal
                                | RouteId::MediaVariant
                                | RouteId::SiteIconPut
                        ),
                    "{:?} is not a tool",
                    r.id
                );
                continue;
            };
            let mut snake = String::new();
            for (i, c) in format!("{:?}", r.id).chars().enumerate() {
                if c.is_ascii_uppercase() && i > 0 {
                    snake.push('_');
                }
                snake.push(c.to_ascii_lowercase());
            }
            assert_eq!(name, snake);
            assert!(name.len() <= 64, "{name}");
            assert!(
                name.starts_with(|c: char| c.is_ascii_lowercase())
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
                "{name}"
            );
            names.push(name);
        }
        let session_only = ROUTES.iter().filter(|r| r.session_only).count();
        assert_eq!(names.len(), ROUTES.len() - 10 - session_only);
        let mut dedup = names.clone();
        dedup.sort_unstable();
        dedup.dedup();
        assert_eq!(dedup.len(), names.len());
    }

    #[test]
    fn type_schemas() {
        let cases = [
            (Type::Str, r#"{"type":"string"}"#),
            (Type::Int, r#"{"type":"integer"}"#),
            (Type::Bool, r#"{"type":"boolean"}"#),
            (Type::IntOrNull, r#"{"type":["integer","null"]}"#),
            (
                Type::IntList,
                r#"{"type":"array","items":{"type":"integer"}}"#,
            ),
            (Type::Json, "{}"),
        ];
        for (ty, want) in cases {
            assert_eq!(ty.json_schema(), want, "{ty:?}");
        }
    }
}
