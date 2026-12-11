//! The reply notice job (docs/architecture/mail.md): while the gate holds, mails at most
//! [`BATCH`] outbox rows per run (`comment_reply_mail`, filled by a trigger when a reply is
//! approved on a comment with an active subscription), each one try. With the gate shut the
//! rows are dropped unsent. The address goes only into the mail's `to`: never into a log line,
//! the system log or a return value.

use plumblog_comments::excerpt;
use plumblog_i18n::Catalog;
use plumblog_mail::build_reply_notice;
use plumblog_mail::token::Kind;
use plumblog_syslog::{EventKind, Scope};
use worker::{Env, console_error, console_log};

use super::subscribe::{UNSUBSCRIBE_PATH, link_token};
use crate::comments::reply_mail::{Notice, ReplyState};
use crate::d1::D1Store;
use crate::reader_locales::core_strings;
use crate::webhooks::ms;

/// Subject of the `job.run` entry.
pub const REPLY_JOB: &str = "mail.replies";
/// Most outbox rows one run handles (the send cap: a burst of replies drains over several runs).
pub const BATCH: u32 = 3;
/// Calls per row: the claim, then the send.
const PER_ROW: u32 = 2;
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
    let state = match store.reply_state().await {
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
        if let Err(e) = store.reply_drop_all().await {
            console_error!(
                "{prefix} job.run {REPLY_JOB} drop failed: {}",
                e.code.as_str()
            );
        }
        return 2;
    }
    let (sent, skipped) = mail_batch(env, store, scope, &state, now).await;
    console_log!("{prefix} job.run {REPLY_JOB} sent={sent} skipped={skipped}");
    let (s, k) = (sent.to_string(), skipped.to_string());
    note(store, scope, now, REPLY_FIXED, &|ev| {
        ev.field("sent", &s).field("skipped", &k)
    })
    .await
}

/// Handles the oldest rows; `(sent, skipped)`. Anything that fails is logged by code.
async fn mail_batch(
    env: &Env,
    store: &D1Store,
    scope: &Scope,
    state: &ReplyState,
    now: i64,
) -> (u32, u32) {
    let prefix = scope.log_prefix();
    let fail = |what: &str, code: &str| {
        console_error!("{prefix} job.run {REPLY_JOB} {what} failed: {code}");
        (0, 0)
    };
    let urls = match crate::pages::try_post_urls(store).await {
        Ok(u) => u,
        Err(e) => return fail("url settings", e.code.as_str()),
    };
    let key = match crate::limit_key::mail_link_key(env, now, &prefix).await {
        Ok(k) => k,
        Err(e) => return fail("link key", e.code.as_str()),
    };
    let rows = match store.reply_rows(BATCH).await {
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
    let (mut sent, mut skipped) = (0, 0);
    for row in &rows {
        match store.reply_claim(row.id).await {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) => {
                console_error!(
                    "{prefix} job.run {REPLY_JOB} claim failed: {}",
                    e.code.as_str()
                );
                continue;
            }
        }
        let Some(n) = &row.notice else {
            skipped += 1;
            continue;
        };
        if send_one(env, &prefix, &cat, &site, &from, &key, &urls, n).await {
            sent += 1;
        }
    }
    (sent, skipped)
}

/// One notice; `true` when the send was accepted. One try: a refused send is not retried.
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
        // state, urls, key, rows, 3 x (claim + send), job.run
        assert_eq!(REPLY_FIXED, 11);
    }
}
