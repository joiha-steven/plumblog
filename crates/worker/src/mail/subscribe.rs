//! The confirmation job of readers' reply subscriptions (docs/architecture/mail.md): deletes
//! unconfirmed rows past 7 days, then, while the gate holds, mails at most [`BATCH`] waiting
//! confirmations, one try each. The address goes only into the mail's `to`: never into a log
//! line, the system log or a return value.

use plumblog_i18n::Catalog;
use plumblog_mail::build_confirmation;
use plumblog_mail::token::{Kind, signed_text, token};
use plumblog_syslog::{EventKind, Scope};
use worker::{Env, console_error, console_log};

use crate::d1::D1Store;
use crate::d1::subscriptions::{JobState, Unsent};
use crate::reader_locales::core_strings;
use crate::webhooks::ms;

/// Subject of the `job.run` entry.
pub const SUBSCRIBE_JOB: &str = "mail.subscriptions";
/// Most confirmations one run mails.
const BATCH: u32 = 2;
/// Calls per confirmation: the claim, then the send (or the drop of a refused claim).
const PER_ROW: u32 = 2;
/// The job's calls when it mails, counted high: the state read, the purge, the URL settings, the
/// link key (a stored key's read), the unsent read, [`PER_ROW`] per row, the `job.run` entry.
pub const SUBSCRIBE_FIXED: u32 = 5 + PER_ROW * BATCH + 1;

/// Where the links point; the page's routes are `crate::comments::links`.
pub const CONFIRM_PATH: &str = "/comments/subscription/confirm";
pub const UNSUBSCRIBE_PATH: &str = "/comments/subscription/unsubscribe";

fn now_ms() -> i64 {
    i64::try_from(worker::Date::now().as_millis()).unwrap_or(i64::MAX)
}

/// The signed `t` of row `u` for `kind` under `key`.
pub async fn link_token(
    key: &[u8; 32],
    kind: Kind,
    id: i64,
    email: &str,
    created_at: i64,
) -> plumblog_model::Result<String> {
    let mac = crate::limit_key::mac(key, &signed_text(kind, id, email, created_at)).await?;
    Ok(token(id, &mac))
}

/// Runs the job; returns the subrequests used (counted high). Idle (nothing expired, nothing
/// unsent or the gate shut) it costs its one read.
pub async fn subscribe_job(env: &Env, store: &D1Store, scope: &Scope) -> u32 {
    let prefix = scope.log_prefix();
    let now = now_ms();
    let state = match store.subs_job_state(now).await {
        Ok(s) => s,
        Err(e) => {
            console_error!("{prefix} job.run {SUBSCRIBE_JOB} failed: {e}");
            return note(store, scope, now, 2, &|ev| ev.error(e.code)).await;
        }
    };
    let mut used = 1;
    if state.expired {
        used += 1;
        if let Err(e) = store.subs_purge(now).await {
            console_error!("{prefix} job.run {SUBSCRIBE_JOB} purge failed: {e}");
        }
    }
    if !state.unsent || !gate_open(env, &state) {
        return used;
    }
    let (sent, refused) = mail_batch(env, store, scope, &state, now).await;
    console_log!("{prefix} job.run {SUBSCRIBE_JOB} sent={sent} dropped={refused}");
    let (s, d) = (sent.to_string(), refused.to_string());
    note(store, scope, now, SUBSCRIBE_FIXED, &|ev| {
        ev.field("sent", &s).field("dropped", &d)
    })
    .await
}

/// Switch on, anonymity off, paid plan, a valid sender and the binding: what `replies_word` calls "on".
fn gate_open(env: &Env, state: &JobState) -> bool {
    super::replies_word(&state.gate, super::has_binding(env)) == "on"
}

