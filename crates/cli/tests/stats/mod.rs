//! `blog stats connect` against the fake API: the read token is checked with one SQL API
//! request before anything is stored, each refusal stores nothing and says why, and the token
//! never shows in any output, error, request other than its own two, or file.

use super::{GOOD, TempDir, client};
use crate::fake_cf::{Failure, Fake, Recorded, Token};
use crate::setup::{ALL, ok as setup_ok, run_with as setup_with, secret, site};
use plumblog_cli::migrations;
use plumblog_cli::setup::{Context, Failure as RunFailure, Options as SetupOptions};
use plumblog_cli::stats;
use plumblog_cli::text::{Code, Text};

const NOW: i64 = 1_790_000_000_000;
const READ: &str = "tok_READ_analytics_0123456789abcdef";
const ANALYTICS_READ: &str = "Account | Account Analytics | Read";
const SQL: &str = "/accounts/acc1/analytics_engine/sql";
const SECRETS: &str = "/accounts/acc1/workers/scripts/plumblog/secrets";

struct Ran {
    result: Result<(), RunFailure>,
    out: String,
}

impl Ran {
    /// Everything the owner sees: output and the error message.
    fn shown(&self) -> String {
        let msg = self.result.as_ref().err().map(|e| e.message.clone());
        format!("{}{}", self.out, msg.unwrap_or_default())
    }
}

/// A site set up by `blog setup`, with `READ` known to Cloudflare with `perms`.
fn set_up(perms: &[&'static str]) -> (Fake, TempDir) {
    let fake = Fake::start(site(ALL));
    let dir = TempDir::new();
    setup_ok(&setup_with(
        &fake,
        &dir,
        &SetupOptions::default(),
        &migrations::bundled(),
        &Text::new("en"),
    ));
    fake.state().tokens.insert(READ.into(), Token::user(perms));
    (fake, dir)
}

fn connect_as(fake: &Fake, dir: &TempDir, owner: &str, read: &str, lang: &str) -> Ran {
    let mut c = client(fake, owner);
    let migs = migrations::bundled();
    let text = Text::new(lang);
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: NOW,
        text: &text,
    };
    let token = stats::read_token(
        &dir.0,
        &|k| (k == "STATS_READ_TOKEN").then(|| read.into()),
        &cx,
    )
    .unwrap();
    let mut buf = Vec::new();
    let result = stats::connect(&mut c, None, &token, &cx, &mut buf);
    let ran = Ran {
        result,
        out: String::from_utf8(buf).unwrap(),
    };
    no_leak(fake, dir, &ran, read);
    ran
}

fn connect(fake: &Fake, dir: &TempDir) -> Ran {
    connect_as(fake, dir, GOOD, READ, "en")
}

fn code(r: &Ran) -> Code {
    match &r.result {
        Ok(()) => panic!("expected a failure\n{}", r.out),
        Err(e) => e.code,
    }
}

/// The token is in no output, no file of the folder, and no request but the check (its
/// Authorization header) and the secret put (its body).
fn no_leak(fake: &Fake, dir: &TempDir, r: &Ran, token: &str) {
    assert!(!r.shown().contains(token), "{}", r.shown());
    if let Err(e) = &r.result {
        assert!(!format!("{e:?}").contains(token));
    }
    for f in std::fs::read_dir(&dir.0).unwrap().flatten() {
        if f.path().is_file() {
            let text = std::fs::read_to_string(f.path()).unwrap_or_default();
            assert!(!text.contains(token), "{}", f.path().display());
        }
    }
    // The owner's own token is in every request by design (refused before any is sent).
    for req in fake.requests().into_iter().filter(|_| token != GOOD) {
        let carries =
            req.body.contains(token) || req.headers.iter().any(|(_, v)| v.contains(token));
        let allowed = req.path == SQL || (req.method == "PUT" && req.path == SECRETS);
        assert!(!carries || allowed, "{} {}", req.method, req.path);
    }
}

fn sql_checks(fake: &Fake) -> Vec<Recorded> {
    fake.requests()
        .into_iter()
        .filter(|r| r.path == SQL)
        .collect()
}

fn secret_puts(fake: &Fake) -> usize {
    fake.requests()
        .iter()
        .filter(|r| r.method == "PUT" && r.path == SECRETS && r.body.contains("STATS_READ_TOKEN"))
        .count()
}

