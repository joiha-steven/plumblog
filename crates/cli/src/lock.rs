//! One setup, deploy, rollback, backup or restore at a time per site folder: two runs would
//! race on the migrations and the state file. The lock names its holder (pid, host, start
//! time) so a later run on the same machine can take over a lock whose process is gone, and
//! refuse, naming the holder, in every case it cannot prove that.

use crate::deploy::utc;
use crate::setup::{Context, Failure, printable};
use crate::text::{Code, Text};
use plumblog_i18n::key;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

pub const LOCK_FILE: &str = ".blog-deploy.lock";

/// Written when the host name cannot be found: never equal to a real host, so such a lock
/// is never taken over.
const UNKNOWN_HOST: &str = "unknown";

/// Takeover attempts before giving up: each lost race means another run just took the lock.
const ATTEMPTS: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Liveness {
    Alive,
    Dead,
    /// The check itself failed; the detail goes into the refusal.
    Unknown(String),
}

/// What the lock needs from the machine; tests inject a fake.
pub(crate) trait Probe {
    fn alive(&self, pid: u32) -> Liveness;
    fn host(&self) -> Option<String>;
}

pub(crate) struct System;

impl Probe for System {
    fn alive(&self, pid: u32) -> Liveness {
        if pid == std::process::id() {
            return Liveness::Alive;
        }
        // A reused pid can only make a dead lock look alive, which refuses: safe.
        if cfg!(windows) {
            let filter = format!("PID eq {pid}");
            match Command::new("tasklist")
                .args(["/FI", filter.as_str(), "/NH", "/FO", "CSV"])
                .output()
            {
                Err(e) => Liveness::Unknown(format!("tasklist: {e}")),
                Ok(o) if !o.status.success() => {
                    Liveness::Unknown(format!("tasklist: {}", o.status))
                }
                Ok(o) if String::from_utf8_lossy(&o.stdout).contains(&format!("\"{pid}\"")) => {
                    Liveness::Alive
                }
                Ok(_) => Liveness::Dead,
            }
        } else {
            let p = pid.to_string();
            match Command::new("ps").args(["-p", &p, "-o", "pid="]).output() {
                Err(e) => Liveness::Unknown(format!("ps -p {pid}: {e}")),
                Ok(o) => {
                    let out = String::from_utf8_lossy(&o.stdout);
                    let err = String::from_utf8_lossy(&o.stderr);
                    match (o.status.success(), out.trim().is_empty(), err.trim()) {
                        (true, false, _) => Liveness::Alive,
                        // No such process: ps exits 1 and says nothing. Anything it says
                        // means the check itself failed.
                        (false, true, "") => Liveness::Dead,
                        (_, _, e) => Liveness::Unknown(format!("ps -p {pid}: {} {e}", o.status)),
                    }
                }
            }
        }
    }

    /// A name that stays the same while the machine runs: `$HOSTNAME` differs between
    /// shells and `hostname` on macOS follows the network (`Mac.lan`, `Mac.local`), and a
    /// changed name would make this machine's own lock look foreign.
    fn host(&self) -> Option<String> {
        if cfg!(windows) {
            return std::env::var("COMPUTERNAME")
                .ok()
                .and_then(|h| clean_host(&h));
        }
        if cfg!(target_os = "macos") {
            return command_host("scutil", &["--get", "LocalHostName"]);
        }
        fs::read_to_string("/etc/hostname")
            .ok()
            .and_then(|h| clean_host(&h))
            .or_else(|| command_host("hostname", &[]))
    }
}

fn command_host(cmd: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(cmd).args(args).output().ok()?;
    o.status.success().then_some(())?;
    clean_host(&String::from_utf8_lossy(&o.stdout))
}

fn clean_host(raw: &str) -> Option<String> {
    let h = raw.trim();
    (!h.is_empty()
        && h.len() <= 255
        && h != UNKNOWN_HOST
        && !h.chars().any(|c| c.is_control() || c.is_whitespace()))
    .then(|| h.to_string())
}

/// Who holds the lock. `host` and `started_ms` are `None` for the old format (a bare pid).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Holder {
    pid: u32,
    host: Option<String>,
    started_ms: Option<i64>,
}

#[derive(Debug, PartialEq, Eq)]
enum Unreadable {
    Empty,
    Format,
}

