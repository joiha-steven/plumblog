//! `blog plugin on | off | remove` and `blog theme remove` against a fake of the site's routes:
//! what is sent, the screen's rules held before anything changes, and the plain messages.

use plumblog_auth::base64url;
use plumblog_cli::setup::Failure;
use plumblog_cli::state::{self, SiteState};
use plumblog_cli::text::{Code, Text};
use plumblog_cli::theme::install::Env;
use plumblog_cli::theme::switch::{
    Ctx, RemoveArgs, SwitchArgs, ThemeRemoveArgs, remove_plugin_to, remove_theme_to, switch_to,
};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

const CF: &str = "cf-secret-token-of-this-folder";

/// `(method path, body)` of every call, in order.
type Calls = Arc<Mutex<Vec<(String, String)>>>;

struct Site {
    dir: PathBuf,
    base: String,
    calls: Calls,
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// What the fake answers to a write (`PUT`, `DELETE`, `POST`): status and body by request line.
type Writes = fn(&str) -> (u16, String);

const PLUGINS: &str = r#"{"plugins":[
 {"name":"reading-time","enabled":false,"server":null},
 {"name":"views","enabled":true,"server":null},
 {"name":"badge","enabled":false,"server":{"events":[]}},
 {"name":"busy","enabled":true,"server":null}]}"#;

const PACKAGES: &str = r#"{"packages":[
 {"kind":"plugin","id":"you/badge","version":"1.0.0","server":{"events":[]}},
 {"kind":"plugin","id":"you/badge","version":"1.1.0","server":{"events":[]}},
 {"kind":"plugin","id":"you/busy","version":"1.0.0"},
 {"kind":"plugin","id":"a/twin","version":"1.0.0"},
 {"kind":"plugin","id":"b/twin","version":"1.0.0"},
 {"kind":"plugin","id":"you/plain","version":"1.0.0"},
 {"kind":"theme","id":"you/paper","version":"1.0.0"}]}"#;

fn ok(_: &str) -> (u16, String) {
    (204, String::new())
}

impl Site {
    fn start(writes: Writes) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "plumblog-switch-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let calls: Calls = Arc::default();
        let shared = Arc::clone(&calls);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let calls = Arc::clone(&shared);
                thread::spawn(move || serve(&stream, &calls, writes));
            }
        });
        let saved = SiteState {
            origin: Some("https://blog.example.com".into()),
            ..SiteState::default()
        };
        state::save(&dir, &saved, &[]).unwrap();
        Self { dir, base, calls }
    }

    fn run<T>(&self, cf: Option<&str>, f: impl FnOnce(&Ctx, &mut Vec<u8>) -> T) -> (T, String) {
        let text = Text::new("en");
        let env = Env {
            token: Some(format!("plb_{}", base64url::encode(&[7u8; 32]))),
            base: Some(self.base.clone()),
        };
        let cf = || {
            cf.map(str::to_string)
                .ok_or_else(|| (Code::TokenMissing, "No CLOUDFLARE_API_TOKEN.".to_string()))
        };
        let c = Ctx {
            text: &text,
            site: &self.dir,
            env: &env,
            cf: &cf,
        };
        let mut out = Vec::new();
        let r = f(&c, &mut out);
        (r, String::from_utf8(out).unwrap())
    }

    /// The calls that change something.
    fn writes(&self) -> Vec<(String, String)> {
        let all = self.calls.lock().unwrap();
        all.iter()
            .filter(|(line, _)| !line.starts_with("GET "))
            .cloned()
            .collect()
    }

    fn lines(&self) -> Vec<String> {
        self.writes().into_iter().map(|(line, _)| line).collect()
    }
}

fn serve(stream: &TcpStream, calls: &Calls, writes: Writes) {
    let mut reader = BufReader::new(stream);
    loop {
        let mut first = String::new();
        if reader.read_line(&mut first).unwrap_or(0) == 0 {
            return;
        }
        let line: Vec<&str> = first.split(' ').take(2).collect();
        let line = line.join(" ");
        let mut length = 0;
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                break;
            }
            if let Some(v) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                length = v.trim().parse().unwrap_or(0);
            }
        }
        let mut body = vec![0; length];
        if reader.read_exact(&mut body).is_err() {
            return;
        }
        calls
            .lock()
            .unwrap()
            .push((line.clone(), String::from_utf8_lossy(&body).into_owned()));
        let (status, answer) = match line.as_str() {
            "GET /api/v1/plugins" => (200, PLUGINS.to_string()),
            "GET /api/v1/packages" => (200, PACKAGES.to_string()),
            other => writes(other),
        };
        let reply = format!(
            "HTTP/1.1 {status} x\r\nContent-Length: {}\r\n\r\n{answer}",
            answer.len()
        );
        if (&*stream).write_all(reply.as_bytes()).is_err() {
            return;
        }
    }
}

fn switch(site: &Site, name: &str, want: bool, cf: Option<&str>) -> (Result<(), Failure>, String) {
    let a = SwitchArgs { name: name.into() };
    site.run(cf, |c, out| switch_to(c, &a, want, out))
}

