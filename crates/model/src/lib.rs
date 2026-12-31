//! Shared types every other crate speaks: ids, errors, roles and permissions. No I/O.

use std::fmt;

pub mod api;
pub mod cloudflare;
pub mod image;
pub mod image_strip;
pub mod logo;
pub mod media_types;
pub mod package;
pub mod package_auto;
pub mod package_index;
pub mod package_store;
pub mod plan;
pub mod plugin_server;
pub mod shape;
pub mod site_image;
pub mod sizes;
pub mod slug;
pub mod sort_key;
pub mod ssrf;
pub mod ts;
pub mod zone;

/// Whether `id` is an anchor the reader page itself owns and public links already use:
/// `comments` (the comment section) and `c<N>` (one comment). Markdown never gives a heading
/// such an id, and a theme may use them without the `_` every other template id carries.
#[must_use]
pub fn is_reserved_anchor(id: &str) -> bool {
    id == "comments"
        || id
            .strip_prefix('c')
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Engine version, taken from the workspace so it never drifts.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Declares an enum whose variants each carry a stable string code. The enum, `ALL` and
/// `as_str` come from one list, so adding a variant cannot leave `ALL` or a code behind.
#[macro_export]
macro_rules! stable_codes {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident { $($variant:ident => $code:literal),+ $(,)? }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        $vis enum $name { $($variant),+ }

        impl $name {
            pub const ALL: &[$name] = &[$($name::$variant),+];

            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self { $($name::$variant => $code),+ }
            }

            /// The variant whose code is `code`; `None` for unknown codes (e.g. a stored row
            /// written by a newer version).
            #[must_use]
            pub fn parse(code: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|v| v.as_str() == code)
            }
        }
    };
}