fn parse(raw: &[u8]) -> Result<Holder, Unreadable> {
    let s = std::str::from_utf8(raw).map_err(|_| Unreadable::Format)?;
    let t = s.trim();
    if t.is_empty() {
        return Err(Unreadable::Empty);
    }
    if t.bytes().all(|b| b.is_ascii_digit()) {
        let pid = t.parse().map_err(|_| Unreadable::Format)?;
        return valid(Holder {
            pid,
            host: None,
            started_ms: None,
        });
    }
    let (mut pid, mut host, mut started) = (None, None, None);
    for line in t.lines() {
        let (k, v) = line.split_once('=').ok_or(Unreadable::Format)?;
        match k.trim() {
            "pid" => pid = v.trim().parse::<u32>().ok(),
            "host" => host = Some(v.trim().to_string()),
            "started_ms" => started = v.trim().parse::<i64>().ok(),
            // Room for later fields.
            _ => {}
        }
    }
    match (pid, host, started) {
        (Some(pid), Some(host), Some(s)) if !host.is_empty() => valid(Holder {
            pid,
            host: Some(host),
            started_ms: Some(s),
        }),
        _ => Err(Unreadable::Format),
    }
}

fn valid(h: Holder) -> Result<Holder, Unreadable> {
    if h.pid == 0 {
        Err(Unreadable::Format)
    } else {
        Ok(h)
    }
}

fn render(h: &Holder) -> String {
    format!(
        "pid={}\nhost={}\nstarted_ms={}\n",
        h.pid,
        h.host.as_deref().unwrap_or(UNKNOWN_HOST),
        h.started_ms.unwrap_or(0)
    )
}

enum Verdict {
    Dead,
    /// Locale key of the reason, with its args.
    Refuse(plumblog_i18n::Key, Vec<(&'static str, String)>),
}

fn judge(h: &Holder, me: Option<&str>, probe: &dyn Probe) -> Verdict {
    // An old lock has no host: it was written by a blog of this machine's folder, so this host.
    if let Some(theirs) = &h.host {
        if theirs == UNKNOWN_HOST || me.is_none() {
            return Verdict::Refuse(key!("cli.lock.why_unknown_host"), vec![]);
        }
        if me != Some(theirs.as_str()) {
            return Verdict::Refuse(key!("cli.lock.why_other_host"), vec![]);
        }
    }
    match probe.alive(h.pid) {
        Liveness::Dead => Verdict::Dead,
        Liveness::Alive => Verdict::Refuse(key!("cli.lock.why_alive"), vec![]),
        Liveness::Unknown(d) => Verdict::Refuse(
            key!("cli.lock.why_unknown"),
            vec![("detail", printable(&d))],
        ),
    }
}

fn holder_args(text: &Text, h: &Holder) -> Vec<(&'static str, String)> {
    let host = match &h.host {
        Some(x) => printable(x),
        None => text.t(key!("cli.lock.this_machine"), &[]),
    };
    let started = match h.started_ms {
        Some(ms) => utc(ms).0,
        None => text.t(key!("cli.lock.started_unknown"), &[]),
    };
    vec![
        ("pid", h.pid.to_string()),
        ("host", host),
        ("started", started),
    ]
}

/// Writes the whole lock under a temp name, then links it into place: `hard_link` fails if
/// the lock exists, and nobody ever sees a half-written lock.
fn create(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static SEQ: AtomicU32 = AtomicU32::new(0);
    let tmp = sibling(
        path,
        &format!(
            "{}.{}.tmp",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ),
    );
    let linked = fs::write(&tmp, bytes).map(|()| fs::hard_link(&tmp, path));
    let _ = fs::remove_file(&tmp);
    match linked? {
        Err(e) if e.kind() != ErrorKind::AlreadyExists => {
            // A filesystem without hard links: create_new is still exclusive; a reader that
            // catches it half written sees an unreadable lock and refuses, which is safe.
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)?;
            f.write_all(bytes).inspect_err(|_| {
                // Ours, just created: a partial lock would block every later run.
                let _ = fs::remove_file(path);
            })
        }
        r => r,
    }
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(suffix);
    path.with_file_name(name)
}

enum TakeOver {
    Done,
    /// The lock vanished before the rename: someone else is taking over too; look again.
    Gone,
    /// The lock changed under us: it is someone else's now.
    Changed,
    /// It changed and could not be put back: left at this path.
    Stuck(PathBuf),
}

/// Moves the dead lock aside and confirms it is the one judged dead; a lock that changed in
/// between is put back, never removed.
fn take_over(path: &Path, seen: &[u8]) -> std::io::Result<TakeOver> {
    let aside = sibling(path, &format!("{}.stale", std::process::id()));
    match fs::rename(path, &aside) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(TakeOver::Gone),
        Err(e) => return Err(e),
    }
    let Ok(now) = fs::read(&aside) else {
        return Ok(TakeOver::Stuck(aside));
    };
    if now == seen {
        let _ = fs::remove_file(&aside);
        return Ok(TakeOver::Done);
    }
    // Put back the same way a lock is made, so it works where hard links do not.
    if create(path, &now).is_ok() {
        let _ = fs::remove_file(&aside);
        Ok(TakeOver::Changed)
    } else {
        Ok(TakeOver::Stuck(aside))
    }
}

