//! `blog setup` as the binary reads and runs it: help texts, the workers.dev choice, and
//! `blog setup owner`. Kept out of `main.rs` so that file does not grow with each new flag.

use crate::{leak, now_ms};
use clap::Subcommand;
use plumblog_cli::cloudflare::token::connect;
use plumblog_cli::one_token;
use plumblog_cli::setup::{self, Failure, WorkersDev};
use plumblog_cli::text::{Code, Text};
use plumblog_cli::{migrations, owner, region, site_api};
use plumblog_i18n::{Key, key};
use std::io::IsTerminal;
use std::path::Path;

#[derive(Subcommand)]
pub(crate) enum Action {
    Owner {
        #[arg(long)]
        login: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        slug: Option<String>,
        #[arg(long)]
        password_stdin: bool,
    },
}

/// The password: piped with `--password-stdin`, else asked at a terminal without echo. Never
/// an argument or an environment variable, which other processes and shell history can read.
fn password(from_stdin: bool, text: &Text) -> Result<String, Failure> {
    let refuse = |k: Key| Failure {
        code: Code::OwnerPasswordInput,
        message: text.t(k, &[]),
    };
    let terminal = std::io::stdin().is_terminal();
    match (from_stdin, terminal) {
        (true, false) => owner::password_line(&mut std::io::stdin().lock(), text),
        (true, true) => Err(refuse(key!("cli.error.owner_password_stdin_terminal"))),
        (false, true) => owner::password_prompt(&mut |p| rpassword::prompt_password(p), text),
        (false, false) => Err(refuse(key!("cli.error.owner_password_no_terminal"))),
    }
}

pub(crate) fn run_action(text: &Text, action: Action) -> Result<String, (Code, String)> {
    let Action::Owner {
        login,
        name,
        slug,
        password_stdin,
    } = action;
    let opts = owner::Options {
        login,
        name,
        slug,
        base_override: std::env::var(site_api::BASE_ENV).ok(),
    };
    let cf = connect(Path::new("."), text)?;
    let mut client = cf.client;
    let migrations = migrations::bundled();
    let cx = setup::Context {
        dir: Path::new("."),
        migrations: &migrations,
        now_ms: now_ms(),
        text,
    };
    owner::run(
        &mut client,
        cf.account_id.as_deref(),
        &opts,
        &mut || password(password_stdin, text),
        &cx,
        &mut std::io::stdout().lock(),
    )
    .map_err(|f| (f.code, f.message))?;
    Ok(String::new())
}

/// `blog setup`: progress goes to stdout as each step finishes, so a failure shows what
/// was already done.
pub(crate) fn setup_site(text: &Text, opts: &setup::Options) -> Result<String, (Code, String)> {
    let fail = |f: setup::Failure| (f.code, f.message);
    setup::check_options(opts, text).map_err(fail)?;
    let cf = connect(Path::new("."), text)?;
    let mut client = cf.client;
    let migrations = migrations::bundled();
    let cx = setup::Context {
        dir: Path::new("."),
        migrations: &migrations,
        now_ms: now_ms(),
        text,
    };
    let mut out = std::io::stdout().lock();
    let account = cf.account_id.as_deref();
    let done = setup::run(&mut client, account, opts, &cx, &mut out).map_err(fail)?;
    // Without the marker the token cannot be stored, and setup's last line says what to run.
    if done == setup::Done::Ready {
        one_token::sync(&mut client, account, &cx, &mut out);
    }
    Ok(String::new())
}

/// `--keep-workers-dev` / `--no-keep-workers-dev` (clap makes them exclusive); neither keeps
/// what `site.local.toml` has.
pub(crate) fn workers_dev(keep: bool, no_keep: bool) -> WorkersDev {
    match (keep, no_keep) {
        (true, _) => WorkersDev::Keep,
        (_, true) => WorkersDev::Redirect,
        _ => WorkersDev::AsStored,
    }
}

/// `blog setup`'s help texts in `text`'s language.
pub(crate) fn setup_help(c: clap::Command, text: &Text) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);
    c.about(t(key!("cli.setup.about")))
        .mut_subcommand("owner", |c| owner_help(c, text))
        .mut_arg("check_token", |a| {
            a.help(t(key!("cli.setup.check_token_help")))
        })
        .mut_arg("name", |a| {
            a.help(t(key!("cli.setup.name_help")))
                .value_name(leak(t(key!("cli.setup.name_value"))))
        })
        .mut_arg("adopt", |a| {
            a.help(t(key!("cli.setup.adopt_help")))
                .value_name(leak(t(key!("cli.setup.adopt_value"))))
        })
        .mut_arg("domain", |a| {
            a.help(t(key!("cli.setup.domain_help")))
                .value_name(leak(t(key!("cli.setup.domain_value"))))
        })
        .mut_arg("alias", |a| {
            a.help(t(key!("cli.setup.alias_help")))
                .value_name(leak(t(key!("cli.setup.alias_value"))))
        })
        .mut_arg("remove_alias", |a| {
            a.help(t(key!("cli.setup.remove_alias_help")))
                .value_name(leak(t(key!("cli.setup.alias_value"))))
        })
        .mut_arg("no_keep_workers_dev", |a| {
            a.help(t(key!("cli.setup.no_keep_workers_dev_help")))
        })
        .mut_arg("keep_workers_dev", |a| {
            a.help(t(key!("cli.setup.keep_workers_dev_help")))
        })
        .mut_arg("region", |a| {
            a.help(text.t(key!("cli.setup.region_help"), &[("names", region::names())]))
                .value_name(leak(t(key!("cli.setup.region_value"))))
        })
        .mut_arg("no_turnstile", |a| {
            a.help(t(key!("cli.setup.no_turnstile_help")))
        })
        .mut_arg("yes_i_understand", |a| {
            a.help(t(key!("cli.setup.yes_help")))
        })
        .mut_arg("change_origin", |a| {
            a.help(t(key!("cli.setup.change_origin_help")))
        })
        .mut_arg("clear_failed_migration", |a| {
            a.help(t(key!("cli.setup.clear_failed_migration_help")))
        })
        .mut_arg("rotate_limit_key", |a| {
            a.help(t(key!("cli.setup.rotate_limit_key_help")))
        })
}

fn owner_help(c: clap::Command, text: &Text) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);
    c.about(t(key!("cli.owner.about")))
        .mut_arg("login", |a| {
            a.help(t(key!("cli.owner.login_help")))
                .value_name(leak(t(key!("cli.owner.login_value"))))
        })
        .mut_arg("name", |a| {
            a.help(t(key!("cli.owner.name_help")))
                .value_name(leak(t(key!("cli.owner.name_value"))))
        })
        .mut_arg("slug", |a| {
            a.help(t(key!("cli.owner.slug_help")))
                .value_name(leak(t(key!("cli.owner.slug_value"))))
        })
        .mut_arg("password_stdin", |a| {
            a.help(t(key!("cli.owner.password_stdin_help")))
        })
}
