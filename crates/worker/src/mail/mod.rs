//! Mail on the Worker (docs/architecture/mail.md): the Cloudflare Email binding and the cron job
//! that mails the owner one digest of the comments waiting for review. Off by default, and
//! without anything to send to the owner it costs the cron one D1 read. The messages themselves
//! are built by `plumblog_mail`; comments never call this, the job reads the pending comments
//! like the webhook notice does (`webhooks::notice_job`).

mod replies;
pub mod reply;
mod send;
pub mod subscribe;

pub use replies::replies_word;
pub use reply::{REPLY_JOB, reply_job};
pub use subscribe::{SUBSCRIBE_JOB, subscribe_job};

use plumblog_comments::excerpt;
use plumblog_i18n::Catalog;
use plumblog_mail::{DigestItem, build_digest, valid_address};
use plumblog_model::CommentId;
use plumblog_store::CommentStore;
use plumblog_syslog::{EventKind, Scope};
use worker::{Env, console_error, console_log};

use crate::d1::D1Store;
use crate::d1::mail::MailRow;
use crate::reader_locales::core_strings;
use crate::webhooks::ms;

fn now_ms() -> i64 {
    i64::try_from(worker::Date::now().as_millis()).unwrap_or(i64::MAX)
}

/// Subject of the `job.run` entry.
pub const MAIL_JOB: &str = "mail.comments";
/// The job's calls when it sends, counted high: the state read, the pending read, the settings
/// for the links, the claim, the send, the state write and its `job.run` entry. Without anything to send it
/// stops after the first or second ([`mail_used`]).
pub const MAIL_FIXED: u32 = 7;
/// How long a run holds the turn while it sends; a run that dies mid-send frees it after this.
const LEASE_MS: i64 = 5 * 60 * 1000;
/// The least time between two digests: a burst of comments is one mail, a slow trickle at most one an hour.
pub const SPACING_MS: i64 = 60 * 60 * 1000;
/// Retry delay after a failed send: 10 minutes, doubled for each failure in a row, up to 6 hours.
const BACKOFF_BASE_MS: i64 = 10 * 60 * 1000;
const BACKOFF_MAX_MS: i64 = 6 * 60 * 60 * 1000;
/// Most pending comments one digest covers (the rest go in the next one).
const WINDOW: u32 = 100;

/// What a run used, by where it stopped (see [`MAIL_FIXED`]).
#[must_use]
pub const fn mail_used(stage: u32) -> u32 {
    if stage > MAIL_FIXED {
        MAIL_FIXED
    } else {
        stage
    }
}

/// Delay before the next try after `failures` failed sends in a row (1 for the first).
#[must_use]
pub fn backoff_ms(failures: i64) -> i64 {
    let shift = u32::try_from(failures.saturating_sub(1).clamp(0, 10)).unwrap_or(10);
    (BACKOFF_BASE_MS << shift).min(BACKOFF_MAX_MS)
}

/// Why the digest is not going out right now, for the admin (`/api/v1/comments/setup`).
#[must_use]
pub fn state_word(row: &MailRow, binding: bool) -> &'static str {
    if !row.enabled {
        "off"
    } else if row.anonymity {
        "anonymity"
    } else if !row.to.as_deref().is_some_and(valid_address)
        || !row.from.as_deref().is_some_and(valid_address)
    {
        "address"
    } else if !binding {
        "binding"
    } else if row.failures > 0 {
        "failing"
    } else {
        "on"
    }
}

/// Whether this Worker has the Email binding (`EMAIL`, a `send_email` binding).
#[must_use]
pub fn has_binding(env: &Env) -> bool {
    send::has_binding(env)
}

fn item(q: &plumblog_store::QueuedComment) -> DigestItem {
    DigestItem {
        name: excerpt(&q.comment.author_name),
        excerpt: excerpt(&q.comment.body),
        post_title: q.post_title.clone(),
        post_url: String::new(),
    }
}

