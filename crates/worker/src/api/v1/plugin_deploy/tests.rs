use super::*;

/// A plugin `name` with `server` as its `[server]` table (JSON) and a browser script.
fn load(name: &str, server: &str) -> Plugin {
    let manifest = format!(r#"{{"name":"{name}","version":"1.2.0","js":["assets/a.js"]{server}}}"#);
    let mut files = vec![("plugin.toml.json", manifest.as_str()), ("assets/a.js", "")];
    // Server files without a `[server]` table are refused as foreign.
    if !server.is_empty() {
        files.push(("server/index.mjs", "export default async () => {};"));
        files.push(("server/lib/x.mjs", "export const x = 1;"));
    }
    match Plugin::load(name, &files.as_slice(), "/p") {
        Ok(p) => p,
        Err(e) => panic!("{}", e.detail),
    }
}

fn files() -> Vec<(String, String)> {
    [
        ("plugin.toml.json", "{}"),
        ("assets/a.js", ""),
        ("server/index.mjs", "export default async () => {};"),
        ("server/lib/x.mjs", "export const x = 1;"),
    ]
    .map(|(p, t)| (p.to_owned(), t.to_owned()))
    .to_vec()
}

const SOUND: &str =
    r#","server":{"entry":"server/index.mjs","api":{"min":1,"max":1},"hosts":["example.com"]}"#;
const TOO_NEW: &str = r#","server":{"entry":"server/index.mjs","api":{"min":9,"max":9}}"#;

/// A sound part goes with its `server/` files only; a part whose `api` this core does not
/// speak is left out with the reason; a plugin without `[server]` adds nothing.
#[test]
fn parts_take_server_files_and_skip_what_this_core_cannot_run() {
    let mut parts = Parts::default();
    parts.add(&load("good", SOUND), files());
    parts.add(&load("later", TOO_NEW), files());
    parts.add(&load("browser-only", ""), files());
    assert_eq!(parts.ready.len(), 1);
    let p = &parts.ready[0];
    assert_eq!((p.name.as_str(), p.version.as_str()), ("good", "1.2.0"));
    assert_eq!(p.entry, "server/index.mjs");
    assert_eq!(p.hosts, ["example.com"]);
    let paths: Vec<&str> = p.files.iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(paths, ["server/index.mjs", "server/lib/x.mjs"]);
    let skipped = Skipped {
        name: "later".into(),
        reason: "plugin.server_api".into(),
    };
    assert_eq!(parts.skipped, [skipped]);
}

/// Only switched-on plugins reach the upload, skipped ones included.
#[test]
fn only_switched_on_parts_are_kept() {
    let mut parts = Parts::default();
    parts.add(&load("good", SOUND), files());
    parts.add(&load("off", SOUND), files());
    parts.add(&load("later", TOO_NEW), files());
    let parts = parts.only(|n| n != "off");
    let names: Vec<&str> = parts.ready.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["good"]);
    assert_eq!(parts.skipped.len(), 1);
    assert_eq!(parts.clone().only(|_| false), Parts::default());
}

/// No bundled plugin has a server part yet; each one still loads here.
#[test]
fn bundled_plugins_have_no_server_part_yet() {
    let parts = bundled_parts();
    assert!(
        parts.ready.is_empty() && parts.skipped.is_empty(),
        "{parts:?}"
    );
}

/// The module's codes outside the six (a bug, `rollback_first`) become a Cloudflare error.
#[test]
fn errors_carry_the_updaters_codes_only() {
    for c in CODES {
        assert_eq!(code_of(c.as_str()), *c);
    }
    for raw in [
        "internal",
        "update.rollback_first",
        "update.state_unreadable",
        "nonsense",
    ] {
        assert_eq!(code_of(raw), ErrorCode::UpdateCloudflareError, "{raw}");
    }
    let e: Error = JobsError {
        code: ErrorCode::UpdateRunBusy,
        detail: "x".into(),
        done: Vec::new(),
    }
    .into();
    assert_eq!(e.code, ErrorCode::UpdateRunBusy);
    assert_eq!(e.extra, None, "only a partial carries `done`");
}

#[test]
fn the_token_never_stays_in_a_detail() {
    let tok = "cfut_secret_token_value_123456".to_owned();
    let out = scrub(
        &format!("HTTP 500: bad {tok} and {tok}"),
        std::slice::from_ref(&tok),
    );
    assert!(!out.contains(&tok) && out.contains("[token]"), "{out}");
}

