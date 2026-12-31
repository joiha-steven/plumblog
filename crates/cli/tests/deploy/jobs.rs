//! `blog deploy` and the plugin Worker `<name>-jobs` (#723, part A): a blog set up before it
//! existed gets its D1 and a runtime-only Worker before the blog's new version, which binds it
//! as `JOBS`; a plugin Worker that exists is never uploaded again (it may carry parts).

use super::{P, V2, WORKERS, active, body_json, calls, code, deploy, load, metadata, ok, set_up};
use crate::fake_cf::{CpuLimits, Failure, Fake};
use plumblog_cli::migrations;
use plumblog_cli::state;
use plumblog_cli::text::Code;
use serde_json::{Value, json};

const PLUGIN_WORKER_PATH: &str = "/accounts/acc1/workers/scripts/plumblog-jobs";
const D1: &str = "/accounts/acc1/d1/database";

/// A blog as `blog setup` made it before the plugin Worker: no jobs D1 or Worker, no tag on
/// the blog Worker (`tags`: the owner's own, kept), and no `jobs_d1` in the folder.
pub(super) fn one_worker_blog(tags: &[&str]) -> (Fake, crate::TempDir, std::path::PathBuf) {
    let (fake, dir, bundle) = set_up(&migrations::bundled());
    {
        let mut st = fake.state();
        st.scripts.remove("plumblog-jobs");
        st.d1.retain(|d| d["name"] != "plumblog-jobs");
        st.scripts.get_mut("plumblog").unwrap().tags = tags.iter().map(|t| (*t).into()).collect();
    }
    state::update(&dir.0, &[], |s| s.jobs_d1 = None).unwrap();
    assert!(state::load(&dir.0).unwrap().unwrap().jobs_d1.is_none());
    (fake, dir, bundle)
}

fn writes(fake: &Fake, skip: usize) -> Vec<String> {
    calls(&fake.requests(), skip)
        .into_iter()
        .filter(|c| !c.starts_with("GET ") && !c.contains("/assets/upload"))
        .collect()
}

#[test]
fn a_one_worker_blog_gets_the_plugin_worker_first_then_a_version_that_binds_it() {
    let (fake, dir, bundle) = one_worker_blog(&["mine"]);
    // A paid account takes the upload's CPU limit, so no second upload for that.
    fake.state().cpu_limits = CpuLimits::Paid;
    let region = load(&dir).region;
    let skip = fake.requests().len();
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    // The region this folder records (where setup made the blog's stores) is not rewritten.
    assert_eq!(load(&dir).region, region);
    assert_eq!(
        writes(&fake, skip),
        [
            // The markers of `embeds` and `lightbox`, on by default (migrations 0051, 0055).
            "PUT /accounts/acc1/r2/buckets/plumblog-media/objects/plugins/on/embeds".to_string(),
            "PUT /accounts/acc1/r2/buckets/plumblog-media/objects/plugins/on/lightbox".to_string(),
            format!("POST {D1}"),
            format!("PUT {PLUGIN_WORKER_PATH}"),
            format!("POST {PLUGIN_WORKER_PATH}/subdomain"),
            format!("PATCH {WORKERS}/script-settings"),
            format!("POST {WORKERS}/assets-upload-session"),
            format!("POST {WORKERS}/versions"),
            format!("POST {WORKERS}/deployments"),
            format!("PUT {WORKERS}/schedules"),
        ]
    );
    let reqs = fake.requests();
    let find = |m: &str, p: &str| reqs[skip..].iter().find(|r| r.method == m && r.path == p);
    assert_eq!(
        body_json(find("POST", D1).unwrap()),
        // Where the blog's database is (the fake puts it in WNAM).
        json!({"name": "plumblog-jobs", "primary_location_hint": "wnam"})
    );
    assert_eq!(
        body_json(find("POST", &format!("{PLUGIN_WORKER_PATH}/subdomain")).unwrap()),
        json!({"enabled": false})
    );
    // The owner's tag stays next to the blog's.
    assert_eq!(
        body_json(find("PATCH", &format!("{WORKERS}/script-settings")).unwrap()),
        json!({"tags": ["mine", "plumblog:plumblog"]})
    );
    for line in [
        "D1 database plumblog-jobs: created",
        "Background Worker plumblog-jobs: created",
        "Background Worker plumblog-jobs: its workers.dev address is off.",
    ] {
        assert!(r.out.contains(line), "{line}\n{}", r.out);
    }
    let saved = load(&dir).jobs_d1.unwrap();
    let st = fake.state();
    let id = st.d1.iter().find(|d| d["name"] == "plumblog-jobs").unwrap()["uuid"].clone();
    assert_eq!(Value::from(saved.id.clone()), id);
    let jobs = &st.scripts["plumblog-jobs"];
    assert_eq!(jobs.uploads, 1);
    assert_eq!(jobs.tags, ["plumblog:plumblog"]);
    assert!(!jobs.workers_dev);
    let v = st
        .versions
        .iter()
        .find(|v| v.id == jobs.versions[0])
        .unwrap();
    assert_eq!(v.modules, ["index.mjs", "runtime.mjs"]);
    assert_eq!(
        v.metadata["bindings"],
        json!([{"type": "d1", "name": "DB", "id": saved.id}])
    );
    drop(st);
    let bindings = metadata(&fake, V2)["bindings"].clone();
    assert!(
        bindings
            .as_array()
            .unwrap()
            .contains(&json!({"type": "service", "name": "JOBS", "service": "plumblog-jobs"})),
        "{bindings}"
    );
    assert_eq!(active(&fake), V2);
}