stable_codes! {
    /// Stable error codes. The string form is a public contract: it appears in API responses,
    /// the system log and locale keys (`error.<code>`), so a code is never renamed once shipped.
    /// Webhooks: `key_invalid` = `WEBHOOK_KEY` missing or malformed; `url_blocked` = a URL
    /// the guard refuses (not https, private address...); `secret_unreadable` = a stored
    /// secret not sealed or not decrypting; `delivery_failed` = an attempt failed (the log
    /// entry says why). `too_complex` = a JSON body with more values in all than the reader
    /// takes (`plumblog_auth::json::MAX_VALUES`): send less, not different.
    pub enum ErrorCode {
        PostNotFound => "post.not_found",
        UserNotFound => "user.not_found",
        Forbidden => "auth.forbidden",
        Unauthenticated => "auth.unauthenticated",
        InvalidInput => "input.invalid",
        Storage => "store.failed",
        Internal => "internal",
        NotFound => "store.not_found",
        Conflict => "store.conflict",
        InviteInvalid => "invite.invalid",
        InvalidCredentials => "auth.invalid_credentials",
        Locked => "auth.locked",
        TurnstileRequired => "auth.turnstile_required",
        PasskeyInvalid => "auth.passkey_invalid",
        SetupInvalid => "setup.invalid",
        RouteNotFound => "api.not_found",
        OriginMissing => "settings.origin_missing",
        ReauthRequired => "auth.reauth_required",
        BodyTooLarge => "api.body_too_large",
        LengthRequired => "api.length_required",
        WebhookKeyInvalid => "webhook.key_invalid",
        WebhookUrlBlocked => "webhook.url_blocked",
        WebhookSecretUnreadable => "webhook.secret_unreadable",
        WebhookDeliveryFailed => "webhook.delivery_failed",
        // The site already has `plumblog_store::MAX_WEBHOOKS`: delete one first.
        WebhookLimit => "webhook.limit_reached",
        TooComplex => "input.too_complex",
        // `status` published with a `published_at` in the future: use `scheduled` instead.
        PostPublishedInFuture => "post.published_in_future",
        // A redirect's `from` with a `?query` or `#fragment`: the reader matches paths only.
        RedirectFromInvalid => "redirect.from_invalid",
        // A redirect away from the path of a published post: the post would never be seen.
        RedirectFromLive => "redirect.from_live",
        // A redirect whose target already leads back to its `from`: visitors would go in a circle.
        RedirectLoop => "redirect.loop",
        // The site already has `plumblog_store::MAX_FOLDER_RULES` folder redirects.
        RedirectLimit => "redirect.limit_reached",
        // Reader comments (docs/ARCHITECTURE.md, Reader site): the form redirects with one
        // of these, and the theme maps it to a message, so input is never echoed back.
        CommentsUnavailable => "comments.unavailable",
        CommentsClosed => "comments.closed",
        CommentName => "comments.name_invalid",
        CommentBody => "comments.body_invalid",
        CommentLinks => "comments.too_many_links",
        CommentForm => "comments.form_invalid",
        CommentCheckFailed => "comments.check_failed",
        CommentRateLimited => "comments.rate_limited",
        // The site's pushed theme failed to load, so its option declarations are unknown:
        // writes to its options wait until it loads again (push it again).
        ThemeUnavailable => "theme.unavailable",
        // The right owner reset code, used after it expired: not a guess, so not counted;
        // the owner runs `blog admin reset` again.
        ResetExpired => "auth.reset_expired",
        // A demote, disable or delete that would leave no active (not disabled) owner:
        // make another user owner first.
        LastOwner => "user.last_owner",
        // A rendered page could not be copied to R2 (system log only): it was served, and
        // other data centres render it until a later miss stores it.
        PageStoreFailed => "pages.store_failed",
        // The cron could not pre-render pages into R2 (system log only): readers render them
        // on their first visit instead, so the site is only slower.
        PagePrerenderFailed => "pages.prerender_failed",
        // The cron could not delete retired pages from R2 (system log only): readers are not
        // affected; old objects stay until a later run deletes them.
        PageCleanupFailed => "pages.cleanup_failed",
        // Too many API writes (uploads included) by one token or session in a minute
        // (`api::WRITE_LIMIT`): wait a minute (`Retry-After`).
        RateLimited => "api.rate_limited",
        // The site's daily upload byte cap (setting `api::UPLOAD_DAILY_BYTES_SETTING`) would
        // be passed: the error carries `limit_bytes`, `left_bytes` and `resets_at` (ms, the
        // next 00:00 UTC).
        UploadQuota => "media.daily_quota",
        // One token or session user passed its share of the D1 rows written in a UTC day
        // (setting `api::WRITE_DAILY_ROWS_SETTING`): the error carries `resets_at` (ms, the
        // next 00:00 UTC); `Retry-After` counts the seconds to it.
        DailyWriteLimit => "api.daily_write_limit",
        // A plugin was turned on in D1 but its R2 marker (`PLUGIN_ON_PREFIX`) was not written,
        // so code that reads the marker (the stats hit endpoint) still treats it as off: turn
        // it on again.
        PluginMarkerFailed => "plugin.marker_failed",
        // A plugin was turned off in D1 but its R2 marker could not be removed, so code that
        // reads the marker may still act for it until the next toggle or `blog deploy`.
        PluginCleanupPending => "plugin.cleanup_pending",
        // A plugin's server part needs the Workers Paid plan and this blog is on Free; nothing changed.
        PluginNeedsPaid => "plugin.needs_paid",
        // Removing a plugin: its plugin Worker did not answer `uninstall`, so its last version
        // and data are kept; the same call again retries (not `package.in_use`: nothing to switch).
        PluginUninstallUnanswered => "plugin.uninstall_unanswered",
        // Removing a plugin: `uninstall` ran and its data is gone, but it was switched on again
        // before its last version was deleted, so that version stays (switch off, remove again).
        PluginRemovalInterrupted => "plugin.removal_interrupted",
        // A package upload was refused as sent: a file whose bytes do not match its SHA-256,
        // or a theme document that is malformed, misnamed, mis-hashed or does not load (its
        // contract `api` range included). Nothing was stored.
        PackageInvalid => "package.invalid",
        // A theme document lists files not uploaded yet: the error names their SHA-256s
        // (`missing`). Nothing was stored; upload them, then send the document again.
        PackageIncomplete => "package.incomplete",
        // A package id's author key is pinned by its first signed install: a zip signed by
        // another key, or not signed, is refused. Nothing was stored.
        PackageKeyChanged => "package.key_changed",
        // A package version is the active one or the rollback (`previous`) of its id, so it
        // cannot be removed: switch away from it first. Nothing was removed.
        PackageInUse => "package.in_use",
        // D1 refused because the Free plan's daily row read or write limit is used up: every
        // query fails until 00:00 UTC. The error carries `resets_at` (ms, the next 00:00 UTC).
        DailyLimit => "store.daily_limit",
        // A site-language change would write more D1 rows (its listing rebuild, estimated
        // before any write, `api/v1/lang_guard.rs`) than the caller's daily budget (setting
        // `api::WRITE_DAILY_ROWS_SETTING`) has left: nothing was saved. The error carries
        // `estimated_rows`, `limit_rows`, `left_rows` and `resets_at`.
        LanguagesOverBudget => "settings.languages_over_budget",
        // A site-language change would write more D1 rows than the Free plan's day has left
        // (`plan::Limits::d1_daily_rows` minus what the write counters saw today): nothing was
        // saved. Same numbers; `resets_at` only when the change fits in one day at all.
        LanguagesOverD1 => "settings.languages_over_d1",
        // Retired (2026-12-09, decision language-change-guard): never sent now. Kept so system
        // log rows written by v0.1.0 and v0.1.1 (`api.limit_refused`) still read and show.
        LanguagesOverSave => "settings.languages_over_save",
        // A `multilang` value other than the JSON string "off" or "by_lang" (`api::Multilang`).
        MultilangInvalid => "settings.multilang_invalid",
        // A setting anonymity mode turns off (the site time zone) was written while the mode
        // is on: the site runs on UTC until the owner turns the mode off.
        AnonymityOn => "settings.anonymity_on",
        // A setting only `blog setup` writes (`api::SETUP_ONLY_SETTINGS`) was sent to the API.
        SettingSetupOnly => "settings.setup_only",
        // Turning on mail to readers (`api::MAIL_REPLIES_SETTING`) needs the Workers Paid plan
        // (setting `cloudflare_plan`): the free plan's subrequests and the sending reputation
        // are too thin for mail to strangers. Nothing was saved.
        PaidPlanRequired => "settings.paid_plan_required",
        // Turning `multilang` off, or changing `site_lang` while off, was refused: two posts
        // that would both be listed in the main language share a slug, and off serves every
        // listed post at `/<slug>`. Nothing was
        // saved; the error carries `clashes`, pairs of post ids (rename one of each first), and `clash_posts`, id, title,
        // slug and language of each post in them.
        MultilangSlugClash => "settings.multilang_slug_clash",
        // No longer returned: `lang` is free while `multilang` is off too. The code stays so
        // clients that still list it (the admin's text table) keep working.
        PostMultilangOff => "post.multilang_off",
        // Cleaning an existing media item (`/api/v1/media/{id}/clean/...`) needs anonymity
        // mode on: turn it on first.
        MediaAnonymityOff => "media.anonymity_off",
        // An upload whose bytes are not a type the library accepts (`media_types::TYPES`), or
        // are not the `mime` it declared, or are HTML, a script or a program: nothing was stored.
        MediaTypeRefused => "media.type_refused",
        // Anonymity mode is on and the file is of a type that can carry the owner's name or
        // location and cannot be cleaned (`MediaType::anonymous_ok`): turn the mode off to
        // upload it.
        MediaAnonymityFiles => "media.anonymity_files",
        // Another clean of the same item committed first, or the item changed (a size was
        // added) since its parts were staged: nothing was changed; discard the staged copies
        // and start again.
        MediaCleanConflict => "media.clean_conflict",
        // Deleting an item's old files was stopped: a file the item uses now (its original or
        // a size) is missing from storage, so nothing was deleted (the log names the file).
        MediaCleanMissing => "media.clean_missing",
        // A commit named more staged files (originals and sizes, over all its items) than one
        // request can check under the Free plan's subrequest limit: nothing was changed; send
        // the items in smaller commits.
        MediaCleanTooMany => "media.clean_too_many",
        // A `blog` older than 0.1.2 called a media-clean route the Worker no longer has: the
        // clean runs inside `blog` now (docs/decisions/2026-12-09-media-clean-cli.md). The old
        // CLI prints only the code, so the code itself says what to do.
        MediaCleanUpdateBlog => "media.clean_update_blog",
        // The demo account (`DEMO_MODE`, docs/decisions/2026-12-06-demo-mode.md) tried to
        // write: nothing was saved. Answered before any route runs, so the text is one
        // plain sentence the admin shows as a toast.
        DemoReadOnly => "demo.read_only",
        // The admin updater (docs/decisions/2026-12-07-update-js.md). `token_missing`: remember
        // asked without a token; `token_invalid`: not a token's shape; `token_rejected`:
        // Cloudflare says the token is not valid; `account_mismatch`: valid, but not for this
        // Worker's account or script, or is not active; `token_needs_d1` /
        // `token_needs_analytics`: it cannot read D1, or Analytics while a stats token is stored,
        // so it would not do what the old tokens did (#908); `cloudflare_error`: the Cloudflare API failed otherwise
        // (the log has its scrubbed text); `needs_deploy`: the Worker lacks `CF_ACCOUNT_ID` /
        // `CF_SCRIPT_NAME`, run `blog deploy` once; `run_busy`: an update is running;
        // `state_unreadable`: the updater's R2 state could not be read; `not_ready`: this build
        // cannot run that step yet. `run_missing`: no update is running; `older_release`,
        // `min_from`, `signature_invalid`, `hash_mismatch`, `pack_invalid`: a start refused by
        // the release gate; `github_unreachable`: a release file could not be fetched (the run
        // is kept, `next` tries again). `cannot_cancel`: the run has reached `migrate`, so
        // dropping it could leave the database changed under the old code: continue or roll
        // back; `cannot_rollback`: no new version was deployed, so there is nothing to roll
        // back; `probe_refused`: the health probe reached a version or run it was not issued
        // for (an old version still answering, a wrong nonce, no run at `health`);
        // `rollback_first`: a finished run still holds its rollback or restore point, so a start or
        // token change waits until the owner rolls back or dismisses the run. `newest_not_live`:
        // no such run, but the newest uploaded version is not the one live at 100% (uploaded and
        // never deployed, a split, a cleared canary): Cloudflare refuses secret changes until it is.
        UpdateTokenMissing => "update.token_missing",
        UpdateTokenInvalid => "update.token_invalid",
        UpdateTokenRejected => "update.token_rejected",
        UpdateAccountMismatch => "update.account_mismatch",
        UpdateTokenNeedsD1 => "update.token_needs_d1",
        UpdateTokenNeedsAnalytics => "update.token_needs_analytics",
        // The bot check set up from the admin (#954): the stored token cannot edit Turnstile
        // widgets; two widgets carry the blog's name, so which one it uses cannot be told; the
        // stored site key is no widget of this blog in this account though a secret is set (a pair the owner
        // made elsewhere), so only `replace` gives it up.
        UpdateTokenNeedsTurnstile => "update.token_needs_turnstile",
        UpdateTurnstileAmbiguous => "update.turnstile_ambiguous",
        UpdateTurnstileElsewhere => "update.turnstile_elsewhere",
        UpdateCloudflareError => "update.cloudflare_error",
        UpdateNeedsDeploy => "update.needs_deploy",
        // The token reaches more Workers than one request may ask which of them is this one (#954).
        UpdateTooManyWorkers => "update.too_many_workers",
        UpdateRunBusy => "update.run_busy",
        UpdateStateUnreadable => "update.state_unreadable",
        UpdateNotReady => "update.not_ready",
        UpdateRunMissing => "update.run_missing",
        UpdateOlderRelease => "update.older_release",
        UpdateMinFrom => "update.min_from",
        UpdateSignatureInvalid => "update.signature_invalid",
        UpdateHashMismatch => "update.hash_mismatch",
        UpdatePackInvalid => "update.pack_invalid",
        UpdateGithubUnreachable => "update.github_unreachable",
        UpdateCannotCancel => "update.cannot_cancel",
        UpdateCannotRollback => "update.cannot_rollback",
        UpdateProbeRefused => "update.probe_refused",
        UpdateRollbackFirst => "update.rollback_first",
        UpdateNewestNotLive => "update.newest_not_live",
        // The owner's switch "Allow updates from the admin" is off (`api::ADMIN_UPDATES_SETTING`):
        // a start, or storing the token, is refused until it is turned on in Settings > Update.
        UpdateAdminDisabled => "update.admin_disabled",
        // The plugin Worker deploy failed after it had already changed something on Cloudflare.
        // What was done (`d1_created`, `uninstalled:<name>`, `worker_uploaded`, `address_off`,
        // `logs_off`) goes in the error's `detail` and the System log, not in the owner text; running it
        // again finishes the job.
        UpdatePartial => "update.partial",
        SetupSecretWeak => "setup.secret_weak",
        // The site already has `plumblog_store::MAX_SECTIONS` sections (tags flagged as
        // sections): unflag one first. Nothing was saved.
        SectionLimit => "section.limit_reached",
        // The weekly backup plugin gave up a backup (three failed cron runs in a row, or a
        // check that failed): its objects were deleted and it tries again the next day. The
        // system log entry says why (crates/worker/js/backup-run.mjs).
        BackupFailed => "backup.failed",
        // A nightly statistics job failed (system log only): the rollup of finished days or the
        // cleanup of old visitor salts. Today's numbers are live; the job tries again.
        StatsJobFailed => "stats.job_failed",
        // The daily check for theme updates failed (system log only): a database or R2 error, or
        // a theme's update index that could not be fetched. Nothing is installed or changed.
        PackageUpdatesFailed => "package_updates.failed",
        // An update install found no update for the version in place: the daily check has none
        // cached, or it was found for a version that is no longer the active one. Nothing changed.
        PackageNoUpdate => "package.no_update",
        // An update install of a package with no pinned key: the owner must accept an unsigned
        // update first (`accept_unsigned`). Nothing was fetched or changed.
        PackageUpdateUnsigned => "package.update_unsigned",
        // An update install could not download the zip from the address the daily check
        // accepted: refused there (`reason`: a status, a redirect to a refused address, a
        // timeout). Nothing was stored.
        PackageDownloadFailed => "package.download_failed",
        // A plugin update declares outside hosts the version it replaces did not: the owner must
        // accept exactly those (`accept_hosts`) first. `extra.hosts` lists them. Nothing was
        // installed or activated.
        PackageHostsAdded => "package.hosts_added",
        // A theme update failed to render the site's pages and switching back to the version it
        // replaced failed too: the update is still active (readers get the default theme on the
        // pages it fails). The owner rolls back by hand.
        PackageRevertFailed => "package.revert_failed",
        // Two-step sign-in (docs/architecture/auth.md): a wrong authenticator or recovery
        // code. Counts toward the sign-in lockout like a wrong password.
        TwoStepWrong => "auth.two_step_wrong",
        // The code step of a sign-in came too late, after too many wrong codes, or its
        // challenge was already used: sign in with the password again.
        TwoStepExpired => "auth.two_step_expired",
        // Two-step needs a password to protect: a passkey-only account sets one first.
        TwoStepNoPassword => "two_step.no_password",
    }
}

