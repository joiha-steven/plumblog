//! The event catalogue and the event record.

use crate::redact;
use plumblog_model::{ErrorCode, RequestId, UserId, stable_codes};

stable_codes! {
    /// Kinds of timeline entries (docs/ARCHITECTURE.md, System log: "Recorded"). Codes are
    /// stored in D1, used by the admin filter and name the locale key `syslog.<code>` the
    /// admin shows, so a code is never renamed once shipped.
    pub enum EventKind {
        SignIn => "auth.sign_in",
        SignInFailed => "auth.sign_in_failed",
        SignInLocked => "auth.sign_in_locked",
        GlobalCap => "auth.global_cap",
        PasswordChanged => "auth.password_changed",
        // `blog admin reset` locked an owner out of every credential and stored a reset code.
        OwnerReset => "auth.owner_reset",
        // The owner used that code to set a new password.
        OwnerResetRedeemed => "auth.owner_reset_redeemed",
        SignOut => "auth.sign_out",
        PasskeyAdded => "auth.passkey_added",
        PasskeyRemoved => "auth.passkey_removed",
        // Someone turned two-step sign-in on or off, made new recovery codes, or `blog admin`
        // cleared it (`action`: on, off, recovery_codes, cleared). Never the secret or a code.
        TwoStepChanged => "auth.two_step_changed",
        // A wrong two-step code (subject: sign-in, recovery_codes or off; `wrong`: how many in a
        // row, `locked_minutes` when this one locked the user's codes). Never the code.
        TwoStepFailed => "auth.two_step_failed",
        TokenCreated => "auth.token_created",
        TokenRevoked => "auth.token_revoked",
        UserCreated => "user.created",
        // An owner created or revoked an invite, or changed, disabled, enabled or deleted a
        // user (`action` says which). Ids and roles only: never the invite code.
        UserChanged => "user.changed",
        ContentChanged => "content.changed",
        SettingsChanged => "settings.changed",
        ThemeChanged => "theme.changed",
        PluginChanged => "plugin.changed",
        PluginDisabled => "plugin.disabled",
        Deploy => "system.deploy",
        Migration => "system.migration",
        ScheduledJob => "job.run",
        WebhookDelivery => "webhook.delivery",
        Error => "error",
        // A reader sent a comment (stored as pending). Ids only: never the name or text.
        CommentCreated => "comment.created",
        // Someone approved, spammed, trashed or deleted a comment.
        CommentModerated => "comment.moderated",
        // The owner or a writer trusted, blocked or reset a browser (a commenter); ids and status only.
        CommenterModerated => "commenter.moderated",
        // A published or scheduled post was saved with media that has no resized copies; the
        // detail lists the media ids. The save itself went through.
        MediaMissingSizes => "media.missing_sizes",
        // A limit refused an API caller: the error code says which (`api.rate_limited`, the
        // per-minute write limit; `media.daily_quota`, the daily upload cap). At most one a
        // minute per caller. The actor is the user; never the address.
        LimitRefused => "api.limit_refused",
        // A reader asked for a file of the active theme or a plugin and its stored copy is gone
        // (a remove racing an install, docs/decisions/2026-12-09-package-remove.md). Written by
        // crates/worker/js/packages.mjs (the asset route), once per file of a version. Subject: the package
        // (`id version`); fields `kind`, `hash` (16 hex) and `path`. Fix: upload that zip again.
        PackageFileMissing => "package.file_missing",
        // A pushed theme declares `[typography] engine` but its document has no engine output:
        // an older `blog` pushed it, so it renders without its fonts. Written by
        // crates/worker/src/theme_log.rs when the isolate loads the theme, once per theme
        // version. Subject: `<name> <version>`. Fix: push the theme again with a current `blog`.
        ThemeEngineOutputMissing => "theme.engine_output_missing",
        // A theme update failed to render the site's own pages right after it became active, so
        // the version it replaced is active again (decision 2026-12-10-update-auto-revert).
        // Subject: the update's reference; fields `version` (back in use), `from` (the update),
        // `path` (the first page that failed) and `detail`. With `package.revert_failed`: the
        // switch back failed and the update is still active.
        ThemeUpdateReverted => "theme.update_reverted",
        // A theme version the owner switched to by hand (Use or Roll back) failed to render the
        // site's pages, so the theme that was in use stays (decision 2026-12-11-use-auto-revert).
        // Subject: the used package's reference; fields `version` and `id` (the one that failed),
        // `back_id` and `back_version` (in use again, empty for the bundled theme), `path`, `detail`.
        ThemeUseReverted => "theme.use_reverted",
        // A plugin's server part answered an event `failed` (docs/architecture/plugin-server.md).
        // Subject: the plugin's name; fields `event` and `reason`, the code the plugin or the
        // runtime gave (a field named `code` would be redacted).
        PluginEventFailed => "plugin.event_failed",
        // A server part went past one of its per-event allowances. Fields `event`, `allowance`.
        PluginOverBudget => "plugin.over_budget",
        // The plugin Worker could not be asked: fields `event` and `reason` (`timeout`, `down`).
        // Pages, saves and cron runs went on without it. No binding: nothing sent, nothing logged.
        PluginUnavailable => "plugin.unavailable",
        // A line a server part wrote through the API (`log`): fields `level`, `entry` (its
        // code) and `detail`.
        // Anonymity mode drops `detail`, since plugin text could hold anything.
        PluginLog => "plugin.log",
        // A server part's `install` failed; written once when a failing streak starts, not per
        // retry. Fields `version`, `reason`, `failures`.
        PluginInstallFailed => "plugin.install_failed",
    }
}

