//! The site's Cloudflare plan (`plumblog_model::plan`): each version upload asks for a CPU
//! limit, which only Workers Paid takes, and the answer is stored as the site setting the
//! Worker tunes its limits by (decision 2026-12-14-plan-probe). It needs no token permission
//! beyond the upload's own.

use crate::cloudflare::{ApiError, ApiErrorKind};
use crate::d1::{self, Database};
use crate::setup::Run;
use plumblog_i18n::key;
use plumblog_model::plan::{PLAN_DETECTED_SETTING, PLAN_SETTING, Plan};
use serde_json::{Value, json};

/// The limit asked for is the paid plan's own default, so a paid site behaves as without it.
const CPU_MS: u32 = 30_000;
/// "CPU limits are not supported for the Free plan", the upload's answer on a free account.
const FREE_REFUSAL: i64 = 100_328;

/// The `limits` field of a version's metadata.
pub(crate) fn probe_limits() -> Value {
    json!({"cpu_ms": CPU_MS})
}

/// What an upload said about the plan.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Probe {
    Plan(Plan),
    /// The limit was refused in words we do not know: Cloudflare's own, scrubbed by the caller.
    Unknown(String),
}

/// Cloudflare refused the upload because of its `limits`: a 4xx reply (not 429) naming the
/// free plan's code or CPU limits. `Some(true)` when it is the free plan's code.
pub(crate) fn limit_refused(e: &ApiError) -> Option<bool> {
    let status = matches!(e.status, Some(s) if (400..500).contains(&s) && s != 429);
    if !(matches!(e.kind, ApiErrorKind::Http) && status) {
        return None;
    }
    if e.errors.iter().any(|m| m.code == FREE_REFUSAL) {
        return Some(true);
    }
    let named = |m: &str| m.to_ascii_lowercase().contains("cpu limit");
    e.errors.iter().any(|m| named(&m.message)).then_some(false)
}

fn stored(db: &Database) -> (Option<Plan>, Option<Plan>) {
    // A database without a settings table yet (or one that cannot be read) has no plan.
    let rows = d1::settings(db, &[PLAN_SETTING, PLAN_DETECTED_SETTING]).unwrap_or_default();
    let get = |k: &str| {
        rows.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| Plan::from_value_json(Some(v)))
    };
    (get(PLAN_SETTING), get(PLAN_DETECTED_SETTING))
}

/// The plan the site already runs on, free while none is stored.
pub(crate) fn stored_plan(db: &Database) -> Plan {
    stored(db).0.unwrap_or_default()
}

/// Says and stores what an upload answered, once the settings table exists. Free is what the
/// account says, whatever the owner chose before. Paid is taken on the first sighting and when
/// the account just moved up; after that the owner may keep a lower plan on purpose. No answer
/// keeps the stored plan and says that its limits are a fallback. A failed write is a warning,
/// never a stop.
pub(crate) fn record(run: &mut Run, db: &Database, probe: &Probe) {
    let (old, old_detected) = stored(db);
    let current = old.unwrap_or_default();
    let detected = match probe {
        Probe::Plan(p) => *p,
        Probe::Unknown(reason) => {
            run.line(
                key!("cli.plan.unknown"),
                &[
                    ("reason", reason.clone()),
                    ("plan", current.as_str().to_owned()),
                ],
            );
            return;
        }
    };
    let plan = match detected {
        Plan::Free => Plan::Free,
        Plan::Paid if old.is_none() || old_detected != Some(Plan::Paid) => Plan::Paid,
        Plan::Paid => current,
    };
    if plan == detected {
        run.line(
            key!("cli.plan.detected"),
            &[("plan", plan.as_str().to_owned())],
        );
    } else {
        run.line(
            key!("cli.plan.kept_manual"),
            &[
                ("detected", detected.as_str().to_owned()),
                ("plan", plan.as_str().to_owned()),
            ],
        );
    }
    let now = run.cx.now_ms;
    let writes = [
        (PLAN_DETECTED_SETTING, detected, old_detected),
        (PLAN_SETTING, plan, old),
    ];
    for (key, value, was) in writes {
        if was == Some(value) {
            continue;
        }
        if let Err(e) = d1::put_setting(db, key, &value.value_json(), now) {
            let error = e.message(run.cx.text);
            run.line(
                key!("cli.plan.store_failed"),
                &[("error", error), ("plan", current.as_str().to_owned())],
            );
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloudflare::{CloudflareMessage, Endpoint};

    fn refusal(status: u16, code: i64, message: &str) -> ApiError {
        ApiError {
            kind: ApiErrorKind::Http,
            endpoint: Some(Endpoint::VersionUpload),
            status: Some(status),
            errors: vec![CloudflareMessage {
                code,
                message: message.into(),
            }],
            detail: String::new(),
            tries: 1,
        }
    }

    #[test]
    fn only_a_refusal_of_the_limits_answers() {
        let free = refusal(
            400,
            100_328,
            "CPU limits are not supported for the Free plan.",
        );
        assert_eq!(limit_refused(&free), Some(true));
        let other_words = refusal(400, 10021, "CPU limits are off for this account");
        assert_eq!(limit_refused(&other_words), Some(false));
        for not_it in [
            refusal(
                400,
                10021,
                "binding SEARCH_LIMIT of type ratelimit is not available",
            ),
            refusal(
                429,
                100_328,
                "CPU limits are not supported for the Free plan.",
            ),
            refusal(
                500,
                100_328,
                "CPU limits are not supported for the Free plan.",
            ),
        ] {
            assert_eq!(limit_refused(&not_it), None, "{:?}", not_it.errors);
        }
    }
}
