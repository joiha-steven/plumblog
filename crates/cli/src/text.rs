//! User-facing text of `blog`: every sentence comes from `locales/<lang>.toml` (`[cli]`), so
//! the CLI speaks the owner's language. Error lines also carry a stable [`Code`], which agents
//! act on in any language.

use plumblog_i18n::{Catalog, Key, key};
use std::collections::HashMap;

include!(concat!(env!("OUT_DIR"), "/locales.rs"));

macro_rules! codes {
    ($($variant:ident => $code:literal),+ $(,)?) => {
        /// Stable error codes `blog` prints. The string form is a contract with agents and
        /// scripts: never rename one once shipped.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Code { $($variant),+ }

        impl Code {
            pub const ALL: &[Code] = &[$(Code::$variant),+];

            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self { $(Code::$variant => $code),+ }
            }
        }
    };
}

codes! {
    TokenMissing => "cf.token_missing",
    TokenMalformed => "cf.token_malformed",
    TokenInvalid => "cf.token_invalid",
    TokenHasLabel => "cf.token_has_label",
    TokenBadFormat => "cf.token_bad_format",
    TokenDisabled => "cf.token_disabled",
    TokenExpired => "cf.token_expired",
    TokenInactive => "cf.token_inactive",
    AccountIdInvalid => "cf.account_id_invalid",
    AccountIdIsToken => "cf.account_id_is_token",
    AccountNone => "cf.account_none",
    TokenRowsMissing => "cf.token_rows_missing",
    AccountAmbiguous => "cf.account_ambiguous",
    AccountNotVisible => "cf.account_not_visible",
    DotenvUnreadable => "cf.dotenv_unreadable",
    DotenvLineInvalid => "cf.dotenv_line_invalid",
    PermissionMissing => "cf.permission_missing",
    AccessDenied => "cf.access_denied",
    HttpFailed => "cf.http_failed",
    Network => "cf.network",
    NetworkWriteUncertain => "cf.network_write_uncertain",
    ReplyMalformed => "cf.reply_malformed",
    BaseRefused => "cf.base_refused",
    Internal => "cli.internal",
    ArgsInvalid => "cli.args_invalid",
    GuideUnknown => "cli.guide_unknown",
    NoTurnstileUnconfirmed => "setup.no_turnstile_unconfirmed",
    NameInvalid => "setup.name_invalid",
    DomainInvalid => "setup.domain_invalid",
    RegionInvalid => "setup.region_invalid",
    ZoneNotFound => "setup.zone_not_found",
    DomainTaken => "setup.domain_taken",
    AliasNeedsDomain => "setup.alias_needs_domain",
    AliasSameAsDomain => "setup.alias_same_as_domain",
    AliasRemoveMain => "setup.alias_remove_main",
    AliasAddAndRemove => "setup.alias_add_and_remove",
    WorkersDevMissing => "setup.workers_dev_missing",
    MigrationFailed => "setup.migration_failed",
    StateUnreadable => "setup.state_unreadable",
    StateUnwritable => "setup.state_unwritable",
    StateMismatch => "setup.state_mismatch",
    OriginChangeUnconfirmed => "setup.origin_change_unconfirmed",
    MigrationRestorePending => "setup.migration_restore_pending",
    CountTriggersMissing => "setup.count_triggers_missing",
    ListingTriggersMissing => "setup.listing_triggers_missing",
    DatabaseForeign => "setup.database_foreign",
    OwnerExists => "setup.owner_exists",
    OwnerFieldInvalid => "setup.owner_invalid",
    OwnerPasswordShort => "setup.password_short",
    OwnerPasswordInput => "setup.password_input",
    OwnerRefused => "setup.owner_refused",
    OwnerSiteUnreachable => "setup.site_unreachable",
    TurnstileAmbiguous => "setup.turnstile_ambiguous",
    NotSetUp => "deploy.not_set_up",
    BundleMissing => "deploy.bundle_missing",
    BuildFailed => "deploy.build_failed",
    BundleInvalid => "deploy.bundle_invalid",
    DumpRowTooLarge => "backup.row_too_large",
    BackupUnwritable => "deploy.backup_unwritable",
    SmokeFailed => "deploy.smoke_failed",
    SmokeBaseRefused => "deploy.smoke_base_refused",
    RollbackNoRecord => "rollback.no_record",
    RollbackVersionUnknown => "rollback.version_unknown",
    RollbackDbUnconfirmed => "rollback.db_unconfirmed",
    DeployLocked => "deploy.locked",
    BundleSymlink => "deploy.bundle_symlink",
    BundleOlder => "deploy.bundle_older",
    PluginsUnreadable => "deploy.plugins_unreadable",
    CronFailed => "deploy.cron_failed",
    AnonymityUnreadable => "deploy.anonymity_unreadable",
    AnonymityIncomplete => "deploy.anonymity_incomplete",
    PluginsIncomplete => "deploy.plugins_incomplete",
    RollbackPlaceholder => "rollback.placeholder",
    ReleaseDevBuild => "release.dev_build",
    ReleaseDownloadFailed => "release.download_failed",
    ReleaseNotFound => "release.not_found",
    ReleaseRedirectRefused => "release.redirect_refused",
    ReleaseBaseRefused => "release.base_refused",
    ReleaseHashMismatch => "release.hash_mismatch",
    ReleaseArchiveInvalid => "release.archive_invalid",
    ReleaseVersionMismatch => "release.version_mismatch",
    ReleaseCacheUnwritable => "release.cache_unwritable",
    ReleaseReplyInvalid => "release.reply_invalid",
    ReleaseSecretMissing => "release.secret_missing",
    ReleaseSecretInvalid => "release.secret_invalid",
    ReleaseKeyExists => "release.key_exists",
    ReleaseFileFailed => "release.file_failed",
    UpdateNoKey => "update.no_key",
    UpdateSignatureMissing => "update.signature_missing",
    UpdateSignatureInvalid => "update.signature_invalid",
    UpdateKeyMismatch => "update.key_mismatch",
    UpdateHashMismatch => "update.hash_mismatch",
    UpdateDowngrade => "update.downgrade",
    UpdateVersionInvalid => "update.version_invalid",
    UpdateNoBuild => "update.no_build",
    UpdateReplaceFailed => "update.replace_failed",
    VerifyNoKey => "verify.no_key",
    VerifyReadFailed => "verify.read_failed",
    VerifyFileMissing => "verify.file_missing",
    VerifyFileUnlisted => "verify.file_unlisted",
    VerifySignatureInvalid => "verify.signature_invalid",
    VerifyKeyMismatch => "verify.key_mismatch",
    VerifySumsInvalid => "verify.sums_invalid",
    VerifyHashMismatch => "verify.hash_mismatch",
    VerifyVersionMismatch => "verify.version_mismatch",
    VerifyPackInvalid => "verify.pack_invalid",
    ScriptForeign => "setup.script_foreign",
    VersionsDisagree => "setup.versions_disagree",
    RollbackOldKeys => "rollback.old_keys",
    SecretNotLive => "setup.secret_not_live",
    AdoptUnconfirmed => "setup.adopt_unconfirmed",
    AdoptNotFound => "setup.adopt_not_found",
    AdoptBinding => "setup.adopt_binding",
    JobsTaken => "setup.jobs_taken",
    BucketJurisdiction => "setup.bucket_jurisdiction",
    DatabaseNewer => "setup.database_newer",
    ResourceMissing => "setup.resource_missing",
    MigrationUnrecorded => "setup.migration_unrecorded",
    RollbackOlder => "rollback.older",
    RollbackOtherData => "rollback.other_data",
    BackupKeyUnsafe => "backup.key_unsafe",
    BackupSizeMismatch => "backup.size_mismatch",
    BackupChecksumMismatch => "backup.checksum_mismatch",
    BackupObjectMissing => "backup.object_missing",
    BackupObjectFailed => "backup.object_failed",
    BackupObjectTooBig => "backup.object_too_big",
    BackupRowInvalid => "backup.row_invalid",
    BackupMediaUnwritable => "backup.media_unwritable",
    BackupIncomplete => "backup.incomplete",
    AdminResetForeign => "admin.reset_foreign",
    AdminResetUnmarked => "admin.reset_unmarked",
    AdminResetUnconfirmed => "admin.reset_unconfirmed",
    AdminResetAmbiguous => "admin.reset_ambiguous",
    AdminResetNotOwner => "admin.reset_not_owner",
    AdminResetNoOwner => "admin.reset_no_owner",
    AdminTwoStepOffNoUser => "admin.two_step_off_no_user",
    AdminTwoStepOffUnconfirmed => "admin.two_step_off_unconfirmed",
    StatsTokenMalformed => "stats.token_malformed",
    StatsTokenIsApiToken => "stats.token_is_api_token",
    StatsTokenInvalid => "stats.token_invalid",
    StatsTokenNoPermission => "stats.token_no_permission",
    StatsTokenUnchecked => "stats.token_unchecked",
    TokenNameInvalid => "token.name_invalid",
    TokenScopeUnknown => "token.scope_unknown",
    TokenExpiresInvalid => "token.expires_invalid",
    TokenNoUser => "token.no_user",
    TokenNoOwner => "token.no_owner",
    TokenAmbiguous => "token.ambiguous",
    TokenScopeTooHigh => "token.scope_too_high",
    TokenUserChanged => "token.user_changed",
    TokenNotFound => "token.not_found",
    TokenUnconfirmed => "token.unconfirmed",
    TokenNotShown => "token.not_shown",
    MediaCleanAnonymityOff => "media_clean.anonymity_off",
    MediaCleanUnconfirmed => "media_clean.unconfirmed",
    MediaCleanRowInvalid => "media_clean.row_invalid",
    MediaCleanBackupMismatch => "media_clean.backup_mismatch",
    MediaCleanStopped => "media_clean.stopped",
    MediaCleanUnreadable => "media_clean.unreadable",
    MediaCleanCopyMismatch => "media_clean.copy_mismatch",
    MediaCleanMissing => "media_clean.missing",
    MediaCleanUnrecovered => "media_clean.unrecovered",
    SiteApi => "site.api_failed",
    RestoreUnconfirmed => "restore.unconfirmed",
    RestoreUnreadable => "restore.unreadable",
    RestoreNotABackup => "restore.not_a_backup",
    RestoreOtherSite => "restore.other_site",
    RestoreBackupNewer => "restore.backup_newer",
    RestoreUploadFailed => "restore.upload_failed",
    RestoreUploadMismatch => "restore.upload_mismatch",
    RestoreImportFailed => "restore.import_failed",
    RestoreImportUncertain => "restore.import_uncertain",
    RestoreCountMismatch => "restore.count_mismatch",
    RestoreCredentialsNotReset => "restore.credentials_not_reset",
    RestoreMediaNoBackup => "restore.media_no_backup",
    RestoreMediaKeyUnsafe => "restore.media_key_unsafe",
    RestoreMediaRowInvalid => "restore.media_row_invalid",
    RestoreMediaMissing => "restore.media_missing",
    RestoreMediaCorrupt => "restore.media_corrupt",
    RestoreMediaTooBig => "restore.media_too_big",
    RestoreMediaConflict => "restore.media_conflict",
    RestoreMediaFailed => "restore.media_failed",
    RestoreMediaUnconfirmed => "restore.media_unconfirmed",
    RestoreMediaIncomplete => "restore.media_incomplete",
    RestoreSiteBackupMissing => "restore.site_backup_missing",
    RestoreSiteBackupCorrupt => "restore.site_backup_corrupt",
    BackupCheckDiffers => "backup.check_differs",
    BackupCheckImport => "backup.check_import_failed",
    BackupCheckLeftover => "backup.check_leftover",
    BackupCheckCreateUncertain => "backup.check_create_uncertain",
    RestoreSiteBackupUnwritable => "restore.site_backup_unwritable",
    BackupKeyExists => "backup.key_exists",
    BackupKeyInSite => "backup.key_in_site",
    BackupKeyUnwritable => "backup.key_unwritable",
    BackupKeyNone => "backup.key_none",
    BackupKeyInvalid => "backup.key_invalid",
    RestoreKeyNeeded => "restore.key_needed",
    RestoreKeyUnreadable => "restore.key_unreadable",
    RestoreWrongKey => "restore.wrong_key",
    RestoreEncryptedTruncated => "restore.encrypted_truncated",
    RestoreEncryptedDamaged => "restore.encrypted_damaged",
    ThemeDirNotEmpty => "theme.dir_not_empty",
    ThemeDirTracked => "theme.dir_tracked",
    ThemeDirUnreadable => "theme.dir_unreadable",
    ThemeNameInvalid => "theme.name_invalid",
    ThemeCheckFailed => "theme.check_failed",
    ThemeServeFailed => "theme.serve_failed",
    PluginCheckFailed => "plugin.check_failed",
    ThemeInvalid => "theme.invalid",
    ThemePushPending => "theme.push_pending_migrations",
    ThemeUnrecoverable => "deploy.theme_unrecoverable",
    ThemeRollbackNoRecord => "theme.rollback_no_record",
    ThemeRollbackUnknown => "theme.rollback_unknown",
    RerenderReleaseMismatch => "rerender.release_mismatch",
    PackageInvalid => "package.invalid",
    PackageKeyInvalid => "package.key_invalid",
    PackageKeyExists => "package.key_exists",
    PackageFileFailed => "package.file_failed",
}