/// How the timeline marks an entry. Derived from the kind, plus `Warning` for a failed job
/// or webhook (an event with an error code), so the owner sees problems first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

impl Severity {
    /// Lowest first, as `plumblog_model::shape::LOG_LEVELS`.
    pub const ALL: &[Severity] = &[Self::Info, Self::Warning, Self::Error];

    /// The code the API and the admin use for the level.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    #[must_use]
    pub fn parse(code: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|s| s.as_str() == code)
    }
}

impl EventKind {
    /// Severity when the event carries no error code. An exhaustive match: a new kind must
    /// decide how loud it is.
    #[must_use]
    pub const fn base_severity(self) -> Severity {
        match self {
            Self::SignIn
            | Self::PasswordChanged
            | Self::OwnerResetRedeemed
            | Self::SignOut
            | Self::PasskeyAdded
            | Self::PasskeyRemoved
            | Self::TwoStepChanged
            | Self::TokenCreated
            | Self::TokenRevoked
            | Self::UserCreated
            | Self::UserChanged
            | Self::ContentChanged
            | Self::SettingsChanged
            | Self::ThemeChanged
            | Self::PluginChanged
            | Self::Deploy
            | Self::Migration
            | Self::ScheduledJob
            | Self::WebhookDelivery
            | Self::CommentCreated
            | Self::CommentModerated
            | Self::CommenterModerated
            | Self::PluginLog => Severity::Info,
            Self::SignInFailed
            | Self::SignInLocked
            | Self::TwoStepFailed
            | Self::GlobalCap
            | Self::PluginDisabled
            | Self::OwnerReset
            | Self::MediaMissingSizes
            | Self::PackageFileMissing
            | Self::ThemeEngineOutputMissing
            | Self::ThemeUpdateReverted
            | Self::ThemeUseReverted
            | Self::PluginEventFailed
            | Self::PluginOverBudget
            | Self::PluginUnavailable
            | Self::PluginInstallFailed
            | Self::LimitRefused => Severity::Warning,
            Self::Error => Severity::Error,
        }
    }

    /// Kinds anonymity mode never stores (docs/decisions/2026-12-05-anonymity-mode.md): each
    /// dates a visit by the owner or a writer. Sign-out dates a session as well as a sign-in.
    pub const SIGN_IN: [Self; 5] = [
        Self::SignIn,
        Self::SignInFailed,
        Self::SignInLocked,
        Self::TwoStepFailed,
        Self::SignOut,
    ];

    /// Whether anonymity mode drops this kind.
    #[must_use]
    pub fn is_sign_in(self) -> bool {
        Self::SIGN_IN.contains(&self)
    }
}

/// Longest stored subject or field value, in characters: keeps one row small and stops a
/// pasted document from turning the log into a copy of the content.
pub const MAX_TEXT: usize = 200;
/// Most context fields per event.
pub const MAX_FIELDS: usize = 8;

/// One timeline entry. Fields are private and set through methods that redact, so no code
/// path can store a password, token or reader data (docs/ARCHITECTURE.md, "Never recorded").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    at_ms: u64,
    request_id: RequestId,
    kind: EventKind,
    actor: Option<UserId>,
    error: Option<ErrorCode>,
    subject: String,
    fields: Vec<(String, String)>,
}

