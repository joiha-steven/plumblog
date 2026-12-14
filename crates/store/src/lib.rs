//! Storage behind traits. The Worker implements them over D1/R2; `memory` implements them
//! in plain Rust so logic is tested without Cloudflare. The files in `migrations/` are the
//! schema both follow; their constraints and ON DELETE rules are part of the contract.
//!
//! Shared rules for every trait:
//! - Times are `i64` ms since the Unix epoch (UTC). The store never reads a clock.
//! - Every write is all-or-nothing: on error nothing changed.
//! - Read paths never write.
//! - `site.content_version` is bumped inside the same write whenever the write can change
//!   what a reader sees (rules on each method).
//! - Page sizes (`limit`) are capped at [`MAX_PAGE`], one more for post, media and log lists (the
//!   probe row, see [`probe_len`]); a limit of 0 returns nothing.

pub mod anonymity;
mod auth;
mod comments;
#[cfg(any(test, feature = "contract"))]
pub mod contract;
mod folder_redirects;
mod generated_keys;
mod log;
mod media;
mod media_upload;
pub mod memory;
mod pending;
mod plugin_results;
mod posts;
mod reader;
mod redirects;
pub mod search;
mod sections;
mod settings;
mod signin;
mod taxonomy;
mod two_step;
mod users;
mod webhooks;

pub use auth::{
    ApiToken, Invite, InviteStore, NewInvite, NewPasskey, NewSession, NewToken, Passkey,
    PasskeyStore, Proof, Session, SessionStore, TokenLookup, TokenStore,
};
pub use comments::{
    Actor, BROWSER_BULK_MAX, BrowserChange, COUNT_CAP, Checked, Comment, CommentCounts,
    CommentRefs, CommentStatus, CommentStore, Commenter, CommenterId, CommenterStatus, Moderation,
    NewComment, NewCommenter, QueuedComment, THREAD_REPLIES_MAX, ThreadsPage,
};
pub use pending::PendingWindow;
/// Comment rules shared by every caller (limits, open, moderation).
pub mod comment {
    pub use crate::comments::{
        BODY_MAX, LINKS_MAX, NAME_MAX, OWN_MAX, Posted, SETTING_ENABLED, check, delete_own,
        edit_own, is_open, is_own, moderate, own_on_post, preview_html, reply_as_author,
        set_browser_status, set_site_enabled, site_enabled, submit, submit_as,
    };
}
pub use folder_redirects::{
    FolderRedirectStore, MAX_FOLDER_DEPTH, MAX_FOLDER_RULES, folder_conflict, folder_hop,
    folder_rule, folder_target, folders_of, is_folder_rule,
};
pub use generated_keys::{GENERATED_KEY_NAMES, GeneratedKeyStore, check_generated_key};
pub use log::{
    Counted, DayCap, LogEntry, LogQuery, LogStore, RETENTION_JOB, SESSIONS_JOB, SESSIONS_PER_RUN,
    WriteSlot, day_cap_of, kinds_at_least, retention_job, sessions_job,
};
pub use media::{
    MEDIA_BY_IDS_MAX, Media, MediaQuery, MediaStore, NewMedia, SITE_IMAGE_SETTINGS, media_in_use,
    settings_naming,
};
pub use media_upload::{MediaUpload, MediaUploadStore, NewMediaUpload, UploadPart, sizes_ok};
pub use plugin_results::{PluginResultRow, PluginResultStore};
pub use posts::{
    GroupLang, MAX_WORD_GOAL, NewRevision, Post, PostCounts, PostCursor, PostKind, PostOrder,
    PostQuery, PostStatus, PostStore, PostSummary, Revision, SavePost, Saved, ordered_tag_ids,
    valid_client_id,
};
pub use reader::{
    READER_MAX_OFFSET, READER_SITEMAP_MAX, RELATED_PER_TAG, RELATED_TAGS, ReaderAuthor,
    ReaderCover, ReaderFilter, ReaderIndexPresence, ReaderLink, ReaderNeighbours, ReaderPage,
    ReaderPost, ReaderRelated, ReaderRow, ReaderSeries, ReaderSitemapRow, ReaderSlugsTaken,
    ReaderStore, ReaderTag, ReaderTaxonCount, ReaderTaxonPage, ReaderYearCount, year_bounds,
    year_bounds_in, year_of, year_of_in,
};
pub use redirects::{
    MAX_HOPS, Redirect, RedirectHit, RedirectStore, RowKeys, SECTIONS, default_lang,
    follow_redirects, from_is_live, normalize_from, normalize_to, other_spelling, post_key,
    rows_for,
};
pub use sections::{check_section_ids, section_limit};
pub use settings::{OptionOwner, PluginState, RenderOptions, SettingsStore};
pub use signin::{
    BACKUP_RECIPIENT_KEY, ChallengePurpose, ChallengeStore, DEVICE_KEY_KEY, GrowingLock,
    INTERNAL_SETTING_KEYS, LAST_BACKUP_KEY, LIMIT_KEY_EPOCH_KEY, LockCount, LoginLimitStore,
    MAX_FAILURE_KEYS, ORIGIN_KEY, OWNER_RESET_AT_KEY, OWNER_RESET_EXPIRES_KEY,
    OWNER_RESET_HASH_KEY, OWNER_RESET_KEEP_TOKENS_KEY, OWNER_RESET_KEYS,
    OWNER_RESET_SINCE_MARGIN_MS, OWNER_RESET_USER_KEY, Recorded, SETUP_CODE_EXPIRES_KEY,
    SETUP_CODE_HASH_KEY, SITE_ID_KEY, SITE_LANG_KEY, SetupStore, TURNSTILE_SITE_KEY,
    UPDATE_PROBE_KEY, WEEKLY_BACKUP_KEY, is_internal_setting, public_settings,
    setting_moves_version, setup_hash_json,
};
pub use taxonomy::{
    MAX_SECTIONS, NewSeries, Series, TAG_COUNT_CAP, TAGS_BY_IDS_MAX, TOP_TAG_CANDIDATES,
    TOP_TAG_WINDOW, TOP_TAGS, Tag, TagCursor, TagUse, TaxonomyStore,
};
pub use two_step::{CHALLENGE_TRIES, RECOVERY_CODES, TwoStep, TwoStepChallenge, TwoStepStore};
pub use users::{Admin, NewUser, ProfileUpdate, SiteHead, SiteStore, User, UserStore};
pub use webhooks::{
    AttemptResult, CommentNotice, Delivery, DeliveryState, DeliveryStore, LastDelivery,
    MAX_WEBHOOKS, NewDelivery, NewWebhook, Webhook, WebhookStore,
};

