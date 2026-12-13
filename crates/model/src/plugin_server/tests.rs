//! The wire shapes are the contract: each test pins the exact JSON (or TOML) a type reads and
//! writes, so a change that would break deployed plugins fails here first.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::manifest::entry_ok;
use super::*;

/// `value` reads as `want` and `want` writes back as `value`.
fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(
    value: &Value,
    want: &T,
) {
    let read: T = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(&read, want);
    assert_eq!(&serde_json::to_value(want).unwrap(), value);
}

fn manifest(src: &str) -> Result<ServerManifest, toml::de::Error> {
    #[derive(serde::Deserialize)]
    struct File {
        server: ServerManifest,
    }
    toml::from_str::<File>(src).map(|f| f.server)
}

const FULL: &str = r#"
[server]
entry = "server/index.mjs"
api = { min = 1, max = 1 }
plan = "paid"
events = ["daily", "post.published", "comment.approved"]
permissions = ["posts.read", "comments.read"]
hosts = ["bsky.social", "mastodon.social"]
"#;

const BASE: &str = "[server]\nentry = \"server/a.mjs\"\napi = { min = 1, max = 1 }\n";

#[test]
fn full_server_table_reads_and_is_sound() {
    let m = manifest(FULL).unwrap();
    assert_eq!(m.entry, "server/index.mjs");
    assert_eq!(m.api, ServerApi { min: 1, max: 1 });
    assert_eq!(m.plan, PluginPlan::Paid);
    assert_eq!(
        m.events(),
        [
            EventKind::Daily,
            EventKind::PostPublished,
            EventKind::CommentApproved
        ]
    );
    assert_eq!(
        m.permissions(),
        [ServerPermission::PostsRead, ServerPermission::CommentsRead]
    );
    assert_eq!(m.hosts, ["bsky.social", "mastodon.social"]);
    assert_eq!(m.problems(), []);
    assert_eq!(m.speaks(), Some(SERVER_API));
    assert!(m.wants(EventKind::Install) && m.wants(EventKind::Uninstall));
    assert!(m.wants(EventKind::Daily) && m.wants(EventKind::CommentApproved));
    assert!(!m.wants(EventKind::Hourly));
    // The admin and the plugin Worker read the manifest as JSON (the Worker loads no TOML).
    let back: ServerManifest = serde_json::from_value(serde_json::to_value(&m).unwrap()).unwrap();
    assert_eq!(back, m);
}

#[test]
fn smallest_server_table_defaults_to_free_and_nothing_granted() {
    let m = manifest(BASE).unwrap();
    assert_eq!(m.plan, PluginPlan::Free);
    assert!(m.events().is_empty() && m.permissions().is_empty() && m.hosts.is_empty());
    assert_eq!(m.problems(), []);
}

#[test]
fn names_from_a_newer_core_are_reported_never_a_read_error() {
    let m = manifest(&format!(
        "{BASE}events = [\"daily\", \"post.deleted\"]\npermissions = [\"media.read\"]\nqueue = true\n"
    ))
    .unwrap();
    assert_eq!(m.events(), [EventKind::Daily]);
    assert!(m.permissions().is_empty());
    let problems = m.problems();
    assert_eq!(
        problems,
        [
            ServerProblem::UnknownEvent("post.deleted".into()),
            ServerProblem::UnknownPermission("media.read".into()),
            ServerProblem::UnknownKey("queue".into()),
        ]
    );
    // The part still runs: none of these is fatal.
    assert!(problems.iter().all(|p| !p.fatal()));
    // A key kept as unknown survives the JSON copy the Worker loads.
    let back: ServerManifest = serde_json::from_value(serde_json::to_value(&m).unwrap()).unwrap();
    assert_eq!(back, m);
}

