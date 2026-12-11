//! The reply notice job (docs/architecture/mail.md): while the gate holds, mails at most
//! [`BATCH`] outbox rows per run and [`DAILY_CAP`] a day (`comment_reply_mail`, filled by a
//! trigger when a reply is approved on a comment with an active subscription). A refused send
//! is tried again on a later run, [`MAX_ATTEMPTS`] times in all; one subscription gets one
//! notice an hour. With the gate shut the rows are closed unsent. The address goes only into the mail's `to`: never into a log line,
//! the system log or a return value.

use plumblog_comments::excerpt;
use plumblog_i18n::Catalog;
use plumblog_mail::build_reply_notice;
use plumblog_mail::token::Kind;
use plumblog_syslog::{EventKind, Scope};
use worker::{Env, console_error, console_log};

use super::subscribe::{UNSUBSCRIBE_PATH, link_token};
use crate::comments::reply_mail::{DAILY_CAP, MAX_ATTEMPTS, Notice, ReplyRow, ReplyState};
use crate::d1::D1Store;
use crate::reader_locales::core_strings;
use crate::webhooks::ms;

/// Subject of the `job.run` entry.
pub const REPLY_JOB: &str = "mail.replies";
/// Most outbox rows one run handles (the send cap: a burst of replies drains over several runs).
pub const BATCH: u32 = 3;
/// Calls per row: the claim (or skip), the send, and the retry mark when the send is refused.
const PER_ROW: u32 = 3;
/// The job's calls when it mails, counted high: the state read, the URL settings, the link key,
/// the rows read, [`PER_ROW`] per row, the `job.run` entry.
pub const REPLY_FIXED: u32 = 4 + PER_ROW * BATCH + 1;

fn now_ms() -> i64 {
    i64::try_from(worker::Date::now().as_millis()).unwrap_or(i64::MAX)
}

/// Runs the job; returns the subrequests used (counted high). Idle (nothing in the outbox) it
/// costs its one read.
pub async fn reply_job(env: &Env, store: &D1Store, scope: &Scope) -> u32 {
    let prefix = scope.log_prefix();
    let now = now_ms();
    let state = match store.reply_state(now).await {
        Ok(s) => s,
        Err(e) => {
            console_error!("{prefix} job.run {REPLY_JOB} failed: {e}");
            return note(store, scope, now, 2, &|ev| ev.error(e.code)).await;
        }
    };
    if !state.waiting {
        return 1;
    }
    if super::replies_word(&state.gate, super::has_binding(env)) != "on" {
        if let Err(e) = store.reply_drop_all(now).await {
            console_error!(
                "{prefix} job.run {REPLY_JOB} drop failed: {}",
                e.code.as_str()
            );
        }
        return 2;
    }
    let room = u32::try_from((DAILY_CAP - state.sent_today).max(0)).unwrap_or(0);
    if room == 0 {
        // Over the day's cap: the rows wait (the gate does not wake the job for them either).
        return 1;
    }
    let Done {
        sent,
        skipped,
        retried,
        failed,
        ..
    } = mail_batch(env, store, scope, &state, now, room.min(BATCH)).await;
    console_log!(
        "{prefix} job.run {REPLY_JOB} sent={sent} skipped={skipped} retried={retried} failed={failed}"
    );
    let (s, k, r, f) = (
        sent.to_string(),
        skipped.to_string(),
        retried.to_string(),
        failed.to_string(),
    );
    note(store, scope, now, REPLY_FIXED, &|ev| {
        ev.field("sent", &s)
            .field("skipped", &k)
            .field("retried", &r)
            .field("failed", &f)
    })
    .await
}

/// What one run did, for the `job.run` entry.
#[derive(Default)]
struct Done {
    sent: u32,
    skipped: u32,
    retried: u32,
    failed: u32,
    /// Subscriptions mailed in this run: the read's `recent` cannot see them.
    mailed: Vec<i64>,
}

/// Handles the oldest `take` rows. Anything that fails is logged by code.
async fn mail_batch(
    env: &Env,
    store: &D1Store,
    scope: &Scope,
    state: &ReplyState,
    now: i64,
    take: u32,
) -> Done {
    let prefix = scope.log_prefix();
    let fail = |what: &str, code: &str| {
        console_error!("{prefix} job.run {REPLY_JOB} {what} failed: {code}");
        Done::default()
    };
    let urls = match crate::pages::try_post_urls(store).await {
        Ok(u) => u,
        Err(e) => return fail("url settings", e.code.as_str()),
    };
    let key = match crate::limit_key::mail_link_key(env, now, &prefix).await {
        Ok(k) => k,
        Err(e) => return fail("link key", e.code.as_str()),
    };
    let rows = match store.reply_rows(take, now).await {
        Ok(r) => r,
        Err(e) => return fail("rows read", e.code.as_str()),
    };
    let lang = state.site_lang.clone().unwrap_or_else(|| "en".to_owned());
    let cat = Catalog::new(core_strings(&lang), core_strings("en")).with_lang(&lang);
    let site = state
        .site_title
        .clone()
        .unwrap_or_else(|| urls.at("/").trim_end_matches('/').to_owned());
    let from = state.gate.from.clone().unwrap_or_default();
    let mut done = Done::default();
    for row in &rows {
        handle(
            env,
            store,
            &prefix,
            &cat,
            (&site, &from, &key, &urls),
            row,
            now,
            &mut done,
        )
        .await;
    }
    done
}

