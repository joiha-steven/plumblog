//! `blog theme install | use | installed`: a theme goes into the site's R2 bucket and becomes
//! active with no deploy (docs/decisions/2026-12-07-packages-in-r2.md). Files go first, then
//! the document (the Worker refuses one whose files are not all there), then the switch. A zip
//! from `blog theme pack` goes in one request (`POST /api/v1/packages/zip`), checked here first.
//!
//! The site's address is the state file's `origin`; the token is an owner API token
//! (`blog token create`) in [`TOKEN_ENV`]. The token reaches the site client only.

use crate::help::leak;
use crate::media_clean::{internal, site_failure as generic_failure};
use crate::package::pack;
use crate::setup::{Failure, state_failure};
use crate::site_api::{self, SiteApi, SiteError};
use crate::state;
use crate::text::{Code, Text};
use plumblog_auth::api_token::ApiTokenSecret;
use plumblog_i18n::{Key, key};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// The API token `install`, `use` and `installed` send.
pub const TOKEN_ENV: &str = "PLUMBLOG_TOKEN";

const BLOBS: &str = "/api/v1/packages/blobs/";
const THEMES: &str = "/api/v1/packages/themes";
const ACTIVE: &str = "/api/v1/packages/themes/active";
const ZIP: &str = "/api/v1/packages/zip";

// Plain comments: clap prints doc comments of a derive as help text.
// `blog theme install <folder or zip>`.
#[derive(clap::Args, Clone, Debug)]
pub struct InstallArgs {
    pub dir: PathBuf,
    #[arg(long)]
    pub no_activate: bool,
}

// `blog theme use <id>@<version>` or `--default`.
#[derive(clap::Args, Clone, Debug)]
pub struct UseArgs {
    #[arg(required_unless_present = "default", conflicts_with = "default")]
    pub target: Option<String>,
    #[arg(long)]
    pub default: bool,
}

/// Where a call goes and with what: the process environment, or a test's own values.
#[derive(Clone, Debug, Default)]
pub struct Env {
    pub token: Option<String>,
    /// [`site_api::BASE_ENV`]: a loopback address in tests, else `None` (the site's origin).
    pub base: Option<String>,
}

impl Env {
    #[must_use]
    pub fn from_process() -> Self {
        let get = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Self {
            token: get(TOKEN_ENV),
            base: get(site_api::BASE_ENV),
        }
    }
}

type Result<T> = std::result::Result<T, Failure>;

// `blog theme install | use | installed`, flattened into `blog theme`.
#[derive(clap::Subcommand, Clone, Debug)]
pub enum PackageAction {
    Install(InstallArgs),
    Use(UseArgs),
    Installed,
    Pack(pack::PackArgs),
    Keygen(pack::KeygenArgs),
    Verify(pack::VerifyArgs),
}

impl PackageAction {
    /// Runs the command, printing progress to stdout.
    ///
    /// # Errors
    /// The failure's code and plain message.
    pub fn run(&self, text: &Text) -> std::result::Result<String, (Code, String)> {
        match self {
            Self::Install(a) => install(text, a),
            Self::Use(a) => use_theme(text, a),
            Self::Installed => installed(text),
            Self::Pack(a) => finish(|out| pack::pack_to(text, a, out).map(drop)),
            Self::Keygen(a) => finish(|out| pack::keygen_to(text, a, out)),
            Self::Verify(a) => finish(|out| pack::verify_to(text, a, out)),
        }
    }
}

