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

/// What a subscription list says about the plan.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Said {
    Plan(Plan),
    /// Not a shape we know. `ids` are the rate plan ids that were listed, kept so the match can
    /// be tightened once a real account shows what its subscription looks like.
    Unknown {
        ids: Vec<String>,
    },
}

/// The plan a subscription list means. Only a known shape counts: an active (Paid or
/// Provisioned) subscription whose rate plan id starts with `workers` and names `paid` is paid,
/// one that names `free` is free. A list with nothing like that (empty, other products, ids we
/// have never seen) says nothing: Cloudflare documents no Workers entry, and a guess would
/// either lock a paid owner out of paid or hand a free account paid limits.
#[must_use]
pub(crate) fn plan_of(subscriptions: &Value) -> Said {
    let list = subscriptions.as_array().map_or(&[][..], Vec::as_slice);
    let mut ids = Vec::new();
    let mut found: Option<Plan> = None;
    for s in list {
        let state = s.get("state").and_then(Value::as_str).unwrap_or_default();
        let id = s
            .get("rate_plan")
            .and_then(|p| p.get("id"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !id.is_empty() {
            ids.push(id.clone());
        }
        if !matches!(state, "Paid" | "Provisioned") || !id.starts_with("workers") {
            continue;
        }
        let said = match (id.contains("paid"), id.contains("free")) {
            (true, false) => Plan::Paid,
            (false, true) => Plan::Free,
            _ => continue,
        };
        // Two different answers are no answer.
        if found.is_some_and(|f| f != said) {
            return Said::Unknown { ids };
        }
        found = Some(said);
    }
    found.map_or(Said::Unknown { ids }, Said::Plan)
}

/// `Ok(Said)` when the account answered, `Err` when it did not (no permission, network).
fn detect(run: &Run) -> Result<Said, ApiError> {
    let v = run.client.call(&Call::new(Endpoint::SubscriptionsList))?;
    Ok(plan_of(&v))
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
        Ok(Said::Plan(d)) => {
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
        // Not knowing is the normal case (the usual deploy token cannot read billing). The
        // stored plan stays, free while none is stored; the owner picks in the admin.
        Ok(Said::Unknown { ids }) => {
            unknown(run, "no known Workers subscription", current);
            if !ids.is_empty() {
                run.line(key!("cli.plan.seen_ids"), &[("ids", ids.join(", "))]);
            }
        }
        Err(e) => {
            // The usual token has no billing scope: say that plainly, not the API's long text.
            let reason = if matches!(e.status, Some(401 | 403)) {
                "the token cannot read billing".to_owned()
            } else {
                e.message(run.cx.text)
            };
            unknown(run, &reason, current);
        }
    }
    seen
}

fn unknown(run: &mut Run, reason: &str, plan: Plan) {
    run.line(
        key!("cli.plan.unknown"),
        &[
            ("reason", reason.to_owned()),
            ("plan", plan.as_str().to_owned()),
        ],
    );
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

    fn sub(id: &str, state: &str) -> Value {
        json!({"state": state, "rate_plan": {"id": id, "public_name": "x"}})
    }

    fn unknown_ids(v: &Value) -> Vec<String> {
        match plan_of(v) {
            Said::Unknown { ids } => ids,
            Said::Plan(p) => panic!("expected unknown, got {p:?}"),
        }
    }

    #[test]
    fn a_known_active_shape_is_paid_or_free() {
        let paid = json!([sub("pro", "Paid"), sub("workers_paid", "Paid")]);
        assert_eq!(plan_of(&paid), Said::Plan(Plan::Paid));
        let free = json!([sub("workers_free", "Provisioned")]);
        assert_eq!(plan_of(&free), Said::Plan(Plan::Free));
    }

    #[test]
    fn anything_else_is_unknown_and_keeps_the_ids_it_saw() {
        assert!(unknown_ids(&json!([])).is_empty());
        assert_eq!(unknown_ids(&json!([sub("pro", "Paid")])), ["pro"]);
        // A Workers-looking id that names neither word is not guessed at.
        assert_eq!(
            unknown_ids(&json!([sub("workers_standard", "Paid")])),
            ["workers_standard"]
        );
        // A known id that is not active.
        for state in ["Cancelled", "Expired", "Failed", "AwaitingPayment", "Trial"] {
            assert_eq!(
                unknown_ids(&json!([sub("workers_paid", state)])),
                ["workers_paid"],
                "{state}"
            );
        }
        // Two different answers.
        let both = json!([sub("workers_paid", "Paid"), sub("workers_free", "Paid")]);
        assert_eq!(unknown_ids(&both).len(), 2);
        // Not a list at all.
        assert!(unknown_ids(&json!({"a": 1})).is_empty());
        assert!(unknown_ids(&Value::Null).is_empty());
    }
}