/// Mails the digest if one is due; returns the subrequests used (counted high). Not run on the
/// daily slot (its budget is the daily jobs'): the comments wait for the next run.
pub async fn mail_job(env: &Env, store: &D1Store, scope: &Scope) -> u32 {
    let prefix = scope.log_prefix();
    let report = |m: &str| console_error!("{m}");
    let now = now_ms();
    let note = async |used: u32, f: &dyn Fn(plumblog_syslog::Event) -> plumblog_syslog::Event| {
        let event = f(scope
            .event(EventKind::ScheduledJob, ms(now))
            .subject(MAIL_JOB));
        plumblog_syslog::record(store, event, report).await;
        mail_used(used)
    };
    let row = match store.mail_row().await {
        Ok(Some(r)) => r,
        Ok(None) => return mail_used(1),
        Err(e) => {
            console_error!("{prefix} job.run {MAIL_JOB} failed: {e}");
            return note(2, &|ev| ev.error(e.code)).await;
        }
    };
    let (Some(to), Some(from)) = (row.to.clone(), row.from.clone()) else {
        return mail_used(1);
    };
    if !row.enabled
        || row.anonymity
        || row.next_at_ms > now
        || !valid_address(&to)
        || !valid_address(&from)
    {
        return mail_used(1);
    }
    let window = match store.pending_after(CommentId(row.cursor), WINDOW).await {
        Ok(w) => w,
        Err(e) => {
            console_error!("{prefix} job.run {MAIL_JOB} failed: {e}");
            return note(3, &|ev| ev.error(e.code)).await;
        }
    };
    let Some(last) = window.items.last().map(|q| q.comment.id.0) else {
        return mail_used(2);
    };
    let urls = crate::pages::post_urls(store).await;
    let items: Vec<DigestItem> = window
        .items
        .iter()
        .map(|q| DigestItem {
            post_url: urls.url(&q.post_lang, &q.post_slug),
            ..item(q)
        })
        .collect();
    let lang = row.site_lang.clone().unwrap_or_else(|| "en".to_owned());
    let cat = Catalog::new(core_strings(&lang), core_strings("en")).with_lang(&lang);
    let site = row
        .site_title
        .clone()
        .unwrap_or_else(|| urls.at("/").trim_end_matches('/').to_owned());
    let digest = build_digest(
        &cat,
        &site,
        &items,
        window.waiting,
        &urls.at("/admin/comments"),
    );
    // Test builds: a worker-test holds this run here, after it read the state and before it claims,
    // so a second run can go through the whole job first.
    #[cfg(feature = "contract-tests")]
    crate::test_hooks::pause_env(env, &format!("mail-{now}"), "mail:before_claim").await;
    // Take the turn first: an overlapping run that read the same state loses here and sends nothing.
    match store.mail_claim(row.next_at_ms, now + LEASE_MS).await {
        Ok(true) => {}
        Ok(false) => {
            console_log!("{prefix} job.run {MAIL_JOB} skipped: another run took this turn");
            return note(MAIL_FIXED - 1, &|ev| ev.field("skipped", "claimed")).await;
        }
        Err(e) => {
            console_error!("{prefix} job.run {MAIL_JOB} claim failed: {e}");
            return note(MAIL_FIXED - 1, &|ev| ev.error(e.code)).await;
        }
    }
    match send::send(env, &from, &to, &digest.subject, &digest.text, &[]).await {
        Ok(()) => {
            let moved = store
                .mail_sent(row.cursor, last, now, now + SPACING_MS)
                .await;
            if let Err(e) = &moved {
                console_error!("{prefix} job.run {MAIL_JOB}: state write failed after a send: {e}");
            }
            console_log!("{prefix} job.run {MAIL_JOB} comments={}", items.len());
            let n = items.len().to_string();
            note(MAIL_FIXED, &|ev| ev.field("comments", &n)).await
        }
        Err(code) => {
            let failures = row.failures + 1;
            if let Err(e) = store
                .mail_failed(now + backoff_ms(failures), failures, code)
                .await
            {
                console_error!("{prefix} job.run {MAIL_JOB}: state write failed: {e}");
            }
            console_error!("{prefix} job.run {MAIL_JOB} send failed: {code} (try {failures})");
            note(MAIL_FIXED, &|ev| ev.field("error", code)).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BACKOFF_MAX_MS, backoff_ms, state_word};
    use crate::d1::mail::MailRow;

    fn row() -> MailRow {
        MailRow {
            enabled: true,
            to: Some("me@example.com".into()),
            from: Some("blog@example.com".into()),
            ..MailRow::default()
        }
    }

    #[test]
    fn the_retry_delay_doubles_and_stops_at_six_hours() {
        assert_eq!(backoff_ms(1), 600_000);
        assert_eq!(backoff_ms(2), 1_200_000);
        assert_eq!(backoff_ms(3), 2_400_000);
        assert_eq!(backoff_ms(99), BACKOFF_MAX_MS);
    }

    #[test]
    fn the_state_word_names_the_first_thing_in_the_way() {
        assert_eq!(state_word(&MailRow::default(), true), "off");
        let mut r = row();
        assert_eq!(state_word(&r, true), "on");
        assert_eq!(state_word(&r, false), "binding");
        r.failures = 2;
        assert_eq!(state_word(&r, true), "failing");
        r.to = Some("nope".into());
        assert_eq!(state_word(&r, true), "address");
        r.anonymity = true;
        assert_eq!(state_word(&r, true), "anonymity");
    }
}
