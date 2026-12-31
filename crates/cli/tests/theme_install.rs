//! `blog theme install | use | installed` against a small fake of the site's package routes:
//! the order of calls, the retry on `package.incomplete`, no call at all after a failed check,
//! and the plain messages for a refused token and for no answer.

use plumblog_auth::base64url;
use plumblog_cli::setup::Failure;
use plumblog_cli::state::{self, SiteState};
use plumblog_cli::text::{Code, Text};
use plumblog_cli::theme::install::{Env, InstallArgs, UseArgs, install_to, installed_to, use_to};
use plumblog_cli::theme::{self, store};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

fn en() -> Text {
    Text::new("en")
}

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!(
            "plumblog-install-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Debug)]
struct Call {
    method: String,
    path: String,
    bearer: bool,
    body: Vec<u8>,
}

type Answer = Box<dyn FnMut(usize, &Call) -> (u16, String) + Send>;

struct Fake {
    base: String,
    calls: Arc<Mutex<Vec<Call>>>,
    /// The most file uploads the fake held open at once.
    peak: Arc<AtomicUsize>,
}

/// Each file upload is held this long (zero: answered at once), to see uploads overlap.
#[derive(Clone, Copy)]
struct Hold(std::time::Duration);

impl Fake {
    fn start(answer: Answer) -> Self {
        Self::start_holding(answer, Hold(std::time::Duration::ZERO))
    }

    fn start_holding(answer: Answer, hold: Hold) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (shared, answer) = (Arc::clone(&calls), Arc::new(Mutex::new(answer)));
        let peak = Arc::new(AtomicUsize::new(0));
        let open = Arc::new(AtomicUsize::new(0));
        let (p, o) = (Arc::clone(&peak), open);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (shared, answer) = (Arc::clone(&shared), Arc::clone(&answer));
                let upload_state = (Arc::clone(&o), Arc::clone(&p), hold);
                thread::spawn(move || serve(&stream, &shared, &answer, &upload_state));
            }
        });
        Self { base, calls, peak }
    }

    /// The steps of an install: the reads of the packages and plugin lists before them are left
    /// out (`listed_calls` has them).
    fn calls(&self) -> Vec<Call> {
        self.listed_calls()
            .into_iter()
            .filter(|c| c.method != "GET")
            .collect()
    }

    fn listed_calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap().clone()
    }

    fn shape(&self) -> Vec<String> {
        self.calls()
            .iter()
            .map(|c| {
                let p = c.path.strip_prefix("/api/v1/packages/").unwrap();
                let p = if p.starts_with("blobs/") { "blobs" } else { p };
                format!("{} {p}", c.method)
            })
            .collect()
    }
}

/// A site that never answers: it takes each connection and drops it. The port stays bound for the
/// life of the test. (Binding a port and freeing it to get "nobody listens" lets a parallel test's
/// `Fake` take the same number, and this test's calls then land in that other fake.)
fn no_answer() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || for _ in listener.incoming() {});
    base
}

fn serve(
    stream: &TcpStream,
    calls: &Mutex<Vec<Call>>,
    answer: &Mutex<Answer>,
    (open, peak, hold): &(Arc<AtomicUsize>, Arc<AtomicUsize>, Hold),
) {
    let mut reader = BufReader::new(stream);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let mut parts = line.split_whitespace();
        let (method, path) = (
            parts.next().unwrap().to_string(),
            parts.next().unwrap().to_string(),
        );
        let (mut len, mut bearer) = (0, false);
        loop {
            let mut h = String::new();
            reader.read_line(&mut h).unwrap();
            let h = h.trim_end().to_ascii_lowercase();
            if h.is_empty() {
                break;
            }
            if let Some(v) = h.strip_prefix("content-length:") {
                len = v.trim().parse().unwrap();
            }
            bearer |= h.starts_with("authorization: bearer plb_");
        }
        let mut body = vec![0; len];
        reader.read_exact(&mut body).unwrap();
        let call = Call {
            method,
            path,
            bearer,
            body,
        };
        let n = {
            let mut all = calls.lock().unwrap();
            all.push(call.clone());
            all.len() - 1
        };
        if call.path.contains("/blobs/") {
            let now = open.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(now, Ordering::SeqCst);
            thread::sleep(hold.0);
            open.fetch_sub(1, Ordering::SeqCst);
        }
        let (status, text) = (answer.lock().unwrap())(n, &call);
        let text = if status == 204 { String::new() } else { text };
        let out = format!(
            "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{text}",
            text.len()
        );
        if (&*stream).write_all(out.as_bytes()).is_err() {
            return;
        }
    }
}