#[test]
fn what_cannot_be_read_safely_fails_the_server_table() {
    // An unknown plan could need more than the account has; a missing api or entry has no meaning.
    assert!(manifest(&format!("{BASE}plan = \"enterprise\"\n")).is_err());
    assert!(manifest("[server]\nentry = \"server/a.mjs\"\n").is_err());
    assert!(manifest("[server]\napi = { min = 1, max = 1 }\n").is_err());
}

#[test]
fn problems_name_each_fault_and_which_stop_the_part() {
    let mut m = manifest(FULL).unwrap();
    m.entry = "server/../x.mjs".into();
    m.api = ServerApi { min: 2, max: 1 };
    m.hosts = (0..17).map(|i| format!("h{i}.example")).collect();
    m.events = ["install", "daily", "daily", "comment.approved"]
        .map(String::from)
        .to_vec();
    m.permissions = ["posts.read", "posts.read"].map(String::from).to_vec();
    let problems = m.problems();
    assert_eq!(
        problems,
        [
            ServerProblem::Entry,
            ServerProblem::ApiRange,
            ServerProblem::HostsTooMany,
            ServerProblem::EventAlwaysSent(EventKind::Install),
            ServerProblem::EventTwice(EventKind::Daily),
            ServerProblem::EventNeedsPermission(EventKind::CommentApproved),
            ServerProblem::PermissionTwice(ServerPermission::PostsRead),
        ]
    );
    let fatal: Vec<bool> = problems.iter().map(ServerProblem::fatal).collect();
    assert_eq!(fatal, [true, true, true, false, false, true, false]);
    // Without the permission the event is never sent, whatever the list says.
    assert!(!m.wants(EventKind::CommentApproved));
}

#[test]
fn the_blog_speaks_the_highest_number_both_know() {
    let speaks = |min, max| {
        let mut m = manifest(BASE).unwrap();
        m.api = ServerApi { min, max };
        (m.speaks(), m.problems())
    };
    assert_eq!(speaks(1, 1), (Some(1), vec![]));
    // A part written for a later contract that still accepts this one is spoken to in this one.
    assert_eq!(speaks(1, 3), (Some(SERVER_API), vec![]));
    assert_eq!(speaks(2, 3), (None, vec![ServerProblem::ApiUnsupported]));
    assert_eq!(speaks(0, 1), (None, vec![ServerProblem::ApiRange]));
    const { assert!(SERVER_API_MIN >= 1 && SERVER_API_MIN <= SERVER_API) };
}

#[test]
fn entry_stays_a_module_under_server() {
    for ok in ["server/index.mjs", "server/lib/run-1.mjs"] {
        assert!(entry_ok(ok), "{ok}");
    }
    for bad in [
        "index.mjs",
        "server/.mjs",
        "server/lib/.mjs",
        "server/a.js",
        "server//a.mjs",
        "server/./a.mjs",
        "server/../a.mjs",
        "server/A.mjs",
        "/server/a.mjs",
        "server/a b.mjs",
    ] {
        assert!(!entry_ok(bad), "{bad}");
    }
}

#[test]
fn table_prefixes_never_start_one_another() {
    assert_eq!(table_prefix("a"), "p1_a_");
    assert_eq!(table_prefix("a-b"), "p3_a_b_");
    assert_eq!(table_prefix("social-responses"), "p16_social_responses_");
    // Pairs whose naive `p_<name>_` prefixes nest or collide.
    let names = [
        "a", "a-b", "a--b", "a-b-c", "ab", "a1", "a-1", "a-b1", "b", "a-bc",
    ];
    for x in names {
        for y in names {
            if x != y {
                let (px, py) = (table_prefix(x), table_prefix(y));
                assert!(!py.starts_with(&px), "{x} would drop {y}'s tables");
                assert!(!format!("{py}posts").starts_with(&px), "{x} / {y}");
            }
        }
    }
}

