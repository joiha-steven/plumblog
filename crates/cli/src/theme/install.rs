//! `blog theme install | use | installed`: a theme goes into the site's R2 bucket and becomes
//! active with no deploy (docs/decisions/2026-12-07-packages-in-r2.md). Files go first, then
//! the document (the Worker refuses one whose files are not all there), then the switch. A zip
//! from `blog theme pack` goes in one request (`POST /api/v1/packages/zip`), checked here first
//! ([`send_zip`], which `blog plugin install` shares).
//!
//! The site's address is the state file's `origin`; the token is an owner API token
//! (`blog token create`) in [`TOKEN_ENV`]. The token reaches the site client only.

use super::consent::{About, Ask, before_use};
use crate::help::leak;
use crate::media_clean::internal;
use crate::package::{Package, pack};
use crate::setup::{Failure, state_failure};
use crate::site_api::{self, SiteApi, SiteError, site_failure as generic_failure};
use crate::state;
use crate::text::{Code, Text};
use plumblog_auth::api_token::ApiTokenSecret;
use plumblog_i18n::{Key, key};
use plumblog_model::package_store::PackageKind;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

pub use super::installed::{installed_to, use_to};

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
    #[arg(long)]
    pub yes: bool,
}

// `blog theme use <id>@<version>` or `--default`.
#[derive(clap::Args, Clone, Debug)]
pub struct UseArgs {
    #[arg(required_unless_present = "default", conflicts_with = "default")]
    pub target: Option<String>,
    #[arg(long)]
    pub default: bool,
    #[arg(long)]
    pub yes: bool,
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
    Remove(super::switch::ThemeRemoveArgs),
    Update(super::update::UpdateArgs),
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
            Self::Remove(a) => super::switch::run(text, |c, input, out| {
                super::switch::remove_theme_to(c, a, input, out)
            }),
            Self::Update(a) => super::update::run(
                text,
                PackageKind::Theme,
                a,
                super::update::Accepted::default(),
            ),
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
            .mut_arg("yes", |a| a.help(t(key!("cli.package.code.yes_help"))))
    })
    .mut_subcommand("use", |c| {
        c.about(t(key!("cli.theme.use.about")))
            .mut_arg("target", |a| {
                a.help(t(key!("cli.theme.use.target_help")))
                    .value_name(leak(t(key!("cli.theme.use.target_value"))))
            })
            .mut_arg("default", |a| a.help(t(key!("cli.theme.use.default_help"))))
            .mut_arg("yes", |a| a.help(t(key!("cli.package.code.yes_help"))))
    })
    .mut_subcommand("installed", |c| {
        c.about(t(key!("cli.theme.installed.about")))
    })
    .mut_subcommand("remove", |c| {
        c.about(t(key!("cli.theme.remove.about")))
            .mut_arg("target", |a| {
                a.help(t(key!("cli.theme.remove.target_help")))
                    .value_name(leak(t(key!("cli.theme.use.target_value"))))
            })
            .mut_arg("yes", |a| a.help(t(key!("cli.package.update.yes_help"))))
    })
    .mut_subcommand("update", |c| {
        super::update::help(c, text, key!("cli.theme.update.about"))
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

pub(crate) fn finish(
    f: impl FnOnce(&mut dyn Write) -> Result<()>,
) -> std::result::Result<String, (Code, String)> {
    let mut out = std::io::stdout().lock();
    f(&mut out)
        .map(|()| String::new())
        .map_err(|e| (e.code, e.message))
}

/// [`finish`], with the terminal's input when there is someone at it.
pub(crate) fn finish_asking(
    f: impl FnOnce(Option<&mut dyn BufRead>, &mut dyn Write) -> Result<()>,
) -> std::result::Result<String, (Code, String)> {
    finish(|out| {
        let stdin = std::io::stdin();
        let tty = stdin.is_terminal();
        let mut lock = stdin.lock();
        f(tty.then_some(&mut lock as &mut dyn BufRead), out)
    })
}

/// `blog theme install <folder>`.
///
/// # Errors
/// The failure's code and plain message.
pub fn install(text: &Text, a: &InstallArgs) -> std::result::Result<String, (Code, String)> {
    finish_asking(|input, out| {
        install_to(text, Path::new("."), &Env::from_process(), a, input, out)
    })
}

/// `blog theme use <id>@<version>` or `--default`.
///
/// # Errors
/// As [`install`].
pub fn use_theme(text: &Text, a: &UseArgs) -> std::result::Result<String, (Code, String)> {
    finish_asking(|input, out| use_to(text, Path::new("."), &Env::from_process(), a, input, out))
}

/// `blog theme installed`.
///
/// # Errors
/// As [`install`].
pub fn installed(text: &Text) -> std::result::Result<String, (Code, String)> {
    finish(|out| installed_to(text, Path::new("."), &Env::from_process(), out))
}

pub(super) fn say(out: &mut dyn Write, text: &Text, k: Key, args: &[(&str, String)]) {
    let _ = writeln!(out, "{}", text.t(k, args));
}

/// The site client: address from the state file in `site`, token from `env`.
pub(super) fn open(text: &Text, site: &Path, env: &Env) -> Result<SiteApi> {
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

/// [`failure`], after one cheap read of the packages route when the site answered 413: a site
/// too old to have packages answers an upload with its generic body cap before any 404, so the
/// 413 alone would blame the file. Only on that failure, so a normal install makes no extra call.
fn upload_failure(api: &SiteApi, text: &Text, e: &SiteError) -> Failure {
    if matches!(e, SiteError::Refused { status: 413, .. })
        && let Err(too_old @ SiteError::RouteMissing) = api.get("/api/v1/packages")
    {
        return failure(text, &too_old);
    }
    failure(text, e)
}

/// Before anything is sent: a document of the pooled shape (`THEME_API_POOL`) needs a site that
/// says it reads it (`theme_api.max` in the packages list, which a site from before the shape
/// lacks). A site that does not gets the "run `blog deploy`" message and nothing is uploaded.
/// Any other failure of the read is left to the call that follows.
fn reads_shape(api: &SiteApi, text: &Text, document: &[u8]) -> Result<()> {
    let shape = serde_json::from_slice::<Value>(document)
        .ok()
        .and_then(|d| d.get("api")?.as_u64())
        .unwrap_or(0);
    if shape <= u64::from(plumblog_render::THEME_API) {
        return Ok(());
    }
    let max = match api.get("/api/v1/packages") {
        // Not a packages list at all: not this check's to judge.
        Ok(list) if !list["packages"].is_array() => return Ok(()),
        Ok(list) => list["theme_api"]["max"]
            .as_u64()
            .unwrap_or(u64::from(plumblog_render::THEME_API)),
        Err(e @ SiteError::RouteMissing) => return Err(generic_failure(text, &e)),
        Err(_) => return Ok(()),
    };
    if max < shape {
        return Err(generic_failure(text, &SiteError::RouteMissing));
    }
    Ok(())
}

/// A call's refusal in words an owner can act on; what is not theirs to fix keeps the
/// generic message with its code.
pub(super) fn failure(text: &Text, e: &SiteError) -> Failure {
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
        // The site tried the theme, it failed, and putting the old one back failed too: the broken theme is live.
        SiteError::Refused { code, .. } if code == "package.revert_failed" => {
            (key!("cli.theme.install.err_revert_failed"), vec![])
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
        Some(e) => Err(upload_failure(api, text, &e)),
        None => Ok(()),
    }
}

/// Checks and builds the theme (no call yet), asks before its code may run ([`super::consent`];
/// `input` as in `blog theme update`), then sends files, document and switch. `site` holds the
/// state file.
///
/// # Errors
/// The check's findings, or a [`Failure`] in plain words.
pub fn install_to(
    text: &Text,
    site: &Path,
    env: &Env,
    a: &InstallArgs,
    input: Option<&mut dyn BufRead>,
    out: &mut dyn Write,
) -> Result<()> {
    let ask = Ask { yes: a.yes, input };
    if a.dir.is_file() {
        return install_zip(text, site, env, a, ask, out);
    }
    let built = pack::build(text, &a.dir, out)?;
    let (id, body) = (built.id.clone(), built.body.clone());
    let api = open(text, site, env)?;
    reads_shape(&api, text, &body)?;
    let version = About {
        id: &id,
        version: &built.version,
        document: Some(&body),
    };
    if !a.no_activate && !before_use(&api, text, PackageKind::Theme, &version, ask, out)? {
        return Ok(());
    }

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
    ask: Ask,
    out: &mut dyn Write,
) -> Result<()> {
    let zip = open_zip(text, site, env, PackageKind::Theme, &a.dir)?;
    if !a.no_activate && !before_use(&zip.api, text, PackageKind::Theme, &zip.about(), ask, out)? {
        return Ok(());
    }
    let (api, name, _) = send_zip(text, PackageKind::Theme, zip, out)?;
    switch(&api, text, a, &name, out)
}

/// The installed package's `id` and `version`, as message arguments.
pub(super) type Name = Vec<(&'static str, String)>;

/// A zip that passed the Worker's rules here, and the site it goes to.
pub(super) struct Zip {
    pub(super) api: SiteApi,
    bytes: Vec<u8>,
    package: Package,
}

impl Zip {
    /// What the question before its use is asked about.
    pub(super) fn about(&self) -> About<'_> {
        About {
            id: &self.package.id,
            version: &self.package.version,
            document: Some(&self.package.document),
        }
    }
}

/// Reads the zip with the Worker's rules (no call when it fails or holds the other `kind`), and
/// makes sure the site reads its shape. Nothing is sent.
pub(super) fn open_zip(
    text: &Text,
    site: &Path,
    env: &Env,
    kind: PackageKind,
    zip: &Path,
) -> Result<Zip> {
    let (bytes, package) = pack::checked_zip(text, zip)?;
    if package.kind != kind {
        let k = match kind {
            PackageKind::Theme => key!("cli.package.wrong.zip_not_theme"),
            PackageKind::Plugin => key!("cli.package.wrong.zip_not_plugin"),
        };
        let path = ("path", zip.display().to_string());
        return Err(Failure::new(Code::PackageInvalid, text, k, &[path]));
    }
    let api = open(text, site, env)?;
    reads_shape(&api, text, &package.document)?;
    Ok(Zip {
        api,
        bytes,
        package,
    })
}

/// Sends the zip and says what was installed and who signed it. Answers the site client, the
/// name and the site's answer (a plugin's adds the `hosts` and `slots` it declares).
pub(super) fn send_zip(
    text: &Text,
    kind: PackageKind,
    zip: Zip,
    out: &mut dyn Write,
) -> Result<(SiteApi, Name, Value)> {
    let Zip {
        api,
        bytes,
        package: p,
    } = zip;
    let answer = api
        .post_zip(ZIP, &bytes)
        .map_err(|e| upload_failure(&api, text, &e))?;
    let name = vec![("id", p.id), ("version", p.version)];
    say(out, text, key!("cli.theme.install.installed"), &name);
    let signed = answer.get("signed") == Some(&Value::Bool(true));
    match (kind, signed, p.signer) {
        (PackageKind::Theme, false, _) => say(out, text, key!("cli.theme.install.unsigned"), &[]),
        (PackageKind::Plugin, false, _) => {
            say(out, text, key!("cli.plugin.install.unsigned"), &[]);
        }
        (PackageKind::Plugin, true, Some(s)) => {
            say(
                out,
                text,
                key!("cli.plugin.install.signed"),
                &[("key", s.key_id)],
            );
        }
        _ => {}
    }
    Ok((api, name, answer))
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

pub(super) fn activate(api: &SiteApi, text: &Text, body: &Value) -> Result<()> {
    let answer = api.put(ACTIVE, Some(body)).map_err(|e| match e {
        SiteError::Refused { status: 404, .. } => Failure::new(
            Code::SiteApi,
            text,
            key!("cli.theme.use.err_not_installed"),
            &[],
        ),
        e => failure(text, &e),
    })?;
    kept_old(text, &answer)
}

/// The site tried the theme on its own pages and kept the old one (`reverted` in the answer): the
/// switch did not happen, so say so and fail, instead of printing that the theme is active.
fn kept_old(text: &Text, answer: &Value) -> Result<()> {
    let Some(r) = answer.get("reverted").filter(|r| r.is_object()) else {
        return Ok(());
    };
    let said = |k: &str| crate::setup::printable(r.get(k).and_then(Value::as_str).unwrap_or(""));
    let back = said("back_id");
    let args = [
        ("id", said("id")),
        ("version", said("version")),
        ("back", format!("{back} {}", said("back_version"))),
    ];
    let k = if back.is_empty() {
        key!("cli.theme.use.err_reverted_default")
    } else {
        key!("cli.theme.use.err_reverted")
    };
    Err(Failure::new(Code::SiteApi, text, k, &args))
}