/// The folder lock of this run; dropped, it removes the lock file if it still names this run.
pub(crate) struct Lock {
    path: PathBuf,
    pid: u32,
    started_ms: i64,
}

impl Lock {
    pub(crate) fn take(cx: &Context) -> Result<Self, Failure> {
        let mut line = Vec::new();
        let r = Self::take_with(cx, &System, &mut line);
        if !line.is_empty() {
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end();
            eprintln!("{line}");
        }
        r
    }

    pub(crate) fn take_with(
        cx: &Context,
        probe: &dyn Probe,
        warn: &mut dyn Write,
    ) -> Result<Self, Failure> {
        let path = cx.dir.join(LOCK_FILE);
        let shown = path.display().to_string();
        let me = probe.host();
        let mine = Holder {
            pid: std::process::id(),
            host: me.clone(),
            started_ms: Some(cx.now_ms),
        };
        let bytes = render(&mine);
        let locked = |k, mut args: Vec<(&'static str, String)>| {
            args.push(("path", shown.clone()));
            Failure::new(Code::DeployLocked, cx.text, k, &args)
        };
        let mut replaced = None;
        for _ in 0..ATTEMPTS {
            match create(&path, bytes.as_bytes()) {
                Ok(()) => {
                    if let Some(h) = replaced {
                        let mut args = holder_args(cx.text, &h);
                        args.push(("path", shown.clone()));
                        let line = cx.text.t(key!("cli.lock.taken_over"), &args);
                        let _ = writeln!(warn, "{line}");
                    }
                    return Ok(Self {
                        path,
                        pid: mine.pid,
                        started_ms: cx.now_ms,
                    });
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => {
                    return Err(locked(
                        key!("cli.error.deploy_lock_unwritable"),
                        vec![("reason", e.to_string())],
                    ));
                }
            }
            let seen = match fs::read(&path) {
                Ok(b) => b,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => {
                    return Err(locked(
                        key!("cli.error.deploy_lock_unreadable"),
                        vec![("reason", e.to_string())],
                    ));
                }
            };
            let holder = match parse(&seen) {
                Ok(h) => h,
                Err(u) => {
                    let why = match u {
                        Unreadable::Empty => key!("cli.lock.reason_empty"),
                        Unreadable::Format => key!("cli.lock.reason_format"),
                    };
                    return Err(locked(
                        key!("cli.error.deploy_lock_unreadable"),
                        vec![("reason", cx.text.t(why, &[]))],
                    ));
                }
            };
            match judge(&holder, me.as_deref(), probe) {
                Verdict::Refuse(k, args) => {
                    let mut all = holder_args(cx.text, &holder);
                    all.push(("why", cx.text.t(k, &args)));
                    return Err(locked(key!("cli.error.deploy_locked"), all));
                }
                Verdict::Dead => {}
            }
            match take_over(&path, &seen) {
                Ok(TakeOver::Done) => replaced = Some(holder),
                // Gone: someone else is taking over too. Changed: the refusal on the next
                // pass names the new holder. Either way, look again.
                Ok(TakeOver::Gone | TakeOver::Changed) => {}
                Ok(TakeOver::Stuck(aside)) => {
                    return Err(locked(
                        key!("cli.error.deploy_lock_stuck"),
                        vec![("aside", aside.display().to_string())],
                    ));
                }
                Err(e) => {
                    return Err(locked(
                        key!("cli.error.deploy_lock_unwritable"),
                        vec![("reason", e.to_string())],
                    ));
                }
            }
        }
        Err(locked(key!("cli.error.deploy_lock_contended"), vec![]))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // A lock taken over by a later run is theirs now: leave it.
        let ours = fs::read(&self.path)
            .ok()
            .and_then(|b| parse(&b).ok())
            .is_some_and(|h| h.pid == self.pid && h.started_ms == Some(self.started_ms));
        if ours {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Fake {
        host: Option<&'static str>,
        alive: fn(u32) -> Liveness,
        /// Runs once, inside the liveness check: between the read and the rename.
        meddle: Cell<Option<Box<dyn FnOnce()>>>,
    }

    impl Fake {
        fn new(alive: fn(u32) -> Liveness) -> Self {
            Self {
                host: Some("box"),
                alive,
                meddle: Cell::new(None),
            }
        }
    }

    impl Probe for Fake {
        fn alive(&self, pid: u32) -> Liveness {
            if let Some(f) = self.meddle.take() {
                f();
            }
            (self.alive)(pid)
        }
        fn host(&self) -> Option<String> {
            self.host.map(str::to_string)
        }
    }

    fn dead(_: u32) -> Liveness {
        Liveness::Dead
    }
    fn alive(_: u32) -> Liveness {
        Liveness::Alive
    }
    fn unknown(_: u32) -> Liveness {
        Liveness::Unknown("ps: not allowed".into())
    }

    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Self {
            let d =
                std::env::temp_dir().join(format!("plumblog-lock-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            Self(d)
        }
        fn lock(&self) -> PathBuf {
            self.0.join(LOCK_FILE)
        }
        fn files(&self) -> Vec<String> {
            let mut v: Vec<String> = fs::read_dir(&self.0)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            v.sort();
            v
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const NOW: i64 = 1_790_000_000_000;
    const OLD: &str = "pid=4242\nhost=box\nstarted_ms=1789990000000\n";

    fn take(dir: &Dir, probe: &Fake) -> (Result<Lock, Failure>, String) {
        let text = Text::new("en");
        let cx = Context {
            dir: &dir.0,
            migrations: &[],
            now_ms: NOW,
            text: &text,
        };
        let mut warn = Vec::new();
        let r = Lock::take_with(&cx, probe, &mut warn);
        (r, String::from_utf8(warn).unwrap())
    }

    fn mine() -> String {
        format!("pid={}\nhost=box\nstarted_ms={NOW}\n", std::process::id())
    }

    fn refused(r: Result<Lock, Failure>) -> String {
        let f = r.err().expect("refused");
        assert_eq!(f.code, Code::DeployLocked);
        f.message
    }

    #[test]
    fn a_free_folder_gets_a_lock_naming_this_run_and_drop_removes_it() {
        let dir = Dir::new("free");
        let (r, warn) = take(&dir, &Fake::new(dead));
        let lock = r.unwrap();
        assert_eq!(fs::read_to_string(dir.lock()).unwrap(), mine());
        assert_eq!(warn, "");
        drop(lock);
        assert!(dir.files().is_empty(), "{:?}", dir.files());
    }

    #[test]
    fn a_dead_runs_lock_is_taken_over_with_one_line() {
        let dir = Dir::new("dead");
        fs::write(dir.lock(), OLD).unwrap();
        let (r, warn) = take(&dir, &Fake::new(dead));
        let lock = r.expect("taken over");
        assert_eq!(fs::read_to_string(dir.lock()).unwrap(), mine());
        assert_eq!(warn.lines().count(), 1, "{warn}");
        assert!(warn.contains("4242"), "{warn}");
        assert!(warn.contains("2026-09-21T11:26:40Z"), "{warn}");
        assert_eq!(dir.files(), vec![LOCK_FILE.to_string()], "no leftovers");
        drop(lock);
        assert!(dir.files().is_empty());
    }

    #[test]
    fn a_live_runs_lock_is_refused_naming_the_holder() {
        let dir = Dir::new("live");
        fs::write(dir.lock(), OLD).unwrap();
        let (r, warn) = take(&dir, &Fake::new(alive));
        let m = refused(r);
        for part in ["4242", "box", "2026-09-21T11:26:40Z", "still running"] {
            assert!(m.contains(part), "{part}: {m}");
        }
        assert_eq!(warn, "");
        assert_eq!(fs::read_to_string(dir.lock()).unwrap(), OLD, "untouched");
    }

    #[test]
    fn another_hosts_lock_is_refused_even_if_its_pid_is_dead_here() {
        let dir = Dir::new("host");
        let other = "pid=4242\nhost=laptop\nstarted_ms=1789990000000\n";
        fs::write(dir.lock(), other).unwrap();
        let m = refused(take(&dir, &Fake::new(dead)).0);
        assert!(m.contains("laptop") && m.contains("another machine"), "{m}");
        assert_eq!(fs::read_to_string(dir.lock()).unwrap(), other);
    }

    #[test]
    fn an_unknown_own_host_never_takes_over() {
        let dir = Dir::new("nohost");
        fs::write(dir.lock(), "pid=4242\nhost=unknown\nstarted_ms=1\n").unwrap();
        let mut probe = Fake::new(dead);
        probe.host = None;
        let m = refused(take(&dir, &probe).0);
        assert!(m.contains("cannot tell whether"), "{m}");
        assert!(fs::read_to_string(dir.lock()).unwrap().contains("4242"));

        let m = refused(take(&dir, &Fake::new(dead)).0);
        assert!(
            m.contains("cannot tell whether"),
            "a lock without a host: {m}"
        );
    }

    #[test]
    fn liveness_that_cannot_be_told_is_refused() {
        let dir = Dir::new("unknown");
        fs::write(dir.lock(), OLD).unwrap();
        let m = refused(take(&dir, &Fake::new(unknown)).0);
        assert!(m.contains("ps: not allowed"), "{m}");
        assert_eq!(fs::read_to_string(dir.lock()).unwrap(), OLD);
    }

    #[test]
    fn a_corrupt_or_empty_lock_is_refused_as_unreadable() {
        for (i, body) in ["", "hello\n", "pid=1\nhost=box\n", "pid=0\n", "0"]
            .iter()
            .enumerate()
        {
            let dir = Dir::new(&format!("corrupt{i}"));
            fs::write(dir.lock(), body).unwrap();
            let m = refused(take(&dir, &Fake::new(dead)).0);
            assert!(m.contains("cannot read"), "{body:?}: {m}");
            assert!(m.contains("no blog run"), "{body:?}: {m}");
            assert_eq!(fs::read_to_string(dir.lock()).unwrap(), *body);
        }
    }

    #[test]
    fn an_old_bare_pid_lock_is_judged_as_this_hosts() {
        let dir = Dir::new("bare-live");
        fs::write(dir.lock(), "123\n").unwrap();
        let m = refused(take(&dir, &Fake::new(alive)).0);
        assert!(m.contains("123") && m.contains("this machine"), "{m}");

        let dir = Dir::new("bare-dead");
        fs::write(dir.lock(), "123\n").unwrap();
        let (r, warn) = take(&dir, &Fake::new(dead));
        let _lock = r.expect("taken over");
        assert!(warn.contains("123"), "{warn}");
        assert_eq!(fs::read_to_string(dir.lock()).unwrap(), mine());
    }

    #[test]
    fn a_lock_replaced_after_the_read_is_never_stolen() {
        let dir = Dir::new("race");
        fs::write(dir.lock(), OLD).unwrap();
        let live = "pid=777\nhost=box\nstarted_ms=1790000000001\n";
        let path = dir.lock();
        let probe = Fake::new(|pid| {
            if pid == 777 {
                Liveness::Alive
            } else {
                Liveness::Dead
            }
        });
        // The dead holder's lock is replaced by a new run's between our read and rename.
        probe.meddle.set(Some(Box::new(move || {
            fs::remove_file(&path).unwrap();
            fs::write(&path, live).unwrap();
        })));
        let (r, warn) = take(&dir, &probe);
        let m = refused(r);
        assert!(m.contains("777") && m.contains("still running"), "{m}");
        assert_eq!(warn, "");
        assert_eq!(fs::read_to_string(dir.lock()).unwrap(), live, "put back");
        assert_eq!(dir.files(), vec![LOCK_FILE.to_string()], "no aside left");
    }

    #[test]
    fn drop_leaves_a_lock_that_is_no_longer_ours() {
        let dir = Dir::new("drop");
        let (r, _) = take(&dir, &Fake::new(dead));
        let lock = r.unwrap();
        let theirs = format!(
            "pid={}\nhost=box\nstarted_ms={}\n",
            std::process::id(),
            NOW + 1
        );
        fs::write(dir.lock(), &theirs).unwrap();
        drop(lock);
        assert_eq!(fs::read_to_string(dir.lock()).unwrap(), theirs);
    }

    #[test]
    fn the_real_probe_sees_this_process_and_init() {
        assert_eq!(System.alive(std::process::id()), Liveness::Alive);
        #[cfg(unix)]
        assert_eq!(System.alive(1), Liveness::Alive, "init or launchd");
        let host = System.host();
        assert!(host.as_ref().is_some_and(|h| !h.is_empty()), "{host:?}");
        assert_eq!(System.host(), host, "stable between calls");
    }
}
