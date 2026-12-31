//! `blog plugin on | off | remove` and `blog theme remove`: the Plugins and Appearance screens'
//! switch and Remove, over the same API routes and with the same rules (a plugin is removed only
//! while it is off; off keeps its data, remove deletes it). Remove asks first, or takes `--yes`.
//!
//! A plugin with a background part redeploys the blog's plugin Worker, and an owner API token may
//! not use the token the blog stored: this folder's Cloudflare token goes along, to the blog's own
//! address only, as `blog deploy` sends it.

use super::consent::{self, Ask, Background};
use super::install::{Env, failure, finish_asking, open, say};
use super::update::confirmed;
use crate::cloudflare::token::connect;
use crate::setup::{Failure, printable};
use crate::site_api::{SiteApi, SiteError};
use crate::text::{Code, Text};
use plumblog_i18n::{Key, key};
use plumblog_model::ErrorCode;
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::Path;

const PLUGINS: &str = "/api/v1/plugins";
const PACKAGES: &str = "/api/v1/packages";

type Result<T> = std::result::Result<T, Failure>;

// Plain comments: clap prints doc comments of a derive as help text.
// `blog plugin off <name>`, and the name of `on`.
#[derive(clap::Args, Clone, Debug)]
pub struct SwitchArgs {
    pub name: String,
}

// `blog plugin on <name>`.
#[derive(clap::Args, Clone, Debug)]
pub struct OnArgs {
    #[command(flatten)]
    pub base: SwitchArgs,
    #[arg(long)]
    pub yes: bool,
}

// `blog plugin remove <name>`.
#[derive(clap::Args, Clone, Debug)]
pub struct RemoveArgs {
    pub name: String,
    #[arg(long)]
    pub yes: bool,
}

// `blog theme remove <id>@<version>`.
#[derive(clap::Args, Clone, Debug)]
pub struct ThemeRemoveArgs {
    pub target: String,
    #[arg(long)]
    pub yes: bool,
}

/// This folder's Cloudflare token, or why `blog` cannot read it, in the owner's language.
pub type CfToken = std::result::Result<String, (Code, String)>;

/// What a command is given: the state folder, the environment, this folder's Cloudflare token
/// (read only when a background part needs it) and where an answer is read from.
pub struct Ctx<'a> {
    pub text: &'a Text,
    pub site: &'a Path,
    pub env: &'a Env,
    pub cf: &'a dyn Fn() -> CfToken,
}

impl Ctx<'_> {
    fn fail(&self, k: Key, args: &[(&str, String)]) -> Failure {
        Failure::new(Code::SiteApi, self.text, k, args)
    }

    /// That the plugin `name` needs the Cloudflare token, with why it cannot be read.
    fn needs_cf(&self, name: &str, (code, why): (Code, String)) -> Failure {
        let args = [("name", name.to_string()), ("why", why)];
        Failure::new(
            code,
            self.text,
            key!("cli.plugin.switch.err_no_cf_token"),
            &args,
        )
    }

    fn open(&self) -> Result<SiteApi> {
        open(self.text, self.site, self.env)
    }
}

/// A row of the site's plugin list: the name it is switched by and what the screen shows of it.
struct Plugin {
    name: String,
    enabled: bool,
    server: bool,
    /// The row as the site sent it.
    row: Value,
}

fn plugins(c: &Ctx, api: &SiteApi) -> Result<Vec<Plugin>> {
    let v = api.get(PLUGINS).map_err(|e| failure(c.text, &e))?;
    let rows = v.get("plugins").and_then(Value::as_array);
    Ok(rows
        .into_iter()
        .flatten()
        .filter_map(|p| {
            Some(Plugin {
                name: p.get("name")?.as_str()?.to_string(),
                enabled: p.get("enabled").and_then(Value::as_bool).unwrap_or(false),
                server: p.get("server").is_some_and(|s| !s.is_null()),
                row: p.clone(),
            })
        })
        .collect())
}

