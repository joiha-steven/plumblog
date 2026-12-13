//! Sending events: one envelope per part, its answer turned into System log lines, the
//! dispatch rows kept. Shared by the cron run and the save path.

use plumblog_model::plugin_server::{
    DispatchOutcome, DispatchReport, Event, EventBody, MAX_CALLS_PER_EVENT, SiteRef,
};

/// Calls an event costs besides its API calls: the RPC call, a log line, one to spare.
const FIXED: u32 = 3;
use plumblog_syslog::Scope;
use worker::{Env, console_log};

use super::api::Grant;
use super::log::{self, Unavailable};
use super::plan::{Part, event_id};
use super::rpc;
use crate::d1::D1Store;
use crate::pages::PostUrls;

/// The blog as any reader sees it, for the envelope; `None` while the settings are unread.
pub fn site(urls: &PostUrls) -> Option<SiteRef> {
    urls.site().map(|(url, lang)| SiteRef {
        url: url.to_owned(),
        lang: lang.to_owned(),
    })
}

/// The allowance an `over_budget` answer names: `plugin.time`, `plugin.over_budget.calls` or
/// `plugin.over_budget.fetches` from the plugin Worker (its runtime pins them).
fn allowance(code: Option<&str>) -> &str {
    match code {
        Some("plugin.time") => "time",
        Some(c) => c.strip_prefix("plugin.over_budget.").unwrap_or(c),
        None => "unknown",
    }
}

/// What sending needs, read once per cron run or save.
pub struct Sender<'a> {
    pub env: &'a Env,
    pub store: &'a D1Store,
    pub scope: &'a Scope,
    pub jobs: worker::wasm_bindgen::JsValue,
    pub urls: PostUrls,
    pub site: SiteRef,
    /// Subrequests the invocation has left for events.
    pub left: std::cell::Cell<u32>,
}

/// How a sent event ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Worked,
    /// The plugin Worker answered with a failure (logged).
    Failed,
    /// No answer: down, hung, or not sent (no allowance, or a part that speaks no contract).
    None,
}

impl Sender<'_> {
    /// Sends `body` to `part` and logs what came back. Returns whether the event worked, and the
    /// calls it may have cost this invocation (the RPC call and the API's D1 calls, counted high).
    pub async fn one(&self, part: &Part, body: EventBody, now: i64) -> (bool, u32) {
        let (a, cost) = self.answer(part, body, now).await;
        (a == Answer::Worked, cost)
    }

    /// [`Sender::one`], telling a failure from no answer.
    pub async fn answer(&self, part: &Part, body: EventBody, now: i64) -> (Answer, u32) {
        let Self {
            env,
            store,
            scope,
            jobs,
            urls,
            site,
            ..
        } = self;
        let (env, store, scope): (&Env, &D1Store, &Scope) = (env, store, scope);
        let Some(v) = part.speaks() else {
            return (Answer::None, 0);
        };
        // The RPC call, its log line and one to spare; then two per API call.
        let left = self.left.get();
        if left < FIXED {
            return (Answer::None, 0);
        }
        let max_calls = ((left - FIXED) / 2).min(MAX_CALLS_PER_EVENT);
        let kind = body.kind();
        let uninstalling = matches!(body, EventBody::Uninstall);
        let event = Event {
            v,
            id: event_id(&part.name, &body, now),
            plugin: part.name.clone(),
            at: now,
            site: site.clone(),
            body,
        };
        let grant = Grant {
            plugin: part.name.clone(),
            event: kind.as_str(),
            permissions: part.manifest.permissions(),
            uninstalling,
            max_calls,
        };
        let method = if uninstalling {
            "uninstall"
        } else {
            "dispatch"
        };
        let answer = rpc::send(env, jobs, method, &event, grant, scope, urls.clone()).await;
        let kind = kind.as_str();
        let name = part.name.as_str();
        match answer {
            Ok(DispatchReport {
                outcome: DispatchOutcome::Ok,
                calls,
                fetches,
                ..
            }) => {
                console_log!(
                    "{} plugin.event ok plugin={name} event={kind} calls={calls} fetches={fetches}",
                    scope.log_prefix()
                );
                (Answer::Worked, self.spend(FIXED + 2 * calls))
            }
            Ok(r) => {
                let code = r.code.as_deref();
                if r.outcome == DispatchOutcome::OverBudget {
                    log::over_budget(store, scope, name, kind, allowance(code)).await;
                } else {
                    let reason = code.unwrap_or(match r.outcome {
                        DispatchOutcome::NotBundled => "plugin.not_bundled",
                        _ => "plugin.threw",
                    });
                    log::event_failed(store, scope, name, kind, reason).await;
                }
                (Answer::Failed, self.spend(FIXED + 2 * r.calls))
            }
            Err(why) => {
                log::unavailable(store, scope, name, kind, why).await;
                (Answer::None, self.spend(FIXED + 2 * max_calls))
            }
        }
    }
}

impl Sender<'_> {
    /// Charges `n` calls, at most what is left: a report can claim more calls than its grant
    /// allowed (`over_budget` counts the refused one), and the run's claim must stay a real bound.
    fn spend(&self, n: u32) -> u32 {
        let n = n.min(self.left.get());
        self.left.set(self.left.get() - n);
        n
    }
}

/// The plugin Worker could not tell what it carries: one line for the run, not one per part.
pub async fn info_failed(store: &D1Store, scope: &Scope, why: Unavailable) {
    log::unavailable(store, scope, "jobs", "info", why).await;
}

#[cfg(test)]
mod tests {
    use super::allowance;

    #[test]
    fn allowances_from_runtime_codes() {
        assert_eq!(allowance(Some("plugin.time")), "time");
        assert_eq!(allowance(Some("plugin.over_budget.calls")), "calls");
        assert_eq!(allowance(Some("plugin.over_budget.fetches")), "fetches");
        assert_eq!(allowance(None), "unknown");
    }
}
