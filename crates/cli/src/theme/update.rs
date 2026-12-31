//! `blog theme update <id>` and `blog plugin update <id>`: the update the site's daily check
//! found, installed from the owner's computer. The site lists the zip's address and checksum
//! beside the update; this downloads it here, holds it to that size and checksum, then sends it
//! the way `blog theme install <zip>` does, so the zip rules, the pinned author key and the
//! plugin's outside hosts are the ones of an install (decision 2026-12-12-cli-package-update).
//! The site's own update route stays a browser-session call; this never uses it.

use super::install::{Env, activate, failure, open, open_zip, say, send_zip};
use crate::cloudflare::client::base_override_ok;
use crate::package::pack;
use crate::release::sha256_hex;
use crate::setup::{Failure, printable};
use crate::text::{Code, Text};
use plumblog_i18n::{Key, key};
use plumblog_model::package::check_update_url;
use plumblog_model::package_store::PackageKind;
use serde_json::{Value, json};
use std::io::{BufRead, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

type Result<T> = std::result::Result<T, Failure>;

const LIST: &str = "/api/v1/packages";
const MAX_HOPS: usize = 3;
/// Characters of the publisher's notes shown before the question.
const NOTES_CHARS: usize = 1200;

// Plain comments: clap prints doc comments of a derive as help text.
// `blog theme update <id>`.
#[derive(clap::Args, Clone, Debug)]
pub struct UpdateArgs {
    pub id: String,
    #[arg(long)]
    pub yes: bool,
    #[arg(long)]
    pub accept_unsigned: bool,
}

// `blog plugin update <id>`: also the outside sites and permissions the new version may add.
#[derive(clap::Args, Clone, Debug)]
pub struct PluginUpdateArgs {
    #[command(flatten)]
    pub base: UpdateArgs,
    #[arg(long, value_delimiter = ',', value_name = "HOSTS")]
    pub accept_hosts: Vec<String>,
    #[arg(long, value_delimiter = ',', value_name = "PERMISSIONS")]
    pub accept_permissions: Vec<String>,
}

/// What the owner accepts of a plugin version's additions, as typed.
#[derive(Clone, Copy, Default)]
pub struct Accepted<'a> {
    pub hosts: &'a [String],
    pub permissions: &'a [String],
}

impl Accepted<'_> {
    /// Adds the accepted lists to a request body; an empty one is left out.
    pub(super) fn put_into(self, body: &mut Value) {
        for (key, list) in [
            ("accept_hosts", self.hosts),
            ("accept_permissions", self.permissions),
        ] {
            if !list.is_empty() {
                body[key] = json!(list);
            }
        }
    }
}

/// The update the site listed on a row: where to get it and what it must be.
struct Offer {
    from: String,
    active: bool,
    signed: bool,
    version: String,
    size: u64,
    changelog: String,
    url: String,
    sha256: String,
}

/// What `update` was asked: the kind, its arguments and, for a plugin, what the owner accepts.
pub struct Request<'a> {
    pub kind: PackageKind,
    pub args: &'a UpdateArgs,
    pub accepted: Accepted<'a>,
}