/// One row: closed unsent when nobody is to be told or the subscription had a notice within the
/// hour, else claimed and sent; a refused send gives the row back (or gives it up).
#[allow(clippy::too_many_arguments)]
async fn handle(
    env: &Env,
    store: &D1Store,
    prefix: &str,
    cat: &Catalog,
    ctx: (&str, &str, &[u8; 32], &crate::pages::PostUrls),
    row: &ReplyRow,
    now: i64,
    done: &mut Done,
) {
    let (site, from, key, urls) = ctx;
    let Some(n) = row
        .notice
        .as_ref()
        .filter(|n| !row.expired && !row.recent && !done.mailed.contains(&n.sub_id))
    else {
        match store.reply_skip(row.id, now).await {
            Ok(()) => done.skipped += 1,
            Err(e) => console_error!(
                "{prefix} job.run {REPLY_JOB} skip failed: {}",
                e.code.as_str()
            ),
        }
        return;
    };
    match store.reply_claim(row.id, now, n.sub_id).await {
        Ok(true) => {}
        Ok(false) => return,
        Err(e) => {
            console_error!(
                "{prefix} job.run {REPLY_JOB} claim failed: {}",
                e.code.as_str()
            );
            return;
        }
    }
    if send_one(env, prefix, cat, site, from, key, urls, n).await {
        done.sent += 1;
        done.mailed.push(n.sub_id);
        return;
    }
    if row.attempts + 1 >= MAX_ATTEMPTS {
        done.failed += 1;
        console_error!(
            "{prefix} job.run {REPLY_JOB} gave up on notice {} after {MAX_ATTEMPTS} tries",
            row.id
        );
    }
    if row.attempts + 1 < MAX_ATTEMPTS {
        done.retried += 1;
    }
    if let Err(e) = store.reply_retry(row.id).await {
        console_error!(
            "{prefix} job.run {REPLY_JOB} retry failed: {}",
            e.code.as_str()
        );
    }
}

/// One notice; `true` when the send was accepted.
#[allow(clippy::too_many_arguments)]
async fn send_one(
    env: &Env,
    prefix: &str,
    cat: &Catalog,
    site: &str,
    from: &str,
    key: &[u8; 32],
    urls: &crate::pages::PostUrls,
    n: &Notice,
) -> bool {
    let stop = match link_token(key, Kind::Unsubscribe, n.sub_id, &n.email, n.sub_created_at).await
    {
        Ok(t) => format!("{}?t={t}", urls.at(UNSUBSCRIBE_PATH)),
        Err(e) => {
            console_error!(
                "{prefix} job.run {REPLY_JOB} link failed: {}",
                e.code.as_str()
            );
            return false;
        }
    };
    let reply_url = format!("{}#c{}", urls.url(&n.post_lang, &n.post_slug), n.reply_id);
    let mail = build_reply_notice(
        cat,
        site,
        &n.post_title,
        &n.name,
        &excerpt(&n.body),
        &reply_url,
        &stop,
    );
    let stop_header = format!("<{stop}>");
    let headers = [
        ("List-Unsubscribe", stop_header.as_str()),
        ("List-Unsubscribe-Post", "List-Unsubscribe=One-Click"),
    ];
    match super::send::send(env, from, &n.email, &mail.subject, &mail.text, &headers).await {
        Ok(()) => true,
        Err(code) => {
            console_error!("{prefix} job.run {REPLY_JOB} send failed: {code}");
            false
        }
    }
}

/// Writes the `job.run` entry and returns `used`.
async fn note(
    store: &D1Store,
    scope: &Scope,
    now: i64,
    used: u32,
    f: &dyn Fn(plumblog_syslog::Event) -> plumblog_syslog::Event,
) -> u32 {
    let event = f(scope
        .event(EventKind::ScheduledJob, ms(now))
        .subject(REPLY_JOB));
    plumblog_syslog::record(store, event, |m: &str| console_error!("{m}")).await;
    used
}

#[cfg(test)]
mod tests {
    use super::REPLY_FIXED;

    #[test]
    fn the_budget_counts_every_call_of_a_full_run() {
        // state, urls, key, rows, 3 x (claim + send + retry), job.run
        assert_eq!(REPLY_FIXED, 14);
    }
}