#[test]
fn a_second_deploy_creates_nothing_and_leaves_the_plugin_worker_alone() {
    let (fake, dir, bundle) = one_worker_blog(&[]);
    ok(&deploy(&fake, &dir, &bundle));
    let saved = load(&dir).jobs_d1;
    let skip = fake.requests().len();
    let r = deploy(&fake, &dir, &bundle);
    ok(&r);
    // Only the kept line: no D1 line, no switch-off line.
    let kept = "Background Worker plumblog-jobs: already there, left as it is";
    assert!(r.out.contains(kept), "{}", r.out);
    assert!(!r.out.contains("D1 database plumblog-jobs"), "{}", r.out);
    assert!(!r.out.contains("workers.dev address is off"), "{}", r.out);
    let w = writes(&fake, skip);
    assert!(
        !w.iter().any(|c| c.contains("/d1/database")
            || c.contains(PLUGIN_WORKER_PATH)
            || c.contains("script-settings")),
        "{w:?}"
    );
    let st = fake.state();
    assert_eq!(
        st.d1
            .iter()
            .filter(|d| d["name"] == "plumblog-jobs")
            .count(),
        1
    );
    assert_eq!(st.scripts["plumblog-jobs"].uploads, 1);
    drop(st);
    assert_eq!(load(&dir).jobs_d1, saved);
}

/// The plugin Worker cannot be made: nothing of the blog changes, the old version serves, and
/// the next deploy makes it and finishes.
#[test]
fn a_failed_plugin_worker_upload_stops_before_the_blog_version() {
    let (fake, dir, bundle) = one_worker_blog(&[]);
    fake.fail_on(&format!("PUT {PLUGIN_WORKER_PATH}"), Failure::Status(500));
    let skip = fake.requests().len();
    let r = deploy(&fake, &dir, &bundle);
    assert_eq!(code(&r), Code::HttpFailed, "{}", r.out);
    assert!(
        !writes(&fake, skip)
            .iter()
            .any(|c| c.starts_with(&format!("POST {WORKERS}"))),
        "no version uploaded"
    );
    assert_eq!(active(&fake), P);
    ok(&deploy(&fake, &dir, &bundle));
    assert_eq!(fake.state().scripts["plumblog-jobs"].uploads, 1);
}