/// One language's `[cli]` text, English behind it.
pub struct Text {
    catalog: Catalog,
    lang: String,
}

fn strings(lang: &str) -> HashMap<String, String> {
    LOCALES
        .iter()
        .find(|(l, _)| *l == lang)
        // The locale check parses these files on every commit; a broken file falls back.
        .and_then(|(_, src)| plumblog_i18n::parse_toml(src).ok())
        .unwrap_or_default()
}

impl Text {
    /// `lang` must be one of [`LOCALES`]; anything else gives English.
    #[must_use]
    pub fn new(lang: &str) -> Self {
        let lang = if LOCALES.iter().any(|(l, _)| *l == lang) {
            lang
        } else {
            "en"
        };
        Self {
            catalog: Catalog::new(strings(lang), strings("en")).with_lang(lang),
            lang: lang.to_string(),
        }
    }

    #[must_use]
    pub fn lang(&self) -> &str {
        &self.lang
    }

    #[must_use]
    pub fn t(&self, key: Key, args: &[(&str, String)]) -> String {
        self.catalog.t(key, args)
    }

    /// `n` with this language's thousands separator: "5,000,000" (en), "5.000.000" (vi).
    #[must_use]
    pub fn number(&self, n: u64) -> String {
        group(n, &self.t(key!("cli.number.group"), &[]))
    }

