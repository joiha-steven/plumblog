//! One setup, deploy, rollback, backup or restore at a time per site folder: two runs would
//! race on the migrations and the state file. The lock names its holder (pid, host, OS, pid
//! namespace, start time) so a later run in the same place can take over a lock whose
//! process is gone, and refuses, naming the holder, in every case it cannot prove that.

use crate::deploy::utc;
use crate::setup::{Context, Failure, printable};
use crate::text::Code;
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

/// Seconds a holder may seem to have started after its lock's `started_ms` and still be
/// the same process: `ps` shows whole seconds, and the lock is written after the start.
const START_SLACK_S: i64 = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Liveness {
    Alive,
    /// Gone, or its pid now belongs to a process that started after the lock.
    Dead,
    /// The check itself failed; the detail goes into the refusal.
    Unknown(String),
}

/// Where a pid means something: the same pid is the same process only on the same OS, host
/// and (on Linux) pid namespace, so a container or WSL with the same host name differs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub os: String,
    pub host: Option<String>,
    pub pidns: Option<String>,
    /// The OS's id of this installation: two machines can share a host name (and a folder
    /// on a network share), never this.
    pub machine: Option<String>,
    /// Linux: the kernel's boot id; a lock from another boot names a process that is gone.
    pub boot: Option<String>,
    /// Linux: this process's start in clock ticks since boot (`/proc/self/stat` field 22).
    pub start: Option<u64>,
    /// Linux: when this boot began, wall-clock ms (now minus `/proc/uptime`).
    pub boot_ms: Option<i64>,
}

/// What the lock needs from the machine; tests inject a fake.
pub(crate) trait Probe {
    /// Whether the lock's pid still runs as the process that wrote it.
    fn alive(&self, h: &Run) -> Liveness;
    fn place(&self) -> Place;
}

pub(crate) struct System;

impl Probe for System {
    fn alive(&self, h: &Run) -> Liveness {
        let pid = h.pid;
        if pid == std::process::id() {
            return Liveness::Alive;
        }
        if cfg!(windows) {
            // A reused pid can only make a dead lock look alive, which refuses: safe.
            let filter = format!("PID eq {pid}");
            return match Command::new("tasklist")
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
            };
        }
        // kill -0 sees every user's processes, even where /proc hides them (hidepid):
        // ESRCH is gone, EPERM is someone else's live process.
        let p = pid.to_string();
        let o = match Command::new("sh")
            .args(["-c", "kill -0 \"$1\"", "sh", &p])
            .env("LC_ALL", "C")
            .output()
        {
            Ok(o) => o,
            Err(e) => return Liveness::Unknown(format!("kill -0 {pid}: {e}")),
        };
        let err = String::from_utf8_lossy(&o.stderr);
        if !o.status.success() {
            if err.contains("No such process") {
                return Liveness::Dead;
            }
            if !err.contains("Operation not permitted") {
                return Liveness::Unknown(format!("kill -0 {pid}: {} {}", o.status, err.trim()));
            }
        }
        // Alive: but is it still the process that wrote the lock, or a reused pid?
        if cfg!(target_os = "linux") {
            // Start ticks since boot: exact, and blind to wall-clock steps. `judge` has
            // checked the boot id and that the lock has a start.
            let Some(lock_start) = h.start else {
                return Liveness::Unknown(format!("/proc/{pid}/stat"));
            };
            let now = fs::read_to_string(format!("/proc/{pid}/stat"));
            let detail = match &now {
                Ok(raw) => format!("/proc/{pid}/stat: {}", raw.trim()),
                Err(e) => format!("/proc/{pid}/stat: {e}"),
            };
            return by_stat(
                lock_start,
                now.ok().as_deref().and_then(stat_start),
                &detail,
            );
        }
        let etime = Command::new("ps")
            .args(["-o", "etime=", "-p", &p])
            .env("LC_ALL", "C")
            .output();
        let (secs, seen) = match &etime {
            Ok(o) => {
                let out = String::from_utf8_lossy(&o.stdout).into_owned();
                (parse_etime(&out), out)
            }
            Err(e) => (None, e.to_string()),
        };
        let now_s = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        let detail = format!("ps -o etime= -p {pid}: {}", seen.trim());
        let seen = by_start(now_s, secs, h.started_ms, &detail);
        // Wall clock minus elapsed time is only trusted where it was tested to be consistent
        // (macOS); elsewhere a clock step could fake "started after", so it never steals.
        if seen == Liveness::Dead && !cfg!(target_os = "macos") {
            return Liveness::Unknown(detail);
        }
        seen
    }

    fn place(&self) -> Place {
        let linux = cfg!(target_os = "linux");
        let pidns = linux
            .then(|| fs::read_link("/proc/self/ns/pid").ok())
            .flatten()
            .and_then(|l| clean_host(&l.to_string_lossy()));
        let boot = linux
            .then(|| fs::read_to_string("/proc/sys/kernel/random/boot_id").ok())
            .flatten()
            .and_then(|b| clean_host(&b));
        let start = linux
            .then(|| fs::read_to_string("/proc/self/stat").ok())
            .flatten()
            .and_then(|s| own_start(&s, std::process::id()));
        // A /proc of another pid namespace (unshare -p without remounting /proc) shows
        // other numbers: then neither our start nor our namespace can be trusted.
        let pidns = start.and(pidns);
        let began = linux
            .then(|| fs::read_to_string("/proc/uptime").ok())
            .flatten()
            .and_then(|u| boot_ms(&u, wall_ms()));
        Place {
            os: std::env::consts::OS.to_string(),
            host: stable_host(),
            machine: machine_id(),
            pidns,
            boot,
            start,
            boot_ms: began,
        }
    }
}

