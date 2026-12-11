//! `blog backup key new|push`: help texts and the command, kept out of `main.rs`
//! (docs/decisions/2026-12-11-encrypted-backups.md).

use crate::{leak, now_ms};
use plumblog_cli::backup::key;
use plumblog_cli::cloudflare::{Client, Credentials};
use plumblog_cli::text::{Code, Text};
use plumblog_cli::{migrations, setup};
use plumblog_i18n::{Key, key as k};
use std::path::{Path, PathBuf};

#[derive(clap::Subcommand)]
pub(crate) enum Action {
    Key {
        #[command(subcommand)]
        action: KeyAction,
    },
    Check {
        // The weekly run to check; the newest finished one when left out.
        run: Option<String>,
        #[arg(long)]
        key_file: Option<PathBuf>,
    },
}

#[derive(clap::Subcommand)]
pub(crate) enum KeyAction {
    New {
        #[arg(long)]
        out: PathBuf,
    },
    Push,
}

/// `blog backup key`'s help texts.
pub(crate) fn help(c: clap::Command, text: &Text) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);
    c.about(t(k!("cli.backup.key_about")))
        .mut_subcommand("new", |c| {
            c.about(t(k!("cli.backup.key_new_about")))
                .mut_arg("out", |a| {
                    a.help(t(k!("cli.backup.key_out_help")))
                        .value_name(leak(t(k!("cli.backup.key_out_value"))))
                })
        })
        .mut_subcommand("push", |c| c.about(t(k!("cli.backup.key_push_about"))))
}

/// `blog backup key new|push`: progress to stdout.
pub(crate) fn command(text: &Text, action: Action) -> Result<String, (Code, String)> {
    let action = match action {
        Action::Key { action } => action,
        Action::Check { run, key_file } => {
            return crate::backup_cmd::run(text, run.as_deref(), key_file);
        }
    };
    let migrations = migrations::bundled();
    let cx = setup::Context {
        dir: Path::new("."),
        migrations: &migrations,
        now_ms: now_ms(),
        text,
    };
    let mut out = std::io::stdout().lock();
    let done = match action {
        // Nothing on Cloudflare: no token needed to make a key.
        KeyAction::New { out: file } => key::new_key(&file, &cx, &mut out),
        KeyAction::Push => {
            let creds = Credentials::load_warn(Path::new("."), text)
                .map_err(|e| (e.code(), e.message(text)))?;
            let mut client =
                Client::from_env(creds.token).map_err(|e| (e.code(), e.message(text)))?;
            key::push(&mut client, creds.account_id.as_deref(), &cx, &mut out)
        }
    };
    done.map_err(|f| (f.code, f.message))?;
    Ok(String::new())
}