/// A part goes to the module in the shape of `plugin-worker/fixtures/modules.json`'s `parts`.
#[test]
fn parts_are_handed_over_in_the_fixtures_shape() {
    let raw = include_str!("../../../../../../plugin-worker/fixtures/modules.json");
    let fixture: Value = serde_json::from_str(raw).unwrap();
    let want = &fixture["parts"][1];
    let files = want["files"].as_array().unwrap();
    let part = ServerPart {
        name: want["name"].as_str().unwrap().to_owned(),
        version: want["version"].as_str().unwrap().to_owned(),
        entry: want["entry"].as_str().unwrap().to_owned(),
        hosts: Vec::new(),
        files: files
            .iter()
            .map(|f| {
                (
                    f["path"].as_str().unwrap().to_owned(),
                    f["content"].as_str().unwrap().to_owned(),
                )
            })
            .collect(),
    };
    assert_eq!(&part_json(&part), want);
}

#[test]
fn the_answer_reads_into_jobs_deployed() {
    let body: Value = serde_json::from_str(
        r#"{"parts":[{"name":"a","version":"1.0.0"}],"skipped":[{"name":"b","reason":"plugin.bundle_entry:b"}],"created":true}"#,
    )
    .unwrap();
    let here = vec![Skipped {
        name: "c".into(),
        reason: "plugin.server_api".into(),
    }];
    let done = deployed(&body, here).unwrap();
    assert_eq!(
        done.parts,
        [DeployedPart {
            name: "a".into(),
            version: "1.0.0".into()
        }]
    );
    let reasons: Vec<&str> = done.skipped.iter().map(|s| s.reason.as_str()).collect();
    assert_eq!(reasons, ["plugin.server_api", "plugin.bundle_entry:b"]);
    assert!(done.created);
    assert!(deployed(&Value::Null, Vec::new()).is_none());
}

/// The route's answer has exactly the props of shape `plugin_jobs_deploy` and its items'.
#[test]
fn the_route_answer_matches_its_shape() {
    use plumblog_model::shape::{all_props, shape};
    let names = |s: &str| -> Vec<&str> {
        all_props(shape(s).expect("shape"))
            .iter()
            .map(|p| p.name)
            .collect()
    };
    let keys = |v: &Value| -> Vec<String> {
        let mut k: Vec<String> = v.as_object().expect("object").keys().cloned().collect();
        k.sort();
        k
    };
    let sorted = |mut v: Vec<&str>| {
        v.sort_unstable();
        v.into_iter().map(str::to_owned).collect::<Vec<_>>()
    };
    let done = JobsDeployed {
        parts: vec![DeployedPart {
            name: "a".into(),
            version: "1.0.0".into(),
        }],
        skipped: vec![Skipped {
            name: "b".into(),
            reason: "plugin.server_api".into(),
        }],
        created: false,
    };
    let out = answer(&done);
    assert_eq!(keys(&out), sorted(names("plugin_jobs_deploy")));
    assert_eq!(keys(&out["parts"][0]), sorted(names("plugin_jobs_part")));
    assert_eq!(
        keys(&out["skipped"][0]),
        sorted(names("plugin_jobs_skipped"))
    );
    assert_eq!(out["parts"][0]["version"], "1.0.0");
    assert_eq!(out["skipped"][0]["reason"], "plugin.server_api");
    assert_eq!(out["created"], false);
}

/// The JS twins name the same test point, and the runtime is the repo's file.
#[test]
fn constants_match_the_js() {
    assert!(RUNTIME_SOURCE.contains("export function entrypoint"));
    let modules = crate::lazy_js::MODULES.iter().find(|(m, _)| *m == "jobs");
    assert!(
        modules.is_some_and(|(_, b)| b.contains(&PLUGIN_WORKER_BINDING)
            && !b.contains(&crate::cf_token::UPDATE_SECRET)
            && !b.contains(&crate::cf_token::TOKEN_SECRET)),
        "the module calls JOBS and never gets the remembered token: Rust hands over the one it chose"
    );
}

/// `known` names an installed package by its plugin name, as `info()` names a part.
#[test]
fn an_installed_package_is_known_by_its_plugin_name() {
    assert_eq!(package_name("alice/bsky-replies"), "bsky-replies");
    assert_eq!(package_name("bare"), "bare");
}

/// A list as long as the read's cap may be cut short: a kept package missing from it would
/// look removed and lose its tables, so the deploy refuses instead.
#[test]
fn a_list_at_the_read_cap_refuses() {
    use plumblog_model::package_store::PackageKind;
    let row = |id: &str| {
        let r = (
            id.to_owned(),
            "1.0.0".to_owned(),
            "h".to_owned(),
            "installed".to_owned(),
        );
        (PackageKind::Plugin, r)
    };
    let few = vec![row("alice/bsky-replies"), row("bob/notes")];
    let names = known_from(&few).expect("a short list reads");
    assert!(names.iter().any(|n| n == "bsky-replies") && names.iter().any(|n| n == "notes"));
    let full: Vec<_> = (0..crate::d1::INSTALLED_MAX)
        .map(|i| row(&format!("a/p{i}")))
        .collect();
    let err = known_from(&full).expect_err("a list at the cap refuses");
    assert!(err.contains("cut short"), "{err}");
    assert!(known_from(&full[1..]).is_ok(), "one under the cap reads");
}