#[test]
fn connect_checks_the_token_then_stores_it_and_can_run_again() {
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    let r = connect(&fake, &dir);
    if let Err(e) = &r.result {
        panic!("{:?}: {}\n{}", e.code, e.message, r.out);
    }
    assert_eq!(secret(&fake, "STATS_READ_TOKEN").as_deref(), Some(READ));
    // One check, with the read token only (never the owner's token), body `SHOW TABLES`.
    let checks = sql_checks(&fake);
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].method, "POST");
    assert_eq!(checks[0].body, "SHOW TABLES");
    assert_eq!(
        checks[0].header("authorization"),
        Some(format!("Bearer {READ}").as_str())
    );
    // The check comes before the put.
    let reqs = fake.requests();
    let at = |p: &dyn Fn(&Recorded) -> bool| reqs.iter().position(p).unwrap();
    assert!(
        at(&|r| r.path == SQL)
            < at(&|r| r.method == "PUT"
                && r.path == SECRETS
                && r.body.contains("STATS_READ_TOKEN"))
    );
    assert!(r.out.contains("STATS_READ_TOKEN"), "{}", r.out);
    assert!(r.out.contains("plumblog"), "{}", r.out);

    // Again, with a new token: replaced, and the other secrets stay.
    let webhook = secret(&fake, "WEBHOOK_KEY");
    let newer = "tok_READ_rotated_9876543210fedcba";
    fake.state()
        .tokens
        .insert(newer.into(), Token::user(&[ANALYTICS_READ]));
    let r = connect_as(&fake, &dir, GOOD, newer, "en");
    assert!(r.result.is_ok(), "{}", r.shown());
    assert_eq!(secret(&fake, "STATS_READ_TOKEN").as_deref(), Some(newer));
    assert_eq!(secret(&fake, "WEBHOOK_KEY"), webhook);
}

#[test]
fn a_wrong_token_is_a_401_message_and_nothing_is_stored() {
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    let r = connect_as(&fake, &dir, GOOD, "tok_NOT_known_to_cloudflare_000", "en");
    assert_eq!(code(&r), Code::StatsTokenInvalid);
    assert!(r.shown().contains("401"), "{}", r.shown());
    assert!(r.shown().contains("Nothing was stored"), "{}", r.shown());
    assert_eq!(secret(&fake, "STATS_READ_TOKEN"), None);
    assert_eq!(secret_puts(&fake), 0);
}

#[test]
fn a_token_without_analytics_read_is_a_403_message_naming_it() {
    let (fake, dir) = set_up(&["Account | Workers Scripts | Edit"]);
    let r = connect(&fake, &dir);
    assert_eq!(code(&r), Code::StatsTokenNoPermission);
    let msg = r.shown();
    assert!(
        msg.contains("403") && msg.contains("Account Analytics, Read"),
        "{msg}"
    );
    assert!(msg.contains("acc1"), "{msg}");
    assert_eq!(secret(&fake, "STATS_READ_TOKEN"), None);
    assert_eq!(secret_puts(&fake), 0);
}

#[test]
fn no_network_for_the_check_stores_nothing() {
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    fake.fail_on(&format!("POST {SQL}"), Failure::Drop);
    let r = connect(&fake, &dir);
    assert_eq!(code(&r), Code::StatsTokenUnchecked);
    assert!(
        r.shown().contains("run `blog stats connect` again"),
        "{}",
        r.shown()
    );
    assert_eq!(secret(&fake, "STATS_READ_TOKEN"), None);
    assert_eq!(secret_puts(&fake), 0);
    // Tried once only: a check, not a loop.
    assert_eq!(sql_checks(&fake).len(), 1);
}

#[test]
fn errors_that_echo_the_token_never_show_it() {
    // The check's reply repeats the Authorization header.
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    fake.fail_on(&format!("POST {SQL}"), Failure::EchoToken);
    let r = connect(&fake, &dir);
    assert!(r.result.is_err());
    assert!(r.shown().contains("[hidden]"), "{}", r.shown());
    assert_eq!(secret(&fake, "STATS_READ_TOKEN"), None);
    // The secret put's reply repeats its body (which holds the token).
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    fake.fail_body("STATS_READ_TOKEN", Failure::EchoBody);
    let r = connect(&fake, &dir);
    assert!(r.result.is_err());
    assert!(r.shown().contains("[hidden]"), "{}", r.shown());
}

#[test]
fn the_owners_own_api_token_is_refused_before_any_call() {
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    let before = fake.requests().len();
    let r = connect_as(&fake, &dir, GOOD, GOOD, "en");
    assert_eq!(code(&r), Code::StatsTokenIsApiToken);
    assert_eq!(fake.requests().len(), before);
    assert_eq!(secret(&fake, "STATS_READ_TOKEN"), None);
}

