//! `blog theme update` and `blog plugin update` against a small fake site: the site lists an
//! update with its address and checksum, the zip is fetched here and held to them, then it goes
//! in through the zip route. Nothing is sent after a refused download, a broken or other-keyed
//! zip, an unsigned zip without the flag, or no answer to the question.

use plumblog_auth::base64url;
use plumblog_cli::package::pack::{self, KeygenArgs, PackArgs, keygen_to, pack_as};
use plumblog_cli::release::sha256_hex;
use plumblog_cli::setup::Failure;
use plumblog_cli::state::{self, SiteState};
use plumblog_cli::text::{Code, Text};
use plumblog_cli::theme;
use plumblog_cli::theme::install::Env;
use plumblog_cli::theme::update::{Accepted, Request, UpdateArgs, update_to};
use plumblog_model::package_store::PackageKind;
use std::io::{BufRead, BufReader, Cursor, Read, Write};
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
            "plumblog-update-test-{}-{}",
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

type Reply = (u16, Vec<u8>);
/// Answers `(method, path, the fake's own base address)`.
type Answer = Box<dyn Fn(&str, &str, &str) -> Reply + Send + Sync>;

/// The method and path of every request the fake got, in order.
struct Fake {
    base: String,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Fake {
    fn start(answer: Answer) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (log, answer, own) = (Arc::clone(&seen), Arc::new(answer), base.clone());
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (log, answer, own) = (Arc::clone(&log), Arc::clone(&answer), own.clone());
                thread::spawn(move || serve(&stream, &log, &*answer, &own));
            }
        });
        Self { base, seen }
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

fn serve(
    stream: &TcpStream,
    log: &Mutex<Vec<String>>,
    answer: &dyn Fn(&str, &str, &str) -> Reply,
    own: &str,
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
        let mut len = 0;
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
        }
        let mut body = vec![0; len];
        reader.read_exact(&mut body).unwrap();
        log.lock().unwrap().push(format!("{method} {path}"));
        let (status, bytes) = answer(&method, &path, own);
        // A redirect carries its `Location` as the body bytes.
        let (head, bytes) = if (300..400).contains(&status) {
            let to = String::from_utf8_lossy(&bytes).to_string();
            (
                format!("HTTP/1.1 {status} X\r\nLocation: {to}\r\nContent-Length: 0\r\n\r\n"),
                Vec::new(),
            )
        } else {
            (
                format!(
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n",
                    bytes.len()
                ),
                bytes,
            )
        };
        if (&*stream).write_all(head.as_bytes()).is_err() || (&*stream).write_all(&bytes).is_err() {
            return;
        }
    }
}

fn token() -> String {
    format!("plb_{}", base64url::encode(&[7u8; 32]))
}

fn env(base: &str) -> Env {
    Env {
        token: Some(token()),
        base: Some(base.to_string()),
    }
}

/// A site folder whose state holds `base` as the origin.
fn site(base: &str) -> Temp {
    let t = Temp::new();
    let st = SiteState {
        origin: Some(base.to_string()),
        ..SiteState::default()
    };
    state::save(&t.0, &st, &[]).unwrap();
    t
}

/// A theme zip (signed with a key made here unless `signed` is false), packed from a new theme.
fn theme_zip(t: &Temp, signed: bool) -> PathBuf {
    let dir = t.0.join("paper");
    theme::new(&en(), &dir, None).unwrap();
    let mut out = Vec::new();
    let key = signed.then(|| {
        let keys = t.0.join("keys");
        std::fs::create_dir_all(&keys).unwrap();
        keygen_to(&en(), &KeygenArgs { dir: keys.clone() }, &mut out).unwrap();
        keys.join("package.key")
    });
    pack_as(
        &en(),
        PackageKind::Theme,
        &PackArgs {
            dir,
            key,
            out: t.0.clone(),
        },
        &mut out,
    )
    .unwrap()
}