/// `blog plugin on <name>` (`want`) or `off <name>`. Switching an uploaded plugin on asks first
/// ([`consent`]): which version ran while it was last on is not known here, so it asks each time.
///
/// # Errors
/// A [`Failure`] in plain words; a plugin that went off while its background part could not be
/// redeployed is off, and fails with [`Code::PluginsIncomplete`].
pub fn switch_to(c: &Ctx, a: &SwitchArgs, want: bool, ask: Ask, out: &mut dyn Write) -> Result<()> {
    let api = c.open()?;
    let all = plugins(c, &api)?;
    let name = printable(&a.name);
    // The route would write a row for any well-formed name: only a listed plugin has a switch.
    let Some(p) = all.iter().find(|p| p.name == a.name) else {
        let names: Vec<String> = all.iter().map(|p| printable(&p.name)).collect();
        return Err(c.fail(
            key!("cli.plugin.switch.err_unknown"),
            &[("name", name), ("names", names.join(", "))],
        ));
    };
    // Off works without the token (decision 2026-12-14-plugin-off-always-works); on does not.
    let (cf, unread) = match p.server.then(c.cf) {
        Some(Ok(t)) => (Some(t), None),
        Some(Err(e)) if want => return Err(c.needs_cf(&name, e)),
        Some(Err((_, why))) => (None, Some(why)),
        None => (None, None),
    };
    if want
        && !p.enabled
        && consent::uploaded(&api, c.text, &p.row)?
        && !consent::question(c.text, &p.name, &Background::of_plugin(&p.row), ask, out)?
    {
        return Ok(());
    }
    let mut body = json!({"enabled": want});
    let api = match &cf {
        Some(t) => {
            body["token"] = json!(t);
            api.hide(t)
        }
        None => api,
    };
    let answer = api
        .put(&format!("{PLUGINS}/{}", p.name), Some(&body))
        .map_err(|e| refusal(c, &name, &e))?;
    if let Some(code) = answer.pointer("/redeploy/error").and_then(Value::as_str) {
        let mut left = Failure::new(
            Code::PluginsIncomplete,
            c.text,
            key!("cli.plugin.switch.off_left"),
            &[("name", name), ("code", printable(code))],
        );
        if let Some(why) = unread {
            left.message = format!("{} {why}", left.message);
        }
        return Err(left);
    }
    let done = if want {
        key!("cli.plugin.switch.on")
    } else {
        key!("cli.plugin.switch.off")
    };
    say(out, c.text, done, &[("name", name)]);
    Ok(())
}

/// The screen's words for a refusal the owner can act on, with its code; the rest as for every
/// other package command.
fn refusal(c: &Ctx, name: &str, e: &SiteError) -> Failure {
    let SiteError::Refused { code, .. } = e else {
        return failure(c.text, e);
    };
    let k = match ErrorCode::parse(code) {
        Some(ErrorCode::PluginNeedsPaid) => key!("error.plugin.needs_paid"),
        Some(ErrorCode::PluginUninstallUnanswered) => key!("error.plugin.uninstall_unanswered"),
        Some(ErrorCode::PluginRemovalInterrupted) => key!("error.plugin.removal_interrupted"),
        Some(ErrorCode::PluginMarkerFailed) => key!("error.plugin.marker_failed"),
        Some(ErrorCode::PluginCleanupPending) => key!("error.plugin.cleanup_pending"),
        Some(ErrorCode::PackageInUse) => key!("cli.plugin.remove.err_on"),
        _ if code.starts_with("update.") => key!("cli.plugin.switch.err_deploy"),
        _ => return failure(c.text, e),
    };
    let why = c.text.t(k, &[("name", name.to_string())]);
    c.fail(
        key!("cli.plugin.switch.refused"),
        &[("why", why), ("code", printable(code))],
    )
}

/// [`refusal`] for the removal itself, where `update.run_busy` means another removal of the
/// plugin is running, not a deploy to fix.
fn remove_refusal(c: &Ctx, name: &str, e: &SiteError) -> Failure {
    match e {
        SiteError::Refused { code, .. }
            if ErrorCode::parse(code) == Some(ErrorCode::UpdateRunBusy) =>
        {
            let why = c.text.t(
                key!("cli.plugin.remove.err_busy"),
                &[("name", name.to_string())],
            );
            c.fail(
                key!("cli.plugin.switch.refused"),
                &[("why", why), ("code", printable(code))],
            )
        }
        _ => refusal(c, name, e),
    }
}

/// A package's `author/name`, with nothing that would change the address it is put in.
fn safe_id(id: &str) -> bool {
    id.split_once('/')
        .is_some_and(|(a, n)| safe_segment(a) && safe_segment(n))
}

fn safe_segment(s: &str) -> bool {
    !matches!(s, "" | "." | "..")
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-+".contains(c))
}

/// The one installed plugin `asked` (`author/name`, or the name alone) stands for, and whether
/// any of its versions has a background part.
fn installed(c: &Ctx, api: &SiteApi, all: &[Plugin], asked: &str) -> Result<(String, bool)> {
    let v = api.get(PACKAGES).map_err(|e| failure(c.text, &e))?;
    let rows: Vec<&Value> = v
        .get("packages")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter(|r| r["kind"] == "plugin").collect())
        .unwrap_or_default();
    let mut ids: Vec<&str> = rows
        .iter()
        .filter_map(|r| r["id"].as_str())
        .filter(|id| safe_id(id))
        .filter(|id| *id == asked || id.split_once('/').is_some_and(|(_, n)| n == asked))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let name = printable(asked);
    match ids.as_slice() {
        [id] => {
            let server = rows
                .iter()
                .any(|r| r["id"] == *id && !r["server"].is_null());
            Ok(((*id).to_string(), server))
        }
        [] if all.iter().any(|p| p.name == asked) => {
            Err(c.fail(key!("cli.plugin.remove.err_bundled"), &[("name", name)]))
        }
        [] => Err(c.fail(key!("cli.plugin.remove.err_missing"), &[("name", name)])),
        many => Err(c.fail(
            key!("cli.plugin.remove.err_many"),
            &[("name", name), ("ids", printable(&many.join(", ")))],
        )),
    }
}