/// R2 key prefix of the markers that mirror each plugin's enabled state (`plugins/on/<id>`,
/// docs/ARCHITECTURE.md, Plugins): code that must not read D1, such as the analytics hit
/// endpoint, checks the marker instead. The plugin route writes it, `blog deploy` and
/// `blog restore` reconcile it from D1.
pub const PLUGIN_ON_PREFIX: &str = "plugins/on/";

/// The Analytics Engine binding the `stats` plugin requires (docs/ARCHITECTURE.md, Analytics).
pub const STATS_BINDING: &str = "STATS";
/// The id of the plugin that requires [`STATS_BINDING`]: `blog deploy` binds it only while
/// this plugin is enabled.
pub const STATS_PLUGIN: &str = "stats";
/// Worker secret holding the owner's one Cloudflare token (issue #908): the updater, the
/// plugin Worker deploy and stats all use it. It replaces `UPDATE_TOKEN` and
/// [`STATS_READ_TOKEN`], which are read only while it is absent.
pub const CLOUDFLARE_TOKEN: &str = "CLOUDFLARE_TOKEN";
/// Worker secret holding a token with only Account Analytics Read, set by `blog stats
/// connect` before #908, for the Analytics Engine SQL API; the fallback of [`CLOUDFLARE_TOKEN`].
pub const STATS_READ_TOKEN: &str = "STATS_READ_TOKEN";
/// Worker secret holding the Cloudflare account id the SQL API URL names; with
/// [`STATS_READ_TOKEN`] it makes the site "connected".
pub const STATS_ACCOUNT_ID: &str = "STATS_ACCOUNT_ID";

