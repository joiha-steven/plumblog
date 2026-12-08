//! `blog setup owner` against the fake Cloudflare (real migrations in SQLite) and a small fake
//! site: the code it sends is the one it stored, neither the code nor the password is ever
//! printed, and every refusal creates nothing. The real Worker side is
//! tools/worker-test/owner-cli.test.mjs.

use super::{GOOD, TempDir, client};
use crate::fake_cf::Fake;
use crate::setup::{ALL, ok as setup_ok, run_with as setup_with, site};
use plumblog_cli::owner::{self, Options};
use plumblog_cli::setup::{Context, Failure, Options as SetupOptions, code_hash};
use plumblog_cli::text::{Code, Text};
use plumblog_cli::{migrations, setup};
use plumblog_store::setup_hash_json;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

const DB: &str = "db-1";
const NOW: i64 = 1_790_000_000_000;
const PASSWORD: &str = "correct horse battery";

/// One request as the fake site saw it.
#[derive(Clone)]
struct Seen {
    line: String,
    origin: Option<String>,
    cookie: Option<String>,
    body: Value,
}

/// A site that answers `params`, `setup` (with `setup_reply`) and `logout`.
struct FakeSite {
    base: String,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl FakeSite {
    fn start(setup_reply: (u16, &'static str)) -> Self {
        Self::start_with_cost(setup_reply, 600_000)
    }

    fn start_with_cost(setup_reply: (u16, &'static str), cost: u32) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let line = line.rsplit_once(' ').map_or("", |(l, _)| l).to_string();
                let (mut origin, mut cookie, mut len) = (None, None, 0);
                loop {
                    let mut h = String::new();
                    reader.read_line(&mut h).unwrap();
                    let Some((n, v)) = h.trim_end().split_once(':') else {
                        break;
                    };
                    let v = v.trim().to_string();
                    match n.to_ascii_lowercase().as_str() {
                        "origin" => origin = Some(v),
                        "cookie" => cookie = Some(v),
                        "content-length" => len = v.parse().unwrap(),
                        _ => {}
                    }
                }
                let mut body = vec![0; len];
                reader.read_exact(&mut body).unwrap();
                let (status, reply, extra) = match line.as_str() {
                    "GET /api/auth/params" => (
                        200,
                        json!({"site_id": "site-1", "stretch_iterations": cost}).to_string(),
                        "",
                    ),
                    "POST /api/auth/setup" => (
                        setup_reply.0,
                        setup_reply.1.to_string(),
                        "set-cookie: __Host-plumblog_session=sess123; Path=/; Secure\r\n",
                    ),
                    _ => (204, String::new(), ""),
                };
                log.lock().unwrap().push(Seen {
                    line,
                    origin,
                    cookie,
                    body: serde_json::from_slice(&body).unwrap_or(Value::Null),
                });
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{reply}",
                    reply.len()
                );
            }
        });
        Self { base, seen }
    }

    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

fn en() -> Text {
    Text::new("en")
}

/// A site `blog setup` made, with no user yet.
fn set_up() -> (Fake, TempDir) {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    setup_ok(&setup_with(
        &fake,
        &dir,
        &SetupOptions::default(),
        &migrations::bundled(),
        &en(),
    ));
    (fake, dir)
}

struct Ran {
    result: Result<(), Failure>,
    out: String,
    asked: u32,
}

impl Ran {
    /// What the owner would read, success or not.
    fn said(&self) -> String {
        let err = self.result.as_ref().err().map_or("", |f| &f.message);
        format!("{}{err}", self.out)
    }

    fn code(&self) -> Code {
        self.result.as_ref().expect_err(&self.out).code
    }
}