/// `blog theme install`'s help texts.
#[must_use]
pub fn help(c: clap::Command, text: &Text) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);
    c.mut_subcommand("install", |c| {
        c.about(t(key!("cli.theme.install.about")))
            .mut_arg("dir", |a| {
                a.help(t(key!("cli.theme.install.dir_help")))
                    .value_name(leak(t(key!("cli.theme.dir_value"))))
            })
            .mut_arg("no_activate", |a| {
                a.help(t(key!("cli.theme.install.no_activate_help")))
            })
    })
    .mut_subcommand("use", |c| {
        c.about(t(key!("cli.theme.use.about")))
            .mut_arg("target", |a| {
                a.help(t(key!("cli.theme.use.target_help")))
                    .value_name(leak(t(key!("cli.theme.use.target_value"))))
            })
            .mut_arg("default", |a| a.help(t(key!("cli.theme.use.default_help"))))
    })
    .mut_subcommand("installed", |c| {
        c.about(t(key!("cli.theme.installed.about")))
    })
    .mut_subcommand("pack", |c| pack::help(c, text))
    .mut_subcommand("keygen", |c| {
        c.about(t(key!("cli.theme.keygen.about")))
            .mut_arg("dir", |a| a.help(t(key!("cli.theme.keygen.dir_help"))))
    })
    .mut_subcommand("verify", |c| {
        c.about(t(key!("cli.theme.verify.about")))
            .mut_arg("zip", |a| a.help(t(key!("cli.theme.verify.zip_help"))))
    })
}

fn finish(
    f: impl FnOnce(&mut dyn Write) -> Result<()>,
) -> std::result::Result<String, (Code, String)> {
    let mut out = std::io::stdout().lock();
    f(&mut out)
        .map(|()| String::new())
        .map_err(|e| (e.code, e.message))
}

/// `blog theme install <folder>`.
///
/// # Errors
/// The failure's code and plain message.
pub fn install(text: &Text, a: &InstallArgs) -> std::result::Result<String, (Code, String)> {
    finish(|out| install_to(text, Path::new("."), &Env::from_process(), a, out))
}

/// `blog theme use <id>@<version>` or `--default`.
///
/// # Errors
/// As [`install`].
pub fn use_theme(text: &Text, a: &UseArgs) -> std::result::Result<String, (Code, String)> {
    finish(|out| use_to(text, Path::new("."), &Env::from_process(), a, out))
}

/// `blog theme installed`.
///
/// # Errors
/// As [`install`].
pub fn installed(text: &Text) -> std::result::Result<String, (Code, String)> {
    finish(|out| installed_to(text, Path::new("."), &Env::from_process(), out))
}

fn say(out: &mut dyn Write, text: &Text, k: Key, args: &[(&str, String)]) {
    let _ = writeln!(out, "{}", text.t(k, args));
}

/// The site client: address from the state file in `site`, token from `env`.
fn open(text: &Text, site: &Path, env: &Env) -> Result<SiteApi> {
    let saved = state::load(site).map_err(|e| state_failure(&e, text))?;
    let origin = saved.and_then(|s| s.origin).ok_or_else(|| {
        Failure::new(
            Code::NotSetUp,
            text,
            key!("cli.error.not_set_up"),
            &[("path", state::path(site).display().to_string())],
        )
    })?;
    let secret = env
        .token
        .as_deref()
        .and_then(ApiTokenSecret::parse)
        .ok_or_else(|| {
            Failure::new(
                Code::SiteApi,
                text,
                key!("cli.theme.install.err_token"),
                &[("var", TOKEN_ENV.to_string())],
            )
        })?;
    SiteApi::new(&origin, env.base.as_deref(), secret, site_api::CALL_TIMEOUT)
        .map_err(|e| failure(text, &e))
}

/// A call's refusal in words an owner can act on; what is not theirs to fix keeps the
/// generic message with its code.
fn failure(text: &Text, e: &SiteError) -> Failure {
    let (k, args): (Key, Vec<(&str, String)>) = match e {
        SiteError::Refused {
            status: 401 | 403, ..
        } => (key!("cli.theme.install.err_forbidden"), vec![]),
        SiteError::PackageInvalid { field: Some(f) } => (
            key!("cli.theme.install.err_invalid_field"),
            vec![("field", crate::setup::printable(f))],
        ),
        SiteError::PackageInvalid { field: None } => {
            (key!("cli.theme.install.err_invalid"), vec![])
        }
        SiteError::PackageIncomplete { missing } => (
            key!("cli.theme.install.err_incomplete"),
            vec![("count", missing.len().to_string())],
        ),
        SiteError::Refused { code, .. } if code == "package.key_changed" => {
            (key!("cli.theme.install.err_key_changed"), vec![])
        }
        SiteError::Refused { status: 409, .. } => (key!("cli.theme.install.err_conflict"), vec![]),
        SiteError::Network(d) => (
            key!("cli.theme.install.err_network"),
            vec![("detail", d.clone())],
        ),
        _ => return generic_failure(text, e),
    };
    Failure::new(Code::SiteApi, text, k, &args)
}

