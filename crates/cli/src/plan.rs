//! The site's Cloudflare plan (`plumblog_model::plan`): `blog setup` and `blog deploy` read it
//! from the account's subscriptions and store it as the site setting the Worker tunes its
//! limits by. A failed read never stops a run: it is logged, the stored plan stays, and a plain
//! warning says so (decision 2026-12-06-plan-profile).

use crate::cloudflare::{ApiError, Call, Endpoint};
use crate::d1::{self, Database};
use crate::setup::Run;
use plumblog_i18n::key;
use plumblog_model::plan::{PLAN_DETECTED_SETTING, PLAN_SETTING, Plan};
use serde_json::Value;

/// What a run decided: the plan to use now, and what Cloudflare said (if it could be asked).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Seen {
    pub plan: Plan,
    pub detected: Option<Plan>,
    stored: Option<Plan>,
    stored_detected: Option<Plan>,
}

/// The plan a subscription list means: paid when a subscription that is paid for (or already
/// provisioned) names Workers, free when the list holds none. The rate plan ids the API
/// documents are zone plans, so the Workers one is found by name: its id or public name says
/// "workers", and a free entry, if one is ever listed, does not count.
#[must_use]
pub(crate) fn plan_of(subscriptions: &Value) -> Option<Plan> {
    let list = subscriptions.as_array()?;
    let paid = list.iter().any(|s| {
        let state = s.get("state").and_then(Value::as_str).unwrap_or_default();
        let plan = s.get("rate_plan");
        let said = |k: &str| {
            plan.and_then(|p| p.get(k))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_ascii_lowercase()
        };
        let (id, name) = (said("id"), said("public_name"));
        matches!(state, "Paid" | "Provisioned")
            && (id.contains("workers") || name.contains("workers"))
            && !id.contains("free")
            && !name.contains("free")
    });
    Some(if paid { Plan::Paid } else { Plan::Free })
}

fn detect(run: &Run) -> Result<Plan, ApiError> {
    let v = run.client.call(&Call::new(Endpoint::SubscriptionsList))?;
    plan_of(&v).ok_or_else(|| d1::malformed("the subscription list is not a list".into()))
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

/// The stored plan, nothing asked: for runs that only need the plan the site already has
/// (`blog theme push`).
pub(crate) fn stored_only(db: &Database) -> Seen {
    let (stored, stored_detected) = stored(db);
    Seen {
        plan: stored.unwrap_or_default(),
        detected: None,
        stored,
        stored_detected,
    }
}

/// Asks Cloudflare which plan the account is on and decides the plan to use. Free is what the
/// account says, whatever the owner chose before. Paid is taken on the first sighting and when
/// the account just moved up; after that the owner may keep a lower plan on purpose. A failed
/// read keeps the stored plan (free while none is stored) and prints a warning.
pub(crate) fn see(run: &mut Run, db: &Database) -> Seen {
    let (stored, stored_detected) = stored(db);
    let current = stored.unwrap_or_default();
    let mut seen = Seen {
        plan: current,
        detected: None,
        stored,
        stored_detected,
    };
    match detect(run) {
        Ok(d) => {
            seen.detected = Some(d);
            seen.plan = match d {
                Plan::Free => Plan::Free,
                Plan::Paid if stored.is_none() || stored_detected != Some(Plan::Paid) => Plan::Paid,
                Plan::Paid => current,
            };
            if seen.plan == d {
                run.line(
                    key!("cli.plan.detected"),
                    &[("plan", d.as_str().to_owned())],
                );
            } else {
                run.line(
                    key!("cli.plan.kept_manual"),
                    &[
                        ("detected", d.as_str().to_owned()),
                        ("plan", seen.plan.as_str().to_owned()),
                    ],
                );
            }
        }
        Err(e) => {
            let error = e.message(run.cx.text);
            run.line(
                key!("cli.plan.failed"),
                &[("error", error), ("plan", current.as_str().to_owned())],
            );
        }
    }
    seen
}

/// Stores what [`see`] decided, once the settings table exists. Only a successful read writes
/// anything. A failed write is a warning, never a stop.
pub(crate) fn save(run: &mut Run, db: &Database, seen: Seen) {
    let Some(detected) = seen.detected else {
        return;
    };
    let now = run.cx.now_ms;
    let writes = [
        (PLAN_DETECTED_SETTING, detected, seen.stored_detected),
        (PLAN_SETTING, seen.plan, seen.stored),
    ];
    for (key, value, old) in writes {
        if old == Some(value) {
            continue;
        }
        if let Err(e) = d1::put_setting(db, key, &value.value_json(), now) {
            let error = e.message(run.cx.text);
            run.line(
                key!("cli.plan.store_failed"),
                &[
                    ("error", error),
                    ("plan", seen.stored.unwrap_or_default().as_str().to_owned()),
                ],
            );
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sub(id: &str, name: &str, state: &str) -> Value {
        json!({"state": state, "rate_plan": {"id": id, "public_name": name}})
    }

    #[test]
    fn a_paid_workers_subscription_is_paid() {
        let l = json!([
            sub("pro", "Pro Website", "Paid"),
            sub("workers_paid", "Workers Paid", "Paid")
        ]);
        assert_eq!(plan_of(&l), Some(Plan::Paid));
    }

    #[test]
    fn no_workers_subscription_is_free() {
        assert_eq!(plan_of(&json!([])), Some(Plan::Free));
        assert_eq!(
            plan_of(&json!([sub("pro", "Pro Website", "Paid")])),
            Some(Plan::Free)
        );
    }

    #[test]
    fn a_workers_subscription_that_is_not_paying_is_free() {
        for state in ["Cancelled", "Expired", "Failed", "AwaitingPayment", "Trial"] {
            assert_eq!(
                plan_of(&json!([sub("x", "Workers Paid", state)])),
                Some(Plan::Free),
                "{state}"
            );
        }
        assert_eq!(
            plan_of(&json!([sub("workers_free", "Workers Free", "Paid")])),
            Some(Plan::Free)
        );
    }

    #[test]
    fn something_that_is_not_a_list_is_no_answer() {
        assert_eq!(plan_of(&json!({"a": 1})), None);
        assert_eq!(plan_of(&Value::Null), None);
    }
}