/// `blog <kind> update`, with the state folder and environment given. `input`: where the answer
/// to the question is read from; `None` when there is no one to ask (then `--yes` is needed).
///
/// # Errors
/// A [`Failure`] in plain words; nothing is installed when the download or its checks fail.
pub fn update_to(
    text: &Text,
    site: &Path,
    env: &Env,
    req: &Request,
    input: Option<&mut dyn BufRead>,
    out: &mut dyn Write,
) -> Result<()> {
    let Request {
        kind,
        args: a,
        accepted,
    } = *req;
    let api = open(text, site, env)?;
    let listed = api.get(LIST).map_err(|e| failure(text, &e))?;
    let offer = find_offer(text, &listed, kind, &a.id)?;
    let size_kb = offer.size.div_ceil(1024).to_string();
    let args = [
        ("id", printable(&a.id)),
        ("from", printable(&offer.from)),
        ("version", printable(&offer.version)),
        ("size", size_kb),
    ];
    say(out, text, key!("cli.package.update.found"), &args);
    if !offer.changelog.trim().is_empty() {
        let news: String = printable(&offer.changelog)
            .chars()
            .take(NOTES_CHARS)
            .collect();
        say(
            out,
            text,
            key!("cli.package.update.news"),
            &[("changelog", news)],
        );
    }
    let code = if offer.signed {
        key!("cli.package.update.code_signed")
    } else {
        key!("cli.package.update.code_unsigned")
    };
    say(out, text, code, &[]);
    if !a.yes && !confirmed(text, key!("cli.package.update.ask"), input, out)? {
        say(out, text, key!("cli.package.update.declined"), &[]);
        return Ok(());
    }
    let bytes = download(text, env, &offer)?;
    let dir = TempDir::new(text)?;
    let zip = dir.0.join("update.zip");
    std::fs::write(&zip, &bytes).map_err(|e| {
        let a = [
            ("path", zip.display().to_string()),
            ("reason", e.to_string()),
        ];
        Failure::new(
            Code::PackageFileFailed,
            text,
            key!("cli.theme.pack.err_read"),
            &a,
        )
    })?;
    let (_, held) = pack::checked_zip(text, &zip)?;
    if held.id != a.id || held.version != offer.version {
        let found = format!("{}@{}", printable(&held.id), printable(&held.version));
        let want = format!("{}@{}", printable(&a.id), printable(&offer.version));
        let args = [("found", found), ("want", want)];
        return Err(Failure::new(
            Code::PackageInvalid,
            text,
            key!("cli.package.update.err_wrong"),
            &args,
        ));
    }
    // An update nobody signed proves nothing about who made it: the owner says yes on purpose.
    if held.signer.is_none() && !a.accept_unsigned {
        return Err(Failure::new(
            Code::PackageInvalid,
            text,
            key!("cli.package.update.err_unsigned"),
            &[],
        ));
    }
    let zip = open_zip(text, site, env, kind, &zip)?;
    let (api, name, _) = send_zip(text, kind, zip, out)?;
    drop(dir);
    if !offer.active {
        say(out, text, key!("cli.package.update.not_in_use"), &name);
        return Ok(());
    }
    let body = switch_body(kind, &a.id, &offer.version, accepted);
    match kind {
        PackageKind::Theme => activate(&api, text, &body)?,
        PackageKind::Plugin => super::plugin::activate(&api, text, &body)?,
    }
    say(out, text, key!("cli.package.update.done"), &name);
    Ok(())
}

/// `blog theme update` / `blog plugin update` from the command line: asks on the terminal.
///
/// # Errors
/// The failure's code and plain message.
pub fn run(
    text: &Text,
    kind: PackageKind,
    a: &UpdateArgs,
    accepted: Accepted,
) -> std::result::Result<String, (Code, String)> {
    super::install::finish_asking(|input, out| {
        let req = Request {
            kind,
            args: a,
            accepted,
        };
        update_to(text, Path::new("."), &Env::from_process(), &req, input, out)
    })
}

/// The help texts of `update`, for both kinds.
#[must_use]
pub fn help(c: clap::Command, text: &Text, about: Key) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);
    c.about(t(about))
        .mut_arg("id", |a| a.help(t(key!("cli.package.update.id_help"))))
        .mut_arg("yes", |a| a.help(t(key!("cli.package.update.yes_help"))))
        .mut_arg("accept_unsigned", |a| {
            a.help(t(key!("cli.package.update.unsigned_help")))
        })
}

/// `{id, version}`, and for a plugin what the owner accepts.
fn switch_body(kind: PackageKind, id: &str, version: &str, accepted: Accepted) -> Value {
    let mut body = json!({"id": id, "version": version});
    if kind == PackageKind::Plugin {
        accepted.put_into(&mut body);
    }
    body
}