/// Mails the waiting confirmations; `(sent, dropped)`. Anything that fails is logged by code.
async fn mail_batch(
    env: &Env,
    store: &D1Store,
    scope: &Scope,
    state: &JobState,
    now: i64,
) -> (u32, u32) {
    let prefix = scope.log_prefix();
    let fail = |what: &str, code: &str| {
        console_error!("{prefix} job.run {SUBSCRIBE_JOB} {what} failed: {code}");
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
    let rows = match store.subs_unsent(i64::from(BATCH)).await {
        Ok(r) => r,
        Err(e) => return fail("unsent read", e.code.as_str()),
    };
    let lang = state.site_lang.clone().unwrap_or_else(|| "en".to_owned());
    let cat = Catalog::new(core_strings(&lang), core_strings("en")).with_lang(&lang);
    let site = state
        .site_title
        .clone()
        .unwrap_or_else(|| urls.at("/").trim_end_matches('/').to_owned());
    let from = state.gate.from.clone().unwrap_or_default();
    let ctx = Mailing {
        env,
        store,
        prefix: &prefix,
        cat: &cat,
        site: &site,
        from: &from,
        key: &key,
        urls: &urls,
    };
    let (mut sent, mut dropped) = (0, 0);
    for u in &rows {
        match ctx.one(u, now).await {
            Some(true) => sent += 1,
            Some(false) => dropped += 1,
            None => {}
        }
    }
    (sent, dropped)
}

struct Mailing<'a> {
    env: &'a Env,
    store: &'a D1Store,
    prefix: &'a str,
    cat: &'a Catalog,
    site: &'a str,
    from: &'a str,
    key: &'a [u8; 32],
    urls: &'a crate::pages::PostUrls,
}

impl Mailing<'_> {
    /// One row: `Some(true)` mailed, `Some(false)` dropped by the 24-hour rule, `None` failed or
    /// claimed by another run.
    async fn one(&self, u: &Unsent, now: i64) -> Option<bool> {
        let p = self.prefix;
        match self.store.subs_claim(u.id, now).await {
            Ok(true) => {}
            Ok(false) => {
                // Unsent and refused: another confirmation went to this address in the last 24
                // hours. The row goes; the drop keeps a row another run has just claimed.
                if let Err(e) = self.store.subs_drop_unsent(u.id).await {
                    console_error!(
                        "{p} job.run {SUBSCRIBE_JOB} drop failed: {}",
                        e.code.as_str()
                    );
                    return None;
                }
                return Some(false);
            }
            Err(e) => {
                console_error!(
                    "{p} job.run {SUBSCRIBE_JOB} claim failed: {}",
                    e.code.as_str()
                );
                return None;
            }
        }
        let link = async |kind: Kind, path: &str| {
            let t = link_token(self.key, kind, u.id, &u.email, u.created_at).await?;
            Ok::<String, plumblog_model::Error>(format!("{}?t={t}", self.urls.at(path)))
        };
        let (confirm, stop) = match (
            link(Kind::Confirm, CONFIRM_PATH).await,
            link(Kind::Unsubscribe, UNSUBSCRIBE_PATH).await,
        ) {
            (Ok(c), Ok(s)) => (c, s),
            (Err(e), _) | (_, Err(e)) => {
                console_error!(
                    "{p} job.run {SUBSCRIBE_JOB} link failed: {}",
                    e.code.as_str()
                );
                return None;
            }
        };
        let mail = build_confirmation(self.cat, self.site, &u.post_title, &confirm, &stop);
        let stop_header = format!("<{stop}>");
        let headers = [
            ("List-Unsubscribe", stop_header.as_str()),
            ("List-Unsubscribe-Post", "List-Unsubscribe=One-Click"),
        ];
        // One try: a refused send is not retried, the row expires after 7 days.
        match super::send::send(
            self.env,
            self.from,
            &u.email,
            &mail.subject,
            &mail.text,
            &headers,
        )
        .await
        {
            Ok(()) => Some(true),
            Err(code) => {
                console_error!("{p} job.run {SUBSCRIBE_JOB} send failed: {code}");
                None
            }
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
        .subject(SUBSCRIBE_JOB));
    plumblog_syslog::record(store, event, |m: &str| console_error!("{m}")).await;
    used
}

#[cfg(test)]
mod tests {
    use super::SUBSCRIBE_FIXED;

    #[test]
    fn the_budget_counts_every_call_of_a_full_run() {
        // state, purge, urls, key, unsent, 2 x (claim + send), job.run
        assert_eq!(SUBSCRIBE_FIXED, 10);
    }
}