#[test]
fn result_keys_are_site_or_one_post() {
    round_trip(&json!("site"), &ResultKey::Site);
    round_trip(&json!("post:42"), &ResultKey::Post(42));
    for bad in [
        "",
        "post:",
        "post:042",
        "post:-1",
        "post:x",
        "posts:1",
        "Site",
        "post:99999999999999999999",
    ] {
        assert!(
            serde_json::from_value::<ResultKey>(json!(bad)).is_err(),
            "{bad}"
        );
    }
}

fn post() -> (Value, PostRef) {
    (
        json!({"id": 7, "slug": "hello", "url": "https://blog.example/hello/", "title": "Hello",
               "published_at": 1_765_000_000_000_i64, "updated_at": 1_765_000_100_000_i64,
               "tags": ["notes"]}),
        PostRef {
            id: 7,
            slug: "hello".into(),
            url: "https://blog.example/hello/".into(),
            title: "Hello".into(),
            published_at: 1_765_000_000_000,
            updated_at: 1_765_000_100_000,
            tags: vec!["notes".into()],
        },
    )
}

fn comment() -> CommentRef {
    CommentRef {
        id: 3,
        post_id: 7,
        created_at: 5,
    }
}

fn event(body: EventBody) -> Event {
    Event {
        v: SERVER_API,
        id: "e1".into(),
        plugin: "social-responses".into(),
        at: 1_765_000_200_000,
        site: SiteRef {
            url: "https://blog.example".into(),
            lang: "en".into(),
        },
        body,
    }
}

fn envelope(kind: &str, data: Option<Value>) -> Value {
    let mut v = json!({"v": 1, "id": "e1", "plugin": "social-responses", "at": 1_765_000_200_000_i64,
                       "site": {"url": "https://blog.example", "lang": "en"}, "kind": kind});
    if let Some(d) = data {
        v["data"] = d;
    }
    v
}

#[test]
fn every_event_kind_has_its_pinned_shape() {
    let (pj, p) = post();
    let cases = [
        (
            envelope("install", Some(json!({"version": "1.2.0"}))),
            EventBody::Install {
                version: "1.2.0".into(),
            },
        ),
        (envelope("uninstall", None), EventBody::Uninstall),
        (envelope("hourly", None), EventBody::Hourly),
        (envelope("daily", None), EventBody::Daily),
        (
            envelope("post.published", Some(json!({"post": pj}))),
            EventBody::PostPublished { post: p.clone() },
        ),
        (
            envelope("post.updated", Some(json!({"post": pj}))),
            EventBody::PostUpdated { post: p },
        ),
        (
            envelope(
                "comment.approved",
                Some(json!({"comment": {"id": 3, "post_id": 7, "created_at": 5}})),
            ),
            EventBody::CommentApproved { comment: comment() },
        ),
    ];
    for (value, body) in cases {
        let kind = body.kind();
        round_trip(&value, &event(body));
        assert_eq!(serde_json::to_value(kind).unwrap(), value["kind"]);
        assert_eq!(EventKind::parse(kind.as_str()), Some(kind));
    }
}

#[test]
fn events_ignore_fields_a_later_core_adds() {
    let mut v = envelope("daily", None);
    v["trace"] = json!("x");
    assert_eq!(
        serde_json::from_value::<Event>(v).unwrap(),
        event(EventBody::Daily)
    );
}

#[test]
fn no_event_payload_names_a_reader() {
    // Every field the real payload types write: none could name, reach or locate a person.
    let fields = |v: Value| -> Vec<String> { v.as_object().unwrap().keys().cloned().collect() };
    assert_eq!(
        fields(serde_json::to_value(post().1).unwrap()),
        [
            "id",
            "published_at",
            "slug",
            "tags",
            "title",
            "updated_at",
            "url"
        ]
    );
    assert_eq!(
        fields(serde_json::to_value(comment()).unwrap()),
        ["created_at", "id", "post_id"]
    );
    assert_eq!(
        fields(serde_json::to_value(event(EventBody::Daily).site).unwrap()),
        ["lang", "url"]
    );
}

