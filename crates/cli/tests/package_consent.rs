//! The question before an uploaded package's code runs, in `blog theme install | use` and
//! `blog plugin install | use | on`, against a fake of the site's lists: when it is asked, that a
//! no or no one to ask changes nothing, and when it is not asked.

use plumblog_auth::base64url;
use plumblog_cli::package::pack::{PackArgs, pack_as};
use plumblog_cli::setup::Failure;
use plumblog_cli::state::{self, SiteState};
use plumblog_cli::text::Text;
use plumblog_cli::theme;
use plumblog_cli::theme::consent::Ask;
use plumblog_cli::theme::install::{Env, InstallArgs, UseArgs, install_to, use_to};
use plumblog_cli::theme::plugin;
use plumblog_cli::theme::switch::{Ctx, SwitchArgs, switch_to};
use plumblog_model::package_store::PackageKind;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

const PACKAGES: &str = r#"{"theme_api":{"min":2,"max":3},"packages":[
 {"kind":"theme","id":"you/paper","version":"1.0.0","status":"previous"},
 {"kind":"theme","id":"you/paper","version":"1.1.0","status":"active"},
 {"kind":"theme","id":"you/paper","version":"1.2.0","status":"installed"},
 {"kind":"plugin","id":"you/badge","version":"1.0.0","status":"active"},
 {"kind":"plugin","id":"you/badge","version":"2.0.0","status":"installed"},
 {"kind":"plugin","id":"you/quiet","version":"1.0.0","status":"active"},
 {"kind":"plugin","id":"you/quiet","version":"2.0.0","status":"installed"},
 {"kind":"plugin","id":"you/paused","version":"1.0.0","status":"installed","stopped":true},
 {"kind":"plugin","id":"you/toc","version":"1.0.0","status":"installed"},
 {"kind":"plugin","id":"you/digest","version":"1.0.0","status":"active"},
 {"kind":"plugin","id":"you/digest","version":"2.0.0","status":"installed","hosts":["cdn.example"],
  "server":{"events":["daily"],"hosts":["api.example"],"permissions":["comments.read"],"plan":"free"}}]}"#;

const PLUGINS: &str = r#"{"plugins":[
 {"name":"badge","enabled":true,"uploaded":true},
 {"name":"paused","enabled":true,"uploaded":true},
 {"name":"hello","enabled":true,"uploaded":true},
 {"name":"quiet","enabled":false,"uploaded":true},
 {"name":"digest","enabled":true,"uploaded":true},
 {"name":"mailer","enabled":false,"uploaded":true,"server":{"events":["hourly","post.published"],
  "hosts":["mail.example"],"permissions":["posts.read"],"browser_hosts":[]}},
 {"name":"toc","enabled":false,"uploaded":false}]}"#;

const CAN: &str = "may run its own code on your blog";
const ASKED: &str = "Go on? [y/N]";

struct Site {
    dir: PathBuf,
    base: String,
    writes: Arc<Mutex<Vec<String>>>,
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

type Said = (Result<(), Failure>, String);

impl Site {
    fn start() -> Self {
        Self::listing(PLUGINS)
    }