/// A name that stays the same while the machine runs: `$HOSTNAME` differs between shells
/// and `hostname` on macOS follows the network (`Mac.lan`, `Mac.local`), and a changed name
/// would make this machine's own lock look foreign.
fn stable_host() -> Option<String> {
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

/// Linux `/etc/machine-id` (or D-Bus's copy), macOS `IOPlatformUUID`, Windows `MachineGuid`.
fn machine_id() -> Option<String> {
    if cfg!(windows) {
        let o = Command::new("reg")
            .args([
                "query",
                r"HKLM\SOFTWARE\Microsoft\Cryptography",
                "/v",
                "MachineGuid",
            ])
            .output()
            .ok()?;
        o.status.success().then_some(())?;
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        let line = out.lines().find(|l| l.contains("MachineGuid"))?;
        return clean_host(line.split_whitespace().last()?);
    }
    if cfg!(target_os = "macos") {
        let o = Command::new("ioreg")
            .args(["-rd1", "-c", "IOPlatformExpertDevice"])
            .output()
            .ok()?;
        o.status.success().then_some(())?;
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        let line = out.lines().find(|l| l.contains("\"IOPlatformUUID\""))?;
        let (_, v) = line.split_once('=')?;
        return clean_host(v.trim().trim_matches('"'));
    }
    ["/etc/machine-id", "/var/lib/dbus/machine-id"]
        .iter()
        .find_map(|f| fs::read_to_string(f).ok().and_then(|s| clean_host(&s)))
}

/// `ps -o etime=`: `[[dd-]hh:]mm:ss`, the same on Linux and macOS.
fn parse_etime(raw: &str) -> Option<i64> {
    let t = raw.trim();
    let num = |x: &str| {
        (!x.is_empty() && x.len() <= 9 && x.bytes().all(|b| b.is_ascii_digit()))
            .then(|| x.parse::<i64>().ok())
            .flatten()
    };
    let (days, rest) = match t.split_once('-') {
        Some((d, r)) => (num(d)?, r),
        None => (0, t),
    };
    let parts: Vec<i64> = rest.split(':').map(num).collect::<Option<_>>()?;
    let (h, m, s) = match parts[..] {
        [m, s] => (0, m, s),
        [h, m, s] => (h, m, s),
        _ => return None,
    };
    Some(((days * 24 + h) * 60 + m) * 60 + s)
}

/// A live pid whose process started clearly after the lock is a reused pid: the holder is
/// gone. A start time that cannot be read refuses.
fn by_start(now_s: i64, etime_s: Option<i64>, started_ms: i64, detail: &str) -> Liveness {
    match etime_s {
        None => Liveness::Unknown(detail.to_string()),
        Some(e) if now_s - e > started_ms.div_euclid(1000) + START_SLACK_S => Liveness::Dead,
        Some(_) => Liveness::Alive,
    }
}

fn wall_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// This process's start ticks, only if `/proc/self/stat` is really ours (its pid field is
/// our pid): a `/proc` mounted for another pid namespace describes another process.
fn own_start(stat: &str, pid: u32) -> Option<u64> {
    let first = stat.split_whitespace().next()?;
    (first.parse::<u32>().ok()? == pid).then_some(())?;
    stat_start(stat)
}

/// When this boot began: now minus the first field of `/proc/uptime` (seconds).
fn boot_ms(uptime: &str, now_ms: i64) -> Option<i64> {
    let up: f64 = uptime.split_whitespace().next()?.parse().ok()?;
    (up.is_finite() && up >= 0.0).then_some(())?;
    // Whole milliseconds are plenty; the slack in `judge` covers the rounding.
    let up_ms = format!("{:.0}", up * 1000.0).parse::<i64>().ok()?;
    Some(now_ms - up_ms)
}

/// Seconds a lock must predate this boot to count as written during an earlier one.
const BOOT_SLACK_MS: i64 = 10_000;

/// Linux: the same pid with the same start ticks is the same process; another start is a
/// reused pid. A stat that cannot be read (hidepid, gone meanwhile) refuses.
fn by_stat(lock_start: u64, now_start: Option<u64>, detail: &str) -> Liveness {
    match now_start {
        None => Liveness::Unknown(detail.to_string()),
        Some(s) if s == lock_start => Liveness::Alive,
        Some(_) => Liveness::Dead,
    }
}

/// Field 22 (`starttime`) of `/proc/<pid>/stat`. The command name (field 2) may hold spaces
/// and `)`, so fields are counted after the last `)`, where field 3 is.
fn stat_start(raw: &str) -> Option<u64> {
    let after = &raw[raw.rfind(')')? + 1..];
    after.split_whitespace().nth(22 - 3)?.parse().ok()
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

/// Who holds the lock.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Holder {
    /// The format before #200: a bare pid, from an unknown machine and time.
    Old(u32),
    Run(Run),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Run {
    pid: u32,
    host: String,
    /// `None` in a lock written before `machine=` existed: refused.
    machine: Option<String>,
    /// `None` in a lock written before `os=` existed: never equal, so refused.
    os: Option<String>,
    pidns: Option<String>,
    boot: Option<String>,
    start: Option<u64>,
    started_ms: i64,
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
        return match t.parse::<u32>() {
            Ok(pid) if pid != 0 => Ok(Holder::Old(pid)),
            _ => Err(Unreadable::Format),
        };
    }
    let (mut pid, mut host, mut os, mut pidns, mut started) = (None, None, None, None, None);
    let (mut boot, mut start, mut machine) = (None, None, None);
    for line in t.lines() {
        let (k, v) = line.split_once('=').ok_or(Unreadable::Format)?;
        let v = v.trim();
        match k.trim() {
            "pid" => pid = v.parse::<u32>().ok(),
            "host" => host = Some(v.to_string()),
            "os" => os = Some(v.to_string()),
            "pidns" => pidns = Some(v.to_string()),
            "boot" => boot = Some(v.to_string()),
            "machine" => machine = Some(v.to_string()),
            "start" => start = v.parse::<u64>().ok(),
            "started_ms" => started = v.parse::<i64>().ok(),
            // Room for later fields.
            _ => {}
        }
    }
    match (pid, host, started) {
        (Some(pid), Some(host), Some(started_ms)) if pid != 0 && !host.is_empty() => {
            Ok(Holder::Run(Run {
                pid,
                host,
                machine,
                os,
                pidns,
                boot,
                start,
                started_ms,
            }))
        }
        _ => Err(Unreadable::Format),
    }
}

fn render(r: &Run) -> String {
    let mut lines = vec![format!("pid={}", r.pid), format!("host={}", r.host)];
    if let Some(m) = &r.machine {
        lines.push(format!("machine={m}"));
    }
    if let Some(os) = &r.os {
        lines.push(format!("os={os}"));
    }
    if let Some(ns) = &r.pidns {
        lines.push(format!("pidns={ns}"));
    }
    if let Some(b) = &r.boot {
        lines.push(format!("boot={b}"));
    }
    if let Some(t) = r.start {
        lines.push(format!("start={t}"));
    }
    lines.push(format!("started_ms={}", r.started_ms));
    lines.join("\n") + "\n"
}

enum Verdict {
    Dead,
    /// Locale key of the reason, with its args.
    Refuse(plumblog_i18n::Key, Vec<(&'static str, String)>),
}

fn judge(h: &Run, me: &Place, probe: &dyn Probe) -> Verdict {
    let Some(mine) = &me.host else {
        return Verdict::Refuse(key!("cli.lock.why_unknown_host"), vec![]);
    };
    if h.host == UNKNOWN_HOST {
        return Verdict::Refuse(key!("cli.lock.why_unknown_host"), vec![]);
    }
    if &h.host != mine {
        return Verdict::Refuse(key!("cli.lock.why_other_host"), vec![]);
    }
    // Same name, maybe another machine on a shared folder: only the machine id tells.
    let Some(my_machine) = &me.machine else {
        return Verdict::Refuse(key!("cli.lock.why_own_machine_unknown"), vec![]);
    };
    let Some(theirs) = &h.machine else {
        return Verdict::Refuse(key!("cli.lock.why_no_machine"), vec![]);
    };
    if theirs != my_machine {
        return Verdict::Refuse(key!("cli.lock.why_other_host"), vec![]);
    }
    let Some(os) = &h.os else {
        return Verdict::Refuse(key!("cli.lock.why_no_os"), vec![]);
    };
    if os != &me.os {
        return Verdict::Refuse(key!("cli.lock.why_other_space"), vec![]);
    }
    if me.os == "linux" {
        // The pid namespace, boot id and start ticks are what make a pid mean one process.
        if me.pidns.is_none() || me.boot.is_none() || me.start.is_none() {
            return Verdict::Refuse(key!("cli.lock.why_own_space_unknown"), vec![]);
        }
        if h.boot.is_none() || h.start.is_none() {
            return Verdict::Refuse(key!("cli.lock.why_no_start"), vec![]);
        }
        // Another boot id on the same machine id (checked above) means a reboot only if the
        // lock was written before this boot began: then every process of that boot is gone,
        // in any namespace. A later lock comes from a boot still running elsewhere (a cloned
        // VM keeps the machine id and host name).
        if h.boot != me.boot {
            return match me.boot_ms {
                Some(b) if h.started_ms < b - BOOT_SLACK_MS => Verdict::Dead,
                _ => Verdict::Refuse(key!("cli.lock.why_other_boot"), vec![]),
            };
        }
    }
    if h.pidns != me.pidns {
        return Verdict::Refuse(key!("cli.lock.why_other_space"), vec![]);
    }
    match probe.alive(h) {
        Liveness::Dead => Verdict::Dead,
        Liveness::Alive => Verdict::Refuse(key!("cli.lock.why_alive"), vec![]),
        Liveness::Unknown(d) => Verdict::Refuse(
            key!("cli.lock.why_unknown"),
            vec![("detail", printable(&d))],
        ),
    }
}

fn holder_args(h: &Run) -> Vec<(&'static str, String)> {
    vec![
        ("pid", h.pid.to_string()),
        ("host", printable(&h.host)),
        ("started", utc(h.started_ms).0),
    ]
}

/// Removes locks moved aside by runs that died before putting them back, when their holder
/// is gone by the same rules as a takeover; anything else stays for a person to look at.
fn sweep(path: &Path, me: &Place, probe: &dyn Probe) {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let prefix = format!("{}.", name.to_string_lossy());
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        // Only the names take_over makes: `<lock>.<pid>.stale`.
        let ours = n
            .strip_prefix(&prefix)
            .and_then(|r| r.strip_suffix(".stale"))
            .is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()));
        if !ours {
            continue;
        }
        let dead = fs::read(e.path())
            .ok()
            .and_then(|b| parse(&b).ok())
            .is_some_and(|h| match h {
                Holder::Run(r) => matches!(judge(&r, me, probe), Verdict::Dead),
                Holder::Old(_) => false,
            });
        if dead {
            let _ = fs::remove_file(e.path());
        }
    }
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

/// Test-only: the lock a run of this binary with `pid` would write. Public only because the
/// integration tests (`crates/cli/tests`) live outside this crate and need a real live holder;
/// nothing in `blog` calls it.
#[doc(hidden)]
#[must_use]
pub fn holder_text_for_tests(pid: u32, started_ms: i64) -> String {
    let me = System.place();
    let start = if cfg!(target_os = "linux") {
        fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|s| stat_start(&s))
    } else {
        None
    };
    render(&Run {
        pid,
        host: me.host.unwrap_or_else(|| UNKNOWN_HOST.to_string()),
        machine: me.machine,
        os: Some(me.os),
        pidns: me.pidns,
        boot: me.boot,
        start,
        started_ms,
    })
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
        let me = probe.place();
        let mine = Run {
            pid: std::process::id(),
            host: me.host.clone().unwrap_or_else(|| UNKNOWN_HOST.to_string()),
            machine: me.machine.clone(),
            os: Some(me.os.clone()),
            pidns: me.pidns.clone(),
            boot: me.boot.clone(),
            start: me.start,
            started_ms: cx.now_ms,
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
                    sweep(&path, &me, probe);
                    if let Some(h) = replaced {
                        let mut args = holder_args(&h);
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
                Ok(Holder::Run(r)) => r,
                Ok(Holder::Old(pid)) => {
                    // Written before the lock named its machine: nothing proves where that
                    // pid lived, so only a person can say the run is over.
                    return Err(locked(
                        key!("cli.error.deploy_lock_old"),
                        vec![("pid", pid.to_string())],
                    ));
                }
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
            match judge(&holder, &me, probe) {
                Verdict::Refuse(k, args) => {
                    let mut all = holder_args(&holder);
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
            .is_some_and(|h| {
                matches!(h, Holder::Run(r) if r.pid == self.pid && r.started_ms == self.started_ms)
            });
        if ours {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Text;
    use std::cell::Cell;

    struct Fake {
        place: Place,
        alive: fn(u32) -> Liveness,
        /// Runs once, inside the liveness check: between the read and the rename.
        meddle: Cell<Option<Box<dyn FnOnce()>>>,
    }

    impl Fake {
        fn new(alive: fn(u32) -> Liveness) -> Self {
            Self {
                place: Place {
                    os: "testos".into(),
                    host: Some("box".into()),
                    pidns: None,
                    machine: Some("m1".into()),
                    boot: None,
                    start: None,
                    boot_ms: None,
                },
                alive,
                meddle: Cell::new(None),
            }
        }
    }

    impl Probe for Fake {
        fn alive(&self, h: &Run) -> Liveness {
            if let Some(f) = self.meddle.take() {
                f();
            }
            (self.alive)(h.pid)
        }
        fn place(&self) -> Place {
            self.place.clone()
        }
    }

    fn dead(_: u32) -> Liveness {
        Liveness::Dead
    }
    fn alive(_: u32) -> Liveness {
        Liveness::Alive
    }
    fn unknown(_: u32) -> Liveness {
        Liveness::Unknown("kill -0: not allowed".into())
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
    const OLD: &str = "pid=4242\nhost=box\nmachine=m1\nos=testos\nstarted_ms=1789990000000\n";

    fn take_at(dir: &Dir, probe: &dyn Probe, now_ms: i64) -> (Result<Lock, Failure>, String) {
        let text = Text::new("en");
        let cx = Context {
            dir: &dir.0,
            migrations: &[],
            now_ms,
            text: &text,
        };
        let mut warn = Vec::new();
        let r = Lock::take_with(&cx, probe, &mut warn);
        (r, String::from_utf8(warn).unwrap())
    }

    fn take(dir: &Dir, probe: &Fake) -> (Result<Lock, Failure>, String) {
        take_at(dir, probe, NOW)
    }

    fn mine() -> String {
        format!(
            "pid={}\nhost=box\nmachine=m1\nos=testos\nstarted_ms={NOW}\n",
            std::process::id()
        )
    }

    fn refused(r: Result<Lock, Failure>) -> String {
        let f = r.err().expect("refused");
        assert_eq!(f.code, Code::DeployLocked);
        f.message
    }

    fn now_ms() -> i64 {
        i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap()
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
        let other = "pid=4242\nhost=laptop\nos=testos\nstarted_ms=1789990000000\n";
        fs::write(dir.lock(), other).unwrap();
        let m = refused(take(&dir, &Fake::new(dead)).0);
        assert!(m.contains("laptop") && m.contains("another machine"), "{m}");
        assert_eq!(fs::read_to_string(dir.lock()).unwrap(), other);
    }

    #[test]
    fn same_host_name_in_another_process_space_is_refused() {
        // Another OS (WSL beside Windows), another pid namespace (a container with the same
        // host name): a dead pid here says nothing about there.
        for (i, body) in [
            "pid=4242\nhost=box\nmachine=m1\nos=windows\nstarted_ms=1\n",
            "pid=4242\nhost=box\nmachine=m1\nos=testos\npidns=pid:[42]\nstarted_ms=1\n",
        ]
        .iter()
        .enumerate()
        {
            let dir = Dir::new(&format!("space{i}"));
            fs::write(dir.lock(), body).unwrap();
            let m = refused(take(&dir, &Fake::new(dead)).0);
            assert!(m.contains("4242") && m.contains("process space"), "{m}");
            assert_eq!(fs::read_to_string(dir.lock()).unwrap(), *body);
        }
        // A lock with no os= line says so, not "another space".
        let dir = Dir::new("space-no-os");
        fs::write(dir.lock(), "pid=4242\nhost=box\nmachine=m1\nstarted_ms=1\n").unwrap();
        let m = refused(take(&dir, &Fake::new(dead)).0);
        assert!(m.contains("operating system wrote it"), "{m}");
    }

    fn linux(pidns: Option<&str>, boot: Option<&str>) -> Fake {
        let mut f = Fake::new(dead);
        f.place.os = "linux".into();
        f.place.pidns = pidns.map(str::to_string);
        f.place.boot = boot.map(str::to_string);
        f.place.start = Some(500);
        // This boot began at 1000 s; LINUX was written at 1 ms, long before.
        f.place.boot_ms = Some(1_000_000);
        f
    }

    const LINUX: &str = "pid=4242\nhost=box\nmachine=m1\nos=linux\npidns=pid:[7]\nboot=b1\nstart=100\nstarted_ms=1\n";

    #[test]
    fn linux_needs_its_own_namespace_and_boot_and_the_locks_start() {
        let no_start = "pid=4242\nhost=box\nmachine=m1\nos=linux\npidns=pid:[7]\nstarted_ms=1\n";
        let cases = [
            (
                linux(None, Some("b1")),
                LINUX,
                "process namespace or boot id",
            ),
            (
                linux(Some("pid:[7]"), None),
                LINUX,
                "process namespace or boot id",
            ),
            (
                linux(Some("pid:[7]"), Some("b1")),
                no_start,
                "boot and process start",
            ),
            (linux(Some("pid:[8]"), Some("b1")), LINUX, "process space"),
        ];
        for (i, (probe, body, why)) in cases.iter().enumerate() {
            let dir = Dir::new(&format!("linux{i}"));
            fs::write(dir.lock(), body).unwrap();
            let m = refused(take(&dir, probe).0);
            assert!(m.contains(why), "{i}: {m}");
            assert_eq!(fs::read_to_string(dir.lock()).unwrap(), *body);
        }
    }

    #[test]
    fn linux_takes_over_after_a_reboot_or_from_a_dead_pid_in_the_same_namespace() {
        // Another boot: gone, even if a process with that pid runs now.
        let dir = Dir::new("linux-reboot");
        fs::write(dir.lock(), LINUX).unwrap();
        let mut probe = linux(Some("pid:[7]"), Some("b2"));
        probe.alive = alive;
        let (r, warn) = take(&dir, &probe);
        let _lock = r.expect("rebooted: taken over");
        assert!(warn.contains("4242"), "{warn}");
        let now = fs::read_to_string(dir.lock()).unwrap();
        assert!(now.contains("boot=b2\nstart=500\n"), "{now}");

        let dir = Dir::new("linux-dead");
        fs::write(dir.lock(), LINUX).unwrap();
        let (r, _) = take(&dir, &linux(Some("pid:[7]"), Some("b1")));
        r.expect("same boot, dead pid: taken over");
    }

    #[test]
    fn another_boot_is_dead_only_if_the_lock_predates_this_boot() {
        // Written after this boot began, under another boot id: a cloned VM still running.
        let late = LINUX.replace("started_ms=1\n", "started_ms=995000\n");
        let dir = Dir::new("boot-late");
        fs::write(dir.lock(), &late).unwrap();
        let m = refused(take(&dir, &linux(Some("pid:[7]"), Some("b2"))).0);
        assert!(m.contains("another boot"), "{m}");
        assert_eq!(fs::read_to_string(dir.lock()).unwrap(), late);
        // This machine cannot tell when it booted: refused too.
        let dir = Dir::new("boot-unknown");
        fs::write(dir.lock(), LINUX).unwrap();
        let mut probe = linux(Some("pid:[7]"), Some("b2"));
        probe.place.boot_ms = None;
        let m = refused(take(&dir, &probe).0);
        assert!(m.contains("another boot"), "{m}");
    }

    #[test]
    fn own_start_needs_our_own_proc_and_boot_ms_parses_uptime() {
        let fields: Vec<String> = (3..=30).map(|n| n.to_string()).collect();
        let stat = format!("4242 (blog) {}\n", fields.join(" "));
        assert_eq!(own_start(&stat, 4242), Some(22));
        // /proc of another pid namespace: the entry is another process's.
        assert_eq!(own_start(&stat, 7), None);
        assert_eq!(boot_ms("12.50 40.00\n", 100_000), Some(87_500));
        assert_eq!(boot_ms("x", 100_000), None);
        assert_eq!(boot_ms("-1 0", 100_000), None);
    }

    #[test]
    fn linux_without_its_own_start_refuses() {
        let dir = Dir::new("linux-nostart");
        fs::write(dir.lock(), LINUX).unwrap();
        let mut probe = linux(Some("pid:[7]"), Some("b1"));
        probe.place.start = None;
        let m = refused(take(&dir, &probe).0);
        assert!(m.contains("process namespace or boot id"), "{m}");
    }

    #[test]
    fn stat_start_survives_odd_command_names() {
        let fields: Vec<String> = (3..=30).map(|n| n.to_string()).collect();
        let tail = fields.join(" ");
        for comm in ["(sh)", "(a b) c)", "()()", "( )", "(x) S 1 (y)"] {
            let raw = format!("4242 {comm} {tail}\n");
            assert_eq!(stat_start(&raw), Some(22), "{raw}");
        }
        assert_eq!(stat_start("4242 (sh) S 1 2"), None);
        assert_eq!(stat_start("no paren"), None);
    }

    #[test]
    fn linux_same_start_is_alive_another_is_reused_unreadable_refuses() {
        assert_eq!(by_stat(100, Some(100), "d"), Liveness::Alive);
        assert_eq!(by_stat(100, Some(101), "d"), Liveness::Dead);
        assert_eq!(
            by_stat(100, None, "/proc/1/stat: denied"),
            Liveness::Unknown("/proc/1/stat: denied".into())
        );
    }

    #[test]
    fn same_host_name_on_another_machine_is_refused() {
        // Two machines named alike on one network share: the machine id tells them apart.
        let other = "pid=4242\nhost=box\nmachine=m2\nos=testos\nstarted_ms=1\n";
        let dir = Dir::new("machine-other");
        fs::write(dir.lock(), other).unwrap();
        let m = refused(take(&dir, &Fake::new(dead)).0);
        assert!(m.contains("4242") && m.contains("another machine"), "{m}");
        assert_eq!(fs::read_to_string(dir.lock()).unwrap(), other);

        let none = "pid=4242\nhost=box\nos=testos\nstarted_ms=1\n";
        let dir = Dir::new("machine-none");
        fs::write(dir.lock(), none).unwrap();
        let m = refused(take(&dir, &Fake::new(dead)).0);
        assert!(m.contains("does not record which machine"), "{m}");
        assert_eq!(fs::read_to_string(dir.lock()).unwrap(), none);

        let dir = Dir::new("machine-mine");
        fs::write(dir.lock(), OLD).unwrap();
        let mut probe = Fake::new(dead);
        probe.place.machine = None;
        let m = refused(take(&dir, &probe).0);
        assert!(m.contains("cannot read this machine's id"), "{m}");
        assert_eq!(fs::read_to_string(dir.lock()).unwrap(), OLD);
    }

    #[test]
    fn an_unknown_own_host_never_takes_over() {
        let dir = Dir::new("nohost");
        fs::write(
            dir.lock(),
            "pid=4242\nhost=unknown\nos=testos\nstarted_ms=1\n",
        )
        .unwrap();
        let mut probe = Fake::new(dead);
        probe.place.host = None;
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
        assert!(m.contains("kill -0: not allowed"), "{m}");
        assert_eq!(fs::read_to_string(dir.lock()).unwrap(), OLD);
    }

    #[test]
    fn a_corrupt_or_empty_lock_is_refused_as_unreadable() {
        for (i, body) in [
            "",
            "hello\n",
            "pid=1\nhost=box\nmachine=m1\n",
            "pid=0\n",
            "0",
        ]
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
    fn an_old_bare_pid_lock_is_refused_even_if_the_pid_is_dead() {
        let dir = Dir::new("bare");
        fs::write(dir.lock(), "123\n").unwrap();
        let (r, warn) = take(&dir, &Fake::new(dead));
        let m = refused(r);
        assert!(m.contains("123") && m.contains("older blog"), "{m}");
        assert!(m.contains("if none is going, delete"), "{m}");
        assert_eq!(warn, "");
        assert_eq!(fs::read_to_string(dir.lock()).unwrap(), "123\n");
    }

    #[test]
    fn a_lock_replaced_after_the_read_is_never_stolen() {
        let dir = Dir::new("race");
        fs::write(dir.lock(), OLD).unwrap();
        let live = "pid=777\nhost=box\nmachine=m1\nos=testos\nstarted_ms=1790000000001\n";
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
            "pid={}\nhost=box\nmachine=m1\nos=testos\nstarted_ms={}\n",
            std::process::id(),
            NOW + 1
        );
        fs::write(dir.lock(), &theirs).unwrap();
        drop(lock);
        assert_eq!(fs::read_to_string(dir.lock()).unwrap(), theirs);
    }

    #[test]
    fn stale_asides_of_dead_holders_are_swept_others_kept() {
        let dir = Dir::new("sweep");
        let aside = |pid: &str| dir.0.join(format!("{LOCK_FILE}.{pid}.stale"));
        fs::write(aside("1"), OLD).unwrap();
        let other = "pid=4242\nhost=laptop\nos=testos\nstarted_ms=1\n";
        fs::write(aside("2"), other).unwrap();
        fs::write(
            aside("3"),
            "pid=777\nhost=box\nmachine=m1\nos=testos\nstarted_ms=1\n",
        )
        .unwrap();
        fs::write(aside("4"), "garbage").unwrap();
        fs::write(aside("5"), "4242\n").unwrap();
        fs::write(dir.0.join("unrelated.stale"), OLD).unwrap();
        let probe = Fake::new(|pid| {
            if pid == 777 {
                Liveness::Alive
            } else {
                Liveness::Dead
            }
        });
        let (r, _) = take(&dir, &probe);
        let _lock = r.unwrap();
        let mut want: Vec<String> = ["2", "3", "4", "5"]
            .iter()
            .map(|p| format!("{LOCK_FILE}.{p}.stale"))
            .collect();
        want.push(LOCK_FILE.to_string());
        want.push("unrelated.stale".to_string());
        want.sort();
        assert_eq!(dir.files(), want);
    }

    #[test]
    fn etime_parses_both_platforms_forms_and_refuses_garbage() {
        assert_eq!(parse_etime("   00:05\n"), Some(5));
        assert_eq!(parse_etime("01:02:03"), Some(3723));
        assert_eq!(
            parse_etime("09-18:45:12"),
            Some(9 * 86_400 + 18 * 3600 + 45 * 60 + 12)
        );
        for bad in ["", "abc", "1:2:3:4", "-1:00", "1-", ":", "12"] {
            assert_eq!(parse_etime(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_pid_started_after_the_lock_is_reused_and_an_unreadable_start_refuses() {
        let lock_s = 1_000_000;
        let ms = lock_s * 1000;
        // Started 100 s after the lock: another process with the recycled pid.
        assert_eq!(by_start(lock_s + 200, Some(100), ms, "d"), Liveness::Dead);
        // Started before the lock, or within the slack: the holder itself.
        assert_eq!(by_start(lock_s + 200, Some(300), ms, "d"), Liveness::Alive);
        assert_eq!(
            by_start(lock_s + 200, Some(200 - START_SLACK_S), ms, "d"),
            Liveness::Alive
        );
        assert_eq!(
            by_start(lock_s + 200, None, ms, "ps failed"),
            Liveness::Unknown("ps failed".into())
        );
    }

    fn proc_start(pid: u32) -> Option<u64> {
        fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|s| stat_start(&s))
    }

    /// The real probe on a lock that `pid` would have written at `started_ms`.
    fn real(pid: u32, started_ms: i64) -> Liveness {
        let me = System.place();
        System.alive(&Run {
            pid,
            host: me.host.unwrap_or_default(),
            machine: me.machine,
            os: Some(me.os),
            pidns: me.pidns,
            boot: me.boot,
            start: proc_start(pid),
            started_ms,
        })
    }

    #[cfg(unix)]
    fn exited_pid() -> u32 {
        let mut c = Command::new("true").spawn().unwrap();
        let pid = c.id();
        c.wait().unwrap();
        pid
    }

    #[cfg(unix)]
    #[test]
    fn the_real_probe_says_dead_for_an_exited_child() {
        assert_eq!(real(exited_pid(), now_ms()), Liveness::Dead);
    }

    #[cfg(unix)]
    #[test]
    fn the_real_probe_tells_a_live_holder_from_a_reused_pid() {
        let mut c = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = c.id();
        // A lock written now: the child started before it (within the slack).
        let live = real(pid, now_ms());
        // Linux: a lock with another start than the child's names a process that reused
        // the pid. macOS: a lock written an hour ago cannot be the child's.
        let reused = if cfg!(target_os = "linux") {
            let me = System.place();
            System.alive(&Run {
                pid,
                host: String::new(),
                machine: me.machine.clone(),
                os: Some(me.os),
                pidns: me.pidns,
                boot: me.boot,
                start: proc_start(pid).map(|s| s + 1),
                started_ms: now_ms(),
            })
        } else {
            real(pid, now_ms() - 3_600_000)
        };
        c.kill().unwrap();
        c.wait().unwrap();
        assert_eq!(live, Liveness::Alive);
        if cfg!(any(target_os = "linux", target_os = "macos")) {
            assert_eq!(reused, Liveness::Dead);
        } else {
            // Elsewhere "started after" never steals.
            assert!(matches!(reused, Liveness::Unknown(_)), "{reused:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_real_probe_sees_init_through_eperm() {
        let uid = Command::new("id").arg("-u").output().unwrap();
        // As root kill -0 1 succeeds, so the EPERM branch is not reached: nothing to check.
        if String::from_utf8_lossy(&uid.stdout).trim() == "0" {
            return;
        }
        assert_eq!(real(1, now_ms()), Liveness::Alive, "init or launchd");
    }

    #[cfg(unix)]
    #[test]
    fn the_real_probe_takes_over_an_exited_runs_lock_end_to_end() {
        let dir = Dir::new("real");
        let pid = exited_pid();
        // Its start cannot be read once it exited; kill -0 decides before the start matters.
        let me = System.place();
        let holder = Run {
            pid,
            host: me.host.expect("this machine has a name"),
            machine: me.machine,
            os: Some(me.os),
            pidns: me.pidns,
            boot: me.boot,
            start: me.start,
            started_ms: now_ms() - 1000,
        };
        fs::write(dir.lock(), render(&holder)).unwrap();
        let (r, warn) = take_at(&dir, &System, now_ms());
        let _lock = r.expect("taken over");
        assert!(warn.contains(&pid.to_string()), "{warn}");
        let now = fs::read_to_string(dir.lock()).unwrap();
        assert!(
            now.contains(&format!("pid={}\n", std::process::id())),
            "{now}"
        );
    }

    #[test]
    fn the_real_place_is_stable_and_named() {
        assert_eq!(real(std::process::id(), 0), Liveness::Alive);
        let place = System.place();
        assert!(
            place.host.as_ref().is_some_and(|h| !h.is_empty()),
            "{place:?}"
        );
        assert_eq!(System.place(), place, "stable between calls");
        assert_eq!(place.os, std::env::consts::OS);
        if cfg!(any(target_os = "linux", target_os = "macos")) {
            assert!(
                place.machine.as_ref().is_some_and(|m| !m.is_empty()),
                "{place:?}"
            );
        }
        if cfg!(target_os = "linux") {
            assert!(place.pidns.is_some() && place.boot.is_some(), "{place:?}");
            // The start the lock records is this process's own stat start.
            assert!(place.start.is_some(), "{place:?}");
            assert_eq!(place.start, proc_start(std::process::id()));
        }
    }
}
