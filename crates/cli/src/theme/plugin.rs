//! `blog plugin install | use | installed` (docs/decisions/2026-12-09-plugin-install.md): a
//! plugin package zip goes into the site's R2 bucket and becomes the active version of that
//! plugin with no deploy, through the site client and zip route of `blog theme install`
//! ([`super::install`]). Activating does not turn it on: Settings > Plugins does, as for a
//! bundled plugin, and its options carry over between versions (they are kept by name).

use super::consent::{About, Ask, before_use};
use super::install::{Env, failure, finish, finish_asking, open, open_zip, say, send_zip};
use super::switch::{self, OnArgs, RemoveArgs, SwitchArgs};
use super::update::Accepted;
use crate::help::leak;
use crate::setup::Failure;
use crate::site_api::{SiteApi, SiteError};
use crate::text::{Code, Text};
use plumblog_i18n::{Key, key};
use plumblog_model::package_store::PackageKind;
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

const ACTIVE: &str = "/api/v1/packages/plugins/active";

type Result<T> = std::result::Result<T, Failure>;

// Plain comments: clap prints doc comments of a derive as help text.
// `blog plugin install <zip>`.
#[derive(clap::Args, Clone, Debug)]
pub struct InstallArgs {
    pub zip: PathBuf,
    #[arg(long)]
    pub no_activate: bool,
    #[arg(
        long,
        value_delimiter = ',',
        value_name = "HOSTS",
        conflicts_with = "no_activate"
    )]
    pub accept_hosts: Vec<String>,
    #[arg(
        long,
        value_delimiter = ',',
        value_name = "PERMISSIONS",
        conflicts_with = "no_activate"
    )]
    pub accept_permissions: Vec<String>,
    #[arg(long)]
    pub yes: bool,
}

// `blog plugin use <id>@<version>` or `--off <id>`.
#[derive(clap::Args, Clone, Debug)]
pub struct UseArgs {
    #[arg(required_unless_present = "off", conflicts_with = "off")]
    pub target: Option<String>,
    #[arg(long)]
    pub off: Option<String>,
    #[arg(
        long,
        value_delimiter = ',',
        value_name = "HOSTS",
        conflicts_with = "off"
    )]
    pub accept_hosts: Vec<String>,
    #[arg(
        long,
        value_delimiter = ',',
        value_name = "PERMISSIONS",
        conflicts_with = "off"
    )]
    pub accept_permissions: Vec<String>,
    #[arg(long)]
    pub yes: bool,
}

// `blog plugin install | use | installed`, flattened into `blog plugin`.
#[derive(clap::Subcommand, Clone, Debug)]
pub enum PluginInstall {
    Install(InstallArgs),
    Use(UseArgs),
    Installed,
    Update(super::update::PluginUpdateArgs),
    On(OnArgs),
    Off(SwitchArgs),
    Remove(RemoveArgs),
}

impl PluginInstall {
    /// Runs the command, printing progress to stdout.
    ///
    /// # Errors
    /// The failure's code and plain message.
    pub fn run(&self, text: &Text) -> std::result::Result<String, (Code, String)> {
        if let Self::Update(a) = self {
            let accepted = Accepted {
                hosts: &a.accept_hosts,
                permissions: &a.accept_permissions,
            };
            return super::update::run(text, PackageKind::Plugin, &a.base, accepted);
        }
        match self {
            Self::On(a) => {
                return switch::run(text, |c, input, out| {
                    let ask = Ask { yes: a.yes, input };
                    switch::switch_to(c, &a.base, true, ask, out)
                });
            }
            Self::Off(a) => {
                return switch::run(text, |c, _, out| {
                    switch::switch_to(c, a, false, Ask::default(), out)
                });
            }
            Self::Remove(a) => {
                return switch::run(text, |c, input, out| {
                    switch::remove_plugin_to(c, a, input, out)
                });
            }
            _ => {}
        }
        let (site, env) = (Path::new("."), Env::from_process());
        match self {
            Self::Install(a) => {
                finish_asking(|input, out| install_to(text, site, &env, a, input, out))
            }
            Self::Use(a) => finish_asking(|input, out| use_to(text, site, &env, a, input, out)),
            _ => finish(|out| installed_to(text, site, &env, out)),
        }
    }
}