/// The row of `id` the site listed an update on: the in-use version's, else the one it checked.
fn find_offer(text: &Text, listed: &Value, kind: PackageKind, id: &str) -> Result<Offer> {
    let name = match kind {
        PackageKind::Theme => "theme",
        PackageKind::Plugin => "plugin",
    };
    let rows: Vec<&Value> = listed
        .get("packages")
        .and_then(Value::as_array)
        .map(|all| {
            all.iter()
                .filter(|r| r["kind"] == name && r["id"] == id)
                .collect()
        })
        .unwrap_or_default();
    let fail = |k: Key| Failure::new(Code::SiteApi, text, k, &[("id", printable(id))]);
    if rows.is_empty() {
        return Err(fail(key!("cli.package.update.err_not_installed")));
    }
    let row = rows
        .iter()
        .find(|r| r["status"] == "active" && r["update"].is_object())
        .or_else(|| rows.iter().find(|r| r["update"].is_object()))
        .ok_or_else(|| fail(key!("cli.package.update.err_no_update")))?;
    let u = &row["update"];
    let s = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_string();
    let (url, sha256) = (s(u, "url"), s(u, "sha256"));
    if url.is_empty() || sha256.is_empty() {
        return Err(fail(key!("cli.package.update.err_no_address")));
    }
    Ok(Offer {
        from: s(row, "version"),
        active: row["status"] == "active",
        signed: row["signed"] == true,
        version: s(u, "version"),
        size: u["size"].as_u64().unwrap_or(0),
        changelog: s(u, "changelog"),
        url,
        sha256,
    })
}

/// Asks `question` and reads the answer; no one to ask is an error that names `--yes`.
pub(super) fn confirmed(
    text: &Text,
    question: Key,
    input: Option<&mut dyn BufRead>,
    out: &mut dyn Write,
) -> Result<bool> {
    let Some(input) = input else {
        return Err(Failure::new(
            Code::SiteApi,
            text,
            key!("cli.package.update.need_yes"),
            &[],
        ));
    };
    let _ = write!(out, "{}", text.t(question, &[]));
    let _ = out.flush();
    let mut line = String::new();
    let _ = input.read_line(&mut line);
    Ok(matches!(
        line.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

/// The zip, fetched here: https only (a loopback address when the site itself is a test one),
/// at most [`MAX_HOPS`] redirects, each to https; held to the listed size and checksum.
fn download(text: &Text, env: &Env, offer: &Offer) -> Result<Vec<u8>> {
    let local = env.base.is_some();
    let host_of = |u: &str| {
        u.split("://")
            .nth(1)
            .and_then(|r| r.split(['/', '?', '#']).next())
            .unwrap_or("")
            .to_string()
    };
    let refused = |url: &str, why: String| {
        let a = [("host", printable(&host_of(url))), ("reason", why)];
        Failure::new(
            Code::PackageFileFailed,
            text,
            key!("cli.package.update.err_download"),
            &a,
        )
    };
    let mut config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_mins(2)))
        .user_agent(concat!("plumblog-cli/", env!("CARGO_PKG_VERSION")))
        .https_only(!local);
    if local {
        config = config.proxy(None);
    }
    let agent: ureq::Agent = config.build().into();
    let words = |k: Key, args: &[(&str, String)]| text.t(k, args);
    let mut url = offer.url.clone();
    for _ in 0..=MAX_HOPS {
        // Every address, the listed one and each redirect, passes the Worker's rules for an
        // update address before a request goes to it; a test site may be a loopback address.
        let allowed = (local && base_override_ok(url.split(['?', '#']).next().unwrap_or("")))
            || check_update_url(&url).is_ok();
        if !allowed {
            let why = words(key!("cli.package.update.reason_address"), &[]);
            return Err(refused(&url, why));
        }
        let resp = agent
            .get(&url)
            .header("Accept", "application/zip")
            .call()
            .map_err(|e| refused(&url, e.to_string().replace(&url, "the address")))?;
        let status = resp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let to = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");
            url = resolve(&url, to);
            continue;
        }
        if status != 200 {
            let why = words(
                key!("cli.package.update.reason_status"),
                &[("status", status.to_string())],
            );
            return Err(refused(&url, why));
        }
        let mut bytes = Vec::new();
        resp.into_body()
            .into_reader()
            .take(offer.size + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| refused(&url, e.to_string()))?;
        return checked(text, offer, bytes);
    }
    let why = words(key!("cli.package.update.reason_redirects"), &[]);
    Err(refused(&url, why))
}

