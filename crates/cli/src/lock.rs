//! One setup, deploy, rollback, backup or restore at a time per site folder: two runs would
//! race on the migrations and the state file. The guard is an OS file lock on
//! `.blog-deploy.lock` (flock on Unix, `LockFileEx` on Windows), held for the whole run; the
//! kernel releases it when the process ends, however it ends, so a killed run never leaves the
//! folder locked (issue #200). The file's content (pid, host, start, command) only names the
//! holder in messages and never decides anything.

use crate::deploy::utc;
use crate::setup::{Context, Failure, printable};
use crate::text::Code;
use plumblog_i18n::key;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Read, Seek, SeekFrom, Write};
use std::process::Command;

pub const LOCK_FILE: &str = ".blog-deploy.lock";

/// Enough for any content blog writes; a larger file is not ours and is cut for the message.
const READ_CAP: u64 = 4096;

/// The folder lock of this run. The file stays when it drops; only the OS lock is released.
/// Deleting it would let a run that opened the old file and a run that creates a new one both
/// hold "the" lock.
pub(crate) struct Lock {
    file: File,
}

impl Lock {
    pub(crate) fn take(cx: &Context) -> Result<Self, Failure> {
        let path = cx.dir.join(LOCK_FILE);
        let shown = path.display().to_string();
        let fail = |k, mut args: Vec<(&'static str, String)>| {
            args.push(("path", shown.clone()));
            Failure::new(Code::DeployLocked, cx.text, k, &args)
        };
        let unwritable = |e: std::io::Error| {
            fail(
                key!("cli.error.deploy_lock_unwritable"),
                vec![("reason", e.to_string())],
            )
        };
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(unwritable)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(match holder(&mut file) {
                    Ok(h) => {
                        let unknown = || cx.text.t(key!("cli.lock.unknown"), &[]);
                        fail(
                            key!("cli.error.deploy_locked"),
                            vec![
                                ("pid", h.pid),
                                ("host", h.host.unwrap_or_else(unknown)),
                                ("started", h.started.unwrap_or_else(unknown)),
                                ("command", h.command.unwrap_or_else(unknown)),
                            ],
                        )
                    }
                    Err(reason) => {
                        let reason = match reason {
                            Unknown::Empty => cx.text.t(key!("cli.lock.reason_empty"), &[]),
                            Unknown::Format => cx.text.t(key!("cli.lock.reason_format"), &[]),
                            // Windows: the locked range cannot be read through another handle.
                            // The OS text is not localized: it goes to stderr for the log, the
                            // message stays in the user's language.
                            Unknown::Io(e) => {
                                let detail = format!("{shown}: {e}");
                                eprintln!("{detail}");
                                cx.text.t(key!("cli.lock.reason_io"), &[])
                            }
                        };
                        fail(
                            key!("cli.error.deploy_locked_unknown"),
                            vec![("reason", reason)],
                        )
                    }
                });
            }
            Err(TryLockError::Error(e)) => return Err(unwritable(e)),
        }
        // Ours now: whatever an earlier run left (any format) is overwritten.
        let content = render(std::process::id(), cx.now_ms);
        write_through(&mut file, content.as_bytes()).map_err(unwritable)?;
        Ok(Self { file })
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Closing the handle releases it too; unlocking first makes the release explicit.
        let _ = self.file.unlock();
    }
}

fn write_through(file: &mut File, bytes: &[u8]) -> std::io::Result<()> {
    file.set_len(0)?;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(bytes)?;
    file.flush()
}

fn render(pid: u32, now_ms: i64) -> String {
    let mut lines = vec![format!("pid={pid}")];
    if let Some(h) = host() {
        lines.push(format!("host={h}"));
    }
    lines.push(format!("started={}", utc(now_ms).0));
    if let Some(c) = command() {
        lines.push(format!("command={c}"));
    }
    lines.join("\n") + "\n"
}

/// One line, no control characters: the value sits on a `key=value` line.
fn one_line(raw: &str) -> Option<String> {
    let v: String = raw
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    (!v.is_empty()).then_some(v)
}

/// Best effort, for messages only.
fn host() -> Option<String> {
    if let Some(h) = std::env::var("COMPUTERNAME")
        .ok()
        .and_then(|v| one_line(&v))
    {
        return Some(h);
    }
    let out = Command::new("hostname").output().ok()?;
    if !out.status.success() {
        return None;
    }
    one_line(&String::from_utf8_lossy(&out.stdout))
}

/// `blog <subcommand>`, when the first argument is one.
fn command() -> Option<String> {
    let sub = std::env::args().nth(1)?;
    if sub.starts_with('-') {
        return None;
    }
    one_line(&format!("blog {sub}"))
}