/// The site's Analytics Engine dataset: `plumblog_` and the Worker's `PLUMBLOG_SITE_ID` (the
/// script marker, 32 lowercase hex). Not the D1 `site_id` setting: `blog restore
/// --allow-other-site` copies that from the backup, so a drill restoring the demo would write
/// into the demo's dataset. Hex keeps it an ordinary SQL identifier (no quoting in queries).
#[must_use]
pub fn stats_dataset(site_marker: &str) -> String {
    format!("plumblog_{site_marker}")
}

/// A named list of id pairs carried by an [`Error`] (see [`Error::pairs`]).
pub type IdPairs = (&'static str, Vec<[i64; 2]>);

/// A post named by an [`Error`] (see [`Error::clash_posts`]): what an admin needs to show it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClashPost {
    pub id: i64,
    pub title: String,
    pub slug: String,
    pub lang: String,
}

/// One error type across crates. `detail` is for logs and agents, never shown to readers:
/// user-facing text comes from the locale key derived from `code`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub code: ErrorCode,
    pub detail: String,
    /// The request field at fault, for input errors: API answers name it so a client can
    /// point at it.
    pub field: Option<String>,
    /// Numbers a client needs to act on the error (a quota and what is left), sent as extra
    /// integer members of the error object next to `error`.
    pub numbers: Vec<(&'static str, i64)>,
    /// Pairs of ids a client needs to act on the error (posts that clash), sent as one extra
    /// member: an array of two-number arrays.
    /// Boxed: most errors carry none, and `Result<_, Error>` stays small.
    pub pairs: Option<Box<IdPairs>>,
    /// The posts named in [`Error::pairs`], one entry each, sent as `clash_posts`.
    pub clash_posts: Option<Box<[ClashPost]>>,
    /// Extra members a lazy JS module names (`extra` in its error answer): key and value as
    /// encoded JSON, sent right after `error` and `field`. Boxed for the same reason as `pairs`.
    pub extra: Option<Box<Vec<(String, String)>>>,
}