fn remove(
    site: &Site,
    name: &str,
    yes: bool,
    answer: Option<&str>,
    cf: Option<&str>,
) -> (Result<(), Failure>, String) {
    let a = RemoveArgs {
        name: name.into(),
        yes,
    };
    let mut answer = answer.map(str::as_bytes);
    site.run(cf, |c, out| {
        let input = answer.as_mut().map(|a| a as &mut dyn BufRead);
        remove_plugin_to(c, &a, input, out)
    })
}

#[test]
fn a_plugin_is_switched_on_and_off_without_a_cloudflare_token() {
    let site = Site::start(ok);
    let (r, out) = switch(&site, "reading-time", true, Some(CF));
    r.unwrap();
    assert_eq!(out, "reading-time is on.\n");
    let (r, out) = switch(&site, "views", false, Some(CF));
    r.unwrap();
    assert!(out.starts_with("views is off."), "{out}");
    let writes = site.writes();
    assert_eq!(writes[0].0, "PUT /api/v1/plugins/reading-time");
    assert_eq!(writes[0].1, r#"{"enabled":true}"#);
    assert_eq!(writes[1].1, r#"{"enabled":false}"#);
}

#[test]
fn a_name_the_site_does_not_list_changes_nothing() {
    let site = Site::start(ok);
    let e = switch(&site, "nope", false, None).0.unwrap_err();
    assert!(e.message.contains("no plugin named nope"), "{}", e.message);
    assert!(e.message.contains("reading-time"), "{}", e.message);
    assert!(site.writes().is_empty());
}

#[test]
fn a_background_part_takes_the_cloudflare_token_and_needs_it_to_go_on() {
    let site = Site::start(ok);
    let e = switch(&site, "badge", true, None).0.unwrap_err();
    assert!(e.message.contains("CLOUDFLARE_API_TOKEN"), "{}", e.message);
    assert!(site.writes().is_empty());

    let (r, out) = switch(&site, "badge", true, Some(CF));
    r.unwrap();
    assert!(!out.contains(CF), "{out}");
    assert!(site.writes()[0].1.contains(CF));
}

#[test]
fn off_that_could_not_redeploy_is_off_and_says_what_is_left() {
    let site = Site::start(|_| {
        (
            200,
            r#"{"redeploy":{"error":"update.token_missing"}}"#.into(),
        )
    });
    let e = switch(&site, "badge", false, None).0.unwrap_err();
    assert_eq!(e.code, Code::PluginsIncomplete);
    assert!(e.message.contains("badge is off"), "{}", e.message);
    assert!(e.message.contains("update.token_missing"), "{}", e.message);
}

#[test]
fn the_screens_refusals_keep_their_codes() {
    let site = Site::start(|_| (409, r#"{"error":"plugin.needs_paid"}"#.into()));
    let e = switch(&site, "reading-time", true, None).0.unwrap_err();
    assert!(e.message.contains("Workers Paid"), "{}", e.message);
    assert!(e.message.contains("plugin.needs_paid"), "{}", e.message);

    let site = Site::start(|_| (503, r#"{"error":"plugin.uninstall_unanswered"}"#.into()));
    let e = remove(&site, "plain", true, None, None).0.unwrap_err();
    assert!(
        e.message.contains("plugin.uninstall_unanswered"),
        "{}",
        e.message
    );
}

#[test]
fn remove_wants_the_plugin_off() {
    let site = Site::start(ok);
    let e = remove(&site, "busy", true, None, None).0.unwrap_err();
    assert!(e.message.contains("blog plugin off busy"), "{}", e.message);
    assert!(e.message.contains("package.in_use"), "{}", e.message);
    assert!(site.writes().is_empty());
}

#[test]
fn remove_asks_first() {
    let site = Site::start(ok);
    let e = remove(&site, "plain", false, None, None).0.unwrap_err();
    assert!(e.message.contains("--yes"), "{}", e.message);
    let (r, out) = remove(&site, "you/plain", false, Some("n\n"), None);
    r.unwrap();
    assert!(out.contains("Nothing changed."), "{out}");
    assert!(site.writes().is_empty());

    let (r, out) = remove(&site, "plain", false, Some("y\n"), None);
    r.unwrap();
    assert!(out.contains("Removed you/plain."), "{out}");
    assert_eq!(site.lines(), ["DELETE /api/v1/packages/plugins/you/plain"]);
}

#[test]
fn removing_a_background_plugin_redeploys_the_plugin_worker() {
    let site = Site::start(ok);
    let (r, out) = remove(&site, "badge", true, None, Some(CF));
    r.unwrap();
    assert!(out.contains("cannot be undone"), "{out}");
    assert!(!out.contains(CF), "{out}");
    let writes = site.writes();
    let lines: Vec<&str> = writes.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(
        lines,
        [
            "POST /api/v1/packages/plugins/you/badge",
            "POST /api/v1/plugins/jobs/deploy"
        ]
    );
    // The removal carries the token, so the site can run the plugin's own uninstall hook.
    assert!(writes[0].1.contains(CF), "{}", writes[0].1);
}

#[test]
fn a_failed_redeploy_after_a_remove_says_it_is_removed() {
    let site = Site::start(|line| match line {
        "POST /api/v1/plugins/jobs/deploy" => (
            502,
            format!(r#"{{"error":"update.cloudflare_error","token":"{CF}"}}"#),
        ),
        _ => (204, String::new()),
    });
    let e = remove(&site, "badge", true, None, Some(CF)).0.unwrap_err();
    assert_eq!(e.code, Code::PluginsIncomplete);
    assert!(e.message.contains("you/badge is removed"), "{}", e.message);
    assert!(e.message.contains("blog deploy"), "{}", e.message);
    assert!(!e.message.contains(CF), "{}", e.message);
}

#[test]
fn removing_a_background_plugin_needs_the_cloudflare_token_before_it_deletes() {
    let site = Site::start(ok);
    let e = remove(&site, "badge", true, None, None).0.unwrap_err();
    assert_eq!(e.code, Code::TokenMissing);
    assert!(e.message.contains("Nothing was changed."), "{}", e.message);
    assert!(
        e.message.contains("No CLOUDFLARE_API_TOKEN."),
        "{}",
        e.message
    );
    assert!(site.writes().is_empty());
}

#[test]
fn only_one_installed_plugin_can_be_meant() {
    let site = Site::start(ok);
    for (name, want) in [
        ("views", "comes with the blog"),
        ("nope", "No installed plugin"),
        ("twin", "a/twin, b/twin"),
    ] {
        let e = remove(&site, name, true, None, None).0.unwrap_err();
        assert!(e.message.contains(want), "{name}: {}", e.message);
    }
    assert!(site.writes().is_empty());
}

fn remove_theme(site: &Site, target: &str, yes: bool) -> (Result<(), Failure>, String) {
    let a = ThemeRemoveArgs {
        target: target.into(),
        yes,
    };
    site.run(None, |c, out| remove_theme_to(c, &a, None, out))
}

#[test]
fn a_theme_version_is_removed_unless_it_is_in_use() {
    let site = Site::start(ok);
    let (r, out) = remove_theme(&site, "you/paper@1.0.0", true);
    r.unwrap();
    assert!(out.contains("Removed you/paper 1.0.0."), "{out}");
    assert_eq!(
        site.lines(),
        ["DELETE /api/v1/packages/themes/you/paper/1.0.0"]
    );

    let site = Site::start(|_| (409, r#"{"error":"package.in_use"}"#.into()));
    let e = remove_theme(&site, "you/paper@1.0.0", true).0.unwrap_err();
    assert!(e.message.contains("in use"), "{}", e.message);
}

#[test]
fn a_target_that_could_change_the_address_is_refused_before_any_call() {
    let site = Site::start(ok);
    for target in [
        "you/paper",
        "paper@1",
        "../x@1",
        "you/paper@../..",
        "a/b?c@1",
    ] {
        let e = remove_theme(&site, target, true).0.unwrap_err();
        assert!(
            e.message.contains("is not id@version"),
            "{target}: {}",
            e.message
        );
    }
    assert!(site.calls.lock().unwrap().is_empty());
}

#[test]
fn a_token_the_site_refuses_is_said_in_plain_words() {
    let refuse: [Writes; 2] = [
        |_| (401, r#"{"error":"auth.unauthorized"}"#.into()),
        |_| (403, r#"{"error":"auth.forbidden"}"#.into()),
    ];
    for status in refuse {
        let site = Site::start(status);
        let messages = [
            switch(&site, "reading-time", true, None).0.unwrap_err(),
            remove(&site, "plain", true, None, None).0.unwrap_err(),
            remove_theme(&site, "you/paper@1.0.0", true).0.unwrap_err(),
        ];
        for e in messages {
            assert!(e.message.contains("token"), "{}", e.message);
        }
    }
}

#[test]
fn a_site_that_does_not_answer_is_said_and_nothing_is_claimed() {
    let mut site = Site::start(ok);
    // Nothing listens on port 1.
    site.base = "http://127.0.0.1:1".into();
    let (r, out) = switch(&site, "reading-time", true, None);
    assert_eq!(r.unwrap_err().code, Code::SiteApi);
    assert!(out.is_empty(), "{out}");
    assert!(remove(&site, "plain", true, None, None).0.is_err());
    let (r, out) = remove_theme(&site, "you/paper@1.0.0", true);
    assert!(r.is_err());
    assert!(!out.contains("Removed"), "{out}");
}

#[test]
fn a_theme_that_is_not_there_is_named_and_one_is_not_removed_unasked() {
    let site = Site::start(|_| (404, r#"{"error":"not_found"}"#.into()));
    let e = remove_theme(&site, "you/paper@9.9.9", true).0.unwrap_err();
    assert!(e.message.contains("9.9.9"), "{}", e.message);

    let site = Site::start(ok);
    let e = remove_theme(&site, "you/paper@1.0.0", false).0.unwrap_err();
    assert!(e.message.contains("--yes"), "{}", e.message);
    assert!(site.writes().is_empty());
}