    fn listing(plugins: &'static str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "plumblog-consent-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let writes: Arc<Mutex<Vec<String>>> = Arc::default();
        let shared = Arc::clone(&writes);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let writes = Arc::clone(&shared);
                thread::spawn(move || serve(&stream, &writes, plugins));
            }
        });
        let saved = SiteState {
            origin: Some(base.clone()),
            ..SiteState::default()
        };
        state::save(&dir, &saved, &[]).unwrap();
        Self { dir, base, writes }
    }

    fn env(&self) -> Env {
        Env {
            token: Some(format!("plb_{}", base64url::encode(&[7u8; 32]))),
            base: Some(self.base.clone()),
        }
    }

    /// Runs a command whose owner types `answer` (`None`: no one is there).
    fn run(
        &self,
        answer: Option<&str>,
        f: impl FnOnce(&Text, &Env, Option<&mut dyn BufRead>, &mut Vec<u8>) -> Result<(), Failure>,
    ) -> Said {
        let mut typed = answer.map(str::as_bytes);
        let input = typed.as_mut().map(|a| a as &mut dyn BufRead);
        let mut out = Vec::new();
        let r = f(&Text::new("en"), &self.env(), input, &mut out);
        (r, String::from_utf8(out).unwrap())
    }

    fn use_theme(&self, target: Option<&str>, yes: bool, answer: Option<&str>) -> Said {
        let a = UseArgs {
            target: target.map(str::to_string),
            default: target.is_none(),
            yes,
        };
        self.run(answer, |text, env, input, out| {
            use_to(text, &self.dir, env, &a, input, out)
        })
    }

    fn use_plugin(&self, target: &str, answer: Option<&str>) -> Said {
        let a = plugin::UseArgs {
            target: Some(target.into()),
            off: None,
            accept_hosts: vec![],
            accept_permissions: vec![],
            yes: false,
        };
        self.run(answer, |text, env, input, out| {
            plugin::use_to(text, &self.dir, env, &a, input, out)
        })
    }

    fn switch(&self, name: &str, want: bool, yes: bool, answer: Option<&str>) -> Said {
        let a = SwitchArgs { name: name.into() };
        self.run(answer, |text, env, input, out| {
            let cf = || Ok("cloudflare-token".to_string());
            let c = Ctx {
                text,
                site: &self.dir,
                env,
                cf: &cf,
            };
            switch_to(&c, &a, want, Ask { yes, input }, out)
        })
    }

    fn pack(&self, kind: PackageKind, dir: PathBuf) -> PathBuf {
        let a = PackArgs {
            dir,
            key: None,
            out: self.dir.clone(),
        };
        pack_as(&Text::new("en"), kind, &a, &mut vec![]).unwrap()
    }

    /// Whether anything was sent that changes the site; forgets it.
    fn changed(&self) -> bool {
        !std::mem::take(&mut *self.writes.lock().unwrap()).is_empty()
    }
}

fn serve(stream: &TcpStream, writes: &Mutex<Vec<String>>, plugins: &str) {
    let mut reader = BufReader::new(stream);
    loop {
        let mut first = String::new();
        if reader.read_line(&mut first).unwrap_or(0) == 0 {
            return;
        }
        let line = first.split(' ').take(2).collect::<Vec<_>>().join(" ");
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
        let answer = match line.as_str() {
            "GET /api/v1/plugins" => plugins,
            "GET /api/v1/packages" => PACKAGES,
            _ => {
                writes.lock().unwrap().push(line);
                r#"{"packages":[],"hosts":[]}"#
            }
        };
        let reply = format!(
            "HTTP/1.1 200 x\r\nContent-Length: {}\r\n\r\n{answer}",
            answer.len()
        );
        if (&*stream).write_all(reply.as_bytes()).is_err() {
            return;
        }
    }
}

/// `r` stopped for want of an answer, naming the flag, with nothing sent.
fn stopped(site: &Site, (r, out): Said) {
    let e = r.expect_err(&out);
    assert!(e.message.contains("--yes"), "{}", e.message);
    assert!(e.message.contains("owner agrees"), "{}", e.message);
    assert!(out.contains(CAN), "the words come first: {out}");
    assert!(!site.changed(), "nothing was sent");
}

/// It went through; `asked`: with the question.
fn went(site: &Site, (r, out): Said, asked: bool) {
    r.unwrap_or_else(|e| panic!("{} {out}", e.message));
    assert_eq!(out.contains(ASKED), asked, "{out}");
    assert!(site.changed(), "{out}");
}

fn declined(site: &Site, (r, out): Said) {
    r.unwrap_or_else(|e| panic!("{}", e.message));
    assert!(out.contains("Nothing changed."), "{out}");
    assert!(!site.changed(), "{out}");
}