/// Made, but its address was not turned off: the next deploy turns it off without uploading
/// the Worker again.
#[test]
fn a_failed_switch_off_is_finished_by_the_next_deploy_without_a_new_upload() {
    let (fake, dir, bundle) = one_worker_blog(&[]);
    fake.fail_on(
        &format!("POST {PLUGIN_WORKER_PATH}/subdomain"),
        Failure::Status(500),
    );
    assert_eq!(code(&deploy(&fake, &dir, &bundle)), Code::HttpFailed);
    assert_eq!(active(&fake), P);
    // As Cloudflare may serve a new script on workers.dev until told otherwise.
    fake.state()
        .scripts
        .get_mut("plumblog-jobs")
        .unwrap()
        .workers_dev = true;
    ok(&deploy(&fake, &dir, &bundle));
    let st = fake.state();
    assert_eq!(st.scripts["plumblog-jobs"].uploads, 1);
    assert!(!st.scripts["plumblog-jobs"].workers_dev);
}

/// The tag is not needed for the binding: a failed read or write of it warns and the deploy
/// goes on with `JOBS`.
#[test]
fn a_failed_tag_warns_and_the_deploy_goes_on() {
    // The read gets a 400: the client retries a GET that answers 5xx, so a single 500 would
    // be retried away.
    for (pattern, status) in [
        (format!("GET {WORKERS}/settings$"), 400),
        (format!("PATCH {WORKERS}/script-settings"), 500),
    ] {
        let (fake, dir, bundle) = one_worker_blog(&[]);
        // The deploy reads the settings at its start too: the last such request is the tag's.
        let nth = {
            let (like, dir, bundle) = one_worker_blog(&[]);
            ok(&deploy(&like, &dir, &bundle));
            let last = |r: &crate::fake_cf::Recorded| {
                format!("{} {}$", r.method, r.path).contains(&pattern)
            };
            like.requests().iter().rposition(last).unwrap() + 1
        };
        fake.fail(nth, Failure::Status(status));
        let r = deploy(&fake, &dir, &bundle);
        ok(&r);
        assert!(
            r.out
                .contains("Could not tag Worker plumblog with plumblog:plumblog; the blog works"),
            "{pattern}\n{}",
            r.out
        );
        assert_eq!(active(&fake), V2, "{pattern}");
        let bindings = metadata(&fake, V2)["bindings"].clone();
        assert!(
            bindings
                .as_array()
                .unwrap()
                .contains(&json!({"type": "service", "name": "JOBS", "service": "plumblog-jobs"})),
            "{pattern} {bindings}"
        );
        assert!(
            fake.state().scripts["plumblog"].tags.is_empty(),
            "{pattern}"
        );
    }
}

/// The metadata of the plugin Worker's one upload in this run.
fn jobs_upload_metadata(fake: &Fake) -> Value {
    let st = fake.state();
    let jobs = &st.scripts["plumblog-jobs"];
    assert_eq!(jobs.uploads, 1);
    st.versions
        .iter()
        .find(|v| v.id == jobs.versions[0])
        .unwrap()
        .metadata
        .clone()
}

#[test]
fn in_anonymity_mode_the_plugin_worker_is_uploaded_with_its_logs_already_off() {
    let (fake, dir, bundle) = one_worker_blog(&[]);
    super::anonymity::mode_on(&fake);
    ok(&deploy(&fake, &dir, &bundle));
    let m = jobs_upload_metadata(&fake);
    assert_eq!(m["logpush"], json!(false), "{m}");
    assert_eq!(m["observability"]["enabled"], json!(false), "{m}");
    assert_eq!(m["observability"]["logs"]["enabled"], json!(false), "{m}");
    // The settings edit after it is kept: it also covers a plugin Worker that already existed.
    let patched = fake
        .requests()
        .iter()
        .any(|q| q.method == "PATCH" && q.path.ends_with("/scripts/plumblog-jobs/script-settings"));
    assert!(patched);

    let (fake, dir, bundle) = one_worker_blog(&[]);
    ok(&deploy(&fake, &dir, &bundle));
    let m = jobs_upload_metadata(&fake);
    assert!(
        m.get("logpush").is_none() && m.get("observability").is_none(),
        "{m}"
    );
}
