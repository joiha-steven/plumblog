//! `blog media`: its arguments, help texts and the call into the library.

use clap::Subcommand;
use plumblog_cli::cloudflare::{Client, Credentials};
use plumblog_cli::text::{Code, Text};
use plumblog_cli::{media_clean, media_clean_run, media_orphans, migrations, setup};
use plumblog_i18n::{Key, key};
use std::path::Path;

use super::{leak, now_ms};

#[derive(Subcommand)]
pub enum MediaAction {
    Clean {
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        login: Option<String>,
        #[arg(long, conflicts_with = "login")]
        orphans: bool,
    },
}

pub fn help(c: clap::Command, text: &Text) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);
    c.about(t(key!("cli.media.about")))
        .mut_subcommand("clean", |c| {
            c.about(t(key!("cli.media.clean_about")))
                .mut_arg("yes", |a| a.help(t(key!("cli.media.yes_help"))))
                .mut_arg("login", |a| {
                    a.help(t(key!("cli.media.login_help")))
                        .value_name(leak(t(key!("cli.media.login_value"))))
                })
                .mut_arg("orphans", |a| a.help(t(key!("cli.media.orphans_help"))))
        })
}

/// `blog media clean`: progress to stdout as each step finishes. Ctrl-C during a clean of the
/// items revokes the run's token and exits 130.
pub fn run(text: &Text, action: MediaAction) -> Result<String, (Code, String)> {
    let MediaAction::Clean {
        yes,
        login,
        orphans,
    } = action;
    let creds = Credentials::load(Path::new(".")).map_err(|e| (e.code(), e.message(text)))?;
    let mut client = Client::from_env(creds.token).map_err(|e| (e.code(), e.message(text)))?;
    let migrations = migrations::bundled();
    let cx = setup::Context {
        dir: Path::new("."),
        migrations: &migrations,
        now_ms: now_ms(),
        text,
    };
    let account = creds.account_id.as_deref();
    let mut out = std::io::stdout().lock();
    if orphans {
        media_orphans::run(&mut client, account, &cx, &mut out, yes)
            .map_err(|f| (f.code, f.message))?;
        return Ok(String::new());
    }
    let opts = media_clean::Options {
        login,
        site_base: std::env::var(plumblog_cli::site_api::BASE_ENV)
            .ok()
            .filter(|v| !v.is_empty()),
        handle_ctrl_c: true,
        yes,
        ..media_clean::Options::default()
    };
    media_clean_run::run(
        &mut client,
        account,
        &cx,
        &mut out,
        &opts,
        &media_clean_run::Hooks::real(),
    )
    .map_err(|f| (f.code, f.message))?;
    Ok(String::new())
}