#[test]
fn a_theme_version_that_never_ran_is_asked_about_before_it_is_used() {
    let site = Site::start();
    let new = Some("you/paper@1.2.0");
    stopped(&site, site.use_theme(new, false, None));
    declined(&site, site.use_theme(new, false, Some("\n")));
    let said = site.use_theme(new, false, Some("y\n"));
    assert!(said.1.contains("you/paper may run"), "{}", said.1);
    assert_eq!(said.1.matches(ASKED).count(), 1, "asked once");
    went(&site, said, true);
    let said = site.use_theme(new, true, None);
    assert!(said.1.contains(CAN), "--yes still says it: {}", said.1);
    went(&site, said, false);
}

#[test]
fn going_back_to_a_version_that_ran_or_to_the_default_theme_is_not_asked_about() {
    let site = Site::start();
    for target in [Some("you/paper@1.0.0"), Some("you/paper@1.1.0"), None] {
        let said = site.use_theme(target, false, None);
        assert!(!said.1.contains(CAN), "{target:?}: {}", said.1);
        went(&site, said, false);
    }
}

#[test]
fn a_theme_folder_is_asked_about_before_a_file_goes_up() {
    let site = Site::start();
    let dir = site.dir.join("paper");
    theme::new(&Text::new("en"), &dir, None).unwrap();
    let install = |no_activate, answer| {
        let a = InstallArgs {
            dir: dir.clone(),
            no_activate,
            yes: false,
        };
        site.run(answer, |text, env, input, out| {
            install_to(text, &site.dir, env, &a, input, out)
        })
    };
    stopped(&site, install(false, None));
    declined(&site, install(false, Some("n\n")));
    went(&site, install(false, Some("yes\n")), true);
    // Only installed: none of it runs, and `blog theme use` asks.
    let said = install(true, None);
    assert!(!said.1.contains(CAN), "{}", said.1);
    went(&site, said, false);
}

#[test]
fn a_theme_zip_is_asked_about_before_it_is_sent() {
    let site = Site::start();
    let dir = site.dir.join("paper");
    theme::new(&Text::new("en"), &dir, None).unwrap();
    let zip = site.pack(PackageKind::Theme, dir);
    let install = |no_activate, answer| {
        let a = InstallArgs {
            dir: zip.clone(),
            no_activate,
            yes: false,
        };
        site.run(answer, |text, env, input, out| {
            install_to(text, &site.dir, env, &a, input, out)
        })
    };
    stopped(&site, install(false, None));
    declined(&site, install(false, Some("n\n")));
    went(&site, install(false, Some("y\n")), true);
    let said = install(true, None);
    assert!(!said.1.contains(CAN), "{}", said.1);
    went(&site, said, false);
}

#[test]
fn a_plugin_zip_is_asked_about_before_it_is_sent_while_its_switch_is_on() {
    let site = Site::start();
    let dir = site.dir.join("hello");
    copy(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../render/tests/fixtures/plugins/hello"),
        &dir,
    );
    let toml = dir.join("plugin.toml");
    let part = "\n[server]\nentry = \"server/jobs.mjs\"\napi = { min = 1, max = 1 }\nevents = [\"daily\"]\nhosts = [\"api.example.com\"]\n";
    std::fs::write(&toml, std::fs::read_to_string(&toml).unwrap() + part).unwrap();
    std::fs::create_dir_all(dir.join("server")).unwrap();
    std::fs::write(dir.join("server/jobs.mjs"), "export default {};\n").unwrap();
    let zip = site.pack(PackageKind::Plugin, dir);
    let install = |no_activate, answer| {
        let a = plugin::InstallArgs {
            zip: zip.clone(),
            no_activate,
            accept_hosts: vec![],
            accept_permissions: vec![],
            yes: false,
        };
        site.run(answer, |text, env, input, out| {
            plugin::install_to(text, &site.dir, env, &a, input, out)
        })
    };
    stopped(&site, install(false, None));
    declined(&site, install(false, Some("no\n")));
    let said = install(false, Some("y\n"));
    says(
        &said,
        &[
            "Works once a day.",
            "Cannot read your posts or comments.",
            "In the background it connects to: api.example.com",
        ],
    );
    went(&site, said, true);
    // Only installed: none of it runs.
    let said = install(true, None);
    assert!(!said.1.contains(CAN), "{}", said.1);
    went(&site, said, false);
}