/// `location` resolved against the address it came from: whole, scheme-relative, from the root
/// or from the folder of `base`.
fn resolve(base: &str, location: &str) -> String {
    if location.contains("://") {
        return location.to_string();
    }
    let (scheme, rest) = base.split_once("://").unwrap_or(("https", base));
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if let Some(r) = location.strip_prefix("//") {
        return format!("{scheme}://{r}");
    }
    if location.starts_with('/') {
        return format!("{scheme}://{host}{location}");
    }
    let path = rest[host.len()..].split(['?', '#']).next().unwrap_or("");
    let dir = path.rfind('/').map_or("/", |i| &path[..=i]);
    format!("{scheme}://{host}{dir}{location}")
}

fn checked(text: &Text, offer: &Offer, bytes: Vec<u8>) -> Result<Vec<u8>> {
    let what = if bytes.len() as u64 != offer.size {
        "size"
    } else if !offer.sha256.eq_ignore_ascii_case(&sha256_hex(&bytes)) {
        "checksum"
    } else {
        return Ok(bytes);
    };
    let args = [("what", what.to_string())];
    Err(Failure::new(
        Code::PackageInvalid,
        text,
        key!("cli.package.update.err_checksum"),
        &args,
    ))
}

/// Sets apart two folders asked for in one process at the same clock value (#896).
static NEXT: AtomicU64 = AtomicU64::new(0);
/// Taken names skipped before giving up.
const MAX_SKIPPED: usize = 100;

/// A folder of its own for the download, gone when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(text: &Text) -> Result<Self> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        Self::in_folder(&std::env::temp_dir(), nanos).map_err(|(dir, e)| {
            let a = [
                ("path", dir.display().to_string()),
                ("reason", e.to_string()),
            ];
            Failure::new(
                Code::PackageFileFailed,
                text,
                key!("cli.theme.pack.err_read"),
                &a,
            )
        })
    }

    /// A new folder under `root`. One that exists belongs to someone else: its name is skipped,
    /// never used, so dropping this one cannot delete theirs.
    fn in_folder(root: &Path, stamp: u128) -> std::result::Result<Self, (PathBuf, std::io::Error)> {
        std::fs::create_dir_all(root).map_err(|e| (root.to_path_buf(), e))?;
        let pid = std::process::id();
        let mut skipped = 0;
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = root.join(format!("plumblog-update-{pid}-{stamp}-{n}"));
            match std::fs::create_dir(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == ErrorKind::AlreadyExists && skipped < MAX_SKIPPED => {
                    skipped += 1;
                }
                Err(e) => return Err((dir, e)),
            }
        }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::TempDir;
    use std::path::PathBuf;

    fn root(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("plumblog-tmp-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn two_folders_from_one_clock_value_are_apart() {
        let root = root("twice");
        let first = TempDir::in_folder(&root, 7).unwrap();
        let second = TempDir::in_folder(&root, 7).unwrap();
        assert_ne!(first.0, second.0);
        std::fs::write(second.0.join("update.zip"), b"second").unwrap();
        drop(first);
        assert!(second.0.join("update.zip").exists());
        drop(second);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_folder_that_exists_is_neither_used_nor_deleted() {
        let root = root("foreign");
        let pid = std::process::id();
        // Every name the next calls could take, and the one without a counter.
        let mut taken = vec![root.join(format!("plumblog-update-{pid}-7"))];
        taken.extend((0..20).map(|n| root.join(format!("plumblog-update-{pid}-7-{n}"))));
        for dir in &taken {
            std::fs::create_dir(dir).unwrap();
            std::fs::write(dir.join("keep"), b"theirs").unwrap();
        }
        let ours = TempDir::in_folder(&root, 7).unwrap();
        assert!(!taken.contains(&ours.0));
        drop(ours);
        assert!(taken.iter().all(|d| d.join("keep").exists()));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_folder_that_cannot_be_made_is_an_error() {
        let root = root("blocked");
        let file = root.join("not-a-folder");
        std::fs::write(&file, b"").unwrap();
        assert!(TempDir::in_folder(&file, 7).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
