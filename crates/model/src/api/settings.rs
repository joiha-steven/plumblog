//! Setting keys, size and time limits, and the integer settings table the API shares.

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
/// `auth.forbidden`. The daily upload cap: a leaked owner token must not lift it and fill R2; so
/// does the daily write budget: a leaked token must not lift it and spend D1's day.
/// The anonymity switch joins them: a leaked owner token must not turn it off and start
/// collecting again. So does the admin-update switch: a leaked owner token must not turn on
/// the updater that can change the running Worker.
/// The owner's comment digest by email (docs/architecture/mail.md): the switch, the address it
/// goes to, and the sender address. Off until the owner turns it on.
pub const MAIL_COMMENTS_SETTING: &str = "mail_comments";
pub const MAIL_TO_SETTING: &str = "mail_to";
pub const MAIL_FROM_SETTING: &str = "mail_from";
/// Readers may ask to be mailed about replies to their comment (docs/architecture/mail.md,
/// subscriptions). Off until the owner turns it on; it sends from `mail_from`.
pub const MAIL_REPLIES_SETTING: &str = "mail_replies";

/// Settings the API refuses to write or clear for everyone (403 `settings.setup_only`): what
/// browser writes, passkeys and sign-in are checked against. `blog setup` writes them in D1, and
/// the first owner's claim stores the origin once (decision 2026-12-31-setup-only-settings).
pub const SETUP_ONLY_SETTINGS: &[&str] = &["origin", "turnstile_site_key"];
pub(super) const SETUP_ONLY_NOTE: &str = "The keys `origin` and `turnstile_site_key` are refused for everyone (403 `settings.setup_only`): only `blog setup` writes them";

pub const SESSION_ONLY_SETTINGS: &[&str] = &[
    ANONYMITY_SETTING,
    ADMIN_UPDATES_SETTING,
    crate::package_auto::SETTING,
    // Where the owner's comment digest goes: a leaked token must not point it at someone else.
    MAIL_COMMENTS_SETTING,
    MAIL_TO_SETTING,
    MAIL_FROM_SETTING,
    // Mail to readers' addresses: a leaked token must not start it.
    MAIL_REPLIES_SETTING,
    UPLOAD_DAILY_BYTES_SETTING,
    WRITE_DAILY_ROWS_SETTING,
    crate::plan::PLAN_SETTING,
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
/// Setting: "Allow updates from the admin" (docs/decisions/2026-12-10-admin-updates-switch.md),
/// JSON `true` or absent. Off until the owner turns it on from a signed-in session: while off,
/// `POST /api/v1/update/run` `start` and `PUT /api/v1/update/token` with `remember: true` answer
/// 403 `update.admin_disabled`; looking for a release and stopping or rolling back a run stay open.
pub const ADMIN_UPDATES_SETTING: &str = "admin_updates";
/// The site's current year for reader dates (`zone::settled_year`, a JSON number or `null`),
/// written only by the daily job and only when it changes. Its write bumps the content version
/// like any setting, so a cached page never keeps a year the calendar has left. Read by themes
/// that drop the year from this year's dates; never by the API.
pub const THIS_YEAR_SETTING: &str = "this_year";
/// Days of system log kept while anonymity mode is on (90 otherwise).
pub const ANONYMITY_LOG_DAYS: u32 = 7;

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

/// How long an invite stays usable when the owner names no expiry.
pub const INVITE_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// The longest expiry an invite may have: an unused link is a standing way in.
pub const INVITE_MAX_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// How many days an API token works when its creator names no expiry (the admin, `POST
/// /api/auth/tokens` and `blog token create` alike).
pub const TOKEN_DEFAULT_TTL_DAYS: i64 = 90;
/// The most days ahead a new API token may expire: a leaked token stops working by itself.
/// Tokens made before this limit keep their own expiry (or none) until the owner revokes them.
pub const TOKEN_MAX_TTL_DAYS: i64 = 365;
/// The most unused invites `GET /api/v1/invites` answers (the newest): far more than an owner
/// keeps pending, and a bound on one answer however many accumulate.
pub const INVITE_LIST_MAX: u32 = 500;
