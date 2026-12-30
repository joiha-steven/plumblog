//! `blog plugin check` on a plugin with a server part: one finding for each thing wrong in its
//! `[server]` table or `server/` folder, and none for a sound one.

use plumblog_cli::text::Text;
use plumblog_cli::theme::check::check_plugin;
use plumblog_cli::theme::files::DirFiles;
use plumblog_cli::theme::finding::{Kind, Level};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const SOUND: &str = r#"entry = "server/jobs.mjs"
api = { min = 1, max = 1 }
events = ["daily", "post.published"]
permissions = ["posts.read"]
hosts = ["api.example.com"]
"#;

/// The `hello` fixture plugin with a server file and `table` as its `[server]`.
fn plugin(table: &str) -> PathBuf {
    plugin_toml(|toml| format!("{toml}\n[server]\n{table}"))
}

/// The same folder with a `plugin.toml` that `edit` makes of the fixture's.
fn plugin_toml(edit: impl FnOnce(&str) -> String) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir()
        .join(format!(
            "plumblog-server-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ))
        .join("hello");
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../render/tests/fixtures/plugins/hello");
    copy_dir(&from, &dir);
    std::fs::create_dir_all(dir.join("server")).unwrap();
    std::fs::write(dir.join("server/jobs.mjs"), "export default {};\n").unwrap();
    let toml = std::fs::read_to_string(dir.join("plugin.toml")).unwrap();
    std::fs::write(dir.join("plugin.toml"), edit(&toml)).unwrap();
    dir
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}

/// The error findings of the folder `dir`, which is removed.
fn errors(dir: &Path) -> Vec<(Kind, String)> {
    let files = DirFiles::read(dir).unwrap();
    let findings = check_plugin(&files, "hello");
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    findings
        .into_iter()
        .filter(|f| f.level == Level::Error)
        .map(|f| (f.kind, f.render(&Text::new("en"))))
        .collect()
}

/// The server findings of `table`, as an English author reads them.
fn said(table: &str) -> Vec<String> {
    errors(&plugin(table))
        .into_iter()
        .map(|(kind, said)| {
            assert_eq!(kind, Kind::PluginServer, "{said}");
            said
        })
        .collect()
}

#[test]
fn a_sound_server_part_has_no_findings() {
    assert_eq!(said(SOUND), Vec::<String>::new());
}

#[test]
fn each_server_problem_is_a_finding() {
    let hosts: Vec<String> = (0..17).map(|n| format!("\"h{n}.example.com\"")).collect();
    let many = format!("hosts = [{}]", hosts.join(", "));
    let cases = [
        (
            "server/jobs.mjs",
            "jobs.js",
            "lowercase .mjs path under server/",
        ),
        (
            "server/jobs.mjs",
            "server/gone.mjs",
            "server/gone.mjs is missing",
        ),
        ("min = 1, max = 1", "min = 2, max = 1", "min not above max"),
        (
            "min = 1, max = 1",
            "min = 7, max = 8",
            "it runs on server API 7 to 8",
        ),
        ("hosts = [\"api.example.com\"]", &many, "17 outside hosts"),
        (
            "api.example.com",
            "https://api.example.com",
            "must be a bare lowercase name",
        ),
        (
            "api.example.com",
            "*.example.com",
            "must be a bare lowercase name",
        ),
        ("api.example.com", "localhost", "needs at least one dot"),
        ("api.example.com", "10.0.0.1", "looks like an IP address"),
        (
            "\"api.example.com\"",
            "\"a.example\", \"a.example\"",
            "is listed twice",
        ),
        (
            "\"post.published\"",
            "\"comment.approved\"",
            "needs the permission \"comments.read\"",
        ),
        ("hosts = ", "colour = 1\nhosts = ", "unknown key \"colour\""),
        (
            "\"post.published\"",
            "\"post.deleted\"",
            "unknown event \"post.deleted\"",
        ),
        (
            "\"posts.read\"",
            "\"posts.write\"",
            "unknown permission \"posts.write\"",
        ),
        ("\"post.published\"", "\"install\"", "is always sent"),
        (
            "\"post.published\"",
            "\"daily\"",
            "the event \"daily\" is listed twice",
        ),
        (
            "\"posts.read\"",
            "\"posts.read\", \"posts.read\"",
            "the permission \"posts.read\" is listed twice",
        ),
    ];
    for (from, to, sentence) in cases {
        assert!(SOUND.contains(from), "{from}");
        let got = said(&SOUND.replacen(from, to, 1));
        assert!(
            got.iter().any(|s| s.contains(sentence)),
            "{to}: wanted {sentence:?}, got {got:?}"
        );
    }
}

/// The sound plugin with `name` written under its folder.
fn with_file(name: &str, source: &str) -> Vec<(Kind, String)> {
    let dir = plugin(SOUND);
    let path = dir.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, source).unwrap();
    errors(&dir)
}