    /// A size as people read it, 1024-based like the admin and file managers: "14 bytes",
    /// "1.5\u{a0}KB", "2\u{a0}GB" (one decimal at most, this language's decimal mark).
    #[must_use]
    pub fn bytes(&self, n: u64) -> String {
        const UNITS: [Key; 4] = [
            key!("cli.size.kb"),
            key!("cli.size.mb"),
            key!("cli.size.gb"),
            key!("cli.size.tb"),
        ];
        if n < 1024 {
            return self.t(
                key!("cli.size.bytes"),
                &[("count", n.to_string()), ("n", self.number(n))],
            );
        }
        let mut i = 0;
        let mut div: u128 = 1024;
        // Tenths of the unit, rounded; a value that rounds up to 1024 moves to the next unit.
        let tenths = |d: u128| (u128::from(n) * 10 + d / 2) / d;
        while i + 1 < UNITS.len() && tenths(div) >= 10_240 {
            i += 1;
            div *= 1024;
        }
        let t = u64::try_from(tenths(div)).unwrap_or(u64::MAX);
        let whole = self.number(t / 10);
        let shown = if t % 10 == 0 {
            whole
        } else {
            format!(
                "{whole}{}{}",
                self.t(key!("cli.number.decimal"), &[]),
                t % 10
            )
        };
        self.t(UNITS[i], &[("n", shown)])
    }