impl Event {
    /// Use [`crate::Scope::event`] in request code so the request id cannot be forgotten.
    #[must_use]
    pub fn new(kind: EventKind, request_id: RequestId, at_ms: u64) -> Self {
        Self {
            at_ms,
            request_id,
            kind,
            actor: None,
            error: None,
            subject: String::new(),
            fields: Vec::new(),
        }
    }

    /// Who did it; `None` for the system (cron, deploy).
    #[must_use]
    pub fn actor(mut self, user: Option<UserId>) -> Self {
        self.actor = user;
        self
    }

    /// The stable error code of a failure; the admin shows its plain message from the locale.
    #[must_use]
    pub fn error(mut self, code: ErrorCode) -> Self {
        self.error = Some(code);
        self
    }

    /// What it was about: a post slug, setting key, job or plugin name. Redacted and capped.
    #[must_use]
    pub fn subject(mut self, subject: &str) -> Self {
        self.subject = redact::subject(subject);
        self
    }

    /// One piece of context (`from` / `to` of a setting, webhook status...). Secret-named
    /// keys and personal-looking values are redacted; extra fields beyond [`MAX_FIELDS`] are
    /// dropped.
    #[must_use]
    pub fn field(mut self, key: &str, value: &str) -> Self {
        if self.fields.len() < MAX_FIELDS {
            // The full name decides redaction: a long name must not hide a `_password`
            // suffix behind the cut.
            let value = redact::value(key.trim(), value);
            let key = redact::truncate(key.trim(), 40);
            self.fields.push((key, value));
        }
        self
    }

    /// Subject and fields as one text column (D1 `system_log.detail`): the subject on the
    /// first line, then one `key<TAB>value` line per field, with `\\`, newline and tab escaped
    /// so any text round-trips.
    #[must_use]
    pub fn detail(&self) -> String {
        let mut out = escape(&self.subject);
        for (k, v) in &self.fields {
            out.push('\n');
            out.push_str(&escape(k));
            out.push('\t');
            out.push_str(&escape(v));
        }
        out
    }

    /// The `detail` column anonymity mode stores, or `None` when it stores [`Self::detail`] as
    /// is. A `plugin.log` keeps its level and code but drops the plugin's own `detail` text,
    /// which could hold anything (docs/architecture/plugin-server.md, the System log).
    #[must_use]
    pub fn anonymous_detail(&self) -> Option<String> {
        if self.kind != EventKind::PluginLog {
            return None;
        }
        let mut kept = self.clone();
        kept.fields.retain(|(k, _)| k != "detail");
        Some(kept.detail())
    }

    /// Rebuilds a stored event from its columns. `detail` goes through the same redacting
    /// setters as a new event, so a row written by an older or buggy build cannot surface a
    /// secret in the admin.
    #[must_use]
    pub fn restore(
        at_ms: u64,
        request_id: RequestId,
        kind: EventKind,
        actor: Option<UserId>,
        error: Option<ErrorCode>,
        detail: &str,
    ) -> Self {
        let mut lines = detail.split('\n');
        let mut event = Self::new(kind, request_id, at_ms)
            .actor(actor)
            .subject(&unescape(lines.next().unwrap_or_default()));
        event.error = error;
        for line in lines {
            let (k, v) = line.split_once('\t').unwrap_or((line, ""));
            event = event.field(&unescape(k), &unescape(v));
        }
        event
    }

    #[must_use]
    pub fn at_ms(&self) -> u64 {
        self.at_ms
    }

    #[must_use]
    pub fn request_id(&self) -> &RequestId {
        &self.request_id
    }

    #[must_use]
    pub fn kind(&self) -> EventKind {
        self.kind
    }

    #[must_use]
    pub fn actor_id(&self) -> Option<UserId> {
        self.actor
    }

    #[must_use]
    pub fn error_code(&self) -> Option<ErrorCode> {
        self.error
    }

    #[must_use]
    pub fn subject_text(&self) -> &str {
        &self.subject
    }

    #[must_use]
    pub fn fields(&self) -> &[(String, String)] {
        &self.fields
    }

    #[must_use]
    pub fn severity(&self) -> Severity {
        let base = self.kind.base_severity();
        if self.error.is_some() {
            base.max(Severity::Warning)
        } else {
            base
        }
    }
}