#[test]
fn api_requests_have_their_pinned_shape() {
    let cases = [
        (
            json!({"op": "posts.list"}),
            ApiRequest::PostsList {
                cursor: None,
                limit: None,
                updated_since: None,
            },
        ),
        (
            json!({"op": "posts.list", "cursor": "c", "limit": 10, "updated_since": 9}),
            ApiRequest::PostsList {
                cursor: Some("c".into()),
                limit: Some(10),
                updated_since: Some(9),
            },
        ),
        (
            json!({"op": "posts.get", "id": 7}),
            ApiRequest::PostsGet { id: 7 },
        ),
        (
            json!({"op": "comments.list", "post_id": 7}),
            ApiRequest::CommentsList {
                post_id: 7,
                cursor: None,
                limit: None,
            },
        ),
        (
            json!({"op": "results.put", "key": "post:7", "value": {"likes": 3}}),
            ApiRequest::ResultsPut {
                key: ResultKey::Post(7),
                value: json!({"likes": 3}),
            },
        ),
        (
            json!({"op": "results.delete", "key": "site"}),
            ApiRequest::ResultsDelete {
                key: ResultKey::Site,
            },
        ),
        (
            json!({"op": "log", "level": "warn", "code": "fetch.slow", "detail": "bsky 4 s"}),
            ApiRequest::Log {
                level: LogLevel::Warn,
                code: "fetch.slow".into(),
                detail: Some("bsky 4 s".into()),
            },
        ),
    ];
    for (value, req) in cases {
        round_trip(&value, &req);
    }
}

#[test]
fn api_requests_from_a_newer_plugin_ignore_new_fields_and_name_new_ops() {
    let read: ApiRequest =
        serde_json::from_value(json!({"op": "posts.get", "id": 7, "with": "toc"})).unwrap();
    assert_eq!(read, ApiRequest::PostsGet { id: 7 });
    // The blog answers an op it cannot read with this code.
    assert!(serde_json::from_value::<ApiRequest>(json!({"op": "media.list"})).is_err());
    assert_eq!(ApiErrorCode::Unsupported.as_str(), "plugin.unsupported");
}

#[test]
fn only_reads_of_blog_data_need_a_permission() {
    let list = ApiRequest::PostsList {
        cursor: None,
        limit: None,
        updated_since: None,
    };
    assert_eq!(list.needs(), Some(ServerPermission::PostsRead));
    assert_eq!(
        ApiRequest::PostsGet { id: 1 }.needs(),
        Some(ServerPermission::PostsRead)
    );
    let comments = ApiRequest::CommentsList {
        post_id: 1,
        cursor: None,
        limit: None,
    };
    assert_eq!(comments.needs(), Some(ServerPermission::CommentsRead));
    assert_eq!(
        ApiRequest::ResultsDelete {
            key: ResultKey::Site
        }
        .needs(),
        None
    );
}

#[test]
fn api_responses_have_their_pinned_shape() {
    let (pj, p) = post();
    let mut with_md = pj.clone();
    with_md["result"] = json!("post");
    with_md["markdown"] = json!("# Hello");
    let cases = [
        (
            json!({"result": "posts", "posts": [pj.clone()], "next": "n"}),
            ApiResponse::Posts {
                posts: vec![p.clone()],
                next: Some("n".into()),
            },
        ),
        (
            json!({"result": "posts", "posts": []}),
            ApiResponse::Posts {
                posts: vec![],
                next: None,
            },
        ),
        (
            with_md,
            ApiResponse::Post(Post {
                post: p,
                markdown: "# Hello".into(),
            }),
        ),
        (
            json!({"result": "comments", "comments": [{"id": 3, "post_id": 7, "author": "Ann", "html": "<p>Hi</p>", "created_at": 5, "parent_id": 2}]}),
            ApiResponse::Comments {
                comments: vec![Comment {
                    id: 3,
                    post_id: 7,
                    author: "Ann".into(),
                    html: "<p>Hi</p>".into(),
                    created_at: 5,
                    parent_id: Some(2),
                }],
                next: None,
            },
        ),
        (json!({"result": "done"}), ApiResponse::Done),
        (
            json!({"result": "error", "code": "plugin.permission_denied"}),
            ApiResponse::Error(ApiError {
                code: ApiErrorCode::PermissionDenied,
                detail: None,
            }),
        ),
    ];
    for (value, resp) in cases {
        round_trip(&value, &resp);
    }
}