    /// One error line: `error [<code>]: <message>`, in this language.
    #[must_use]
    pub fn error_line(&self, code: Code, message: &str) -> String {
        self.t(
            key!("cli.error_line"),
            &[
                ("code", code.as_str().to_string()),
                ("message", message.to_string()),
            ],
        )
    }
}

/// `zh_TW.UTF-8` -> `zh_TW` (the codeset and modifier dropped); `C` and `POSIX` -> none.
fn locale_tag(value: &str) -> Option<&str> {
    let v = value.split(['.', '@']).next().unwrap_or("").trim();
    (!v.is_empty() && v != "C" && v != "POSIX").then_some(v)
}

/// Language from `--lang`, else `PLUMBLOG_LANG`, else the OS locale (`LC_ALL`, `LC_MESSAGES`,
/// `LANG`, the first one set, as POSIX does), else English. Unknown languages give English.
#[must_use]
pub fn pick_lang(flag: Option<&str>, env: &dyn Fn(&str) -> Option<String>) -> String {
    let names: Vec<&str> = LOCALES.iter().map(|(name, _)| *name).collect();
    pick_lang_in(&names, flag, env)
}

/// [`pick_lang`] among `available`, matched as `plumblog_i18n::best_match` does (`zh_TW` is
/// `zh-hant`, `es_419` is `es`).
fn pick_lang_in(
    available: &[&str],
    flag: Option<&str>,
    env: &dyn Fn(&str) -> Option<String>,
) -> String {
    let set = |v: Option<String>| v.filter(|v| !v.trim().is_empty());
    let chosen = flag
        .map(str::to_string)
        .or_else(|| set(env("PLUMBLOG_LANG")))
        .or_else(|| {
            ["LC_ALL", "LC_MESSAGES", "LANG"]
                .iter()
                .find_map(|k| set(env(k)))
        });
    chosen
        .as_deref()
        .and_then(locale_tag)
        .and_then(|tag| plumblog_i18n::best_match(tag, available))
        .unwrap_or("en")
        .to_string()
}