const BACKGROUND: &str = "also works in the background";

/// The question comes with the background part's own lines, before it is asked.
fn says((_, out): &Said, lines: &[&str]) {
    let before = out.split(ASKED).next().unwrap_or_default();
    for want in lines.iter().chain([&BACKGROUND]) {
        assert!(before.contains(want), "{want}: {out}");
    }
}

#[test]
fn a_background_part_is_told_with_what_it_reads_and_connects_to() {
    let site = Site::start();
    let said = site.switch("mailer", true, false, Some("y\n"));
    says(
        &said,
        &[
            "mailer also works",
            "Works every hour, when a post is published.",
            "Can read your published posts and pages.",
            "In the background it connects to: mail.example",
        ],
    );
    assert!(!said.1.contains("In readers' browsers"), "{}", said.1);
    went(&site, said, true);
    let said = site.use_plugin("you/digest@2.0.0", Some("y\n"));
    says(
        &said,
        &[
            "Works once a day.",
            "Can read approved comments.",
            "In the background it connects to: api.example",
            "In readers' browsers it connects to: cdn.example",
        ],
    );
    went(&site, said, true);
    let said = site.use_plugin("you/badge@2.0.0", Some("y\n"));
    assert!(!said.1.contains(BACKGROUND), "{}", said.1);
    went(&site, said, true);
}

#[test]
fn a_version_the_site_does_not_have_is_said_before_any_question() {
    let site = Site::start();
    for (r, out) in [
        site.use_theme(Some("you/paper@9.0.0"), false, Some("y\n")),
        site.use_plugin("you/badge@9.0.0", Some("y\n")),
    ] {
        let e = r.expect_err(&out);
        assert!(e.message.contains("is not installed"), "{}", e.message);
        assert!(!out.contains(CAN), "{out}");
        assert!(!site.changed());
    }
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

#[test]
fn using_a_plugin_version_asks_only_while_its_switch_is_on() {
    let site = Site::start();
    stopped(&site, site.use_plugin("you/badge@2.0.0", None));
    went(&site, site.use_plugin("you/badge@2.0.0", Some("y\n")), true);
    // Off: the words, and that switching it on asks.
    let said = site.use_plugin("you/quiet@2.0.0", None);
    assert!(
        said.1.contains(CAN) && said.1.contains("none of its code runs yet"),
        "{}",
        said.1
    );
    went(&site, said, false);
    // Stopped by an older release, and it ran before.
    let said = site.use_plugin("you/paused@1.0.0", None);
    assert!(!said.1.contains(CAN), "{}", said.1);
    went(&site, said, false);
}

#[test]
fn switching_an_uploaded_plugin_on_asks_and_a_bundled_one_or_off_does_not() {
    let site = Site::start();
    stopped(&site, site.switch("quiet", true, false, None));
    declined(&site, site.switch("quiet", true, false, Some("n\n")));
    went(&site, site.switch("quiet", true, false, Some("y\n")), true);
    went(&site, site.switch("quiet", true, true, None), false);
    for (name, want) in [("toc", true), ("badge", false), ("badge", true)] {
        let said = site.switch(name, want, false, None);
        assert!(!said.1.contains(CAN), "{name}: {}", said.1);
        went(&site, said, false);
    }
}

/// A site from before the plugin list said `uploaded`: its packages say it.
#[test]
fn an_older_site_that_does_not_say_uploaded_still_gets_the_question() {
    let site = Site::listing(
        r#"{"plugins":[{"name":"quiet","enabled":false},{"name":"toc","enabled":false}]}"#,
    );
    stopped(&site, site.switch("quiet", true, false, None));
    // `you/toc` is only installed: the plugin of that name in the list is the bundled one.
    went(&site, site.switch("toc", true, false, None), false);
}