/// `id` of `theme.toml`, which the install route needs and a push does without.
/// Files sent at once: each is one request of about a second to a real Worker, so 24 files
/// took 29 s one by one. The same bound as `blog backup` (backup.rs `PARALLEL`).
const PARALLEL: usize = 6;

/// Sends the files named by `shas`, up to [`PARALLEL`] at a time. The first failure stops new
/// uploads; of the files that failed, the first in order names the error.
fn upload(api: &SiteApi, text: &Text, have: &BTreeMap<&str, &[u8]>, shas: &[&str]) -> Result<()> {
    let jobs = shas
        .iter()
        .map(|sha| {
            have.get(sha).map(|b| (*sha, *b)).ok_or_else(|| {
                internal(
                    text,
                    &format!("the site asked for a file {sha} the theme lacks"),
                )
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let slots: Vec<Mutex<Option<SiteError>>> = jobs.iter().map(|_| Mutex::new(None)).collect();
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..PARALLEL.min(jobs.len()) {
            scope.spawn(|| {
                while !stop.load(Ordering::SeqCst) {
                    let n = next.fetch_add(1, Ordering::SeqCst);
                    let Some((sha, bytes)) = jobs.get(n) else {
                        return;
                    };
                    if let Err(e) = api.put_raw(&format!("{BLOBS}{sha}"), bytes) {
                        stop.store(true, Ordering::SeqCst);
                        if let Ok(mut slot) = slots[n].lock() {
                            *slot = Some(e);
                        }
                    }
                }
            });
        }
    });
    match slots
        .into_iter()
        .find_map(|m| m.into_inner().ok().flatten())
    {
        Some(e) => Err(failure(text, &e)),
        None => Ok(()),
    }
}

/// Checks and builds the theme (no call yet), then sends files, document and switch. `site`
/// holds the state file.
///
/// # Errors
/// The check's findings, or a [`Failure`] in plain words.
pub fn install_to(
    text: &Text,
    site: &Path,
    env: &Env,
    a: &InstallArgs,
    out: &mut dyn Write,
) -> Result<()> {
    if a.dir.is_file() {
        return install_zip(text, site, env, a, out);
    }
    let built = pack::build(text, &a.dir, out)?;
    let (id, body) = (built.id.clone(), built.body.clone());
    let api = open(text, site, env)?;

    let have: BTreeMap<&str, &[u8]> = built
        .files
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    if !have.is_empty() {
        let bytes: usize = have.values().map(|b| b.len()).sum();
        #[allow(clippy::cast_precision_loss)]
        let mb = (bytes as f64 / 1_048_576.0).max(0.1);
        say(
            out,
            text,
            key!("cli.theme.install.uploading"),
            &[
                ("count", have.len().to_string()),
                ("size", format!("{mb:.1}")),
            ],
        );
        upload(&api, text, &have, &have.keys().copied().collect::<Vec<_>>())?;
    }
    let posted = match api.post_raw_json(THEMES, &body) {
        // Another install's sweep or a lost file: send what the site names, once more.
        Err(SiteError::PackageIncomplete { missing }) => {
            let missing: Vec<&str> = missing.iter().map(String::as_str).collect();
            upload(&api, text, &have, &missing)?;
            api.post_raw_json(THEMES, &body)
        }
        other => other,
    };
    posted.map_err(|e| failure(text, &e))?;
    let name = vec![("id", id), ("version", built.version)];
    say(out, text, key!("cli.theme.install.installed"), &name);
    switch(&api, text, a, &name, out)
}

/// A zip: read with the Worker's rules here (no call when it fails), then sent in one request;
/// the site reads it again, loads the theme and pins a signed zip's key.
fn install_zip(
    text: &Text,
    site: &Path,
    env: &Env,
    a: &InstallArgs,
    out: &mut dyn Write,
) -> Result<()> {
    let (bytes, p) = pack::checked_zip(text, &a.dir)?;
    let api = open(text, site, env)?;
    let answer = api.post_zip(ZIP, &bytes).map_err(|e| failure(text, &e))?;
    let name = vec![("id", p.id), ("version", p.version)];
    say(out, text, key!("cli.theme.install.installed"), &name);
    if answer.get("signed") != Some(&Value::Bool(true)) {
        say(out, text, key!("cli.theme.install.unsigned"), &[]);
    }
    switch(&api, text, a, &name, out)
}

/// Makes the installed `name` (`id`, `version`) active, unless `--no-activate`.
fn switch(
    api: &SiteApi,
    text: &Text,
    a: &InstallArgs,
    name: &[(&str, String)],
    out: &mut dyn Write,
) -> Result<()> {
    if a.no_activate {
        say(out, text, key!("cli.theme.install.not_active"), name);
        return Ok(());
    }
    activate(api, text, &json!({"id": name[0].1, "version": name[1].1}))?;
    say(out, text, key!("cli.theme.install.active"), &[]);
    Ok(())
}

fn activate(api: &SiteApi, text: &Text, body: &Value) -> Result<()> {
    api.put(ACTIVE, Some(body)).map(drop).map_err(|e| match e {
        SiteError::Refused { status: 404, .. } => Failure::new(
            Code::SiteApi,
            text,
            key!("cli.theme.use.err_not_installed"),
            &[],
        ),
        e => failure(text, &e),
    })
}

/// `blog theme use`, with the state folder and environment given.
///
/// # Errors
/// As [`install_to`].
pub fn use_to(text: &Text, site: &Path, env: &Env, a: &UseArgs, out: &mut dyn Write) -> Result<()> {
    let body = match a.target.as_deref().map(|t| t.rsplit_once('@')) {
        None => json!({"default": true}),
        Some(Some((id, version))) if !id.is_empty() && !version.is_empty() => {
            json!({"id": id, "version": version})
        }
        Some(_) => {
            let t = a.target.clone().unwrap_or_default();
            return Err(Failure::new(
                Code::SiteApi,
                text,
                key!("cli.theme.use.err_target"),
                &[("target", crate::setup::printable(&t))],
            ));
        }
    };
    activate(&open(text, site, env)?, text, &body)?;
    let k = if a.default {
        key!("cli.theme.use.default")
    } else {
        key!("cli.theme.install.active")
    };
    say(out, text, k, &[]);
    Ok(())
}

fn status_words(text: &Text, status: &str) -> String {
    match status {
        "active" => text.t(key!("cli.theme.installed.status_active"), &[]),
        "previous" => text.t(key!("cli.theme.installed.status_previous"), &[]),
        "installed" => text.t(key!("cli.theme.installed.status_installed"), &[]),
        other => other.to_string(),
    }
}

/// `blog theme installed`, with the state folder and environment given.
///
/// # Errors
/// As [`install_to`].
pub fn installed_to(text: &Text, site: &Path, env: &Env, out: &mut dyn Write) -> Result<()> {
    let v = open(text, site, env)?
        .get("/api/v1/packages")
        .map_err(|e| failure(text, &e))?;
    let field = |p: &Value, k: &str| p.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let mut rows: Vec<[String; 3]> = v
        .get("packages")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|p| {
                    [
                        field(p, "id"),
                        field(p, "version"),
                        status_words(text, &field(p, "status")),
                    ]
                })
                .collect()
        })
        .unwrap_or_default();
    if rows.is_empty() {
        say(out, text, key!("cli.theme.installed.empty"), &[]);
        return Ok(());
    }
    rows.insert(
        0,
        [
            text.t(key!("cli.theme.installed.col_id"), &[]),
            text.t(key!("cli.theme.installed.col_version"), &[]),
            text.t(key!("cli.theme.installed.col_status"), &[]),
        ],
    );
    let width = |i: usize| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0);
    let (w0, w1) = (width(0), width(1));
    for r in &rows {
        let _ = writeln!(out, "{:<w0$}  {:<w1$}  {}", r[0], r[1], r[2]);
    }
    Ok(())
}