/// The stored form of one subject, key or value (see [`Event::detail`]); a text search over
/// `detail` escapes its needle the same way.
#[must_use]
pub fn escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\t', "\\t")
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Event, EventKind, MAX_FIELDS, Severity};
    use crate::REDACTED;
    use plumblog_model::{ErrorCode, RequestId, UserId};

    fn rid() -> RequestId {
        RequestId::parse("8f2a1c3b9d-SIN").unwrap()
    }

    /// The model crate cannot see these enums, so it keeps copies for the admin's types.
    #[test]
    fn model_code_lists_match_the_enums() {
        let kinds: Vec<_> = EventKind::ALL.iter().map(|k| k.as_str()).collect();
        assert_eq!(plumblog_model::shape::LOG_KINDS, kinds);
        let levels: Vec<_> = Severity::ALL.iter().map(|s| s.as_str()).collect();
        assert_eq!(plumblog_model::shape::LOG_LEVELS, levels);
        assert!(Severity::ALL.is_sorted(), "lowest first");
    }

    #[test]
    fn anonymity_drops_only_plugin_log_detail() {
        let id = RequestId::parse("8f2a1c3b9d-SIN").unwrap();
        let log = Event::new(EventKind::PluginLog, id.clone(), 1)
            .subject("social")
            .field("level", "warn")
            .field("entry", "feed_down")
            .field("detail", "any text a plugin wrote");
        let kept = log
            .anonymous_detail()
            .expect("plugin.log has an anonymous form");
        assert!(kept.contains("feed_down") && kept.contains("warn"));
        assert!(!kept.contains("any text"));
        let other = Event::new(EventKind::PluginEventFailed, id, 1).field("detail", "x");
        assert_eq!(other.anonymous_detail(), None);
    }

    /// Pins every stored code: renaming one orphans existing D1 rows.
    #[test]
    fn event_kind_codes_are_pinned() {
        let table: Vec<_> = EventKind::ALL.iter().map(|k| (*k, k.as_str())).collect();
        assert_eq!(
            table,
            [
                (EventKind::SignIn, "auth.sign_in"),
                (EventKind::SignInFailed, "auth.sign_in_failed"),
                (EventKind::SignInLocked, "auth.sign_in_locked"),
                (EventKind::GlobalCap, "auth.global_cap"),
                (EventKind::PasswordChanged, "auth.password_changed"),
                (EventKind::OwnerReset, "auth.owner_reset"),
                (EventKind::OwnerResetRedeemed, "auth.owner_reset_redeemed"),
                (EventKind::SignOut, "auth.sign_out"),
                (EventKind::PasskeyAdded, "auth.passkey_added"),
                (EventKind::PasskeyRemoved, "auth.passkey_removed"),
                (EventKind::TwoStepChanged, "auth.two_step_changed"),
                (EventKind::TwoStepFailed, "auth.two_step_failed"),
                (EventKind::TokenCreated, "auth.token_created"),
                (EventKind::TokenRevoked, "auth.token_revoked"),
                (EventKind::UserCreated, "user.created"),
                (EventKind::UserChanged, "user.changed"),
                (EventKind::ContentChanged, "content.changed"),
                (EventKind::SettingsChanged, "settings.changed"),
                (EventKind::ThemeChanged, "theme.changed"),
                (EventKind::PluginChanged, "plugin.changed"),
                (EventKind::PluginDisabled, "plugin.disabled"),
                (EventKind::Deploy, "system.deploy"),
                (EventKind::Migration, "system.migration"),
                (EventKind::ScheduledJob, "job.run"),
                (EventKind::WebhookDelivery, "webhook.delivery"),
                (EventKind::Error, "error"),
                (EventKind::CommentCreated, "comment.created"),
                (EventKind::CommentModerated, "comment.moderated"),
                (EventKind::CommenterModerated, "commenter.moderated"),
                (EventKind::MediaMissingSizes, "media.missing_sizes"),
                (EventKind::LimitRefused, "api.limit_refused"),
                (EventKind::PackageFileMissing, "package.file_missing"),
                (
                    EventKind::ThemeEngineOutputMissing,
                    "theme.engine_output_missing"
                ),
                (EventKind::ThemeUpdateReverted, "theme.update_reverted"),
                (EventKind::ThemeUseReverted, "theme.use_reverted"),
                (EventKind::PluginEventFailed, "plugin.event_failed"),
                (EventKind::PluginOverBudget, "plugin.over_budget"),
                (EventKind::PluginUnavailable, "plugin.unavailable"),
                (EventKind::PluginLog, "plugin.log"),
                (EventKind::PluginInstallFailed, "plugin.install_failed"),
            ]
        );
        for k in EventKind::ALL {
            assert_eq!(EventKind::parse(k.as_str()), Some(*k));
        }
        assert_eq!(EventKind::parse("page.view"), None);
    }

    /// How API writes are attributed: `via` is `session` or `token`, and `client` names the
    /// token. "token <name>" in one value would read as a secret and be redacted whole, so the
    /// name gets its own field. The name stays readable; a pasted secret never does.
    #[test]
    fn via_fields_keep_token_names_and_drop_secrets() {
        let secret = "plb_BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";
        let e = Event::new(EventKind::ContentChanged, rid(), 1)
            .field("via", "token")
            .field("client", "Claude agent")
            .field("via", "session")
            .field("client", secret);
        let values: Vec<_> = e.fields().iter().map(|(_, v)| v.as_str()).collect();
        assert_eq!(values[..3], ["token", "Claude agent", "session"]);
        assert!(!values[3].contains(secret), "{values:?}");
    }

    #[test]
    fn severity_rises_with_an_error_code() {
        let ok = Event::new(EventKind::WebhookDelivery, rid(), 1);
        assert_eq!(ok.severity(), Severity::Info);
        let failed = ok.clone().error(ErrorCode::Internal);
        assert_eq!(failed.severity(), Severity::Warning);
        assert_eq!(
            Event::new(EventKind::Error, rid(), 1).severity(),
            Severity::Error
        );
        assert_eq!(
            Event::new(EventKind::SignInFailed, rid(), 1).severity(),
            Severity::Warning
        );
        assert_eq!(
            Event::new(EventKind::SignInLocked, rid(), 1).severity(),
            Severity::Warning
        );
        assert_eq!(
            Event::new(EventKind::GlobalCap, rid(), 1).severity(),
            Severity::Warning
        );
        assert_eq!(
            Event::new(EventKind::PasskeyRemoved, rid(), 1).severity(),
            Severity::Info
        );
    }

    #[test]
    fn builder_records_context_and_caps_it() {
        let mut e = Event::new(EventKind::SettingsChanged, rid(), 42)
            .actor(Some(UserId(7)))
            .subject("site.title")
            .field("from", "Old")
            .field("to", "New");
        assert_eq!(e.actor_id(), Some(UserId(7)));
        assert_eq!(e.subject_text(), "site.title");
        assert_eq!(e.fields()[1], ("to".to_owned(), "New".to_owned()));
        for i in 0..20 {
            e = e.field(&format!("k{i}"), "v");
        }
        assert_eq!(e.fields().len(), MAX_FIELDS);
    }

    #[test]
    fn detail_round_trips_any_text() {
        let e = Event::new(EventKind::SettingsChanged, rid(), 9)
            .actor(Some(UserId(3)))
            .error(ErrorCode::Storage)
            .subject("a\\b\nc\td")
            .field("from", "line1\nline2")
            .field("to", "tab\there \\n literal")
            .field("empty", "");
        let back = Event::restore(
            9,
            rid(),
            EventKind::SettingsChanged,
            Some(UserId(3)),
            Some(ErrorCode::Storage),
            &e.detail(),
        );
        assert_eq!(back, e);
        let bare = Event::new(EventKind::Deploy, rid(), 1);
        assert_eq!(bare.detail(), "");
        assert_eq!(
            Event::restore(1, rid(), EventKind::Deploy, None, None, ""),
            bare
        );
    }

    #[test]
    fn restore_redacts_again() {
        let raw = "x\npassword\thunter2\nnote\tmail me at a@b.co\ncolor\tblue";
        let e = Event::restore(1, rid(), EventKind::SettingsChanged, None, None, raw);
        let values: Vec<_> = e.fields().iter().map(|(_, v)| v.clone()).collect();
        assert_eq!(
            values,
            [
                REDACTED.to_owned(),
                format!("mail me at {REDACTED}"),
                "blue".to_owned()
            ]
        );
    }

    /// A long key is checked whole, then cut: the `_password` suffix past 40 chars counts.
    #[test]
    fn long_keys_are_checked_before_truncation() {
        let key = format!("{}_password", "a".repeat(60));
        let e = Event::new(EventKind::SettingsChanged, rid(), 1).field(&key, "hunter2");
        assert_eq!(e.fields()[0].1, REDACTED);
        assert_eq!(e.fields()[0].0.chars().count(), 41);
    }
}
