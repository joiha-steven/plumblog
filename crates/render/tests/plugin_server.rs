//! A plugin's `[server]` table from outside: each thing wrong in it has its own code, and a
//! sound part is a package like any other.

use plumblog_render::{Plugin, package_problems};

/// A plugin with one browser script and `server` as its `[server]` table (JSON).
fn load(server: &str) -> Plugin {
    let manifest = format!(r#"{{"name":"demo","version":"1.0.0","js":["assets/a.js"]{server}}}"#);
    let files = [
        ("plugin.toml.json", manifest.as_str()),
        ("assets/a.js", ""),
        ("server/index.mjs", "export default {}"),
    ];
    match Plugin::load("demo", &files.as_slice(), "/p") {
        Ok(p) => p,
        Err(e) => panic!("{}", e.detail),
    }
}

const SOUND: &str = r#","server":{"entry":"server/index.mjs","api":{"min":1,"max":1},"events":["daily"],"hosts":["example.com"]}"#;

/// Every `ServerProblem`, a bad host and a missing entry file has its own code.
#[test]
fn each_problem_has_a_code() {
    let table = |rest: &str| {
        format!(r#","server":{{"entry":"server/index.mjs","api":{{"min":1,"max":1}}{rest}}}"#)
    };
    let many: Vec<String> = (0..17).map(|i| format!(r#""h{i}.example.com""#)).collect();
    for (server, code) in [
        (
            r#","server":{"entry":"x.js","api":{"min":1,"max":1}}"#.to_owned(),
            "server.entry",
        ),
        (
            r#","server":{"entry":"server/index.mjs","api":{"min":2,"max":1}}"#.to_owned(),
            "server.api_range",
        ),
        (
            r#","server":{"entry":"server/index.mjs","api":{"min":9,"max":9}}"#.to_owned(),
            "server.api_unsupported",
        ),
        (
            r#","server":{"entry":"server/gone.mjs","api":{"min":1,"max":1}}"#.to_owned(),
            "file.missing",
        ),
        (
            table(&format!(r#","hosts":[{}]"#, many.join(","))),
            "hosts.too_many",
        ),
        (table(r#","hosts":["Example.com"]"#), "host.not_bare"),
        (table(r#","hosts":["a.example","a.example"]"#), "host.twice"),
        (
            table(r#","events":["comment.approved"]"#),
            "server.event_needs_permission",
        ),
        (table(r#","later":1"#), "server.unknown_key"),
        (table(r#","events":["weekly"]"#), "server.unknown_event"),
        (
            table(r#","permissions":["users.read"]"#),
            "server.unknown_permission",
        ),
        (
            table(r#","events":["install"]"#),
            "server.event_always_sent",
        ),
        (
            table(r#","events":["daily","daily"]"#),
            "server.event_twice",
        ),
        (
            table(r#","permissions":["posts.read","posts.read"]"#),
            "server.permission_twice",
        ),
    ] {
        let codes: Vec<&str> = load(&server)
            .server_problems()
            .iter()
            .map(|p| p.kind.code())
            .collect();
        assert_eq!(codes, [code], "{server}");
    }
    assert!(load(SOUND).server_problems().is_empty());
}

#[test]
fn a_server_part_installs_as_a_package() {
    let files = [
        (
            "plugin.toml.json",
            r#"{"name":"demo","version":"1.0.0","server":{"entry":"server/index.mjs","api":{"min":1,"max":1},"hosts":["example.com"]}}"#,
        ),
        (
            "server/index.mjs",
            "export default { u: 'https://example.com/x' }",
        ),
    ];
    let f = files.as_slice();
    let p = Plugin::load("demo", &f, "/p").expect("loads");
    // Server code is not browser code: its hosts are `[server] hosts`, not `[capabilities]`.
    assert!(package_problems(&p, &f, &[]).is_empty());
}