/// A failure after a Cloudflare write keeps its own code, so the admin never says "nothing
/// changed" for it.
#[test]
fn a_partial_deploy_keeps_its_code() {
    assert_eq!(code_of("update.partial"), ErrorCode::UpdatePartial);
}

/// A partial answers `{"error":"update.partial","done":[...]}`: the steps that ran, ids only;
/// a URL, a token or anything not shaped as a step id is left out.
#[test]
fn a_partial_answer_names_what_was_done() {
    let tok = "cfut_secret_token_value_123456".to_owned();
    let raw = serde_json::json!([
        "d1_created",
        "uninstalled:old-one",
        "worker_uploaded",
        "https://api.cloudflare.com/x",
        format!("leak:{tok}"),
        "",
        7,
    ]);
    let done = done_from(&raw, std::slice::from_ref(&tok));
    assert_eq!(
        done,
        ["d1_created", "uninstalled:old-one", "worker_uploaded"]
    );
    assert!(done_from(&Value::Null, &[]).is_empty(), "no list: none");
    let e: Error = JobsError {
        code: ErrorCode::UpdatePartial,
        detail: "done=d1_created failed=cloudflare_error: PUT".into(),
        done,
    }
    .into();
    let reply = crate::api::error_reply(&e);
    let want = r#"{"error":"update.partial","done":["d1_created","uninstalled:old-one","worker_uploaded"]}"#;
    assert_eq!(reply.body.as_deref(), Some(want));
}

/// Only an admin session may fall back to the remembered Cloudflare token; an API token (the
/// `blog` CLI, or a leaked one) must paste its own.
#[test]
fn only_a_session_or_the_scheduled_run_may_use_the_remembered_token() {
    use plumblog_model::{Role, TokenScope, UserId};
    let user = plumblog_store::User {
        id: UserId(1),
        login: "olga".into(),
        slug: "olga".into(),
        display_name: "Olga".into(),
        bio: String::new(),
        role: Role::Owner,
        password_hash: None,
        disabled_at: None,
        created_at: 1,
        updated_at: 2,
    };
    let session = Principal::Session {
        user: user.clone(),
        token_hash: "h".into(),
        demo: false,
    };
    let token = Principal::Token {
        user,
        token_id: 1,
        name: "cli".into(),
        scope: TokenScope::Owner,
    };
    assert_eq!(Remembered::for_principal(&session), Remembered::Allowed);
    assert_eq!(Remembered::for_principal(&token), Remembered::Refused);
    // The scheduled run has no token of its own: it redeploys with the stored one (#892).
    assert_eq!(
        Remembered::for_principal(&Principal::Auto),
        Remembered::Allowed
    );
    let anonymous = Principal::Anonymous { stale_hash: None };
    assert_eq!(Remembered::for_principal(&anonymous), Remembered::Refused);
}

/// An installed plugin that does not load is left out by name with `plugin.load_failed`, so
/// the owner sees it; switched off, it is not listed.
#[test]
fn an_unloadable_plugin_is_skipped_with_a_reason() {
    let unloaded = |name: &str| crate::plugin_package::Unloaded {
        name: name.into(),
        package: format!("steven/{name}@1.0.0#0101010101010101"),
        detail: "no plugin.toml".into(),
    };
    let mut parts = Parts::default();
    parts.add(&load("good", SOUND), files());
    parts.unloadable(&[unloaded("broken"), unloaded("off")]);
    let parts = parts.only(|n| n != "off");
    assert_eq!(parts.ready.len(), 1);
    let skipped = Skipped {
        name: "broken".into(),
        reason: "plugin.load_failed".into(),
    };
    assert_eq!(parts.skipped, [skipped]);
}

fn ready<F: Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    match f.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(v) => v,
        std::task::Poll::Pending => panic!("pending"),
    }
}

/// A deploy call that never answered gives the lease back; an answer (ok or `error`) does not,
/// since the module's `deployJobs` drops it itself.
#[test]
fn only_a_call_that_never_answered_gives_the_lease_back() {
    let err = || JobsError {
        code: ErrorCode::UpdateCloudflareError,
        detail: "jobs module: isolate gone".into(),
        done: Vec::new(),
    };
    let given = std::cell::Cell::new(0);
    let hand_back = || async { given.set(given.get() + 1) };
    let out: Result<(), _> = ready(released(Err(Failed::Call(err())), hand_back()));
    assert_eq!(out, Err(err()));
    assert_eq!(
        given.get(),
        1,
        "the lease goes back when the call itself failed"
    );
    let out: Result<(), _> = ready(released(Err(Failed::Answer(err())), hand_back()));
    assert_eq!(out, Err(err()));
    assert_eq!(ready(released(Ok(7), hand_back())), Ok(7));
    assert_eq!(given.get(), 1, "an answer never gives the lease back twice");
}