/// The list the site answers: the theme `id` at `from` (status `status`) with an update.
fn listed(id: &str, from: &str, status: &str, update: &str) -> Vec<u8> {
    format!(
        r#"{{"theme_api":{{"min":2,"max":3}},"packages":[{{"kind":"theme","id":"{id}","version":"{from}","hash":"h","status":"{status}","installed_at":1{update}}}]}}"#
    )
    .into_bytes()
}

fn update_json(zip: &[u8], version: &str, url: &str, sha: Option<String>) -> String {
    let sha = sha.unwrap_or_else(|| sha256_hex(zip));
    format!(
        r#","update":{{"version":"{version}","size":{},"changelog":"Darker nights.","url":"{url}","sha256":"{sha}"}}"#,
        zip.len()
    )
}

const ROW: &str = r#"{"kind":"theme","id":"x/y","version":"1.0.0","hash":"h","status":"installed","installed_at":1,"signed":true}"#;

/// What the fake site does about the zip: `list` is built from the fake's own address.
struct Site<'a> {
    id: &'a str,
    version: &'a str,
    served: Vec<u8>,
    /// The checksum the site lists (None: the real one of `served`).
    sha: Option<String>,
    status: &'a str,
    /// The answer to `POST /packages/zip` and `PUT .../active`.
    post: Reply,
    put: Reply,
    /// The address the zip is listed at, from the fake's base.
    url: Box<dyn Fn(&str) -> String + Send + Sync>,
}