impl Error {
    pub fn new(code: ErrorCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
            field: None,
            numbers: Vec::new(),
            pairs: None,
            clash_posts: None,
            extra: None,
        }
    }

    /// The same error with one more member for the client, `raw` already encoded JSON (see
    /// [`Error::extra`]). `error` and `field` are never replaced this way.
    #[must_use]
    pub fn with_extra(mut self, name: &str, raw: String) -> Self {
        if name != "error" && name != "field" {
            self.extra
                .get_or_insert_default()
                .push((name.to_owned(), raw));
        }
        self
    }

    /// The same error with pairs of ids for the client (see [`Error::pairs`]).
    #[must_use]
    pub fn with_pairs(mut self, name: &'static str, pairs: Vec<[i64; 2]>) -> Self {
        self.pairs = Some(Box::new((name, pairs)));
        self
    }

    /// The same error with the posts its pairs name (see [`Error::clash_posts`]).
    #[must_use]
    pub fn with_clash_posts(mut self, posts: Vec<ClashPost>) -> Self {
        self.clash_posts = Some(posts.into_boxed_slice());
        self
    }

    /// The same error with one more number for the client (see [`Error::numbers`]).
    #[must_use]
    pub fn with_number(mut self, name: &'static str, value: i64) -> Self {
        self.numbers.push((name, value));
        self
    }

    /// The same error, naming the request field at fault (the first one named wins).
    #[must_use]
    pub fn at(mut self, field: &str) -> Self {
        if self.field.is_none() {
            self.field = Some(field.to_owned());
        }
        self
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.detail)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// Ties a system log entry to the Worker log line of the same request.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RequestId(String);

