//! The wire shapes are the contract: each test pins the exact JSON (or TOML) a type reads and
//! writes, so a change that would break deployed plugins fails here first.

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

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
events = ["daily", "post.published", "comment.created"]
permissions = ["posts.read", "comments.read"]
hosts = ["bsky.social", "mastodon.social"]
"#;

#[test]
fn full_server_table_reads_and_is_sound() {
    let m = manifest(FULL).unwrap();
    assert_eq!(
        m,
        ServerManifest {
            entry: "server/index.mjs".into(),
            api: ServerApi { min: 1, max: 1 },
            plan: PluginPlan::Paid,
            events: vec![
                EventKind::Daily,
                EventKind::PostPublished,
                EventKind::CommentCreated
            ],
            permissions: vec![ServerPermission::PostsRead, ServerPermission::CommentsRead],
            hosts: vec!["bsky.social".into(), "mastodon.social".into()],
        }
    );
    assert_eq!(m.problems(), []);
    assert!(m.wants(EventKind::Install) && m.wants(EventKind::Uninstall));
    assert!(m.wants(EventKind::Daily) && !m.wants(EventKind::Hourly));
    // The admin and the plugin Worker read the manifest as JSON (the Worker loads no TOML).
    let back: ServerManifest = serde_json::from_value(serde_json::to_value(&m).unwrap()).unwrap();
    assert_eq!(back, m);
}

#[test]
fn smallest_server_table_defaults_to_free_and_nothing_granted() {
    let m = manifest("[server]\nentry = \"server/a.mjs\"\napi = { min = 1, max = 1 }\n").unwrap();
    assert_eq!(m.plan, PluginPlan::Free);
    assert!(m.events.is_empty() && m.permissions.is_empty() && m.hosts.is_empty());
    assert_eq!(m.problems(), []);
}

#[test]
fn unknown_fields_events_and_permissions_are_refused() {
    let base = "[server]\nentry = \"server/a.mjs\"\napi = { min = 1, max = 1 }\n";
    for extra in [
        "cron = \"* * * * *\"",
        "events = [\"post.deleted\"]",
        "permissions = [\"settings.write\"]",
        "plan = \"enterprise\"",
    ] {
        assert!(manifest(&format!("{base}{extra}\n")).is_err(), "{extra}");
    }
    assert!(
        manifest("[server]\nentry = \"server/a.mjs\"\napi = { min = 1, max = 1, at = 2 }\n")
            .is_err()
    );
}

#[test]
fn problems_name_each_fault() {
    let mut m = manifest(FULL).unwrap();
    m.entry = "server/../x.mjs".into();
    m.api = ServerApi { min: 2, max: 1 };
    m.events = vec![EventKind::Install, EventKind::Daily, EventKind::Daily];
    m.permissions = vec![ServerPermission::PostsRead, ServerPermission::PostsRead];
    m.hosts = (0..17).map(|i| format!("h{i}.example")).collect();
    assert_eq!(
        m.problems(),
        [
            ServerProblem::Entry,
            ServerProblem::ApiRange,
            ServerProblem::EventAlwaysSent(EventKind::Install),
            ServerProblem::EventTwice(EventKind::Daily),
            ServerProblem::PermissionTwice(ServerPermission::PostsRead),
            ServerProblem::HostsTooMany,
        ]
    );
    m = manifest(FULL).unwrap();
    m.api = ServerApi { min: 2, max: 3 };
    assert_eq!(m.problems(), [ServerProblem::ApiUnsupported]);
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
fn table_prefix_is_per_plugin_name() {
    assert_eq!(table_prefix("social-responses"), "p_social_responses_");
    assert_eq!(table_prefix("stats"), "p_stats_");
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
                "comment.created",
                Some(
                    json!({"comment": {"id": 3, "post_id": 7, "approved": false, "created_at": 5}}),
                ),
            ),
            EventBody::CommentCreated {
                comment: CommentRef {
                    id: 3,
                    post_id: 7,
                    approved: false,
                    created_at: 5,
                },
            },
        ),
    ];
    for (value, body) in cases {
        let kind = body.kind();
        round_trip(&value, &event(body));
        assert_eq!(serde_json::to_value(kind).unwrap(), value["kind"]);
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
fn no_event_names_a_reader() {
    // The payload types hold no field that could identify a reader or commenter.
    let (pj, _) = post();
    let all = [
        pj,
        json!({"id": 3, "post_id": 7, "approved": true, "created_at": 5}),
    ];
    for v in all {
        for key in v.as_object().unwrap().keys() {
            assert!(
                !["ip", "email", "author", "user_agent", "country", "name"].contains(&key.as_str()),
                "{key}"
            );
        }
    }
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
    assert!(
        serde_json::from_value::<ApiRequest>(json!({"op": "posts.list", "status": "draft"}))
            .is_err()
    );
    assert!(serde_json::from_value::<ApiRequest>(json!({"op": "settings.get"})).is_err());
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
    round_trip(
        &json!({"api": 1, "plugins": [{"name": "social-responses", "version": "0.1.0"}]}),
        &RuntimeInfo {
            api: 1,
            plugins: vec![BundledPlugin {
                name: "social-responses".into(),
                version: "0.1.0".into(),
            }],
        },
    );
}