const ROW: &str = r#"{"kind":"theme","id":"x/y","version":"1.0.0","hash":"h","status":"installed","installed_at":1}"#;

/// Blobs 204, install 201, switch 200, list: the happy answers.
fn happy() -> Answer {
    Box::new(|_, c| match (c.method.as_str(), c.path.as_str()) {
        ("PUT", p) if p.contains("/blobs/") => (204, String::new()),
        ("POST", _) => (201, ROW.to_string()),
        ("PUT", _) => (200, r#"{"packages":[]}"#.to_string()),
        _ => (
            200,
            format!(
                r#"{{"theme_api":{{"min":2,"max":3}},"packages":[{ROW},{}]}}"#,
                ROW.replace("1.0.0", "1.1.0").replace("installed", "active")
            ),
        ),
    })
}

/// A site that lists its packages and refuses every change.
fn refusing(status: u16, answer: &'static str) -> Answer {
    let mut lists = happy();
    Box::new(move |n, c| match c.method.as_str() {
        "GET" => lists(n, c),
        _ => (status, answer.to_string()),
    })
}

fn token() -> String {
    format!("plb_{}", base64url::encode(&[7u8; 32]))
}

/// A site folder whose state holds `base` as the origin, and a fresh theme folder in it.
fn setup(base: &str) -> (Temp, PathBuf) {
    let t = Temp::new();
    let st = SiteState {
        origin: Some(base.to_string()),
        ..SiteState::default()
    };
    state::save(&t.0, &st, &[]).unwrap();
    let dir = t.0.join("paper");
    theme::new(&en(), &dir, None).unwrap();
    (t, dir)
}

fn env(base: &str) -> Env {
    Env {
        token: Some(token()),
        base: Some(base.to_string()),
    }
}

fn install(site: &Path, e: &Env, dir: &Path, no_activate: bool) -> (Result<(), Failure>, String) {
    let mut out = Vec::new();
    let a = InstallArgs {
        dir: dir.to_path_buf(),
        no_activate,
        yes: true,
    };
    let r = install_to(&en(), site, e, &a, None, &mut out);
    (r, String::from_utf8(out).unwrap())
}

fn post_body(f: &Fake) -> serde_json::Value {
    let c = f.calls().into_iter().find(|c| c.method == "POST").unwrap();
    serde_json::from_slice(&c.body).unwrap()
}

#[test]
fn installs_files_then_document_then_switches() {
    let f = Fake::start(happy());
    let (t, dir) = setup(&f.base);
    let (r, out) = install(&t.0, &env(&f.base), &dir, false);
    r.unwrap_or_else(|e| panic!("{}", e.message));
    let shape = f.shape();
    let n = shape.iter().filter(|s| *s == "PUT blobs").count();
    assert!(n > 0, "the default theme has files: {shape:?}");
    let mut want = vec!["PUT blobs"; n];
    want.extend(["POST themes", "PUT themes/active"]);
    assert_eq!(shape, want);
    assert!(f.calls().iter().all(|c| c.bearer));
    // Each file goes to the path named by its own SHA-256.
    for c in f.calls().iter().filter(|c| c.path.contains("/blobs/")) {
        let sha = c.path.rsplit('/').next().unwrap();
        assert_eq!(store::sha256_hex(&c.body), sha);
    }
    let doc = post_body(&f);
    assert!(doc["id"].as_str().unwrap().contains('/'), "{doc}");
    assert!(doc["files"]["theme.toml.json"].is_string());
    let active: serde_json::Value =
        serde_json::from_slice(&f.calls().last().unwrap().body).unwrap();
    assert_eq!(active["id"], doc["id"]);
    assert_eq!(active["version"], doc["version"]);
    assert!(out.contains("Uploading"), "{out}");
    assert!(out.contains("Installed "), "{out}");
    assert!(out.contains("Now active"), "{out}");
}

#[test]
fn no_activate_stops_after_the_install() {
    let f = Fake::start(happy());
    let (t, dir) = setup(&f.base);
    let (r, out) = install(&t.0, &env(&f.base), &dir, true);
    r.unwrap_or_else(|e| panic!("{}", e.message));
    assert_eq!(f.shape().last().unwrap(), "POST themes");
    assert!(out.contains("blog theme use"), "{out}");
    assert!(!out.contains("Now active"), "{out}");
}

#[test]
fn incomplete_answer_uploads_the_missing_file_and_posts_once_more() {
    // Uploads run side by side, so the file the fake names is the first it answered, which is not
    // always the first it logged: the test reads the name from the fake, not from the log.
    let named = Arc::new(Mutex::new(String::new()));
    let seen = Arc::clone(&named);
    let mut posts = 0;
    let mut ok = happy();
    let f = Fake::start(Box::new(move |n, c| {
        let mut first = seen.lock().unwrap();
        if c.method == "PUT" && first.is_empty() {
            *first = c.path.rsplit('/').next().unwrap().to_string();
        }
        let first = first.clone();
        if c.method == "POST" {
            posts += 1;
            if posts == 1 {
                return (
                    409,
                    format!(r#"{{"error":"package.incomplete","missing":["{first}"]}}"#),
                );
            }
        }
        ok(n, c)
    }));
    let (t, dir) = setup(&f.base);
    let (r, _) = install(&t.0, &env(&f.base), &dir, true);
    r.unwrap_or_else(|e| panic!("{}", e.message));
    let calls = f.calls();
    let first = format!("/api/v1/packages/blobs/{}", named.lock().unwrap());
    let shape = f.shape();
    let posts: Vec<usize> = (0..shape.len())
        .filter(|i| shape[*i] == "POST themes")
        .collect();
    assert_eq!(posts.len(), 2, "{shape:?}");
    assert_eq!(shape[posts[0] + 1], "PUT blobs", "{shape:?}");
    assert_eq!(posts[1], posts[0] + 2, "{shape:?}");
    assert_eq!(calls[posts[0] + 1].path, first, "the file the site named");
}

#[test]
fn a_failed_check_sends_nothing() {
    let f = Fake::start(happy());
    let (t, dir) = setup(&f.base);
    let toml = dir.join("theme.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    let broken = text
        .lines()
        .map(|l| {
            if l.starts_with("version") {
                "version = \"one\""
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&toml, broken).unwrap();
    let (r, _) = install(&t.0, &env(&f.base), &dir, false);
    assert_eq!(r.unwrap_err().code, Code::ThemeCheckFailed);
    assert!(f.listed_calls().is_empty());
}

#[test]
fn a_token_without_the_permission_gets_a_plain_message() {
    let f = Fake::start(refusing(403, r#"{"error":"auth.forbidden"}"#));
    let (t, dir) = setup(&f.base);
    let (r, _) = install(&t.0, &env(&f.base), &dir, false);
    let e = r.unwrap_err();
    assert!(e.message.contains("theme.manage"), "{}", e.message);
    // Up to six uploads are in flight when the first refusal comes back; none starts after.
    let shape = f.shape();
    assert!(
        (1..=6).contains(&shape.len()) && shape.iter().all(|s| s == "PUT blobs"),
        "stops at the first refusal: {shape:?}"
    );
}

#[test]
fn files_go_up_six_at_a_time() {
    let f = Fake::start_holding(happy(), Hold(std::time::Duration::from_millis(150)));
    let (t, dir) = setup(&f.base);
    let (r, _) = install(&t.0, &env(&f.base), &dir, false);
    r.unwrap_or_else(|e| panic!("{}", e.message));
    let n = f.shape().iter().filter(|s| *s == "PUT blobs").count();
    let peak = f.peak.load(Ordering::SeqCst);
    assert!(n > 6, "the default theme has more than six files: {n}");
    assert_eq!(peak, 6, "{n} files, at most {peak} at once");
}

#[test]
fn a_refused_theme_names_the_field() {
    let f = Fake::start(Box::new(|_, c| {
        if c.method == "POST" {
            (
                400,
                r#"{"error":"package.invalid","field":"version"}"#.to_string(),
            )
        } else {
            (204, String::new())
        }
    }));
    let (t, dir) = setup(&f.base);
    let (r, _) = install(&t.0, &env(&f.base), &dir, false);
    assert!(r.unwrap_err().message.contains("version"));
}

#[test]
fn no_token_and_no_answer_say_what_to_do() {
    let f = Fake::start(happy());
    let (t, dir) = setup(&f.base);
    let none = Env {
        token: None,
        ..env(&f.base)
    };
    let (r, _) = install(&t.0, &none, &dir, false);
    assert!(r.unwrap_err().message.contains("PLUMBLOG_TOKEN"));
    assert!(f.listed_calls().is_empty());
    let (r, _) = install(&t.0, &env(&no_answer()), &dir, false);
    assert!(
        r.unwrap_err()
            .message
            .contains("run the same command again")
    );
}

fn run_use(f: &Fake, t: &Temp, a: &UseArgs) -> (Result<(), Failure>, String) {
    let mut out = Vec::new();
    let r = use_to(&en(), &t.0, &env(&f.base), a, None, &mut out);
    (r, String::from_utf8(out).unwrap())
}

#[test]
fn use_switches_to_a_version_or_to_the_default() {
    let f = Fake::start(happy());
    let (t, _) = setup(&f.base);
    let (r, out) = run_use(
        &f,
        &t,
        &UseArgs {
            target: Some("x/y@1.0.0".into()),
            default: false,
            yes: true,
        },
    );
    r.unwrap();
    assert!(out.contains("Now active"));
    let (r, out) = run_use(
        &f,
        &t,
        &UseArgs {
            target: None,
            default: true,
            yes: true,
        },
    );
    r.unwrap();
    assert!(out.contains("default"), "{out}");
    let bodies: Vec<serde_json::Value> = f
        .calls()
        .iter()
        .map(|c| serde_json::from_slice(&c.body).unwrap())
        .collect();
    assert_eq!(
        bodies[0],
        serde_json::json!({"id": "x/y", "version": "1.0.0"})
    );
    assert_eq!(bodies[1], serde_json::json!({"default": true}));
    let (r, _) = run_use(
        &f,
        &t,
        &UseArgs {
            target: Some("nonsense".into()),
            default: false,
            yes: true,
        },
    );
    assert!(r.unwrap_err().message.contains("id@version"));
    assert_eq!(f.calls().len(), 2, "a bad target sends nothing");
}

/// The site tried the theme on its own pages and kept the old one: `blog theme use` must not say
/// "Now active", and must fail (a script reads the exit code).
#[test]
fn use_of_a_theme_the_site_could_not_show_fails_with_a_plain_message() {
    let f = Fake::start(Box::new(|_, _| {
        (
            200,
            r#"{"packages":[{"kind":"theme","id":"x/y","version":"1.0.0","status":"installed"}],"reverted":{"id":"x/y","version":"1.0.0","back_id":"a/b","back_version":"2.0.0","reason":"/: boom"}}"#
                .to_string(),
        )
    }));
    let (t, _) = setup(&f.base);
    let (r, out) = run_use(
        &f,
        &t,
        &UseArgs {
            target: Some("x/y@1.0.0".into()),
            default: false,
            yes: true,
        },
    );
    let e = r.unwrap_err();
    assert!(
        e.message.contains("x/y 1.0.0 could not show your site")
            && e.message.contains("a/b 2.0.0 is still in use"),
        "{}",
        e.message
    );
    assert!(!out.contains("Now active"), "{out}");
}

/// Same when nothing was in use before: the bundled theme stays.
#[test]
fn use_of_a_theme_the_site_could_not_show_names_the_bundled_theme() {
    let f = Fake::start(Box::new(|_, _| {
        (
            200,
            r#"{"packages":[{"kind":"theme","id":"x/y","version":"1.0.0","status":"installed"}],"reverted":{"id":"x/y","version":"1.0.0","back_id":"","back_version":"","reason":"/: boom"}}"#
                .to_string(),
        )
    }));
    let (t, _) = setup(&f.base);
    let (r, _) = run_use(
        &f,
        &t,
        &UseArgs {
            target: Some("x/y@1.0.0".into()),
            default: false,
            yes: true,
        },
    );
    assert!(r.unwrap_err().message.contains("bundled theme"));
}

/// The site tried the theme, it failed, and switching back failed too (500 `package.revert_failed`): the broken
/// theme is live, and the message says to pick a theme by hand instead of a bare code.
#[test]
fn use_when_the_switch_back_failed_says_the_broken_theme_is_live() {
    let f = Fake::start(Box::new(|_, _| {
        (500, r#"{"error":"package.revert_failed"}"#.to_string())
    }));
    let (t, _) = setup(&f.base);
    let (r, out) = run_use(
        &f,
        &t,
        &UseArgs {
            target: Some("x/y@1.0.0".into()),
            default: false,
            yes: true,
        },
    );
    let m = r.unwrap_err().message;
    assert!(
        m.contains("still live") && m.contains("blog theme use"),
        "{m}"
    );
    assert!(!out.contains("Now active"), "{out}");
}

#[test]
fn use_of_a_version_the_site_lacks_says_so() {
    let f = Fake::start(refusing(404, r#"{"error":"store.not_found"}"#));
    let (t, _) = setup(&f.base);
    let (r, _) = run_use(
        &f,
        &t,
        &UseArgs {
            target: Some("x/y@9.9.9".into()),
            default: false,
            yes: true,
        },
    );
    assert!(r.unwrap_err().message.contains("not installed"));
}

/// A site older than this `blog` has no packages API: 404 `api.not_found` is "run blog deploy",
/// never "not installed".
#[test]
fn use_on_a_site_without_packages_says_the_blog_is_older() {
    let f = Fake::start(Box::new(|_, _| {
        (404, r#"{"error":"api.not_found"}"#.to_string())
    }));
    let (t, _) = setup(&f.base);
    let (r, _) = run_use(
        &f,
        &t,
        &UseArgs {
            target: Some("x/y@1.0.0".into()),
            default: false,
            yes: true,
        },
    );
    let message = r.unwrap_err().message;
    assert!(message.contains("blog deploy"), "{message}");
    assert!(!message.contains("not installed"), "{message}");
}

#[test]
fn installed_lists_id_version_and_status() {
    let f = Fake::start(happy());
    let (t, _) = setup(&f.base);
    let mut out = Vec::new();
    installed_to(&en(), &t.0, &env(&f.base), &mut out).unwrap();
    let out = String::from_utf8(out).unwrap();
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{out}");
    assert!(lines[0].starts_with("Theme"), "{out}");
    assert!(
        lines[1].contains("x/y") && lines[1].contains("1.0.0") && lines[1].contains("installed")
    );
    assert!(lines[2].contains("1.1.0") && lines[2].contains("active"));
}

// --- Package zips (#456 step B) ----------------------------------------------------------------

/// The site's theme folder packed into a zip in the site folder, signed with a fresh key unless
/// `signed` is false.
fn packed(t: &Temp, dir: &Path, signed: bool) -> PathBuf {
    use plumblog_cli::package::pack::{KeygenArgs, PackArgs, keygen_to, pack_to};
    let mut out = Vec::new();
    let key = signed.then(|| {
        let keys = t.0.join("keys");
        std::fs::create_dir_all(&keys).unwrap();
        keygen_to(&en(), &KeygenArgs { dir: keys.clone() }, &mut out).unwrap();
        keys.join("package.key")
    });
    let a = PackArgs {
        dir: dir.to_path_buf(),
        key,
        out: t.0.clone(),
    };
    pack_to(&en(), &a, &mut out).unwrap()
}

/// The zip install's answer: the row, `signed` as given.
fn zip_answer(signed: bool) -> Answer {
    Box::new(move |_, c| match c.method.as_str() {
        "POST" => (
            201,
            ROW.replace(
                "\"installed_at\":1",
                &format!("\"installed_at\":1,\"signed\":{signed}"),
            ),
        ),
        _ => (
            200,
            r#"{"theme_api":{"min":2,"max":3},"packages":[]}"#.to_string(),
        ),
    })
}

#[test]
fn a_zip_goes_in_one_request_then_switches() {
    let f = Fake::start(zip_answer(true));
    let (t, dir) = setup(&f.base);
    let zip = packed(&t, &dir, true);
    let (r, out) = install(&t.0, &env(&f.base), &zip, false);
    r.unwrap_or_else(|e| panic!("{}", e.message));
    assert_eq!(f.shape(), ["POST zip", "PUT themes/active"]);
    let calls = f.calls();
    assert_eq!(
        calls[0].body,
        std::fs::read(&zip).unwrap(),
        "the zip as it is"
    );
    assert!(calls.iter().all(|c| c.bearer));
    assert!(
        out.contains("Installed ") && out.contains("Now active"),
        "{out}"
    );
    assert!(!out.contains("isn't signed"), "{out}");
}

#[test]
fn an_unsigned_zip_installs_with_a_warning() {
    let f = Fake::start(zip_answer(false));
    let (t, dir) = setup(&f.base);
    let zip = packed(&t, &dir, false);
    let (r, out) = install(&t.0, &env(&f.base), &zip, true);
    r.unwrap_or_else(|e| panic!("{}", e.message));
    assert_eq!(f.shape(), ["POST zip"]);
    assert!(out.contains("This zip isn't signed"), "{out}");
}

#[test]
fn a_broken_zip_sends_nothing_and_says_why() {
    let f = Fake::start(zip_answer(true));
    let (t, dir) = setup(&f.base);
    let zip = packed(&t, &dir, true);
    let mut bytes = std::fs::read(&zip).unwrap();
    // A byte of the first member's data (the document) changed: its CRC no longer matches.
    let at = 30 + "package.json".len() + 5;
    bytes[at] ^= 1;
    std::fs::write(&zip, &bytes).unwrap();
    let (r, _) = install(&t.0, &env(&f.base), &zip, false);
    let e = r.unwrap_err();
    assert_eq!(e.code, Code::PackageInvalid, "{}", e.message);
    assert!(
        e.message.contains("is not a package a blog will install"),
        "{}",
        e.message
    );
    assert!(f.listed_calls().is_empty(), "no call at all");
}

#[test]
fn a_changed_key_gets_a_plain_message() {
    let f = Fake::start(refusing(409, r#"{"error":"package.key_changed"}"#));
    let (t, dir) = setup(&f.base);
    let zip = packed(&t, &dir, true);
    let (r, _) = install(&t.0, &env(&f.base), &zip, false);
    let e = r.unwrap_err();
    assert!(
        e.message.contains("signed with a different key"),
        "{}",
        e.message
    );
    assert_eq!(f.shape(), ["POST zip"], "nothing after the refusal");
}

// --- Plugin packages (#456 step D part 2) -------------------------------------------------------

mod plugins {
    use super::{Answer, Failure, Fake, Temp, en, env, packed, setup};
    use plumblog_cli::package::pack::{KeygenArgs, PackArgs, keygen_to, pack_as};
    use plumblog_cli::theme::plugin::{InstallArgs, UseArgs, install_to, installed_to, use_to};
    use plumblog_model::package_store::PackageKind;
    use std::path::{Path, PathBuf};

    const ROW: &str = r#"{"kind":"plugin","id":"test-author/hello","version":"0.1.0","hash":"h","status":"installed","installed_at":1"#;

    /// The `hello` fixture plugin packed into a zip in the site folder, signed unless `signed`
    /// is false.
    fn plugin_zip(t: &Temp, signed: bool) -> PathBuf {
        let dir = t.0.join("hello");
        let from = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/render/tests/fixtures/plugins/hello");
        copy(&from, &dir);
        let mut out = Vec::new();
        let key = signed.then(|| {
            let keys = t.0.join("pkeys");
            std::fs::create_dir_all(&keys).unwrap();
            keygen_to(&en(), &KeygenArgs { dir: keys.clone() }, &mut out).unwrap();
            keys.join("package.key")
        });
        let a = PackArgs {
            dir,
            key,
            out: t.0.clone(),
        };
        pack_as(&en(), PackageKind::Plugin, &a, &mut out).unwrap()
    }

    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap().flatten() {
            if e.path().is_dir() {
                copy(&e.path(), &to.join(e.file_name()));
            } else {
                std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
            }
        }
    }

    /// The zip install's answer for a plugin (`signed` and the declared hosts), then 200s.
    fn answer(signed: bool, hosts: &'static str) -> Answer {
        Box::new(move |_, c| match c.method.as_str() {
            "POST" => (
                201,
                format!(r#"{ROW},"signed":{signed},"hosts":{hosts},"slots":["footer","head"]}}"#),
            ),
            "PUT" => (200, r#"{"packages":[]}"#.to_string()),
            _ => (
                200,
                format!(
                    r#"{{"packages":[{ROW}}},{}]}}"#,
                    r#"{"kind":"theme","id":"x/y","version":"1.0.0","hash":"h","status":"active","installed_at":1}"#
                ),
            ),
        })
    }

    fn install(t: &Temp, f: &Fake, zip: &Path, no_activate: bool) -> (Result<(), Failure>, String) {
        let mut out = Vec::new();
        let a = InstallArgs {
            zip: zip.to_path_buf(),
            no_activate,
            accept_hosts: vec![],
            accept_permissions: vec![],
            yes: true,
        };
        let r = install_to(&en(), &t.0, &env(&f.base), &a, None, &mut out);
        (r, String::from_utf8(out).unwrap())
    }

    fn body(f: &Fake, i: usize) -> serde_json::Value {
        serde_json::from_slice(&f.calls()[i].body).unwrap()
    }

    #[test]
    fn a_plugin_zip_installs_says_its_hosts_and_signer_then_becomes_active() {
        let f = Fake::start(answer(true, r#"["cdn.example.org"]"#));
        let (t, _) = setup(&f.base);
        let zip = plugin_zip(&t, true);
        let (r, out) = install(&t, &f, &zip, false);
        r.unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(f.shape(), ["POST zip", "PUT plugins/active"]);
        assert_eq!(f.calls()[0].body, std::fs::read(&zip).unwrap());
        assert_eq!(
            body(&f, 1),
            serde_json::json!({"id": "test-author/hello", "version": "0.1.0"})
        );
        for want in [
            "Installed test-author/hello 0.1.0",
            "cdn.example.org",
            "Signed with key",
            "Now active",
        ] {
            assert!(out.contains(want), "{want}: {out}");
        }
    }

    #[test]
    fn an_unsigned_plugin_warns_and_no_activate_stops_after_the_install() {
        let f = Fake::start(answer(false, "[]"));
        let (t, _) = setup(&f.base);
        let (r, out) = install(&t, &f, &plugin_zip(&t, false), true);
        r.unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(f.shape(), ["POST zip"]);
        for want in [
            "isn't signed",
            "only install plugins",
            "no outside sites",
            "blog plugin use test-author/hello@0.1.0",
        ] {
            assert!(out.contains(want), "{want}: {out}");
        }
    }

    #[test]
    fn the_wrong_kind_or_a_folder_sends_nothing() {
        let f = Fake::start(answer(true, "[]"));
        let (t, theme_dir) = setup(&f.base);
        let theme_zip = packed(&t, &theme_dir, true);
        let (r, _) = install(&t, &f, &theme_zip, false);
        assert!(r.unwrap_err().message.contains("is a theme package"));
        let (r, _) = install(&t, &f, &theme_dir, false);
        assert!(r.unwrap_err().message.contains("is a folder"));
        // And a plugin zip given to `blog theme install`.
        let (r, _) = super::install(&t.0, &env(&f.base), &plugin_zip(&t, true), false);
        assert!(r.unwrap_err().message.contains("is a plugin package"));
        assert!(f.listed_calls().is_empty(), "no call at all");
    }

    fn run_use(
        f: &Fake,
        t: &Temp,
        target: Option<&str>,
        off: Option<&str>,
    ) -> (Result<(), Failure>, String) {
        run_use_hosts(f, t, target, off, &[])
    }

    fn run_use_hosts(
        f: &Fake,
        t: &Temp,
        target: Option<&str>,
        off: Option<&str>,
        accept: &[&str],
    ) -> (Result<(), Failure>, String) {
        let mut out = Vec::new();
        let a = UseArgs {
            target: target.map(str::to_string),
            off: off.map(str::to_string),
            accept_hosts: accept.iter().map(|h| (*h).to_string()).collect(),
            accept_permissions: vec![],
            yes: true,
        };
        let r = use_to(&en(), &t.0, &env(&f.base), &a, None, &mut out);
        (r, String::from_utf8(out).unwrap())
    }

    #[test]
    fn use_activates_a_version_or_stops_a_plugin() {
        let f = Fake::start(Box::new(|_, _| {
            let badge = r#"{"packages":[{"kind":"plugin","id":"me/badge","version":"2.0.0","status":"installed"}]}"#;
            (200, badge.to_string())
        }));
        let (t, _) = setup(&f.base);
        run_use(&f, &t, Some("me/badge@2.0.0"), None).0.unwrap();
        let (r, out) = run_use(&f, &t, None, Some("me/badge"));
        r.unwrap();
        assert!(out.contains("Stopped using me/badge"), "{out}");
        assert_eq!(f.shape(), ["PUT plugins/active", "PUT plugins/active"]);
        assert_eq!(
            body(&f, 0),
            serde_json::json!({"id": "me/badge", "version": "2.0.0"})
        );
        assert_eq!(
            body(&f, 1),
            serde_json::json!({"id": "me/badge", "off": true})
        );
        let (r, _) = run_use(&f, &t, Some("me-badge"), None);
        assert!(r.unwrap_err().message.contains("is not id@version"));
        assert_eq!(f.calls().len(), 2, "a bad target sends nothing");
    }

    #[test]
    fn use_refusals_say_what_to_do() {
        for (status, want) in [
            (409, "same name"),
            (404, "not installed"),
            (403, "plugin.manage"),
        ] {
            let f = Fake::start(Box::new(move |_, c| match c.method.as_str() {
                // Without the permission the lists are refused, too.
                "GET" if status != 403 => (200, "{}".to_string()),
                _ => (status, r#"{"error":"x"}"#.to_string()),
            }));
            let (t, _) = setup(&f.base);
            let (r, _) = run_use(&f, &t, Some("me/badge@2.0.0"), None);
            let e = r.unwrap_err();
            assert!(e.message.contains(want), "{status}: {}", e.message);
        }
    }

    #[test]
    fn added_hosts_are_listed_with_the_command_that_accepts_them() {
        let f = Fake::start(Box::new(|_, c| {
            if c.method == "GET" {
                return (200, "{}".to_string());
            }
            let body: serde_json::Value = serde_json::from_slice(&c.body).unwrap();
            if body.get("accept_hosts").is_some() {
                return (200, r#"{"packages":[]}"#.to_string());
            }
            let refusal =
                r#"{"error":"package.hosts_added","hosts":["a.example.com","b.example.com"]}"#;
            (409, refusal.to_string())
        }));
        let (t, _) = setup(&f.base);
        let (r, _) = run_use(&f, &t, Some("me/badge@2.0.0"), None);
        let e = r.unwrap_err().message;
        for want in [
            "me/badge@2.0.0 asks for more",
            "new outside sites a.example.com, b.example.com",
            "Nothing was switched",
            "blog plugin use me/badge@2.0.0 --accept-hosts a.example.com,b.example.com --yes`",
        ] {
            assert!(e.contains(want), "{want}: {e}");
        }
        let hosts = ["a.example.com", "b.example.com"];
        let (r, _) = run_use_hosts(&f, &t, Some("me/badge@2.0.0"), None, &hosts);
        r.unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(
            body(&f, 1),
            serde_json::json!({"id": "me/badge", "version": "2.0.0", "accept_hosts": hosts})
        );
    }

    #[test]
    fn added_permissions_alone_are_named_with_their_own_flag() {
        let f = Fake::start(Box::new(|_, c| {
            if c.method == "GET" {
                return (200, "{}".to_string());
            }
            let body: serde_json::Value = serde_json::from_slice(&c.body).unwrap();
            if body.get("accept_permissions").is_some() {
                return (200, r#"{"packages":[]}"#.to_string());
            }
            let refusal =
                r#"{"error":"package.hosts_added","hosts":[],"permissions_added":["posts.read"]}"#;
            (409, refusal.to_string())
        }));
        let (t, _) = setup(&f.base);
        let refused = run_use(&f, &t, Some("me/badge@2.0.0"), None).0;
        let said = refused.unwrap_err().message;
        assert!(said.contains("new permissions posts.read"), "{said}");
        assert!(
            said.contains("blog plugin use me/badge@2.0.0 --accept-permissions posts.read --yes`"),
            "{said}"
        );
        assert!(!said.contains("--accept-hosts"), "{said}");
        let args = UseArgs {
            target: Some("me/badge@2.0.0".to_string()),
            off: None,
            accept_hosts: vec![],
            accept_permissions: vec!["posts.read".to_string()],
            yes: true,
        };
        use_to(&en(), &t.0, &env(&f.base), &args, None, &mut Vec::new())
            .unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(
            body(&f, 1),
            serde_json::json!({"id": "me/badge", "version": "2.0.0", "accept_permissions": ["posts.read"]})
        );
    }

    #[test]
    fn accept_hosts_is_refused_beside_no_activate_or_off() {
        // clap refuses the pair (exit 2) before any file is read or any call made.
        let dir = std::env::temp_dir();
        for args in [
            &[
                "plugin",
                "install",
                "x.zip",
                "--no-activate",
                "--accept-hosts",
                "a.example.com",
            ][..],
            &[
                "plugin",
                "use",
                "--off",
                "me/badge",
                "--accept-hosts",
                "a.example.com",
            ][..],
        ] {
            let out = std::process::Command::new(env!("CARGO_BIN_EXE_blog"))
                .args(args)
                .env_clear()
                .env("PLUMBLOG_LANG", "en")
                .current_dir(&dir)
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.code(), Some(2), "{args:?}: {stderr}");
            assert!(
                stderr.contains("[cli.args_invalid]") && stderr.contains("cannot be used"),
                "{args:?}: {stderr}"
            );
        }
    }

    #[test]
    fn installed_lists_only_plugins() {
        let f = Fake::start(answer(true, "[]"));
        let (t, _) = setup(&f.base);
        let mut out = Vec::new();
        installed_to(&en(), &t.0, &env(&f.base), &mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2, "{out}");
        assert!(lines[0].starts_with("Plugin"), "{out}");
        assert!(
            lines[1].contains("test-author/hello") && !out.contains("x/y"),
            "{out}"
        );
    }
}

/// A site from before the pooled document shape: its list names no `theme_api`.
#[test]
fn a_site_that_reads_no_pooled_shape_is_told_to_update_and_gets_nothing() {
    let f = Fake::start(Box::new(|_, c| match c.method.as_str() {
        "GET" => (200, r#"{"packages":[]}"#.to_string()),
        _ => (400, r#"{"error":"package.invalid"}"#.to_string()),
    }));
    let (t, dir) = setup(&f.base);
    let (r, _) = install(&t.0, &env(&f.base), &dir, false);
    let said = r.unwrap_err().message;
    assert!(said.contains("blog deploy"), "{said}");
    assert!(
        f.calls().iter().all(|c| c.method == "GET"),
        "{:?}",
        f.calls()
    );
}

/// A site that does read it and refuses for another reason: the real message, not "update".
#[test]
fn a_current_site_refusing_with_no_field_is_not_called_old() {
    let f = Fake::start(Box::new(|_, c| match c.method.as_str() {
        "GET" => (
            200,
            r#"{"theme_api":{"min":2,"max":3},"packages":[]}"#.to_string(),
        ),
        "PUT" => (204, String::new()),
        _ => (400, r#"{"error":"package.invalid"}"#.to_string()),
    }));
    let (t, dir) = setup(&f.base);
    let (r, _) = install(&t.0, &env(&f.base), &dir, false);
    let said = r.unwrap_err().message;
    assert!(said.contains("refused the theme"), "{said}");
    assert!(!said.contains("blog deploy"), "{said}");
}
