//! `blog posts`: help texts and the command, kept out of `main.rs` so that file does not grow
//! with each post tool.

use crate::now_ms;
use plumblog_cli::cloudflare::{Client, Credentials};
use plumblog_cli::text::{Code, Text};
use plumblog_cli::{migrations, rerender, setup};
use plumblog_i18n::{Key, key};
use std::path::Path;

#[derive(clap::Subcommand)]
pub(crate) enum Action {
    Rerender {
        #[arg(long)]
        dry_run: bool,
    },
}

/// `blog posts`'s help texts.
pub(crate) fn help(c: clap::Command, text: &Text) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);
    c.about(t(key!("cli.posts.about")))
        .mut_subcommand("rerender", |c| {
            c.about(t(key!("cli.posts.rerender_about")))
                .mut_arg("dry_run", |a| a.help(t(key!("cli.posts.dry_run_help"))))
        })
}

/// `blog posts rerender`: one line per batch, then a summary.
pub(crate) fn rerender(text: &Text, dry_run: bool) -> Result<String, (Code, String)> {
    let creds =
        Credentials::load_warn(Path::new("."), text).map_err(|e| (e.code(), e.message(text)))?;
    let mut client = Client::from_env(creds.token).map_err(|e| (e.code(), e.message(text)))?;
    let migrations = migrations::bundled();
    let cx = setup::Context {
        dir: Path::new("."),
        migrations: &migrations,
        now_ms: now_ms(),
        text,
    };
    let mut out = std::io::stdout().lock();
    let account = creds.account_id.as_deref();
    rerender::command(&mut client, account, &cx, &mut out, dry_run)
        .map_err(|f| (f.code, f.message))?;
    Ok(String::new())
}