struct Holder {
    pid: String,
    host: Option<String>,
    started: Option<String>,
    command: Option<String>,
}

enum Unknown {
    Empty,
    Format,
    Io(std::io::Error),
}

/// Who holds the lock, as far as the content says. Read through our own (unlocked) handle.
fn holder(file: &mut File) -> Result<Holder, Unknown> {
    let mut raw = Vec::new();
    file.seek(SeekFrom::Start(0)).map_err(Unknown::Io)?;
    file.take(READ_CAP)
        .read_to_end(&mut raw)
        .map_err(Unknown::Io)?;
    parse(&raw)
}

fn parse(raw: &[u8]) -> Result<Holder, Unknown> {
    let s = String::from_utf8_lossy(raw);
    let t = s.trim();
    if t.is_empty() {
        return Err(Unknown::Empty);
    }
    let field = |name: &str| {
        t.lines().find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == name)
                .then(|| one_line(&printable(v)))
                .flatten()
        })
    };
    // A bare pid is the format before #200; held means a run of an older blog wrote it.
    let pid = if t.bytes().all(|b| b.is_ascii_digit()) {
        Some(t.to_string())
    } else {
        field("pid").filter(|p| p.bytes().all(|b| b.is_ascii_digit()))
    };
    let pid = pid.ok_or(Unknown::Format)?;
    Ok(Holder {
        pid,
        host: field("host"),
        started: field("started"),
        command: field("command"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Text;
    use std::io::{BufRead, BufReader};
    use std::path::{Path, PathBuf};
    use std::process::{Child, Stdio};

    const NOW: i64 = 1_790_000_000_000;
    /// Set only in the child [`hold_lock_child`] runs in: the folder whose lock it holds.
    const HOLD_ENV: &str = "PLUMBLOG_TEST_HOLD_LOCK_DIR";
    const HOLD_TEST: &str = "lock::tests::hold_lock_child";

    struct Dir(PathBuf);
    impl Dir {
        fn new(name: &str) -> Self {
            let d =
                std::env::temp_dir().join(format!("plumblog-lock-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
        fn lock(&self) -> PathBuf {
            self.0.join(LOCK_FILE)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn take_in(dir: &Path, now_ms: i64) -> Result<Lock, Failure> {
        let text = Text::new("en");
        let cx = Context {
            dir,
            migrations: &[],
            now_ms,
            text: &text,
        };
        Lock::take(&cx)
    }

    /// Not a test on its own: the child that [`Holding`] starts. It takes the lock the way a
    /// real run does, says so, then waits to be killed (60 s at most, so it never lingers).
    #[test]
    #[ignore = "helper process for the lock tests"]
    fn hold_lock_child() {
        let Some(dir) = std::env::var_os(HOLD_ENV) else {
            return;
        };
        let lock = take_in(Path::new(&dir), NOW).expect("child takes the lock");
        println!("locked {}", std::process::id());
        std::io::stdout().flush().unwrap();
        std::thread::sleep(std::time::Duration::from_secs(60));
        drop(lock);
    }

    /// Another process holding the folder lock; killed and reaped on drop, even on panic.
    struct Holding(Child);
    impl Holding {
        fn start(dir: &Path) -> Self {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", HOLD_TEST, "--ignored", "--nocapture"])
                .env(HOLD_ENV, dir)
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let out = BufReader::new(child.stdout.take().unwrap());
            let held = Self(child);
            for line in out.lines() {
                if line.unwrap().contains("locked ") {
                    return held;
                }
            }
            panic!("the helper exited before it took the lock");
        }
        fn pid(&self) -> u32 {
            self.0.id()
        }
        fn kill(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    impl Drop for Holding {
        fn drop(&mut self) {
            self.kill();
        }
    }

    fn refused(r: Result<Lock, Failure>) -> String {
        let f = r.err().expect("refused");
        assert_eq!(f.code, Code::DeployLocked);
        f.message
    }

    fn free(path: &Path) -> bool {
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .unwrap();
        f.try_lock().is_ok()
    }

    #[test]
    fn a_free_folder_gets_a_lock_naming_this_run_and_the_file_stays_free_after() {
        let dir = Dir::new("free");
        let lock = take_in(&dir.0, NOW).expect("free folder");
        drop(lock);
        // Read once released: Windows refuses reads of a locked range from another handle.
        let body = std::fs::read_to_string(dir.lock()).unwrap();
        assert!(
            body.starts_with(&format!("pid={}\n", std::process::id())),
            "{body}"
        );
        assert!(body.contains("started=2026-09-21T"), "{body}");
        assert!(dir.lock().exists(), "the file is never deleted");
        assert!(free(&dir.lock()), "dropped: the OS lock is released");
        take_in(&dir.0, NOW).expect("and taken again");
    }

    #[test]
    fn a_lock_held_by_another_process_is_refused_naming_it() {
        let dir = Dir::new("held");
        let child = Holding::start(&dir.0);
        let msg = refused(take_in(&dir.0, NOW + 1));
        assert!(msg.contains(&dir.lock().display().to_string()), "{msg}");
        if cfg!(windows) {
            // The holder's locked content cannot be read there: refused as unknown.
            assert!(msg.contains("cannot read which run"), "{msg}");
            assert!(msg.contains("the file could not be read"), "{msg}");
            return;
        }
        assert!(msg.contains(&format!("process {}", child.pid())), "{msg}");
        assert!(msg.contains("started 2026-09-21T"), "{msg}");
        let host = host().unwrap_or_else(|| "unknown".into());
        assert!(msg.contains(&format!(" on {host}")), "{msg}");
        // Refusing changes nothing: the holder's content stays.
        let body = std::fs::read_to_string(dir.lock()).unwrap();
        assert!(
            body.starts_with(&format!("pid={}\n", child.pid())),
            "{body}"
        );
    }

    #[test]
    fn a_killed_holder_frees_the_lock_and_the_next_run_rewrites_it() {
        let dir = Dir::new("killed");
        let mut child = Holding::start(&dir.0);
        let dead = child.pid();
        refused(take_in(&dir.0, NOW));
        child.kill();
        drop(take_in(&dir.0, NOW).expect("the kernel released the killed run's lock"));
        let body = std::fs::read_to_string(dir.lock()).unwrap();
        assert!(
            body.starts_with(&format!("pid={}\n", std::process::id())),
            "{body}"
        );
        assert!(!body.contains(&format!("pid={dead}\n")), "{body}");
    }

    #[test]
    fn an_unlocked_file_of_any_content_is_taken_and_overwritten() {
        for old in [
            "4242\n",
            "",
            "garbage\nwith no pid",
            "pid=1\nhost=x\nstarted_ms=1\nos=y\n",
        ] {
            let dir = Dir::new("old");
            std::fs::write(dir.lock(), old).unwrap();
            drop(take_in(&dir.0, NOW).expect("no OS lock: free"));
            let body = std::fs::read_to_string(dir.lock()).unwrap();
            assert!(
                body.starts_with(&format!("pid={}\n", std::process::id())),
                "{old:?}: {body}"
            );
            assert!(!body.contains("4242") && !body.contains("os=y"), "{body}");
        }
    }

    /// Unix only: Windows cannot rewrite a range another process holds locked.
    #[cfg(unix)]
    #[test]
    fn a_held_lock_with_unreadable_content_is_refused_as_unknown() {
        let dir = Dir::new("unknown");
        let child = Holding::start(&dir.0);
        // The child's content replaced by what an interrupted write or a stranger leaves.
        for (raw, why) in [("", "the file is empty"), ("x=1\n", "not a blog lock")] {
            std::fs::write(dir.lock(), raw).unwrap();
            let msg = refused(take_in(&dir.0, NOW));
            assert!(msg.contains(why), "{msg}");
            assert!(msg.contains(&dir.lock().display().to_string()), "{msg}");
        }
        drop(child);
    }

    #[test]
    fn parse_reads_both_formats_and_falls_back_per_field() {
        let h = parse(b"pid=7\nhost=box\nstarted=2026-01-01T00:00:00Z\ncommand=blog deploy\n")
            .ok()
            .unwrap();
        assert_eq!(
            (
                h.pid.as_str(),
                h.host.as_deref(),
                h.started.as_deref(),
                h.command.as_deref()
            ),
            (
                "7",
                Some("box"),
                Some("2026-01-01T00:00:00Z"),
                Some("blog deploy")
            )
        );
        let old = parse(b"123\n").ok().unwrap();
        assert_eq!((old.pid.as_str(), old.host), ("123", None));
        assert!(matches!(parse(b"  \n"), Err(Unknown::Empty)));
        assert!(matches!(parse(b"pid=abc\n"), Err(Unknown::Format)));
        let esc = parse(b"pid=1\nhost=a\x1b[31mb\n").ok().unwrap();
        assert!(!esc.host.unwrap().contains('\x1b'));
    }

    #[test]
    fn content_is_one_value_per_line() {
        assert_eq!(one_line("  box\nother"), Some("box".into()));
        assert_eq!(one_line("a\rb"), Some("ab".into()));
        assert_eq!(one_line(" \n"), None);
        let body = render(9, NOW);
        assert!(
            body.starts_with("pid=9\n") && body.ends_with('\n'),
            "{body}"
        );
        assert!(body.lines().all(|l| l.contains('=')), "{body}");
    }
}