/// The help texts of the commands above.
#[must_use]
pub fn help(c: clap::Command, text: &Text) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);
    c.mut_subcommand("install", |c| {
        c.about(t(key!("cli.plugin.install.about")))
            .mut_arg("zip", |a| a.help(t(key!("cli.plugin.install.zip_help"))))
            .mut_arg("no_activate", |a| {
                a.help(t(key!("cli.plugin.install.no_activate_help")))
            })
            .mut_arg("accept_hosts", |a| {
                a.help(t(key!("cli.plugin.use.accept_hosts_help")))
            })
            .mut_arg("accept_permissions", |a| {
                a.help(t(key!("cli.plugin.use.accept_permissions_help")))
            })
            .mut_arg("yes", |a| a.help(t(key!("cli.package.code.yes_help"))))
    })
    .mut_subcommand("use", |c| {
        c.about(t(key!("cli.plugin.use.about")))
            .mut_arg("target", |a| {
                a.help(t(key!("cli.plugin.use.target_help")))
                    .value_name(leak(t(key!("cli.theme.use.target_value"))))
            })
            .mut_arg("off", |a| {
                a.help(t(key!("cli.plugin.use.off_help")))
                    .value_name(leak(t(key!("cli.plugin.use.off_value"))))
            })
            .mut_arg("accept_hosts", |a| {
                a.help(t(key!("cli.plugin.use.accept_hosts_help")))
            })
            .mut_arg("accept_permissions", |a| {
                a.help(t(key!("cli.plugin.use.accept_permissions_help")))
            })
            .mut_arg("yes", |a| a.help(t(key!("cli.package.code.yes_help"))))
    })
    .mut_subcommand("installed", |c| {
        c.about(t(key!("cli.plugin.installed.about")))
    })
    .mut_subcommand("on", |c| {
        c.about(t(key!("cli.plugin.switch.on_about")))
            .mut_arg("name", |a| a.help(t(key!("cli.plugin.switch.name_help"))))
            .mut_arg("yes", |a| a.help(t(key!("cli.package.code.yes_help"))))
    })
    .mut_subcommand("off", |c| {
        c.about(t(key!("cli.plugin.switch.off_about")))
            .mut_arg("name", |a| a.help(t(key!("cli.plugin.switch.name_help"))))
    })
    .mut_subcommand("remove", |c| {
        c.about(t(key!("cli.plugin.remove.about")))
            .mut_arg("name", |a| a.help(t(key!("cli.plugin.remove.name_help"))))
            .mut_arg("yes", |a| a.help(t(key!("cli.package.update.yes_help"))))
    })
    .mut_subcommand("update", |c| {
        super::update::help(c, text, key!("cli.plugin.update.about"))
            .mut_arg("accept_hosts", |a| {
                a.help(t(key!("cli.plugin.use.accept_hosts_help")))
            })
            .mut_arg("accept_permissions", |a| {
                a.help(t(key!("cli.plugin.use.accept_permissions_help")))
            })
    })
}

