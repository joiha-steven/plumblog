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
    .unwrap()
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
    // The Worker also needs the account id for the SQL API's URL.
    assert_eq!(secret(&fake, "STATS_ACCOUNT_ID").as_deref(), Some("acc1"));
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
    assert_eq!(secret(&fake, "STATS_ACCOUNT_ID").as_deref(), Some("acc1"));
    assert_eq!(secret(&fake, "WEBHOOK_KEY"), webhook);
}

#[test]
fn a_half_done_connect_keeps_the_record_of_the_made_token() {
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    let marker = "SELECT count(*) FROM settings WHERE key = 'stats_token_id'";
    fake.exec(
        "db-1",
        "INSERT INTO settings (key, value_json, updated_at) VALUES ('stats_token_id', '\"old\"', 1)",
    );
    fake.fail_body("\"STATS_ACCOUNT_ID\"", Failure::Status(400));
    assert!(connect(&fake, &dir).result.is_err());
    assert_eq!(fake.count("db-1", marker), 1);
    assert!(connect(&fake, &dir).result.is_ok());
    assert_eq!(fake.count("db-1", marker), 0);
}

#[test]
fn a_wrong_token_is_a_401_message_and_nothing_is_stored() {
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    let r = connect_as(&fake, &dir, GOOD, "tok_NOT_known_to_cloudflare_000", "en");
    assert_eq!(code(&r), Code::StatsTokenInvalid);
    assert!(r.shown().contains("401"), "{}", r.shown());
    assert!(r.shown().contains("Nothing was stored"), "{}", r.shown());
    assert_eq!(secret(&fake, "STATS_READ_TOKEN"), None);
    assert_eq!(secret(&fake, "STATS_ACCOUNT_ID"), None);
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
    // About the token pasted for statistics, never the owner's API token.
    assert!(
        msg.contains("The token in STATS_READ_TOKEN may not read analytics"),
        "{msg}"
    );
    assert!(!msg.contains("API token"), "{msg}");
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

fn read(dir: &TempDir, env: Option<&str>) -> Result<Option<String>, Code> {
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
    .map(|t| t.map(|t| format!("{t}")))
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
    let from_file = stats::read_token(&dir.0, &|_| None, &cx).unwrap().unwrap();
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
    .unwrap()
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
    assert_eq!(read(&dir, None), Ok(None));
    assert_eq!(read(&dir, Some("  ")), Ok(None));
    assert_eq!(
        read(&dir, Some("tok_has space")),
        Err(Code::StatsTokenMalformed)
    );
    assert_eq!(read(&dir, Some("tok_env")), Ok(Some("[hidden]".into())));
    std::fs::write(dir.0.join(".env"), "STATS_READ_TOKEN=tok_file\n").unwrap();
    assert_eq!(read(&dir, None), Ok(Some("[hidden]".into())));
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

// --- `blog stats show` ---

/// NOW is 2026-09-21 (UTC): the default range is 2026-09-14 to 2026-09-20.
fn show_as(fake: &Fake, dir: &TempDir, opts: &stats::Show, lang: &str) -> Ran {
    let mut c = client(fake, GOOD);
    let migs = migrations::bundled();
    let text = Text::new(lang);
    let cx = Context {
        dir: &dir.0,
        migrations: &migs,
        now_ms: NOW,
        text: &text,
    };
    let mut buf = Vec::new();
    let result = stats::show(&mut c, None, opts, &cx, &mut buf);
    Ran {
        result,
        out: String::from_utf8(buf).unwrap(),
    }
}

fn show(fake: &Fake, dir: &TempDir) -> Ran {
    show_as(fake, dir, &stats::Show::default(), "en")
}

fn seed(fake: &Fake, sql: &str) {
    let st = fake.state();
    st.sqlite
        .get("db-1")
        .unwrap()
        .execute_batch(&format!("PRAGMA foreign_keys = OFF; {sql}"))
        .unwrap();
}

const SEED_ROWS: &str = "
INSERT INTO plugins (id, enabled, updated_at) VALUES ('stats', 1, 1);
INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
  VALUES (1, 'post', 1, 'en', 'alpha', 'published', 1, 1, 'Alpha', 'x', '<p>x</p>', 1, 1),
         (2, 'post', 2, 'en', 'beta', 'published', 1, 1, 'Beta', 'x', '<p>x</p>', 1, 1);
INSERT INTO stats_daily (day, kind, key, visitors, views, depth_views, reached_25, reached_50, reached_75, reached_100, engaged_ms_median) VALUES
  ('2026-09-14', 'site', '', 3, 6, 4, 4, 3, 3, 2, 2000),
  ('2026-09-18', 'site', '', 5, 10, 6, 6, 5, 4, 3, 4000),
  ('2026-09-21', 'site', '', 90, 99, 0, 0, 0, 0, 0, NULL),
  ('2026-09-14', 'post', '1', 3, 4, 3, 3, 2, 2, 1, NULL),
  ('2026-09-18', 'post', '1', 4, 6, 3, 3, 3, 2, 2, NULL),
  ('2026-09-18', 'post', '2', 2, 6, 4, 4, 3, 2, 2, NULL),
  ('2026-09-14', 'channel', 'direct', 3, 4, 0, 0, 0, 0, 0, NULL),
  ('2026-09-18', 'channel', 'direct', 3, 5, 0, 0, 0, 0, 0, NULL),
  ('2026-09-18', 'channel', 'search', 2, 2, 0, 0, 0, 0, 0, NULL),
  ('2026-09-18', 'channel', '(other)', 0, 3, 0, 0, 0, 0, 0, NULL),
  ('2026-09-18', 'country', 'VN', 2, 7, 0, 0, 0, 0, 0, NULL);
";

#[test]
fn show_prints_finished_days_totals_top_posts_and_keys_and_never_today() {
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    seed(&fake, SEED_ROWS);
    let before = fake.requests().len();
    let r = show(&fake, &dir);
    assert!(r.result.is_ok(), "{}", r.shown());
    let o = &r.out;
    assert!(
        o.contains("Statistics 2026-09-14 to 2026-09-20, finished days only (2 of 7 days)."),
        "{o}"
    );
    assert!(
        o.contains("Visitors 8 (a reader back on another day counts again), views 16."),
        "{o}"
    );
    assert!(o.contains("measured on 63% of views; of those, 50% were read to the end. Engaged time, median: 4.0 s."), "{o}");
    assert!(o.contains("  Alpha: 10 views, 50% read to the end"), "{o}");
    assert!(
        o.find("Alpha").unwrap() < o.find("Beta").unwrap(),
        "most viewed first: {o}"
    );
    assert!(
        o.contains("Top channels:\n  direct: 9 views\n  search: 2 views\n"),
        "{o}"
    );
    assert!(!o.contains("(other)"), "{o}");
    assert!(o.contains("Top countries:\n  VN: 7 views"), "{o}");
    assert!(
        !o.contains("Top referrers"),
        "empty groups are left out: {o}"
    );
    assert!(!o.contains("99"), "today's row is never read: {o}");
    assert!(
        o.contains("Today's estimate is in the admin and in the MCP tool stats_get."),
        "{o}"
    );
    // Read only: no secret put, nothing but the lookups and D1 reads.
    assert!(
        fake.requests()[before..]
            .iter()
            .all(|r| r.method != "PUT" || r.path.ends_with("/query")),
        "only reads"
    );
}

#[test]
fn show_a_post_lists_its_days_and_read_through() {
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    seed(&fake, SEED_ROWS);
    let opts = stats::Show {
        post: Some(1),
        ..stats::Show::default()
    };
    let r = show_as(&fake, &dir, &opts, "en");
    assert!(r.result.is_ok(), "{}", r.shown());
    let o = &r.out;
    assert!(
        o.contains("Post 1 \"Alpha\", 2026-09-14 to 2026-09-20: 10 views, 7 visitors."),
        "{o}"
    );
    assert!(
        o.contains("  2026-09-14: 4 views, 3 visitors\n  2026-09-18: 6 views, 4 visitors"),
        "{o}"
    );
    assert!(
        o.contains("Read through (of 6 views measured): 25% 100%, 50% 83%, 75% 67%, 100% 50%."),
        "{o}"
    );
    let opts = stats::Show {
        post: Some(77),
        ..stats::Show::default()
    };
    assert!(
        show_as(&fake, &dir, &opts, "en")
            .out
            .contains("No post with id 77.")
    );
}

#[test]
fn show_json_is_one_machine_readable_line() {
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    seed(&fake, SEED_ROWS);
    let opts = stats::Show {
        json: true,
        from: Some("2026-09-14".into()),
        to: Some("2026-09-18".into()),
        ..stats::Show::default()
    };
    let r = show_as(&fake, &dir, &opts, "en");
    let v: serde_json::Value = serde_json::from_str(r.out.trim()).expect(&r.out);
    assert_eq!(v["views"], 16);
    assert_eq!(v["visitors"], 8);
    assert_eq!(v["read_to_end_pct"], 50);
    assert_eq!(v["engaged_ms_median"], 4000);
    assert_eq!(v["posts"][0]["title"], "Alpha");
    assert_eq!(v["channel"][0]["key"], "direct");
    assert_eq!(v["channel"][0]["views"], 9);
}

#[test]
fn show_says_plainly_when_the_plugin_is_off_or_nothing_is_rolled_up() {
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    let r = show(&fake, &dir);
    assert!(r.out.contains("The stats plugin is off"), "{}", r.out);
    seed(
        &fake,
        "INSERT INTO plugins (id, enabled, updated_at) VALUES ('stats', 1, 1);",
    );
    let r = show(&fake, &dir);
    assert!(r.result.is_ok());
    assert!(
        r.out
            .contains("No finished days with statistics between 2026-09-14 and 2026-09-20"),
        "{}",
        r.out
    );
}

#[test]
fn show_refuses_bad_dates_and_ids_before_any_request() {
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    let before = fake.requests().len();
    let bad = |from: Option<&str>, to: Option<&str>, post: Option<i64>| {
        let opts = stats::Show {
            from: from.map(Into::into),
            to: to.map(Into::into),
            post,
            json: false,
        };
        let r = show_as(&fake, &dir, &opts, "en");
        assert_eq!(code(&r), Code::ArgsInvalid, "{from:?} {to:?} {post:?}");
    };
    bad(Some("2026-9-1"), None, None);
    bad(Some("2026-02-30"), None, None);
    bad(Some("x'; DROP TABLE posts; --"), None, None);
    bad(Some("2026-09-18"), Some("2026-09-14"), None);
    bad(None, Some("2026-09-22"), None);
    bad(Some("2025-08-01"), Some("2026-09-20"), None);
    bad(None, None, Some(0));
    assert_eq!(fake.requests().len(), before);
    // Today is allowed as the last day, but it is cut to yesterday (see the test below).
    let ok = stats::Show {
        to: Some("2026-09-21".into()),
        ..stats::Show::default()
    };
    assert!(show_as(&fake, &dir, &ok, "en").result.is_ok());
}

const NO_DEPTH_ROWS: &str = "
INSERT INTO plugins (id, enabled, updated_at) VALUES ('stats', 1, 1);
INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at)
  VALUES (1, 'post', 1, 'en', 'alpha', 'published', 1, 1, 'Alpha', 'x', '<p>x</p>', 1, 1);
INSERT INTO stats_daily (day, kind, key, visitors, views, depth_views, reached_25, reached_50, reached_75, reached_100, engaged_ms_median) VALUES
  ('2026-09-18', 'site', '', 5, 10, 0, 0, 0, 0, 0, NULL),
  ('2026-09-18', 'post', '1', 4, 6, 0, 0, 0, 0, 0, NULL);
";

#[test]
fn show_never_prints_a_percent_sign_after_n_a() {
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    seed(&fake, NO_DEPTH_ROWS);
    for (lang, na) in [("en", "n/a"), ("vi", "kh\u{f4}ng c\u{f3}")] {
        for post in [None, Some(1)] {
            let opts = stats::Show {
                post,
                ..stats::Show::default()
            };
            let r = show_as(&fake, &dir, &opts, lang);
            assert!(r.result.is_ok(), "{}", r.shown());
            assert!(r.out.contains(na), "{lang} {post:?}: {}", r.out);
            assert!(
                !r.out.contains(&format!("{na}%")),
                "{lang} {post:?}: {}",
                r.out
            );
        }
    }
}

#[test]
fn show_cuts_an_end_of_today_to_yesterday_and_counts_only_finished_days() {
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    seed(&fake, SEED_ROWS);
    let opts = stats::Show {
        from: Some("2026-09-15".into()),
        to: Some("2026-09-21".into()),
        ..stats::Show::default()
    };
    let r = show_as(&fake, &dir, &opts, "en");
    assert!(r.result.is_ok(), "{}", r.shown());
    let o = &r.out;
    assert!(
        o.contains("Today is not finished, so the range ends yesterday, 2026-09-20."),
        "{o}"
    );
    assert!(
        o.contains("Statistics 2026-09-15 to 2026-09-20, finished days only (1 of 6 days)."),
        "{o}"
    );
    assert!(!o.contains("99"), "today's row stays out: {o}");
    // A range that already ends on a finished day says nothing about it.
    assert!(!show(&fake, &dir).out.contains("Today is not finished"));
    let vi = show_as(&fake, &dir, &opts, "vi");
    assert!(
        vi.out
            .contains("H\u{f4}m nay ch\u{1b0}a k\u{1ebf}t th\u{fa}c"),
        "{}",
        vi.out
    );
}

#[test]
fn show_says_the_figures_are_approximate_when_a_day_was_sampled() {
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    seed(&fake, SEED_ROWS);
    assert!(!show(&fake, &dir).out.contains("approximate"));
    seed(
        &fake,
        "INSERT INTO stats_daily (day, kind, key, visitors, views, depth_views, reached_25, reached_50, reached_75, reached_100, engaged_ms_median)
           VALUES ('2026-09-18', 'sampled', '', 0, 4, 0, 0, 0, 0, 0, NULL);",
    );
    let r = show(&fake, &dir);
    assert!(
        r.out
            .contains("sampled some of these days, so the figures are approximate."),
        "{}",
        r.out
    );
    // The sampled marker is not a day: still 2 finished days.
    assert!(r.out.contains("(2 of 7 days)"), "{}", r.out);
    let post = stats::Show {
        post: Some(1),
        ..stats::Show::default()
    };
    assert!(
        show_as(&fake, &dir, &post, "en")
            .out
            .contains("approximate")
    );
    let json = stats::Show {
        json: true,
        ..stats::Show::default()
    };
    let v: serde_json::Value =
        serde_json::from_str(show_as(&fake, &dir, &json, "en").out.trim()).unwrap();
    assert_eq!(v["approximate"], true);
    let vi = show_as(&fake, &dir, &stats::Show::default(), "vi");
    assert!(vi.out.contains("l\u{1ea5}y m\u{1eab}u"), "{}", vi.out);
}

#[test]
fn show_speaks_vietnamese_too() {
    let (fake, dir) = set_up(&[ANALYTICS_READ]);
    seed(&fake, SEED_ROWS);
    let r = show_as(&fake, &dir, &stats::Show::default(), "vi");
    assert!(
        r.out
            .contains("Th\u{1ed1}ng k\u{ea} 2026-09-14 \u{111}\u{1ebf}n 2026-09-20"),
        "{}",
        r.out
    );
    assert!(
        r.out
            .contains("B\u{e0}i \u{111}\u{1ecd}c nhi\u{1ec1}u nh\u{1ea5}t:"),
        "{}",
        r.out
    );
}