#[test]
fn error_codes_write_as_their_names() {
    for code in [
        ApiErrorCode::PermissionDenied,
        ApiErrorCode::NotFound,
        ApiErrorCode::BadRequest,
        ApiErrorCode::TooLarge,
        ApiErrorCode::OverBudget,
        ApiErrorCode::Unavailable,
        ApiErrorCode::Unsupported,
    ] {
        assert_eq!(serde_json::to_value(code).unwrap(), json!(code.as_str()));
    }
}

#[test]
fn dispatch_reports_and_runtime_info_have_their_pinned_shape() {
    round_trip(
        &json!({"outcome": "ok", "fetches": 2, "calls": 3}),
        &DispatchReport {
            outcome: DispatchOutcome::Ok,
            fetches: 2,
            calls: 3,
            code: None,
        },
    );
    round_trip(
        &json!({"outcome": "not_bundled", "fetches": 0, "calls": 0, "code": "plugin.not_bundled"}),
        &DispatchReport {
            outcome: DispatchOutcome::NotBundled,
            fetches: 0,
            calls: 0,
            code: Some("plugin.not_bundled".into()),
        },
    );
    let bundled = |installed: Option<&str>| BundledPlugin {
        name: "social-responses".into(),
        version: "0.1.0".into(),
        installed: installed.map(String::from),
    };
    round_trip(
        &json!({"api": 1, "plugins": [{"name": "social-responses", "version": "0.1.0", "installed": "0.1.0"},
                                      {"name": "social-responses", "version": "0.1.0"}]}),
        &RuntimeInfo {
            api: 1,
            plugins: vec![bundled(Some("0.1.0")), bundled(None)],
            stale: vec![],
        },
    );
}

#[test]
fn install_retries_are_bounded() {
    const { assert!(MAX_INSTALL_RETRIES_PER_RUN < MAX_DISPATCHES_PER_RUN) };
    assert!(INSTALL_BACKOFF_MS.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn an_unknown_op_is_unsupported_and_a_bad_known_op_is_bad_request() {
    assert_eq!(
        ApiRequest::parse(json!({"op": "media.list"})),
        Err(ApiErrorCode::Unsupported)
    );
    assert_eq!(
        ApiRequest::parse(json!({"id": 1})),
        Err(ApiErrorCode::Unsupported)
    );
    assert_eq!(
        ApiRequest::parse(json!({"op": "posts.get"})),
        Err(ApiErrorCode::BadRequest)
    );
    assert_eq!(
        ApiRequest::parse(json!({"op": "posts.get", "id": 3, "later": true})),
        Ok(ApiRequest::PostsGet { id: 3 })
    );
    for op in KNOWN_OPS {
        assert_ne!(
            ApiRequest::parse(json!({"op": op})),
            Err(ApiErrorCode::Unsupported),
            "{op}"
        );
    }
}

#[test]
fn runtime_info_names_stale_parts_and_an_older_runtime_reads_as_none() {
    round_trip(
        &json!({"api": 1, "plugins": [], "stale": [{"name": "gone", "installed": "0.3.0"}]}),
        &RuntimeInfo {
            api: 1,
            plugins: vec![],
            stale: vec![StalePlugin {
                name: "gone".into(),
                installed: "0.3.0".into(),
            }],
        },
    );
    let old: RuntimeInfo = serde_json::from_value(json!({"api": 1, "plugins": []})).unwrap();
    assert!(old.stale.is_empty());
}
