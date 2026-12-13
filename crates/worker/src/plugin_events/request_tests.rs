use plumblog_model::plugin_server::ApiRequest;
use serde_json::{Value, json};

use super::parse;

/// The hand reader answers every call as the model's serde reader does.
#[test]
fn answers_as_the_model_reader() {
    let calls: Vec<Value> = vec![
        json!({}),
        json!([]),
        json!("posts.list"),
        json!({"op": 1}),
        json!({"op": "posts.delete"}),
        json!({"op": "posts.list"}),
        json!({"op": "posts.list", "extra": true}),
        json!({"op": "posts.list", "cursor": "c", "limit": 5, "updated_since": -3}),
        json!({"op": "posts.list", "cursor": null, "limit": null, "updated_since": null}),
        json!({"op": "posts.list", "cursor": 4}),
        json!({"op": "posts.list", "limit": -1}),
        json!({"op": "posts.list", "limit": 4_294_967_296_u64}),
        json!({"op": "posts.list", "limit": 2.5}),
        json!({"op": "posts.list", "updated_since": 18_446_744_073_709_551_615_u64}),
        json!({"op": "posts.list", "updated_since": "1"}),
        json!({"op": "posts.get"}),
        json!({"op": "posts.get", "id": 7}),
        json!({"op": "posts.get", "id": null}),
        json!({"op": "posts.get", "id": "7"}),
        json!({"op": "posts.get", "id": 1.5}),
        json!({"op": "comments.list", "post_id": 3}),
        json!({"op": "comments.list", "post_id": 3, "cursor": "x", "limit": 50}),
        json!({"op": "comments.list"}),
        json!({"op": "results.put", "key": "site", "value": {"n": 1}}),
        json!({"op": "results.put", "key": "post:9", "value": null}),
        json!({"op": "results.put", "key": "site"}),
        json!({"op": "results.put", "key": "page:1", "value": 1}),
        json!({"op": "results.put", "key": 3, "value": 1}),
        json!({"op": "results.put", "value": 1}),
        json!({"op": "results.delete", "key": "post:1"}),
        json!({"op": "results.delete", "key": "post:x"}),
        json!({"op": "results.delete"}),
        json!({"op": "log", "level": "warn", "code": "a.b"}),
        json!({"op": "log", "level": "info", "code": "a", "detail": "d"}),
        json!({"op": "log", "level": "error", "code": "a", "detail": null}),
        json!({"op": "log", "level": "debug", "code": "a"}),
        json!({"op": "log", "level": "warn"}),
        json!({"op": "log", "code": "a"}),
        json!({"op": "log", "level": "warn", "code": 1}),
    ];
    for c in calls {
        assert_eq!(parse(c.clone()), ApiRequest::parse(c.clone()), "{c}");
    }
}