/// Largest page any list query returns, so one request cannot read a whole table.
pub const MAX_PAGE: u32 = 100;

/// Everything the Worker needs from storage, as one bound.
pub trait Store:
    anonymity::AnonymityStore
    + SiteStore
    + UserStore
    + SessionStore
    + PasskeyStore
    + TokenStore
    + InviteStore
    + LoginLimitStore
    + ChallengeStore
    + TwoStepStore
    + SetupStore
    + MediaStore
    + MediaUploadStore
    + TaxonomyStore
    + PostStore
    + ReaderStore
    + RedirectStore
    + FolderRedirectStore
    + GeneratedKeyStore
    + CommentStore
    + SettingsStore
    + WebhookStore
    + DeliveryStore
    + LogStore
    + plumblog_syslog::LogSink
{
}

impl<T> Store for T where
    T: anonymity::AnonymityStore
        + SiteStore
        + UserStore
        + SessionStore
        + PasskeyStore
        + TokenStore
        + InviteStore
        + LoginLimitStore
        + ChallengeStore
        + TwoStepStore
        + SetupStore
        + MediaStore
        + MediaUploadStore
        + TaxonomyStore
        + PostStore
        + ReaderStore
        + RedirectStore
        + FolderRedirectStore
        + GeneratedKeyStore
        + CommentStore
        + SettingsStore
        + WebhookStore
        + DeliveryStore
        + LogStore
        + plumblog_syslog::LogSink
        + ?Sized
{
}

/// `limit` as a slice length for a list that is paged by a probe row: capped at
/// [`MAX_PAGE`] + 1. A client page of `MAX_PAGE` asks for one more row to learn whether
/// another page exists; clamping that request to `MAX_PAGE` would hide the row, so
/// `next_cursor` would never be set. Still bounded: one row over a page, never a table.
#[must_use]
pub fn probe_len(limit: u32) -> usize {
    usize::try_from(limit.min(MAX_PAGE + 1)).unwrap_or(0)
}

/// `limit` as a slice length, capped at [`MAX_PAGE`].
#[must_use]
pub fn page_len(limit: u32) -> usize {
    // u32 -> usize never truncates on the 32/64-bit targets we build for.
    usize::try_from(limit.min(MAX_PAGE)).unwrap_or(0)
}