fn create(fake: &Fake, dir: &TempDir, base: &str, password: &str, login: &str) -> Ran {
    let mut c = client(fake, GOOD);
    let migs = migrations::bundled();
    let text = en();
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: NOW,
        text: &text,
    };
    let opts = Options {
        login: login.into(),
        base_override: Some(base.into()),
        ..Options::default()
    };
    let mut out = Vec::new();
    let mut asked = 0;
    let mut ask = || -> Result<String, setup::Failure> {
        asked += 1;
        Ok(password.to_string())
    };
    let result = owner::run(&mut c, None, &opts, &mut ask, &cx, &mut out);
    Ran {
        result,
        out: String::from_utf8(out).unwrap(),
        asked,
    }
}

fn setting(fake: &Fake, key: &str) -> Option<String> {
    fake.sql(
        DB,
        &format!("SELECT value_json FROM settings WHERE key = '{key}'"),
    )
    .first()
    .and_then(|r| r["value_json"].as_str().map(str::to_string))
}

#[test]
fn creates_the_owner_with_its_own_code_and_shows_no_secret() {
    let (fake, dir) = set_up();
    let before = setting(&fake, "setup_code_hash").unwrap();
    let site = FakeSite::start((201, r#"{"user":{}}"#));
    let r = create(&fake, &dir, &site.base, PASSWORD, " Steven ");
    assert!(r.result.is_ok(), "{}", r.said());
    assert_eq!(r.asked, 1);

    let seen = site.seen();
    let lines: Vec<&str> = seen.iter().map(|s| s.line.as_str()).collect();
    assert_eq!(
        lines,
        [
            "GET /api/auth/params",
            "POST /api/auth/setup",
            "POST /api/auth/logout"
        ]
    );
    let sent = &seen[1];
    // The site's own origin, which its CSRF check wants, not the address dialled.
    assert!(sent.origin.as_deref().unwrap().starts_with("https://"));
    assert_eq!(sent.body["login"], "Steven");
    assert_eq!(sent.body["slug"], "steven");
    assert_eq!(sent.body["display_name"], "Steven");
    assert_eq!(
        seen[2].cookie.as_deref(),
        Some("__Host-plumblog_session=sess123")
    );

    let code = sent.body["code"].as_str().unwrap();
    let stored = setting(&fake, "setup_code_hash").unwrap();
    assert_eq!(stored, setup_hash_json(&code_hash(code)));
    assert_ne!(stored, before, "a new code replaced the printed one");
    let expires: i64 = setting(&fake, "setup_code_expires_at")
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        expires,
        NOW + 600_000,
        "minutes, not the printed code's day"
    );

    // Stretched here: the site never receives the password.
    let stretched = sent.body["password"].as_str().unwrap();
    assert_eq!(stretched.len(), 43);
    assert!(!sent.body.to_string().contains(PASSWORD));
    for secret in [code, PASSWORD, stretched, "sess123"] {
        assert!(!r.said().contains(secret), "{}", r.said());
    }
}

#[test]
fn an_existing_user_is_refused_before_anything_is_asked_or_written() {
    let (fake, dir) = set_up();
    fake.exec(
        DB,
        "INSERT INTO users (id, login, slug, display_name, role, password_hash, created_at, \
         updated_at) VALUES (1, 'a', 'a', 'A', 'owner', 'x', 1, 1)",
    );
    let before = setting(&fake, "setup_code_hash");
    let site = FakeSite::start((201, "{}"));
    let r = create(&fake, &dir, &site.base, PASSWORD, "steven");
    assert_eq!(r.code(), Code::OwnerExists, "{}", r.said());
    assert_eq!(r.asked, 0);
    assert!(site.seen().is_empty());
    assert_eq!(setting(&fake, "setup_code_hash"), before);
}

#[test]
fn a_short_password_or_a_bad_login_creates_nothing() {
    let (fake, dir) = set_up();
    let before = setting(&fake, "setup_code_hash");
    let site = FakeSite::start((201, "{}"));
    let short = create(&fake, &dir, &site.base, "elevenchars", "steven");
    assert_eq!(short.code(), Code::OwnerPasswordShort);
    assert!(!short.said().contains("elevenchars"));
    let login = create(&fake, &dir, &site.base, PASSWORD, "   ");
    assert_eq!(login.code(), Code::OwnerFieldInvalid);
    assert_eq!(login.asked, 0);
    assert!(site.seen().iter().all(|s| s.line.starts_with("GET ")));
    assert_eq!(setting(&fake, "setup_code_hash"), before);
}

#[test]
fn a_refusal_by_the_site_is_reported_without_secrets() {
    let (fake, dir) = set_up();
    for reply in [
        (403, r#"{"error":"setup.invalid"}"#),
        (429, r#"{"error":"auth.locked"}"#),
    ] {
        let site = FakeSite::start(reply);
        let r = create(&fake, &dir, &site.base, PASSWORD, "steven");
        assert_eq!(r.code(), Code::OwnerRefused, "{}", r.said());
        let sent = &site.seen()[1].body;
        for secret in [&sent["code"], &sent["password"]] {
            assert!(!r.said().contains(secret.as_str().unwrap()), "{}", r.said());
        }
        assert!(!r.said().contains(PASSWORD));
    }
}

#[test]
fn a_site_that_is_not_deployed_yet_is_said_before_the_password() {
    let (fake, dir) = set_up();
    // Nothing listens: the port of a listener already dropped.
    let base = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", l.local_addr().unwrap())
    };
    let r = create(&fake, &dir, &base, PASSWORD, "steven");
    assert_eq!(r.code(), Code::OwnerSiteUnreachable, "{}", r.said());
    assert_eq!(r.asked, 0);
}

#[test]
fn a_site_with_another_stretch_cost_is_refused_before_the_password() {
    let (fake, dir) = set_up();
    let site = FakeSite::start_with_cost((201, "{}"), 1000);
    let r = create(&fake, &dir, &site.base, PASSWORD, "steven");
    assert_eq!(r.code(), Code::OwnerSiteUnreachable, "{}", r.said());
    assert!(
        r.said().contains("1000") && r.said().contains("600000"),
        "{}",
        r.said()
    );
    assert_eq!(r.asked, 0);
}

#[test]
fn the_password_comes_from_one_line_or_two_matching_prompts() {
    let text = en();
    let line = |s: &str| owner::password_line(&mut s.as_bytes(), &text);
    assert_eq!(
        line("  spaced pass word \r\nsecond\n").unwrap(),
        "  spaced pass word "
    );
    assert_eq!(line("no newline at all").unwrap(), "no newline at all");
    for empty in ["", "\n"] {
        assert_eq!(line(empty).unwrap_err().code, Code::OwnerPasswordInput);
    }
    // The bound refuses; it never cuts a password short.
    let fits = "x".repeat(4096);
    assert_eq!(line(&format!("{fits}\r\n")).unwrap(), fits);
    for long in ["x".repeat(4097), format!("{}\n", "x".repeat(10_000))] {
        let e = line(&long).unwrap_err();
        assert_eq!(e.code, Code::OwnerPasswordInput);
        assert!(
            e.message.contains("4096") && !e.message.contains("xxx"),
            "{}",
            e.message
        );
    }
    let binary = owner::password_line(&mut &b"\xff\xfe not text at all\n"[..], &text).unwrap_err();
    assert!(binary.message.contains("UTF-8"), "{}", binary.message);
    let prompt = |answers: [&str; 2]| {
        let mut it = answers.into_iter();
        owner::password_prompt(&mut |_| Ok(it.next().unwrap().to_string()), &text)
    };
    assert_eq!(prompt([PASSWORD, PASSWORD]).unwrap(), PASSWORD);
    let mismatch = prompt([PASSWORD, "correct horse batterY"]).unwrap_err();
    assert_eq!(mismatch.code, Code::OwnerPasswordInput);
    assert!(!mismatch.message.contains("horse"));
    assert_eq!(
        prompt(["short", "short"]).unwrap_err().code,
        Code::OwnerPasswordShort
    );
}