/// `n`'s digits in groups of three, joined by `sep`.
fn group(n: u64, sep: &str) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 * sep.len());
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push_str(sep);
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn numbers_and_sizes_read_as_people_write_them() {
        let en = super::Text::new("en");
        let vi = super::Text::new("vi");
        assert_eq!(en.number(0), "0");
        assert_eq!(en.number(999), "999");
        assert_eq!(en.number(1_000), "1,000");
        assert_eq!(en.number(5_000_000), "5,000,000");
        assert_eq!(vi.number(5_000_000), "5.000.000");
        assert_eq!(vi.number(75_000), "75.000");
        assert_eq!(en.bytes(1), "1 byte");
        assert_eq!(en.bytes(14), "14 bytes");
        assert_eq!(en.bytes(1536), "1.5\u{a0}KB");
        assert_eq!(vi.bytes(1536), "1,5\u{a0}KB");
        assert_eq!(en.bytes(2 * 1024 * 1024 * 1024), "2\u{a0}GB");
        assert_eq!(en.bytes(1024 * 1024 - 1), "1\u{a0}MB");
        assert_eq!(en.bytes(1_288_490_189), "1.2\u{a0}GB");
        assert_eq!(en.bytes(3 * (1 << 40)), "3\u{a0}TB");
        assert_eq!(en.bytes(2000 * (1 << 40)), "2,000\u{a0}TB");
    }

    use super::*;

    #[test]
    fn language_order_and_fallback() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| (*v).to_string())
            }
        };
        let none = env(&[]);
        assert_eq!(pick_lang(None, &none), "en");
        assert_eq!(
            pick_lang(Some("vi"), &env(&[("PLUMBLOG_LANG", "en")])),
            "vi"
        );
        assert_eq!(
            pick_lang(None, &env(&[("PLUMBLOG_LANG", "vi"), ("LANG", "en_US")])),
            "vi"
        );
        assert_eq!(pick_lang(None, &env(&[("LANG", "vi_VN.UTF-8")])), "vi");
        assert_eq!(
            pick_lang(None, &env(&[("LC_ALL", "C"), ("LANG", "vi_VN")])),
            "en"
        );
        assert_eq!(
            pick_lang(None, &env(&[("LC_MESSAGES", "vi-VN"), ("LANG", "en")])),
            "vi"
        );
        assert_eq!(pick_lang(Some("xx"), &none), "en");
        // Regional and Chinese-script locale names (the repo ships only some of these files).
        let all = ["en", "es", "ja", "vi", "zh-hans", "zh-hant"];
        let pick_in = |available: &[&str], v: &str| {
            let v = v.to_owned();
            pick_lang_in(available, None, &move |k| (k == "LANG").then(|| v.clone()))
        };
        let lang = |v: &str| pick_in(&all, v);
        assert_eq!(lang("zh_TW.UTF-8"), "zh-hant");
        assert_eq!(lang("zh_HK"), "zh-hant");
        assert_eq!(lang("zh_CN.UTF-8"), "zh-hans");
        assert_eq!(lang("ja_JP.UTF-8"), "ja");
        assert_eq!(lang("es_419.UTF-8"), "es");
        assert_eq!(lang("de_DE.UTF-8"), "en");
        assert_eq!(pick_in(&["en", "zh-hans"], "zh_TW"), "en");
        assert_eq!(Text::new("xx").lang(), "en");
    }

    #[test]
    fn codes_are_unique_and_dotted() {
        for (i, c) in Code::ALL.iter().enumerate() {
            assert!(c.as_str().contains('.'), "{c:?}");
            assert!(
                Code::ALL[i + 1..].iter().all(|d| d.as_str() != c.as_str()),
                "{c:?}"
            );
        }
    }

    #[test]
    fn every_language_has_the_cli_text() {
        let en = strings("en");
        assert!(en.keys().any(|k| k.starts_with("cli.")));
        for (lang, _) in LOCALES {
            let line = Text::new(lang).error_line(Code::TokenInvalid, "m");
            assert!(
                line.contains("[cf.token_invalid]") && line.ends_with('m'),
                "{lang}: {line}"
            );
        }
    }
}