impl RequestId {
    /// Accepts 1-64 chars of `[A-Za-z0-9-]` (fits Cloudflare's `cf-ray`), so ids are safe to
    /// print in logs and URLs without escaping.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let ok = (1..=64).contains(&raw.len())
            && raw.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        ok.then(|| Self(raw.to_owned()))
    }

    /// For work with no id to inherit and no working RNG, so an event never lacks one.
    #[must_use]
    pub fn unknown() -> Self {
        Self("unknown".to_owned())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UserId(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PostId(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MediaId(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TagId(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SeriesId(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CommentId(pub i64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RevisionId(pub i64);

stable_codes! {
    /// Codes are stored in D1 (`users.role`, `invites.role`); token scopes are [`TokenScope`].
    pub enum Role {
        Owner => "owner",
        Writer => "writer",
    }
}

stable_codes! {
    /// What a role (or a token scope, see [`TokenScope::can`]) may do.
    pub enum Permission {
        WritePost => "post.write",
        PublishPost => "post.publish",
        EditAnyPost => "post.edit_any",
        DeleteAnyPost => "post.delete_any",
        DeleteAnyMedia => "media.delete_any",
        UploadMedia => "media.upload",
        CreateOwnToken => "token.create_own",
        ManageSettings => "settings.manage",
        ManageThemes => "theme.manage",
        ManagePlugins => "plugin.manage",
        ManageUsers => "user.manage",
        ModerateComments => "comment.moderate",
        ViewSystemLog => "syslog.view",
    }
}

impl Permission {
    /// The whole role model (docs/ARCHITECTURE.md, Users and auth). An exhaustive match, so a
    /// new permission does not compile until someone decides who holds it.
    #[must_use]
    pub const fn roles(self) -> &'static [Role] {
        const BOTH: &[Role] = &[Role::Owner, Role::Writer];
        const OWNER: &[Role] = &[Role::Owner];
        match self {
            Self::WritePost
            | Self::PublishPost
            | Self::EditAnyPost
            | Self::DeleteAnyPost
            | Self::UploadMedia
            | Self::CreateOwnToken
            // Moderation is content work: writers already edit any post. The site-wide
            // comments switch is a setting, so it stays with ManageSettings (owner).
            | Self::ModerateComments => BOTH,
            // Media is a shared library: writers use and edit anyone's, but deleting another
            // uploader's (or an orphan's) is the owner's call (issue #59).
            Self::DeleteAnyMedia
            | Self::ManageSettings
            | Self::ManageThemes
            | Self::ManagePlugins
            | Self::ManageUsers
            | Self::ViewSystemLog => OWNER,
        }
    }
}

impl Role {
    #[must_use]
    pub fn can(self, permission: Permission) -> bool {
        permission.roles().contains(&self)
    }
}

stable_codes! {
    /// What an API token may do, stored in `api_tokens.scope`. Ordered `MediaClean < Read <
    /// Writer < Owner` ([`TokenScope::rank`]), so the effective scope is a plain `min`.
    /// `MediaClean` is the one-hour token older `blog media clean` runs minted for themselves.
    /// The routes it reached are gone, so it reaches nothing, not even a read; the code stays so
    /// rows minted earlier still parse (migration 0030's CHECK names it).
    pub enum TokenScope {
        Read => "read",
        Writer => "writer",
        Owner => "owner",
        MediaClean => "media_clean",
    }
}

impl PartialOrd for TokenScope {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for TokenScope {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.rank().cmp(&other.rank())
    }
}

impl From<Role> for TokenScope {
    fn from(role: Role) -> Self {
        match role {
            Role::Owner => Self::Owner,
            Role::Writer => Self::Writer,
        }
    }
}

impl TokenScope {
    /// The order: `MediaClean` holds less than `Read` (no read at all), so `min` keeps it.
    const fn rank(self) -> u8 {
        match self {
            Self::MediaClean => 0,
            Self::Read => 1,
            Self::Writer => 2,
            Self::Owner => 3,
        }
    }

    /// Whether a person may mint it (the admin, `blog token create`). `MediaClean` is minted
    /// only by `blog media clean`, for its own run, and revoked when it ends.
    #[must_use]
    pub const fn grantable(self) -> bool {
        !matches!(self, Self::MediaClean)
    }

    /// What a token acts as right now: never more than its user's current role, so a demoted
    /// owner's owner token acts as writer without touching the token row.
    #[must_use]
    pub fn effective(self, role: Role) -> Self {
        self.min(Self::from(role))
    }

    /// `Read` holds no permission at all (every [`Permission`] is a write or an owner
    /// action); `Writer` and `Owner` hold exactly what the role of the same name holds.
    /// `MediaClean` holds none either, and no route accepts it.
    #[must_use]
    pub fn can(self, permission: Permission) -> bool {
        match self {
            Self::Read | Self::MediaClean => false,
            Self::Writer => Role::Writer.can(permission),
            Self::Owner => Role::Owner.can(permission),
        }
    }
}

/// `en`, `vi`, `pt-br`, `es-419`: a 2-3 letter language with optional 2-8 character region or
/// script parts. The one check for site languages and URL prefixes; the redirects SQL
/// (`d1/redirects.rs`) repeats it in GLOB and a worker-test keeps the two equal.
#[must_use]
pub fn is_lang(s: &str) -> bool {
    let mut parts = s.split('-');
    let primary = parts.next().unwrap_or("");
    (2..=3).contains(&primary.len())
        && primary.bytes().all(|b| b.is_ascii_lowercase())
        && parts.all(|p| {
            (2..=8).contains(&p.len())
                && p.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

#[cfg(test)]
mod tests {
    #[test]
    fn reserved_anchors_are_comments_and_c_digits() {
        use super::is_reserved_anchor as r;
        assert!(r("comments") && r("c1") && r("c12"));
        assert!(!r("c") && !r("c12a") && !r("comments-1") && !r("c_12") && !r("main_content"));
    }

    use super::{ErrorCode, Permission, RequestId, Role};

    /// Every shipped code: renaming one breaks API clients and stored log rows.
    const PINNED: &[(ErrorCode, &str)] = &[
        (ErrorCode::PostNotFound, "post.not_found"),
        (ErrorCode::UserNotFound, "user.not_found"),
        (ErrorCode::Forbidden, "auth.forbidden"),
        (ErrorCode::Unauthenticated, "auth.unauthenticated"),
        (ErrorCode::InvalidInput, "input.invalid"),
        (ErrorCode::Storage, "store.failed"),
        (ErrorCode::Internal, "internal"),
        (ErrorCode::NotFound, "store.not_found"),
        (ErrorCode::Conflict, "store.conflict"),
        (ErrorCode::InviteInvalid, "invite.invalid"),
        (ErrorCode::InvalidCredentials, "auth.invalid_credentials"),
        (ErrorCode::Locked, "auth.locked"),
        (ErrorCode::TurnstileRequired, "auth.turnstile_required"),
        (ErrorCode::PasskeyInvalid, "auth.passkey_invalid"),
        (ErrorCode::SetupInvalid, "setup.invalid"),
        (ErrorCode::RouteNotFound, "api.not_found"),
        (ErrorCode::OriginMissing, "settings.origin_missing"),
        (ErrorCode::ReauthRequired, "auth.reauth_required"),
        (ErrorCode::BodyTooLarge, "api.body_too_large"),
        (ErrorCode::LengthRequired, "api.length_required"),
        (ErrorCode::WebhookKeyInvalid, "webhook.key_invalid"),
        (ErrorCode::WebhookUrlBlocked, "webhook.url_blocked"),
        (
            ErrorCode::WebhookSecretUnreadable,
            "webhook.secret_unreadable",
        ),
        (ErrorCode::WebhookDeliveryFailed, "webhook.delivery_failed"),
        (ErrorCode::WebhookLimit, "webhook.limit_reached"),
        (ErrorCode::TooComplex, "input.too_complex"),
        (ErrorCode::PostPublishedInFuture, "post.published_in_future"),
        (ErrorCode::RedirectFromInvalid, "redirect.from_invalid"),
        (ErrorCode::RedirectFromLive, "redirect.from_live"),
        (ErrorCode::RedirectLoop, "redirect.loop"),
        (ErrorCode::RedirectLimit, "redirect.limit_reached"),
        (ErrorCode::CommentsUnavailable, "comments.unavailable"),
        (ErrorCode::CommentsClosed, "comments.closed"),
        (ErrorCode::CommentName, "comments.name_invalid"),
        (ErrorCode::CommentBody, "comments.body_invalid"),
        (ErrorCode::CommentLinks, "comments.too_many_links"),
        (ErrorCode::CommentForm, "comments.form_invalid"),
        (ErrorCode::CommentCheckFailed, "comments.check_failed"),
        (ErrorCode::CommentRateLimited, "comments.rate_limited"),
        (ErrorCode::ThemeUnavailable, "theme.unavailable"),
        (ErrorCode::ResetExpired, "auth.reset_expired"),
        (ErrorCode::LastOwner, "user.last_owner"),
        (ErrorCode::PageStoreFailed, "pages.store_failed"),
        (ErrorCode::PagePrerenderFailed, "pages.prerender_failed"),
        (ErrorCode::PageCleanupFailed, "pages.cleanup_failed"),
        (ErrorCode::RateLimited, "api.rate_limited"),
        (ErrorCode::UploadQuota, "media.daily_quota"),
        (ErrorCode::DailyWriteLimit, "api.daily_write_limit"),
        (ErrorCode::PluginMarkerFailed, "plugin.marker_failed"),
        (ErrorCode::PluginCleanupPending, "plugin.cleanup_pending"),
        (ErrorCode::PluginNeedsPaid, "plugin.needs_paid"),
        (
            ErrorCode::PluginUninstallUnanswered,
            "plugin.uninstall_unanswered",
        ),
        (
            ErrorCode::PluginRemovalInterrupted,
            "plugin.removal_interrupted",
        ),
        (ErrorCode::PackageInvalid, "package.invalid"),
        (ErrorCode::PackageIncomplete, "package.incomplete"),
        (ErrorCode::PackageKeyChanged, "package.key_changed"),
        (ErrorCode::PackageInUse, "package.in_use"),
        (ErrorCode::DailyLimit, "store.daily_limit"),
        (
            ErrorCode::LanguagesOverBudget,
            "settings.languages_over_budget",
        ),
        (ErrorCode::LanguagesOverD1, "settings.languages_over_d1"),
        (ErrorCode::LanguagesOverSave, "settings.languages_over_save"),
        (ErrorCode::MultilangInvalid, "settings.multilang_invalid"),
        (ErrorCode::AnonymityOn, "settings.anonymity_on"),
        (ErrorCode::SettingSetupOnly, "settings.setup_only"),
        (ErrorCode::PaidPlanRequired, "settings.paid_plan_required"),
        (
            ErrorCode::MultilangSlugClash,
            "settings.multilang_slug_clash",
        ),
        (ErrorCode::PostMultilangOff, "post.multilang_off"),
        (ErrorCode::MediaAnonymityOff, "media.anonymity_off"),
        (ErrorCode::MediaTypeRefused, "media.type_refused"),
        (ErrorCode::MediaAnonymityFiles, "media.anonymity_files"),
        (ErrorCode::MediaCleanConflict, "media.clean_conflict"),
        (ErrorCode::MediaCleanMissing, "media.clean_missing"),
        (ErrorCode::MediaCleanTooMany, "media.clean_too_many"),
        (ErrorCode::MediaCleanUpdateBlog, "media.clean_update_blog"),
        (ErrorCode::DemoReadOnly, "demo.read_only"),
        (ErrorCode::UpdateTokenMissing, "update.token_missing"),
        (ErrorCode::UpdateTokenInvalid, "update.token_invalid"),
        (ErrorCode::UpdateTokenRejected, "update.token_rejected"),
        (ErrorCode::UpdateAccountMismatch, "update.account_mismatch"),
        (ErrorCode::UpdateTokenNeedsD1, "update.token_needs_d1"),
        (
            ErrorCode::UpdateTokenNeedsAnalytics,
            "update.token_needs_analytics",
        ),
        (
            ErrorCode::UpdateTokenNeedsTurnstile,
            "update.token_needs_turnstile",
        ),
        (
            ErrorCode::UpdateTurnstileAmbiguous,
            "update.turnstile_ambiguous",
        ),
        (
            ErrorCode::UpdateTurnstileElsewhere,
            "update.turnstile_elsewhere",
        ),
        (ErrorCode::UpdateCloudflareError, "update.cloudflare_error"),
        (ErrorCode::UpdateNeedsDeploy, "update.needs_deploy"),
        (ErrorCode::UpdateTooManyWorkers, "update.too_many_workers"),
        (ErrorCode::UpdateRunBusy, "update.run_busy"),
        (ErrorCode::UpdateStateUnreadable, "update.state_unreadable"),
        (ErrorCode::UpdateNotReady, "update.not_ready"),
        (ErrorCode::UpdateRunMissing, "update.run_missing"),
        (ErrorCode::UpdateOlderRelease, "update.older_release"),
        (ErrorCode::UpdateMinFrom, "update.min_from"),
        (
            ErrorCode::UpdateSignatureInvalid,
            "update.signature_invalid",
        ),
        (ErrorCode::UpdateHashMismatch, "update.hash_mismatch"),
        (ErrorCode::UpdatePackInvalid, "update.pack_invalid"),
        (
            ErrorCode::UpdateGithubUnreachable,
            "update.github_unreachable",
        ),
        (ErrorCode::UpdateCannotCancel, "update.cannot_cancel"),
        (ErrorCode::UpdateCannotRollback, "update.cannot_rollback"),
        (ErrorCode::UpdateProbeRefused, "update.probe_refused"),
        (ErrorCode::UpdateRollbackFirst, "update.rollback_first"),
        (ErrorCode::UpdateNewestNotLive, "update.newest_not_live"),
        (ErrorCode::UpdateAdminDisabled, "update.admin_disabled"),
        (ErrorCode::UpdatePartial, "update.partial"),
        (ErrorCode::SetupSecretWeak, "setup.secret_weak"),
        (ErrorCode::SectionLimit, "section.limit_reached"),
        (ErrorCode::BackupFailed, "backup.failed"),
        (ErrorCode::StatsJobFailed, "stats.job_failed"),
        (ErrorCode::PackageUpdatesFailed, "package_updates.failed"),
        (ErrorCode::PackageNoUpdate, "package.no_update"),
        (ErrorCode::PackageUpdateUnsigned, "package.update_unsigned"),
        (ErrorCode::PackageDownloadFailed, "package.download_failed"),
        (ErrorCode::PackageHostsAdded, "package.hosts_added"),
        (ErrorCode::PackageRevertFailed, "package.revert_failed"),
        (ErrorCode::TwoStepWrong, "auth.two_step_wrong"),
        (ErrorCode::TwoStepExpired, "auth.two_step_expired"),
        (ErrorCode::TwoStepNoPassword, "two_step.no_password"),
    ];

    #[test]
    fn error_codes_are_pinned() {
        let table: Vec<_> = ErrorCode::ALL.iter().map(|c| (*c, c.as_str())).collect();
        assert_eq!(table, PINNED);
    }

    /// Role codes are stored in D1 rows.
    #[test]
    fn role_codes_are_pinned_and_parse() {
        assert_eq!(Role::Owner.as_str(), "owner");
        assert_eq!(Role::Writer.as_str(), "writer");
        for r in Role::ALL {
            assert_eq!(Role::parse(r.as_str()), Some(*r));
        }
        assert_eq!(Role::parse("Owner"), None);
        assert_eq!(
            ErrorCode::parse("store.conflict"),
            Some(ErrorCode::Conflict)
        );
        assert_eq!(ErrorCode::parse("nope"), None);
    }

    /// The full owner/writer table, so any change to who holds what is a visible test edit.
    #[test]
    fn permission_table_is_pinned() {
        let writer_only_lacks = [
            Permission::DeleteAnyMedia,
            Permission::ManageSettings,
            Permission::ManageThemes,
            Permission::ManagePlugins,
            Permission::ManageUsers,
            Permission::ViewSystemLog,
        ];
        for p in Permission::ALL {
            assert!(Role::Owner.can(*p), "owner must have {p:?}");
            assert_eq!(
                Role::Writer.can(*p),
                !writer_only_lacks.contains(p),
                "writer and {p:?}"
            );
        }
        assert_eq!(Permission::ALL.len(), 13);
    }

    /// Scope codes are stored in D1 rows; the order and the effective scope are the token
    /// security model, so every pair is pinned.
    #[test]
    fn token_scopes_are_pinned_ordered_and_capped_by_role() {
        use super::TokenScope::{self, MediaClean, Owner, Read, Writer};
        let codes: Vec<_> = TokenScope::ALL.iter().map(|s| s.as_str()).collect();
        assert_eq!(codes, ["read", "writer", "owner", "media_clean"]);
        for s in TokenScope::ALL {
            assert_eq!(TokenScope::parse(s.as_str()), Some(*s));
        }
        assert_eq!(TokenScope::parse("Read"), None);
        assert!(Read < Writer && Writer < Owner && Read < Owner);
        assert!(
            MediaClean < Read,
            "media_clean must not reach what a read token reaches"
        );
        let grantable: Vec<_> = TokenScope::ALL.iter().filter(|s| s.grantable()).collect();
        assert_eq!(grantable, [&Read, &Writer, &Owner]);
        assert_eq!(TokenScope::from(Role::Owner), Owner);
        assert_eq!(TokenScope::from(Role::Writer), Writer);
        for (scope, role, want) in [
            (Read, Role::Owner, Read),
            (Read, Role::Writer, Read),
            (Writer, Role::Owner, Writer),
            (Writer, Role::Writer, Writer),
            (Owner, Role::Owner, Owner),
            (Owner, Role::Writer, Writer),
            (MediaClean, Role::Owner, MediaClean),
            (MediaClean, Role::Writer, MediaClean),
        ] {
            assert_eq!(scope.effective(role), want, "{scope:?} of a {role:?}");
        }
        for p in Permission::ALL {
            assert!(!Read.can(*p), "read must not hold {p:?}");
            assert!(!MediaClean.can(*p), "media_clean must not hold {p:?}");
            assert_eq!(Writer.can(*p), Role::Writer.can(*p), "writer and {p:?}");
            assert_eq!(Owner.can(*p), Role::Owner.can(*p), "owner and {p:?}");
        }
    }

    /// Owner and writer moderate comments; only the owner turns comments on for the site.
    #[test]
    fn comment_moderation_is_content_work() {
        assert!(Role::Owner.can(Permission::ModerateComments));
        assert!(Role::Writer.can(Permission::ModerateComments));
        assert!(Role::Owner.can(Permission::ManageSettings));
        assert!(!Role::Writer.can(Permission::ManageSettings));
    }

    /// Writers delete only their own media; deleting anyone's is the owner's (issue #59).
    #[test]
    fn deleting_any_media_is_owner_only() {
        assert_eq!(Permission::DeleteAnyMedia.roles(), [Role::Owner]);
        assert_eq!(Permission::DeleteAnyMedia.as_str(), "media.delete_any");
    }

    #[test]
    fn request_id_rejects_unsafe_input() {
        assert!(RequestId::parse("8f2a1c3b9d-SIN").is_some());
        assert!(RequestId::parse("").is_none());
        assert!(RequestId::parse("a b").is_none());
        assert!(RequestId::parse(&"a".repeat(65)).is_none());
    }
}