fn fake(s: Site<'static>) -> Fake {
    Fake::start(Box::new(move |m, p, base| match (m, p) {
        ("GET", "/api/v1/packages") => {
            let up = update_json(&s.served, s.version, &(s.url)(base), s.sha.clone());
            // The row says whether the version in place was signed; here as its update is.
            let signed = s.served.windows(7).any(|w| w == b"minisig");
            let up = format!(r#","signed":{signed}{up}"#);
            (200, listed(s.id, "0.0.1", s.status, &up))
        }
        ("GET", "/dl/update.zip") => (200, s.served.clone()),
        ("POST", "/api/v1/packages/zip") => s.post.clone(),
        ("PUT", _) => s.put.clone(),
        _ => (404, b"{}".to_vec()),
    }))
}

/// The theme's zip, its id and version, and a [`Site`] serving it.
fn themed(t: &Temp, signed: bool) -> (Site<'static>, PathBuf) {
    let zip = theme_zip(t, signed);
    let (id, version) = id_version(&zip);
    let site = Site {
        id: Box::leak(id.into_boxed_str()),
        version: Box::leak(version.into_boxed_str()),
        served: std::fs::read(&zip).unwrap(),
        sha: None,
        status: "active",
        post: (201, ROW.as_bytes().to_vec()),
        put: (200, br#"{"packages":[]}"#.to_vec()),
        url: Box::new(|base| format!("{base}/dl/update.zip")),
    };
    (site, zip)
}

struct Run {
    result: Result<(), Failure>,
    out: String,
}

fn run(t: &Temp, f: &Fake, id: &str, yes: bool, unsigned: bool, answer: Option<&str>) -> Run {
    let mut out = Vec::new();
    let a = UpdateArgs {
        id: id.to_string(),
        yes,
        accept_unsigned: unsigned,
    };
    let mut cursor = answer.map(|s| Cursor::new(s.to_string()));
    let input = cursor.as_mut().map(|c| c as &mut dyn BufRead);
    let req = Request {
        kind: PackageKind::Theme,
        args: &a,
        accepted: Accepted::default(),
    };
    let result = update_to(&en(), &t.0, &env(&f.base), &req, input, &mut out);
    Run {
        result,
        out: String::from_utf8(out).unwrap(),
    }
}

fn id_version(zip: &Path) -> (String, String) {
    let (_, p) = pack::checked_zip(&en(), zip).unwrap();
    (p.id, p.version)
}

fn message(r: &Run) -> String {
    r.result
        .as_ref()
        .err()
        .map(|e| e.message.clone())
        .unwrap_or_default()
}

#[test]
fn a_signed_update_is_downloaded_checked_installed_and_switched_on() {
    let t = Temp::new();
    let (s, _) = themed(&t, true);
    let id = s.id;
    let f = fake(s);
    let t = site(&f.base);
    let r = run(&t, &f, id, true, false, None);
    r.result.unwrap_or_else(|e| panic!("{}", e.message));
    assert_eq!(
        f.seen(),
        [
            "GET /api/v1/packages",
            "GET /dl/update.zip",
            // The pooled document's shape is checked with the site before the zip is sent.
            "GET /api/v1/packages",
            "POST /api/v1/packages/zip",
            "PUT /api/v1/packages/themes/active"
        ]
    );
    assert!(
        r.out.contains("can be updated to")
            && r.out.contains("Darker nights.")
            && r.out.contains("Updated "),
        "{}",
        r.out
    );
}

#[test]
fn the_question_is_asked_and_a_no_changes_nothing() {
    let t = Temp::new();
    let (s, _) = themed(&t, true);
    let id = s.id;
    let f = fake(s);
    let t = site(&f.base);
    let r = run(&t, &f, id, false, false, Some("n\n"));
    r.result.unwrap();
    assert_eq!(
        f.seen(),
        ["GET /api/v1/packages"],
        "no download, nothing sent"
    );
    assert!(r.out.contains("Nothing changed."), "{}", r.out);
    assert!(r.out.contains("new code from the same author"), "{}", r.out);
    let yes = run(&t, &f, id, false, false, Some("y\n"));
    yes.result.unwrap_or_else(|e| panic!("{}", e.message));
    assert!(f.seen().contains(&"POST /api/v1/packages/zip".to_string()));
}

#[test]
fn with_no_one_to_ask_it_stops_and_names_yes() {
    let t = Temp::new();
    let (s, _) = themed(&t, true);
    let id = s.id;
    let f = fake(s);
    let t = site(&f.base);
    let r = run(&t, &f, id, false, false, None);
    assert!(message(&r).contains("--yes"), "{}", message(&r));
    assert_eq!(f.seen(), ["GET /api/v1/packages"]);
}

#[test]
fn no_update_listed_changes_nothing() {
    let t = Temp::new();
    let f = Fake::start(Box::new(|m, p, _| match (m, p) {
        ("GET", "/api/v1/packages") => (200, listed("a/b", "1.0.0", "active", "")),
        _ => (404, b"{}".to_vec()),
    }));
    let t2 = site(&f.base);
    let r = run(&t2, &f, "a/b", true, false, None);
    assert!(
        message(&r).contains("knows of no update"),
        "{}",
        message(&r)
    );
    let other = run(&t2, &f, "a/c", true, false, None);
    assert!(
        message(&other).contains("is not installed"),
        "{}",
        message(&other)
    );
    assert_eq!(f.seen(), ["GET /api/v1/packages", "GET /api/v1/packages"]);
    drop(t);
}

#[test]
fn a_download_that_is_not_the_listed_file_is_never_sent() {
    let t = Temp::new();
    let (mut s, _) = themed(&t, true);
    s.sha = Some("0".repeat(64));
    let id = s.id;
    let f = fake(s);
    let t = site(&f.base);
    let r = run(&t, &f, id, true, false, None);
    assert_eq!(
        r.result.as_ref().unwrap_err().code,
        Code::PackageInvalid,
        "{}",
        message(&r)
    );
    assert!(
        message(&r).contains("Nothing was installed"),
        "{}",
        message(&r)
    );
    assert_eq!(f.seen(), ["GET /api/v1/packages", "GET /dl/update.zip"]);
}

#[test]
fn a_zip_with_a_bad_signature_is_refused_here_and_nothing_is_sent() {
    let t = Temp::new();
    let (mut s, _) = themed(&t, true);
    // A byte of the document changed after signing; the site lists the changed file's own checksum.
    let at = 30 + "package.json".len() + 5;
    s.served[at] ^= 1;
    s.sha = Some(sha256_hex(&s.served));
    let id = s.id;
    let f = fake(s);
    let t = site(&f.base);
    let r = run(&t, &f, id, true, false, None);
    assert_eq!(
        r.result.as_ref().unwrap_err().code,
        Code::PackageInvalid,
        "{}",
        message(&r)
    );
    assert_eq!(f.seen(), ["GET /api/v1/packages", "GET /dl/update.zip"]);
}

#[test]
fn a_zip_signed_by_another_key_is_refused_by_the_site_and_not_switched_on() {
    let t = Temp::new();
    let (mut s, _) = themed(&t, true);
    s.post = (409, br#"{"error":"package.key_changed"}"#.to_vec());
    let id = s.id;
    let f = fake(s);
    let t = site(&f.base);
    let r = run(&t, &f, id, true, false, None);
    assert!(
        message(&r).contains("signed with a different key"),
        "{}",
        message(&r)
    );
    assert_eq!(
        f.seen().last().unwrap(),
        "POST /api/v1/packages/zip",
        "nothing after the refusal"
    );
}

#[test]
fn an_unsigned_update_needs_its_flag() {
    let t = Temp::new();
    let (s, _) = themed(&t, false);
    let id = s.id;
    let f = fake(s);
    let t = site(&f.base);
    let r = run(&t, &f, id, true, false, None);
    assert!(message(&r).contains("--accept-unsigned"), "{}", message(&r));
    assert!(r.out.contains("nothing proves it comes"), "{}", r.out);
    assert!(
        !f.seen().iter().any(|c| c.starts_with("POST")),
        "{:?}",
        f.seen()
    );
    let ok = run(&t, &f, id, true, true, None);
    ok.result.unwrap_or_else(|e| panic!("{}", e.message));
    assert!(
        f.seen()
            .contains(&"PUT /api/v1/packages/themes/active".to_string())
    );
}

#[test]
fn an_update_for_a_version_not_in_use_is_installed_but_not_switched_on() {
    let t = Temp::new();
    let (mut s, _) = themed(&t, true);
    s.status = "previous";
    let id = s.id;
    let f = fake(s);
    let t = site(&f.base);
    let r = run(&t, &f, id, true, false, None);
    r.result.unwrap_or_else(|e| panic!("{}", e.message));
    assert!(
        !f.seen().iter().any(|c| c.starts_with("PUT")),
        "{:?}",
        f.seen()
    );
    assert!(r.out.contains("nothing was switched"), "{}", r.out);
}

#[test]
fn an_address_that_does_not_answer_says_so_and_sends_nothing() {
    let t = Temp::new();
    let (mut s, _) = themed(&t, true);
    // A port that takes connections and drops them: the download never completes.
    let dead = TcpListener::bind("127.0.0.1:0").unwrap();
    let dead_url = format!("http://{}/dl/update.zip", dead.local_addr().unwrap());
    thread::spawn(move || for _ in dead.incoming() {});
    s.url = Box::new(move |_| dead_url.clone());
    let id = s.id;
    let f = fake(s);
    let t = site(&f.base);
    let r = run(&t, &f, id, true, false, None);
    assert_eq!(
        r.result.as_ref().unwrap_err().code,
        Code::PackageFileFailed,
        "{}",
        message(&r)
    );
    assert!(
        message(&r).contains("Nothing was changed"),
        "{}",
        message(&r)
    );
    assert_eq!(f.seen(), ["GET /api/v1/packages"]);
}

/// The `hello` fixture plugin, signed, packed into a zip in the site folder.
fn plugin_zip(t: &Temp) -> PathBuf {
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
    let dir = t.0.join("hello");
    copy(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../crates/render/tests/fixtures/plugins/hello"),
        &dir,
    );
    let keys = t.0.join("pkeys");
    std::fs::create_dir_all(&keys).unwrap();
    let mut out = Vec::new();
    keygen_to(&en(), &KeygenArgs { dir: keys.clone() }, &mut out).unwrap();
    let a = PackArgs {
        dir,
        key: Some(keys.join("package.key")),
        out: t.0.clone(),
    };
    pack_as(&en(), PackageKind::Plugin, &a, &mut out).unwrap()
}

#[test]
fn a_plugin_update_that_adds_outside_hosts_is_installed_but_never_silently_switched_on() {
    let tmp = Temp::new();
    let zip = plugin_zip(&tmp);
    let (id, version) = id_version(&zip);
    let want = id.clone();
    let served = std::fs::read(&zip).unwrap();
    let hosts = br#"{"error":"package.hosts_added","hosts":["cdn.example.com"]}"#.to_vec();
    let fake = Fake::start(Box::new(move |verb, path, base| match (verb, path) {
        ("GET", "/api/v1/packages") => {
            let up = update_json(&served, &version, &format!("{base}/dl/update.zip"), None);
            let row = listed(&id, "0.0.1", "active", &up);
            (
                200,
                String::from_utf8(row)
                    .unwrap()
                    .replace(r#""kind":"theme""#, r#""kind":"plugin""#)
                    .into_bytes(),
            )
        }
        ("GET", "/dl/update.zip") => (200, served.clone()),
        ("POST", "/api/v1/packages/zip") => (
            201,
            br#"{"kind":"plugin","signed":true,"hosts":["cdn.example.com"]}"#.to_vec(),
        ),
        ("PUT", _) => (409, hosts.clone()),
        _ => (404, b"{}".to_vec()),
    }));
    let folder = site(&fake.base);
    let mut out = Vec::new();
    let a = UpdateArgs {
        id: want,
        yes: true,
        accept_unsigned: false,
    };
    let result = update_to(
        &en(),
        &folder.0,
        &env(&fake.base),
        &Request {
            kind: PackageKind::Plugin,
            args: &a,
            accepted: Accepted::default(),
        },
        None,
        &mut out,
    );
    let err = result.unwrap_err();
    assert!(
        err.message.contains("cdn.example.com")
            && err.message.contains("--accept-hosts cdn.example.com"),
        "{}",
        err.message
    );
    assert!(
        err.message.contains("Nothing was switched"),
        "{}",
        err.message
    );
    assert_eq!(
        fake.seen().last().unwrap(),
        "PUT /api/v1/packages/plugins/active"
    );
}

/// A site whose listed address redirects to `to`; the zip is served at `/dl/update.zip` too.
fn redirecting(t: &Temp, to: &'static str) -> (Fake, &'static str) {
    let (s, _) = themed(t, true);
    let (id, version, served) = (s.id, s.version, s.served.clone());
    let list = move |base: &str| {
        let up = update_json(&served, version, &format!("{base}/hop"), None);
        listed(id, "0.0.1", "active", &up)
    };
    let zip = s.served.clone();
    let f = Fake::start(Box::new(move |m, p, base| match (m, p) {
        ("GET", "/api/v1/packages") => (200, list(base)),
        ("GET", "/hop") => (302, to.as_bytes().to_vec()),
        ("GET", "/dl/update.zip") => (200, zip.clone()),
        ("POST", "/api/v1/packages/zip") => (201, ROW.as_bytes().to_vec()),
        ("PUT", _) => (200, br#"{"packages":[]}"#.to_vec()),
        _ => (404, b"{}".to_vec()),
    }));
    (f, id)
}

#[test]
fn a_redirect_to_a_private_address_is_refused_before_any_request_goes_there() {
    let t = Temp::new();
    let (f, id) = redirecting(&t, "https://192.168.1.1/update.zip");
    let t = site(&f.base);
    let r = run(&t, &f, id, true, false, None);
    assert_eq!(
        r.result.as_ref().unwrap_err().code,
        Code::PackageFileFailed,
        "{}",
        message(&r)
    );
    assert!(message(&r).contains("192.168.1.1"), "{}", message(&r));
    assert_eq!(f.seen(), ["GET /api/v1/packages", "GET /hop"]);
}

#[test]
fn a_relative_redirect_is_resolved_against_the_address_it_came_from() {
    let t = Temp::new();
    let (f, id) = redirecting(&t, "/dl/update.zip");
    let t = site(&f.base);
    let r = run(&t, &f, id, true, false, None);
    r.result.unwrap_or_else(|e| panic!("{}", e.message));
    assert!(f.seen().contains(&"GET /dl/update.zip".to_string()));
    assert!(f.seen().contains(&"POST /api/v1/packages/zip".to_string()));
}
