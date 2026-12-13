use std::collections::BTreeMap;

use plumblog_model::plugin_server::{
    EventBody, EventKind, INSTALL_BACKOFF_MS, MAX_DISPATCHES_PER_RUN, ServerManifest,
};

use super::{Part, Slot, after_install, cron, event_id, hour_and_day, on_save};

const NOW: i64 = 1_765_000_000_000;

fn part(name: &str, events: &[&str], permissions: &[&str]) -> Part {
    let manifest = serde_json::json!({
        "entry": "server/index.mjs",
        "api": {"min": 1, "max": 1},
        "events": events,
        "permissions": permissions,
    });
    Part {
        name: name.to_owned(),
        version: "1.0.0".to_owned(),
        manifest: serde_json::from_value::<ServerManifest>(manifest).expect("manifest"),
    }
}

fn installed(parts: &[Part]) -> BTreeMap<String, String> {
    parts
        .iter()
        .map(|p| (p.name.clone(), p.version.clone()))
        .collect()
}

fn kinds(parts: &[Part], plan: &super::CronPlan) -> Vec<(String, &'static str)> {
    plan.send
        .iter()
        .map(|s| (parts[s.part].name.clone(), s.body.kind().as_str()))
        .collect()
}

#[test]
fn a_new_part_gets_install_and_nothing_else() {
    let parts = [part("a", &["hourly", "daily"], &[])];
    let plan = cron(&parts, &BTreeMap::new(), &BTreeMap::new(), NOW, 0);
    assert_eq!(kinds(&parts, &plan), [("a".to_owned(), "install")]);
}

#[test]
fn an_installed_part_gets_its_hour_and_day_once() {
    let parts = [part("a", &["hourly", "daily"], &[])];
    let done = installed(&parts);
    let plan = cron(&parts, &done, &BTreeMap::new(), NOW, 0);
    assert_eq!(
        kinds(&parts, &plan),
        [("a".to_owned(), "daily"), ("a".to_owned(), "hourly")]
    );
    let (hour, day) = hour_and_day(NOW);
    let slots = BTreeMap::from([(
        "a".to_owned(),
        Slot {
            hourly_at: hour,
            daily_at: day,
            ..Slot::default()
        },
    )]);
    assert!(cron(&parts, &done, &slots, NOW + 60_000, 0).send.is_empty());
}

#[test]
fn the_cap_cuts_whole_parts_and_they_go_first_next_run() {
    let parts: Vec<Part> = (0..6)
        .map(|i| part(&format!("p{i}"), &["hourly", "daily"], &[]))
        .collect();
    let done = installed(&parts);
    let plan = cron(&parts, &done, &BTreeMap::new(), NOW, 0);
    assert_eq!(plan.send.len(), MAX_DISPATCHES_PER_RUN as usize);
    assert_eq!(plan.advanced.len(), 4, "two events each, eight in all");
    // Scheduled posts' events sent first this run take their share of the cap.
    assert_eq!(cron(&parts, &done, &BTreeMap::new(), NOW, 3).send.len(), 4);
    let (hour, day) = hour_and_day(NOW);
    let slots: BTreeMap<String, Slot> = plan
        .advanced
        .iter()
        .map(|&i| {
            let s = Slot {
                hourly_at: hour,
                daily_at: day,
                ..Slot::default()
            };
            (parts[i].name.clone(), s)
        })
        .collect();
    let next = cron(&parts, &done, &slots, NOW + 600_000, 0);
    let names: Vec<_> = next
        .send
        .iter()
        .map(|s| parts[s.part].name.as_str())
        .collect();
    assert_eq!(names, ["p4", "p4", "p5", "p5"]);
}

#[test]
fn install_retries_wait_their_backoff_and_are_capped() {
    let parts: Vec<Part> = (0..4).map(|i| part(&format!("p{i}"), &[], &[])).collect();
    let failing = Slot {
        install_failures: 1,
        install_next_at: NOW,
        ..Slot::default()
    };
    let slots: BTreeMap<String, Slot> = parts.iter().map(|p| (p.name.clone(), failing)).collect();
    assert_eq!(cron(&parts, &BTreeMap::new(), &slots, NOW, 0).send.len(), 2);
    assert!(
        cron(&parts, &BTreeMap::new(), &slots, NOW - 1, 0)
            .send
            .is_empty()
    );
}

#[test]
fn backoff_steps_and_log_lines() {
    let (one, logged) = after_install(Slot::default(), false, NOW);
    assert_eq!(
        (one.install_failures, one.install_next_at),
        (1, NOW + INSTALL_BACKOFF_MS[0])
    );
    assert!(logged, "the first failure of a streak is logged");
    let (two, logged) = after_install(one, false, NOW);
    assert_eq!(two.install_next_at, NOW + INSTALL_BACKOFF_MS[1]);
    assert!(!logged, "a retry is not");
    let (three, _) = after_install(two, false, NOW);
    let (four, _) = after_install(three, false, NOW);
    assert_eq!(
        four.install_next_at,
        NOW + INSTALL_BACKOFF_MS[2],
        "the last step repeats"
    );
    let (ok, logged) = after_install(four, true, NOW);
    assert_eq!((ok.install_failures, ok.install_next_at), (0, 0));
    assert!(logged, "the success that ends a streak is logged");
    assert!(!after_install(Slot::default(), true, NOW).1);
}

#[test]
fn comment_events_need_the_permission() {
    let parts = [
        part("reads", &["comment.approved"], &["comments.read"]),
        part("blind", &["comment.approved"], &[]),
    ];
    let done = installed(&parts);
    let to: Vec<_> = on_save(&parts, &done, EventKind::CommentApproved)
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(to, ["reads"]);
    assert!(on_save(&parts, &BTreeMap::new(), EventKind::CommentApproved).is_empty());
}

#[test]
fn event_ids_are_stable_per_event() {
    let a = event_id("x", &EventBody::Hourly, NOW);
    assert_eq!(a, event_id("x", &EventBody::Hourly, NOW + 60_000));
    assert_ne!(a, event_id("x", &EventBody::Hourly, NOW + 3_600_000));
    assert!(a.starts_with("hourly:x:"));
}