#[test]
fn another_sites_worker_or_a_token_that_cannot_edit_workers_gets_nothing() {
    // The folder's marker differs from the Worker's: someone else's Worker of the same name.
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    let path = dir.0.join("site.local.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    let marker = plumblog_cli::state::load(&dir.0)
        .unwrap()
        .unwrap()
        .script_marker
        .unwrap();
    std::fs::write(
        &path,
        text.replace(&marker, "0123456789abcdef0123456789abcdef"),
    )
    .unwrap();
    let r = connect(&fake, &dir);
    assert_eq!(code(&r), Code::AdminResetForeign);
    assert!(sql_checks(&fake).is_empty());
    assert_eq!(secret_puts(&fake), 0);

    // An owner token without Workers Scripts Edit cannot put the secret either.
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    let weak = "tok_WEAK_no_workers_0123456789ab";
    fake.state()
        .tokens
        .insert(weak.into(), Token::user(&["Account | D1 | Edit"]));
    let r = connect_as(&fake, &dir, weak, READ, "en");
    assert!(r.result.is_err(), "{}", r.out);
    assert_eq!(secret(&fake, "STATS_READ_TOKEN"), None);
    assert_eq!(secret_puts(&fake), 0);
}

#[test]
fn messages_come_in_the_owners_language() {
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    // The Vietnamese texts come from locales/vi.toml (source stays ASCII).
    let vi = Text::new("vi");
    let lead = |k| vi.t(k, &[]).split('.').next().unwrap().to_string();
    let bad = "tok_NOT_known_to_cloudflare_000";
    let r = connect_as(&fake, &dir, GOOD, bad, "vi");
    assert_eq!(code(&r), Code::StatsTokenInvalid);
    let nothing = lead(plumblog_i18n::key!("cli.error.stats_token_invalid"));
    assert!(
        !nothing.is_ascii() && r.shown().contains(&nothing),
        "{}",
        r.shown()
    );
    let r = connect_as(&fake, &dir, GOOD, READ, "vi");
    assert!(r.result.is_ok(), "{}", r.shown());
    let set = vi.t(
        plumblog_i18n::key!("cli.stats.connected"),
        &[
            ("name", "STATS_READ_TOKEN".into()),
            ("worker", "plumblog".into()),
        ],
    );
    assert!(!set.is_ascii() && r.out.contains(&set), "{}", r.out);
}

fn read(dir: &TempDir, env: Option<&str>) -> Result<String, Code> {
    let migs = migrations::bundled();
    let text = Text::new("en");
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: NOW,
        text: &text,
    };
    let env = env.map(str::to_string);
    stats::read_token(
        &dir.0,
        &|k| env.clone().filter(|_| k == "STATS_READ_TOKEN"),
        &cx,
    )
    // Only `[hidden]` can be printed; compare by what a check would send.
    .map(|t| format!("{t}"))
    .map_err(|e| {
        assert!(!e.message.contains("tok_"), "{}", e.message);
        e.code
    })
}

#[test]
fn a_token_in_env_file_is_the_one_stored_and_the_environment_wins() {
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    std::fs::write(dir.0.join(".env"), format!("STATS_READ_TOKEN={READ}\n")).unwrap();
    let migs = migrations::bundled();
    let text = Text::new("en");
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: NOW,
        text: &text,
    };
    let from_file = stats::read_token(&dir.0, &|_| None, &cx).unwrap();
    let mut c = client(&fake, GOOD);
    let mut buf = Vec::new();
    stats::connect(&mut c, None, &from_file, &cx, &mut buf).unwrap();
    assert_eq!(secret(&fake, "STATS_READ_TOKEN").as_deref(), Some(READ));
    let env_token = "tok_READ_from_environment_00000";
    fake.state()
        .tokens
        .insert(env_token.into(), Token::user(&[ANALYTICS_READ]));
    let from_env = stats::read_token(
        &dir.0,
        &|k| (k == "STATS_READ_TOKEN").then(|| env_token.into()),
        &cx,
    )
    .unwrap();
    stats::connect(&mut c, None, &from_env, &cx, &mut buf).unwrap();
    assert_eq!(
        secret(&fake, "STATS_READ_TOKEN").as_deref(),
        Some(env_token)
    );
    let out = String::from_utf8(buf).unwrap();
    assert!(!out.contains(READ) && !out.contains(env_token), "{out}");
}

#[test]
fn the_token_comes_from_the_environment_or_env_file_never_argv() {
    let dir = TempDir::new();
    assert_eq!(read(&dir, None), Err(Code::StatsTokenMissing));
    assert_eq!(read(&dir, Some("  ")), Err(Code::StatsTokenMissing));
    assert_eq!(
        read(&dir, Some("tok_has space")),
        Err(Code::StatsTokenMalformed)
    );
    assert_eq!(read(&dir, Some("tok_env")).as_deref(), Ok("[hidden]"));
    std::fs::write(dir.0.join(".env"), "STATS_READ_TOKEN=tok_file\n").unwrap();
    assert_eq!(read(&dir, None).as_deref(), Ok("[hidden]"));
    // The binary takes no value for it on the command line: clap refuses the argument (exit
    // 2) before any call. No credentials in its environment, so it could never reach
    // Cloudflare even if it did not.
    std::fs::remove_file(dir.0.join(".env")).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_blog"))
        .args(["stats", "connect", "tok_argv_value"])
        .env_clear()
        .env("PLUMBLOG_LANG", "en")
        .current_dir(&dir.0)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("[cli.args_invalid]: Unknown option or command"),
        "{stderr}"
    );
    // The refusal never echoes the stray value: it may be the secret itself.
    assert!(!stderr.contains("tok_argv_value"), "{stderr}");
}