#[test]
fn modules_that_stay_under_server_have_no_findings() {
    let source = r#"import { a } from "../jobs.mjs";
export * from "./b.mjs";
const c = () => import("cloudflare:workers");
"#;
    let dir = plugin(SOUND);
    std::fs::create_dir_all(dir.join("server/lib")).unwrap();
    std::fs::write(dir.join("server/lib/a.mjs"), source).unwrap();
    std::fs::write(dir.join("server/lib/b.mjs"), "import \"node:buffer\";\n").unwrap();
    assert_eq!(errors(&dir), Vec::new());
}

#[test]
fn an_import_the_plugin_worker_will_not_have_is_refused() {
    for spec in [
        "https://example.com/x.mjs",
        "data:text/javascript,export default 1",
        "./nope.mjs",
    ] {
        let got = with_file("server/b.mjs", &format!("import \"{spec}\";\n"));
        assert_eq!(got.len(), 1, "{spec}: {got:?}");
        assert_eq!(got[0].0, Kind::PluginServerImport, "{spec}");
        assert!(got[0].1.contains(spec), "{got:?}");
    }
}

#[test]
fn a_module_too_big_for_the_loader_still_has_its_imports_read() {
    let filler = "//\n".repeat(2 * 1024 * 1024);
    let got = with_file("server/b.mjs", &format!("import \"../x.mjs\";\n{filler}"));
    assert!(
        got.iter().any(|(k, _)| *k == Kind::PluginServerImport),
        "{got:?}"
    );
}

#[test]
fn a_file_that_is_not_a_lowercase_module_is_refused() {
    for name in ["server/helper.js", "server/Feed.mjs", "server/README.md"] {
        let got = with_file(name, "export default {};\n");
        assert_eq!(got.len(), 1, "{name}: {got:?}");
        assert_eq!(got[0].0, Kind::PluginServerFile, "{name}");
        let sentence = format!("{name} cannot be in server/");
        assert!(got[0].1.contains(&sentence), "{got:?}");
    }
}

#[test]
fn an_import_leaving_server_is_refused() {
    for source in [
        "import a from \"../assets/a.mjs\";\n",
        "export * from '../../x.mjs';\n",
        "await import(\"./lib/../../partials/x.mjs\");\n",
    ] {
        let got = with_file("server/b.mjs", source);
        assert_eq!(got.len(), 1, "{source}: {got:?}");
        assert_eq!(got[0].0, Kind::PluginServerImport, "{source}");
        assert!(got[0].1.contains("server/b.mjs:1:"), "{got:?}");
        assert!(got[0].1.contains("will not have"), "{got:?}");
    }
    let got = with_file("server/b.mjs", "const m = (n) => import(n);\n");
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].0, Kind::PluginServerImportComputed);
}

/// A `[server]` table the reader refuses is said in the owner's language, at the line of the
/// key that is wrong (of `[server]` when one is left out), never as the parser wrote it (#861).
#[test]
fn an_unreadable_server_table_names_the_line_in_the_owners_language() {
    // The table, the line of plugin.toml to point at, the key named.
    let cases = [
        ("entry = \"server/jobs.mjs\"\napi = 1\n", "api = 1", "api"),
        (
            "entry = \"server/jobs.mjs\"\napi = { min = 1, max = 1 }\nplan = \"team\"\n",
            "plan = ",
            "plan",
        ),
        ("api = { min = 1, max = 1 }\n", "[server]", "entry"),
    ];
    for (table, at, key) in cases {
        for (lang, not) in [("en", "\u{0}"), ("vi", "The server part")] {
            let dir = plugin(table);
            let toml = std::fs::read_to_string(dir.join("plugin.toml")).unwrap();
            let line = 1 + toml.lines().position(|l| l.starts_with(at)).unwrap();
            let files = DirFiles::read(&dir).unwrap();
            let _ = std::fs::remove_dir_all(dir.parent().unwrap());
            let said: Vec<String> = check_plugin(&files, "hello")
                .iter()
                .filter(|f| f.kind == Kind::PluginServer)
                .map(|f| f.render(&Text::new(lang)))
                .collect();
            let [said] = said.as_slice() else {
                panic!("{table}: {said:?}");
            };
            assert!(said.contains(&format!("plugin.toml:{line}: ")), "{said}");
            assert!(said.contains(&format!("\"{key}\"")), "{said}");
            for parser in ["missing field", "invalid type", "unknown variant", not] {
                assert!(!said.contains(parser), "{lang}: {said}");
            }
        }
    }
}

/// `server = "x"` is no table at all: said in the owner's words, at its own line.
#[test]
fn a_server_that_is_not_a_table_is_said_so_at_its_line() {
    let dir = plugin_toml(|toml| format!("server = \"x\"\n{toml}"));
    let files = DirFiles::read(&dir).unwrap();
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    let said: Vec<String> = check_plugin(&files, "hello")
        .iter()
        .filter(|f| f.kind == Kind::PluginServer)
        .map(|f| f.render(&Text::new("en")))
        .collect();
    let [said] = said.as_slice() else {
        panic!("{said:?}");
    };
    assert!(said.contains("plugin.toml:1: "), "{said}");
    assert!(said.contains("must be a table"), "{said}");
}