/// `blog plugin remove <name>`: every version of a switched-off plugin, after the question.
///
/// # Errors
/// A [`Failure`] in plain words. With a background part the site itself takes the code off
/// Cloudflare again after the plugin's `uninstall`; a failure there is in its System log, and
/// the code left gets no event until the next deploy drops it.
pub fn remove_plugin_to(
    c: &Ctx,
    a: &RemoveArgs,
    input: Option<&mut dyn BufRead>,
    out: &mut dyn Write,
) -> Result<()> {
    let api = c.open()?;
    let all = plugins(c, &api)?;
    let (id, server) = installed(c, &api, &all, &a.name)?;
    let short = id.split_once('/').map_or(id.as_str(), |(_, n)| n);
    let args = [("name", printable(short)), ("id", printable(&id))];
    if all.iter().any(|p| p.name == short && p.enabled) {
        let e = SiteError::Refused {
            status: 409,
            code: ErrorCode::PackageInUse.as_str().to_string(),
        };
        return Err(refusal(c, &args[0].1, &e));
    }
    // Before anything is deleted: the redeploy after it cannot run without the token.
    let cf = match server.then(c.cf) {
        Some(Ok(t)) => Some(t),
        Some(Err(e)) => return Err(c.needs_cf(&args[0].1, e)),
        None => None,
    };
    let warning = if server {
        key!("cli.plugin.remove.warn_data")
    } else {
        key!("cli.plugin.remove.warn")
    };
    say(out, c.text, warning, &args);
    if !a.yes && !confirmed(c.text, key!("cli.package.remove.ask"), input, out)? {
        say(out, c.text, key!("cli.package.update.declined"), &[]);
        return Ok(());
    }
    let path = format!("{PACKAGES}/plugins/{id}");
    // With a background part the token goes in the body, so the site can carry the part
    // into the plugin Worker once more and its own `uninstall` hook runs.
    let api = match &cf {
        Some(cf) => api.hide(cf),
        None => api,
    };
    let removed = match &cf {
        Some(cf) => api.post(&path, Some(&json!({"token": cf}))),
        None => api.delete(&path),
    };
    removed.map_err(|e| remove_refusal(c, &args[0].1, &e))?;
    say(out, c.text, key!("cli.plugin.remove.done"), &args);
    Ok(())
}

/// `blog theme remove <id>@<version>`: one installed version that is not in use.
///
/// # Errors
/// A [`Failure`] in plain words.
pub fn remove_theme_to(
    c: &Ctx,
    a: &ThemeRemoveArgs,
    input: Option<&mut dyn BufRead>,
    out: &mut dyn Write,
) -> Result<()> {
    let target = printable(&a.target);
    let Some((id, version)) = a
        .target
        .rsplit_once('@')
        .filter(|(id, v)| safe_id(id) && safe_segment(v))
    else {
        return Err(c.fail(key!("cli.theme.use.err_target"), &[("target", target)]));
    };
    let api = c.open()?;
    let args = [("id", printable(id)), ("version", printable(version))];
    say(out, c.text, key!("cli.theme.remove.warn"), &args);
    if !a.yes && !confirmed(c.text, key!("cli.package.remove.ask"), input, out)? {
        say(out, c.text, key!("cli.package.update.declined"), &[]);
        return Ok(());
    }
    api.delete(&format!("{PACKAGES}/themes/{id}/{version}"))
        .map_err(|e| match &e {
            SiteError::Refused { code, .. } if code == ErrorCode::PackageInUse.as_str() => {
                c.fail(key!("cli.theme.remove.err_in_use"), &args)
            }
            SiteError::Refused { status: 404, .. } => {
                c.fail(key!("cli.theme.remove.err_missing"), &args)
            }
            _ => failure(c.text, &e),
        })?;
    say(out, c.text, key!("cli.theme.remove.done"), &args);
    Ok(())
}

/// Runs `f` against this folder, the process environment and the terminal.
pub(super) fn run(
    text: &Text,
    f: impl FnOnce(&Ctx, Option<&mut dyn BufRead>, &mut dyn Write) -> Result<()>,
) -> std::result::Result<String, (Code, String)> {
    let env = Env::from_process();
    let site = Path::new(".");
    let cf = || connect(site, text).map(|c| c.client.token().expose().to_string());
    let c = Ctx {
        text,
        site,
        env: &env,
        cf: &cf,
    };
    finish_asking(|input, out| f(&c, input, out))
}
