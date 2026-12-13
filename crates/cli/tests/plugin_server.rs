//! `blog plugin check` on a plugin with a server part: one finding for each thing wrong in its
//! `[server]` table, and none for a sound one.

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
    std::fs::write(
        dir.join("plugin.toml"),
        format!("{toml}\n[server]\n{table}"),
    )
    .unwrap();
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

/// The server findings of `table`, as an English author reads them.
fn said(table: &str) -> Vec<String> {
    let dir = plugin(table);
    let files = DirFiles::read(&dir).unwrap();
    let findings = check_plugin(&files, "hello");
    let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    findings
        .into_iter()
        .filter(|f| f.level == Level::Error)
        .map(|f| {
            assert_eq!(f.kind, Kind::PluginServer, "{f:?}");
            f.render(&Text::new("en"))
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
