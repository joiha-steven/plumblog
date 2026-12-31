//! The HTTP status of every stable error code.

use plumblog_model::ErrorCode;

/// HTTP status for each stable code. Exhaustive, so a new code must pick one.
#[expect(
    clippy::too_many_lines,
    reason = "one flat match, an arm per error code"
)]
pub(super) fn status(code: ErrorCode) -> u16 {
    match code {
        ErrorCode::InvalidInput
        | ErrorCode::PostPublishedInFuture
        | ErrorCode::RedirectFromInvalid
        | ErrorCode::RedirectFromLive
        | ErrorCode::RedirectLoop
        | ErrorCode::PasskeyInvalid
        | ErrorCode::WebhookUrlBlocked
        | ErrorCode::CommentName
        | ErrorCode::CommentBody
        | ErrorCode::CommentLinks
        | ErrorCode::CommentForm
        | ErrorCode::MultilangInvalid
        | ErrorCode::PackageInvalid
        | ErrorCode::UpdateTokenMissing
        | ErrorCode::UpdateTokenInvalid
        // Cloudflare refused the pasted token: the owner must paste another one.
        | ErrorCode::UpdateTokenRejected
        | ErrorCode::UpdateAccountMismatch
        | ErrorCode::UpdateTokenNeedsD1
        | ErrorCode::UpdateTokenNeedsAnalytics
        | ErrorCode::UpdateTokenNeedsTurnstile => 400,
        ErrorCode::Unauthenticated
        | ErrorCode::InvalidCredentials
        | ErrorCode::TwoStepWrong
        | ErrorCode::TwoStepExpired => 401,
        // A signed-in user must prove it again (adding or removing a passkey): not a dead
        // session, so not 401.
        ErrorCode::Forbidden
        | ErrorCode::SetupInvalid
        | ErrorCode::SetupSecretWeak
        | ErrorCode::ResetExpired
        | ErrorCode::TurnstileRequired
        | ErrorCode::ReauthRequired
        | ErrorCode::CommentsClosed
        | ErrorCode::DemoReadOnly
        | ErrorCode::SettingSetupOnly
        | ErrorCode::UpdateAdminDisabled
        | ErrorCode::CommentCheckFailed => 403,
        ErrorCode::PostNotFound
        | ErrorCode::UserNotFound
        | ErrorCode::NotFound
        | ErrorCode::RouteNotFound => 404,
        ErrorCode::Conflict
        | ErrorCode::ThemeUnavailable
        | ErrorCode::LastOwner
        | ErrorCode::WebhookLimit
        | ErrorCode::RedirectLimit
        | ErrorCode::SectionLimit
        | ErrorCode::MultilangSlugClash
        | ErrorCode::AnonymityOn
        | ErrorCode::PaidPlanRequired
        | ErrorCode::MediaAnonymityOff
        | ErrorCode::MediaAnonymityFiles
        | ErrorCode::MediaCleanConflict
        | ErrorCode::MediaCleanMissing
        | ErrorCode::PostMultilangOff
        | ErrorCode::UpdateNeedsDeploy
        | ErrorCode::UpdateTooManyWorkers
        | ErrorCode::UpdateRunBusy
        | ErrorCode::UpdateRunMissing
        | ErrorCode::UpdateOlderRelease
        | ErrorCode::UpdateMinFrom
        | ErrorCode::UpdateCannotCancel
        | ErrorCode::UpdateCannotRollback
        | ErrorCode::UpdateProbeRefused
        | ErrorCode::UpdateRollbackFirst
        | ErrorCode::UpdateNewestNotLive
        | ErrorCode::UpdateTurnstileAmbiguous
        | ErrorCode::UpdateTurnstileElsewhere
        | ErrorCode::PackageIncomplete
        | ErrorCode::PackageKeyChanged
        | ErrorCode::PackageInUse
        | ErrorCode::PluginRemovalInterrupted
        | ErrorCode::PackageNoUpdate
        | ErrorCode::PackageUpdateUnsigned
        | ErrorCode::PackageHostsAdded
        | ErrorCode::TwoStepNoPassword
        | ErrorCode::PluginNeedsPaid => 409,
        ErrorCode::InviteInvalid | ErrorCode::MediaCleanUpdateBlog => 410,
        ErrorCode::LengthRequired => 411,
        ErrorCode::MediaTypeRefused => 415,
        // A size cap like the byte cap: the client must send less, not fix a field.
        ErrorCode::BodyTooLarge | ErrorCode::TooComplex | ErrorCode::MediaCleanTooMany => 413,
        ErrorCode::Locked
        | ErrorCode::CommentRateLimited
        | ErrorCode::RateLimited
        | ErrorCode::UploadQuota
        | ErrorCode::DailyWriteLimit
        | ErrorCode::LanguagesOverBudget
        | ErrorCode::LanguagesOverD1
        | ErrorCode::LanguagesOverSave => 429,
        // The pages.* codes are only ever logged; 500 if an API answer ever carries one.
        ErrorCode::Storage
        | ErrorCode::Internal
        | ErrorCode::WebhookSecretUnreadable
        | ErrorCode::PageStoreFailed
        | ErrorCode::PagePrerenderFailed
        | ErrorCode::PageCleanupFailed
        | ErrorCode::StatsJobFailed
        | ErrorCode::PackageUpdatesFailed
        | ErrorCode::PackageRevertFailed
        | ErrorCode::UpdateStateUnreadable
        // Only in the system log (the cron's backup job); no request answers with it.
        | ErrorCode::BackupFailed => 500,
        ErrorCode::UpdateNotReady => 501,
        // The receiver (or the Cloudflare API) failed, not this server.
        // A release that fails its checks came from GitHub as it is: not the caller's input.
        ErrorCode::WebhookDeliveryFailed
        | ErrorCode::PackageDownloadFailed
        | ErrorCode::UpdateCloudflareError
        | ErrorCode::UpdatePartial
        | ErrorCode::UpdateGithubUnreachable
        | ErrorCode::UpdateSignatureInvalid
        | ErrorCode::UpdateHashMismatch
        | ErrorCode::UpdatePackInvalid => 502,
        // The site is not set up for this yet (no configured origin, no WEBHOOK_KEY): not the
        // client's fault.
        ErrorCode::OriginMissing
        | ErrorCode::WebhookKeyInvalid
        | ErrorCode::CommentsUnavailable
        // R2 refused the plugin's marker write: a storage fault, worth a retry.
        | ErrorCode::PluginMarkerFailed
        | ErrorCode::PluginCleanupPending
        // The plugin Worker did not answer `uninstall`: a retry may work.
        | ErrorCode::PluginUninstallUnanswered
        | ErrorCode::DailyLimit => 503,
    }
}