/// `blog plugin install <zip>`, with the state folder and environment given: the zip is read
/// with the Worker's rules first (no call when it fails), then sent once the owner agreed to its
/// code ([`super::consent`]); the outside hosts it declares and its signer are said before it is
/// made active.
///
/// # Errors
/// The zip's problem, or a [`Failure`] in plain words.
pub fn install_to(
    text: &Text,
    site: &Path,
    env: &Env,
    a: &InstallArgs,
    input: Option<&mut dyn BufRead>,
    out: &mut dyn Write,
) -> Result<()> {
    if a.zip.is_dir() {
        let path = ("path", a.zip.display().to_string());
        return Err(Failure::new(
            Code::PackageInvalid,
            text,
            key!("cli.plugin.install.err_folder"),
            &[path],
        ));
    }
    let zip = open_zip(text, site, env, PackageKind::Plugin, &a.zip)?;
    let ask = Ask { yes: a.yes, input };
    if !a.no_activate && !before_use(&zip.api, text, PackageKind::Plugin, &zip.about(), ask, out)? {
        return Ok(());
    }
    let (api, name, answer) = send_zip(text, PackageKind::Plugin, zip, out)?;
    let hosts: Vec<&str> = answer
        .get("hosts")
        .and_then(Value::as_array)
        .map(|h| h.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if hosts.is_empty() {
        say(out, text, key!("cli.plugin.install.no_hosts"), &[]);
    } else {
        let list = hosts
            .iter()
            .map(|h| crate::setup::printable(h))
            .collect::<Vec<_>>();
        say(
            out,
            text,
            key!("cli.plugin.install.hosts"),
            &[("hosts", list.join(", "))],
        );
    }
    if a.no_activate {
        say(out, text, key!("cli.plugin.install.not_active"), &name);
        return Ok(());
    }
    activate(
        &api,
        text,
        &use_body(
            &name[0].1,
            &name[1].1,
            Accepted {
                hosts: &a.accept_hosts,
                permissions: &a.accept_permissions,
            },
        ),
    )?;
    say(out, text, key!("cli.plugin.install.active"), &[]);
    Ok(())
}

/// `blog plugin installed`, with the state folder and environment given.
///
/// # Errors
/// As [`install_to`].
pub fn installed_to(text: &Text, site: &Path, env: &Env, out: &mut dyn Write) -> Result<()> {
    super::installed::list_to(text, site, env, PackageKind::Plugin, out)
}

/// `blog plugin use`, with the state folder and environment given.
///
/// # Errors
/// As [`install_to`].
pub fn use_to(
    text: &Text,
    site: &Path,
    env: &Env,
    a: &UseArgs,
    input: Option<&mut dyn BufRead>,
    out: &mut dyn Write,
) -> Result<()> {
    let (body, done, args) = match (&a.off, a.target.as_deref().map(|t| t.rsplit_once('@'))) {
        (Some(id), _) => (
            json!({"id": id, "off": true}),
            key!("cli.plugin.use.off"),
            vec![("id", crate::setup::printable(id))],
        ),
        (None, Some(Some((id, version)))) if !id.is_empty() && !version.is_empty() => (
            use_body(
                id,
                version,
                Accepted {
                    hosts: &a.accept_hosts,
                    permissions: &a.accept_permissions,
                },
            ),
            key!("cli.plugin.install.active"),
            vec![],
        ),
        _ => {
            let t = a.target.clone().unwrap_or_default();
            return Err(Failure::new(
                Code::SiteApi,
                text,
                key!("cli.plugin.use.err_target"),
                &[("target", crate::setup::printable(&t))],
            ));
        }
    };
    let api = open(text, site, env)?;
    if let (Some(id), Some(version)) = (body["id"].as_str(), body["version"].as_str()) {
        let ask = Ask { yes: a.yes, input };
        let v = About {
            id,
            version,
            document: None,
        };
        if !before_use(&api, text, PackageKind::Plugin, &v, ask, out)? {
            return Ok(());
        }
    }
    activate(&api, text, &body)?;
    say(out, text, done, &args);
    Ok(())
}

/// `{id, version}`, with what the owner said the version may add.
fn use_body(id: &str, version: &str, accepted: Accepted) -> Value {
    let mut body = json!({"id": id, "version": version});
    accepted.put_into(&mut body);
    body
}

/// The refusal of a version that adds hosts or permissions, naming them and the flags.
fn asks(text: &Text, body: &Value, hosts: &[String], permissions: &[String]) -> Failure {
    let (mut asks, mut flags) = (Vec::new(), Vec::new());
    for (list, key, flag) in [
        (hosts, key!("cli.plugin.use.asks_hosts"), "--accept-hosts"),
        (
            permissions,
            key!("cli.plugin.use.asks_permissions"),
            "--accept-permissions",
        ),
    ] {
        if list.is_empty() {
            continue;
        }
        let list: Vec<String> = list.iter().map(|h| crate::setup::printable(h)).collect();
        asks.push(text.t(key, &[("list", list.join(", "))]));
        flags.push(format!("{flag} {}", list.join(",")));
    }
    // Whoever runs it has read what it may do: it also works where no one can answer, and asks nothing twice.
    flags.push("--yes".to_string());
    let at = format!(
        "{}@{}",
        body["id"].as_str().unwrap_or_default(),
        body["version"].as_str().unwrap_or_default()
    );
    Failure::new(
        Code::SiteApi,
        text,
        key!("cli.plugin.use.err_hosts"),
        &[
            ("target", crate::setup::printable(&at)),
            ("asks", asks.join("; ")),
            ("flags", flags.join(" ")),
        ],
    )
}

pub(super) fn activate(api: &SiteApi, text: &Text, body: &Value) -> Result<()> {
    let plain = |k: Key| Failure::new(Code::SiteApi, text, k, &[]);
    api.put(ACTIVE, Some(body)).map(drop).map_err(|e| match e {
        // The version asks for more than the one in place (decision
        // 2026-12-10-plugin-use-hosts): said with the exact command that accepts it.
        SiteError::HostsAdded { hosts, permissions } => asks(text, body, &hosts, &permissions),
        SiteError::Refused { status: 404, .. } => plain(key!("cli.plugin.use.err_not_installed")),
        SiteError::Refused { status: 409, .. } => plain(key!("cli.plugin.use.err_conflict")),
        SiteError::Refused {
            status: 401 | 403, ..
        } => plain(key!("cli.plugin.install.err_forbidden")),
        e => failure(text, &e),
    })
}
