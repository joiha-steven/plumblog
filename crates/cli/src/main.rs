use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use plumblog_cli::cloudflare::token::connect;
use plumblog_cli::cloudflare::{Permission, TokenError, TokenKind, token};
use plumblog_cli::release::{self, Version, fetch::Source};
use plumblog_cli::text::{Code, Text, pick_lang};
use plumblog_cli::{
    admin, backup, deploy, migrations, one_token, region, restore, setup, state, stats, theme,
};
use plumblog_cli::{
    guides::{GENERATED, GUIDES},
    help,
    help::leak,
    token as api_token_cmd,
};
use plumblog_i18n::{Key, key};
use std::{fmt::Write, path::Path, process::ExitCode};

mod backup_cli;
mod posts_cli;
mod setup_cli;
use setup_cli::{setup_help, setup_site};

mod backup_cmd;
mod cmd_help;
mod cmd_route;
mod cmd_run;
use cmd_help::{admin_help, plugin_help, restore_help, stats_help, theme_help, token_help};
#[cfg(test)]
use cmd_route::media_flags_note;
use cmd_route::{deploy_command, restore_command, theme_command};
use cmd_run::{
    Versions, admin_reset, backup_command, deploy_or_rollback, stats_command, token_command,
};
mod media_cmd;
use media_cmd::MediaAction;

// Help text is set from locale keys in `command()`, never from doc comments here: clap would
// print doc comments as English help.
// clap's help and version flags and help subcommand print English, so ours replace them.
#[derive(Parser)]
#[command(
    name = "blog",
    disable_help_flag = true,
    disable_version_flag = true,
    disable_help_subcommand = true
)]
struct Cli {
    #[arg(long, global = true)]
    lang: Option<String>,
    // Handled before parsing (see `main`); declared so help lists them.
    #[arg(short = 'h', long, global = true)]
    help: bool,
    #[arg(short = 'V', long)]
    version: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

/// `blog rollback`.
#[derive(clap::Args)]
struct RollbackArgs {
    #[arg(long, conflicts_with = "db")]
    to: Option<String>,
    #[arg(long)]
    db: Option<String>,
    #[arg(long, requires = "db")]
    yes: bool,
    #[arg(long, requires = "db")]
    clear_failed_migration: bool,
    #[command(flatten)]
    allow: RollbackAllow,
}

/// What a rollback does only when asked.
#[derive(clap::Args)]
struct RollbackAllow {
    #[arg(long, conflicts_with = "db")]
    allow_older: bool,
    #[arg(long, conflicts_with = "db")]
    allow_old_keys: bool,
}

#[derive(Subcommand)]
enum Command {
    Guide {
        topic: Option<String>,
    },
    #[command(args_conflicts_with_subcommands = true)]
    Setup {
        #[command(subcommand)]
        action: Option<setup_cli::Action>,
        #[arg(long, conflicts_with_all = ["name", "adopt", "domain", "alias", "remove_alias", "keep_workers_dev", "no_keep_workers_dev", "region", "no_turnstile", "change_origin", "clear_failed_migration", "rotate_limit_key"])]
        check_token: bool,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, conflicts_with = "name")]
        adopt: Option<String>,
        #[arg(long)]
        domain: Option<String>,
        #[arg(long = "alias", action = clap::ArgAction::Append)]
        alias: Vec<String>,
        #[arg(long = "remove-alias", action = clap::ArgAction::Append)]
        remove_alias: Vec<String>,
        #[arg(long)]
        keep_workers_dev: bool,
        #[arg(long, conflicts_with = "keep_workers_dev")]
        no_keep_workers_dev: bool,
        #[arg(long)]
        region: Option<String>,
        #[arg(long)]
        no_turnstile: bool,
        #[arg(long, requires = "no_turnstile")]
        yes_i_understand: bool,
        #[arg(long)]
        change_origin: bool,
        #[arg(long)]
        clear_failed_migration: bool,
        #[arg(long)]
        rotate_limit_key: bool,
    },
    Deploy {
        #[arg(long)]
        export: bool,
        #[arg(long, conflicts_with = "build")]
        bundle: Option<std::path::PathBuf>,
        #[arg(long)]
        build: bool,
        #[arg(long)]
        allow_older: bool,
        #[arg(long)]
        theme_default: bool,
    },
    #[command(args_conflicts_with_subcommands = true)]
    Backup {
        #[command(subcommand)]
        action: Option<backup_cli::Action>,
        #[arg(long)]
        no_media: bool,
        #[arg(long)]
        out: Option<std::path::PathBuf>,
    },
    Restore {
        #[arg(required_unless_present_any = ["reset_credentials", "media", "from_site_backup"])]
        file: Option<std::path::PathBuf>,
        #[arg(long)]
        yes: bool,
        #[arg(
            long,
            requires = "yes",
            conflicts_with_all = ["file", "bundle", "build", "allow_other_site"]
        )]
        reset_credentials: bool,
        #[arg(
            long,
            conflicts_with_all = ["file", "allow_other_site", "reset_credentials"]
        )]
        media: bool,
        // clap waives `requires` when the required arg conflicts with one given, so the
        // conflicts are listed here too.
        #[arg(
            long,
            requires = "media",
            conflicts_with_all = ["file", "allow_other_site", "reset_credentials"]
        )]
        from: Option<std::path::PathBuf>,
        #[arg(long, conflicts_with = "build")]
        bundle: Option<std::path::PathBuf>,
        #[arg(long)]
        build: bool,
        #[arg(long)]
        allow_other_site: bool,
        // A run of the weekly backup plugin; bare, the newest finished one.
        #[arg(
            long,
            num_args = 0..=1,
            default_missing_value = "",
            conflicts_with_all = ["file", "reset_credentials", "media"]
        )]
        from_site_backup: Option<String>,
        #[arg(long, conflicts_with_all = ["reset_credentials", "media"])]
        key_file: Option<std::path::PathBuf>,
    },
    Update {
        #[arg(long, conflicts_with = "check")]
        to: Option<String>,
        #[arg(long)]
        check: bool,
        #[arg(long)]
        allow_older: bool,
        #[arg(long, conflicts_with_all = ["to", "check", "allow_older"])]
        verify: Option<std::path::PathBuf>,
    },
    Rollback(RollbackArgs),
    Theme {
        #[command(subcommand)]
        action: ThemeAction,
    },
    Plugin {
        #[command(subcommand)]
        action: PluginAction,
    },
    Admin {
        #[command(subcommand)]
        action: AdminAction,
    },
    Token {
        #[command(subcommand)]
        action: TokenAction,
    },
    Stats {
        #[command(subcommand)]
        action: StatsAction,
    },
    Media {
        #[command(subcommand)]
        action: MediaAction,
    },
    Posts {
        #[command(subcommand)]
        action: posts_cli::Action,
    },
}

#[derive(Subcommand)]
enum StatsAction {
    Connect,
    Show {
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        post: Option<i64>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum TokenAction {
    Create {
        #[arg(long)]
        name: String,
        #[arg(long, default_value = "writer")]
        scope: String,
        #[arg(long)]
        login: Option<String>,
        // Hyphen values reach our own check, which answers `-1` in the user's language.
        #[arg(long, allow_hyphen_values = true)]
        expires: Option<String>,
    },
    List {
        #[arg(long)]
        login: Option<String>,
    },
    Revoke {
        id: i64,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum AdminAction {
    Reset {
        #[arg(long)]
        login: Option<String>,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        keep_tokens: bool,
    },
    TwoStepOff {
        #[arg(long)]
        login: String,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum ThemeAction {
    New {
        dir: std::path::PathBuf,
        #[arg(long)]
        name: Option<String>,
    },
    Check {
        dir: std::path::PathBuf,
    },
    Dev {
        dir: std::path::PathBuf,
        #[arg(long, default_value_t = 4321)]
        port: u16,
    },
    #[command(flatten)]
    Pkg(theme::install::PackageAction),
    Push {
        #[arg(required_unless_present = "default", conflicts_with = "default")]
        dir: Option<std::path::PathBuf>,
        #[arg(long)]
        default: bool,
        #[arg(long, conflicts_with = "build")]
        bundle: Option<std::path::PathBuf>,
        #[arg(long)]
        build: bool,
    },
    Rollback {
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        allow_older: bool,
    },
    List,
}

#[derive(Subcommand)]
enum PluginAction {
    Check {
        dir: std::path::PathBuf,
    },
    #[command(flatten)]
    Pkg(plumblog_cli::package::pack::PluginPackage),
    #[command(flatten)]
    Install(plumblog_cli::theme::plugin::PluginInstall),
}

/// The clap command with every help text in `text`'s language.
fn command(text: &Text) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);
    Cli::command()
        .about(t(key!("cli.about")))
        .mut_arg("lang", |a| {
            a.help(t(key!("cli.lang_help")))
                .value_name(leak(t(key!("cli.lang_value"))))
        })
        .mut_arg("help", |a| a.help(t(key!("cli.help.help_help"))))
        .mut_arg("version", |a| a.help(t(key!("cli.help.version_help"))))
        .mut_subcommand("guide", |c| {
            c.about(t(key!("cli.guide.about"))).mut_arg("topic", |a| {
                a.help(t(key!("cli.guide.topic_help")))
                    .value_name(leak(t(key!("cli.guide.topic_value"))))
            })
        })
        .mut_subcommand("setup", |c| setup_help(c, text))
        .mut_subcommand("deploy", |c| {
            c.about(t(key!("cli.deploy.about")))
                .mut_arg("export", |a| a.help(t(key!("cli.deploy.export_help"))))
                .mut_arg("bundle", |a| {
                    a.help(t(key!("cli.deploy.bundle_help")))
                        .value_name(leak(t(key!("cli.deploy.bundle_value"))))
                })
                .mut_arg("build", |a| a.help(t(key!("cli.deploy.build_help"))))
                .mut_arg("allow_older", |a| {
                    a.help(t(key!("cli.deploy.allow_older_help")))
                })
                .mut_arg("theme_default", |a| {
                    a.help(t(key!("cli.deploy.theme_default_help")))
                })
        })
        .mut_subcommand("backup", |c| {
            c.about(t(key!("cli.backup.about")))
                .mut_arg("no_media", |a| a.help(t(key!("cli.backup.no_media_help"))))
                .mut_arg("out", |a| {
                    a.help(t(key!("cli.backup.out_help")))
                        .value_name(leak(t(key!("cli.backup.out_value"))))
                })
                .mut_subcommand("key", |c| backup_cli::help(c, text))
                .mut_subcommand("check", |c| backup_cmd::check_help(c, text))
        })
        .mut_subcommand("restore", |c| restore_help(c, text))
        .mut_subcommand("update", |c| {
            c.about(t(key!("cli.update.about")))
                .mut_arg("to", |a| {
                    a.help(t(key!("cli.update.to_help")))
                        .value_name(leak(t(key!("cli.update.to_value"))))
                })
                .mut_arg("check", |a| a.help(t(key!("cli.update.check_help"))))
                .mut_arg("allow_older", |a| {
                    a.help(t(key!("cli.update.allow_older_help")))
                })
                .mut_arg("verify", |a| {
                    a.help(t(key!("cli.update.verify_help")))
                        .value_name(leak(t(key!("cli.update.verify_value"))))
                })
        })
        .mut_subcommand("theme", |c| theme::install::help(theme_help(c, text), text))
        .mut_subcommand("plugin", |c| plugin_help(c, text))
        .mut_subcommand("admin", |c| admin_help(c, text))
        .mut_subcommand("token", |c| token_help(c, text))
        .mut_subcommand("stats", |c| stats_help(c, text))
        .mut_subcommand("media", |c| media_cmd::help(c, text))
        .mut_subcommand("posts", |c| posts_cli::help(c, text))
        .mut_subcommand("rollback", |c| {
            c.about(t(key!("cli.rollback.about")))
                .mut_arg("to", |a| {
                    a.help(t(key!("cli.rollback.to_help")))
                        .value_name(leak(t(key!("cli.rollback.to_value"))))
                })
                .mut_arg("db", |a| {
                    a.help(t(key!("cli.rollback.db_help")))
                        .value_name(leak(t(key!("cli.rollback.db_value"))))
                })
                .mut_arg("yes", |a| a.help(t(key!("cli.rollback.yes_help"))))
                .mut_arg("clear_failed_migration", |a| {
                    a.help(t(key!("cli.rollback.clear_failed_help")))
                })
                .mut_arg("allow_older", |a| {
                    a.help(t(key!("cli.rollback.allow_older_help")))
                })
                .mut_arg("allow_old_keys", |a| {
                    a.help(t(key!("cli.rollback.allow_old_keys_help")))
                })
        })
}

/// `--lang` from the raw arguments, read before clap so its own messages use the language.
fn lang_arg(args: &[String]) -> Option<String> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--lang" {
            return it.next().cloned();
        }
        if let Some(v) = a.strip_prefix("--lang=") {
            return Some(v.to_string());
        }
    }
    None
}

fn guide_list(text: &Text) -> String {
    let mut out = text.t(key!("cli.guide.list_head"), &[]);
    out.push('\n');
    for (name, summary, _) in GUIDES {
        writeln!(out, "  {name:<20} {summary}").unwrap();
    }
    for (name, summary, _) in GENERATED {
        writeln!(out, "  {name:<20} {}", text.t(*summary, &[])).unwrap();
    }
    out
}

/// Guides (`guides/*.md`) are AI instructions and stay English; generated ones follow `text`.
fn guide_output(text: &Text, topic: Option<&str>) -> Result<String, (Code, String)> {
    match topic {
        None => Ok(guide_list(text)),
        Some(t) => GUIDES
            .iter()
            .find(|(name, _, _)| *name == t)
            .map(|(name, _, body)| {
                match (*name == "setup")
                    .then(|| region_note(text, Path::new(".")))
                    .flatten()
                {
                    Some(note) => format!("{body}\n{note}\n"),
                    None => (*body).to_string(),
                }
            })
            .or_else(|| {
                GENERATED
                    .iter()
                    .find(|(name, _, _)| *name == t)
                    .map(|(_, _, build)| build(text))
            })
            .ok_or_else(|| {
                let msg = text.t(key!("cli.error.guide_unknown"), &[("topic", t.to_string())]);
                (Code::GuideUnknown, format!("{msg}\n{}", guide_list(text)))
            }),
    }
}

/// `blog setup --check-token`: credentials from env or `.env` in the current folder.
fn check_token(text: &Text) -> Result<String, (Code, String)> {
    let fail = |e: &TokenError| (e.code(), e.message(text));
    let cf = token::connect(Path::new("."), text)?;
    let mut client = cf.client;
    let v = token::verify(&mut client, cf.account_id.as_deref()).map_err(|e| fail(&e))?;
    let missing = token::missing_rows(&client);
    if !missing.is_empty() {
        let rows: Vec<String> = missing.into_iter().map(Permission::label).collect();
        let args = [("rows", rows.join("\n  "))];
        return Err((
            Code::TokenRowsMissing,
            text.t(key!("cli.error.token_rows_missing"), &args),
        ));
    }
    let kind = text.t(
        match v.kind {
            TokenKind::User => key!("cli.setup.kind_user"),
            TokenKind::Account => key!("cli.setup.kind_account"),
        },
        &[],
    );
    let ok = match v.expires_on {
        Some(date) => text.t(
            key!("cli.setup.token_ok_expires"),
            &[("kind", kind), ("date", date)],
        ),
        None => text.t(key!("cli.setup.token_ok"), &[("kind", kind)]),
    };
    // Names come from Cloudflare; no terminal control characters.
    let name: String = v.account.name.chars().filter(|c| !c.is_control()).collect();
    let account = text.t(
        key!("cli.setup.account"),
        &[("name", name), ("id", v.account.id)],
    );
    Ok(format!("{ok}\n{account}\n"))
}

/// A person can answer a question: both ends are a terminal, so scripts and agents never hang.
fn someone_is_there() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

/// `blog guide setup` ends with what this folder's site chose, when it chose.
fn region_note(text: &Text, dir: &Path) -> Option<String> {
    let region = state::load(dir).ok()??.region?;
    let region = region::Region::parse(&region)?.name().to_string();
    Some(text.t(key!("cli.region.guide_note"), &[("region", region)]))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// The running executable with symlinks resolved: the file update replaces and `clean_old`
/// looks beside.
fn real_exe() -> std::io::Result<std::path::PathBuf> {
    std::env::current_exe().and_then(std::fs::canonicalize)
}

/// `blog update`: the running executable, the embedded key, GitHub (or the loopback test base).
fn update(
    text: &Text,
    to: Option<&str>,
    check: bool,
    allow_older: bool,
) -> Result<String, (Code, String)> {
    let to = match to {
        Some(v) => Some(Version::parse(v).ok_or_else(|| {
            let msg = text.t(
                key!("cli.error.update_version_invalid"),
                &[("value", v.chars().filter(|c| !c.is_control()).collect())],
            );
            (Code::UpdateVersionInvalid, msg)
        })?),
        None => None,
    };
    let source = Source::from_env().map_err(|e| {
        let f = release::fetch_failure(&e, text);
        (f.code, f.message)
    })?;
    // The real file, not a symlink to it: that is what must be replaced.
    let exe = real_exe().map_err(|e| {
        let msg = text.t(key!("cli.error.internal"), &[("detail", e.to_string())]);
        (Code::Internal, msg)
    })?;
    let u = release::update::Update {
        current: Version::current(),
        target: release::TARGET.into(),
        key: release::PUBLIC_KEY.into(),
        exe,
        source,
        to,
        check,
        allow_older,
    };
    let mut out = std::io::stdout().lock();
    release::update::run(&u, text, &mut out).map_err(|f| (f.code, f.message))?;
    Ok(String::new())
}

/// Parses `args`; a clap error becomes our own line (code + sentence + the argument).
fn parse(text: &Text, args: &[String]) -> Result<Cli, (Code, String)> {
    command(text)
        .try_get_matches_from(args)
        .and_then(|m| Cli::from_arg_matches(&m))
        .map_err(|e| help::args_error(&e, text))
}

/// What a run prints, and how it ends.
enum Outcome {
    Out(String),
    /// Bare `blog`: help, but a failure, since nothing was done.
    Help(String),
    Fail(Code, String),
}

fn rollback(text: &Text, a: RollbackArgs) -> Result<String, (Code, String)> {
    let old_keys = if a.allow.allow_old_keys {
        deploy::OldKeys::BringBack
    } else {
        deploy::OldKeys::Refuse
    };
    deploy_or_rollback(
        text,
        Versions::Rollback(deploy::RollbackOptions {
            to: a.to,
            db: a.db,
            yes: a.yes,
            clear_failed_migration: a.clear_failed_migration,
            allow_older: a.allow.allow_older,
            old_keys,
        }),
    )
}

fn run(text: &Text, args: &[String]) -> Outcome {
    let has = |flags: &[&str]| args.iter().skip(1).any(|a| flags.contains(&a.as_str()));
    let cmd = command(text);
    // Before parsing: `--help` must show help even next to an incomplete command line.
    if has(&["-h", "--help"]) {
        return Outcome::Out(help::render(&cmd, &help::target(&cmd, args), text));
    }
    if has(&["-V", "--version"]) {
        return Outcome::Out(format!(
            "{} {}\n",
            cmd.get_name(),
            env!("CARGO_PKG_VERSION")
        ));
    }
    let cli = match parse(text, args) {
        Ok(cli) => cli,
        Err((code, msg)) => return Outcome::Fail(code, msg),
    };
    let result = match cli.command {
        Some(Command::Guide { topic }) => guide_output(text, topic.as_deref()),
        Some(Command::Setup {
            action: Some(action),
            ..
        }) => setup_cli::run_action(text, action),
        Some(Command::Setup {
            check_token: true, ..
        }) => check_token(text),
        Some(Command::Setup {
            name,
            adopt,
            domain,
            alias,
            remove_alias,
            keep_workers_dev,
            no_keep_workers_dev,
            region,
            no_turnstile,
            yes_i_understand,
            change_origin,
            clear_failed_migration,
            rotate_limit_key,
            ..
        }) => setup_site(
            text,
            &setup::Options {
                name,
                domain,
                aliases: alias,
                remove_aliases: remove_alias,
                workers_dev: setup_cli::workers_dev(keep_workers_dev, no_keep_workers_dev),
                turnstile: setup::Turnstile::from_flags(no_turnstile, yes_i_understand),
                change_origin,
                clear_failed_migration,
                rotate_limit_key,
                region,
                ask: someone_is_there().then_some(region::ask_stdin as region::Ask),
                adopt,
                confirm: someone_is_there().then_some(setup::ask_adopt_stdin as setup::Confirm),
            },
        ),
        Some(c @ Command::Deploy { .. }) => deploy_command(text, c),
        Some(c @ Command::Backup { .. }) => backup_command(text, c),
        Some(c @ Command::Restore { .. }) => restore_command(text, c),
        Some(Command::Update {
            verify: Some(dir), ..
        }) => release::verify::command(text, dir),
        Some(Command::Update {
            to,
            check,
            allow_older,
            verify: None,
        }) => update(text, to.as_deref(), check, allow_older),
        Some(Command::Rollback(a)) => rollback(text, a),
        Some(c @ (Command::Theme { .. } | Command::Plugin { .. })) => theme_command(text, c),
        Some(Command::Admin { action }) => admin_reset(text, action),
        Some(Command::Token { action }) => token_command(text, action),
        Some(Command::Stats { action }) => stats_command(text, action),
        Some(Command::Media { action }) => media_cmd::run(text, action),
        Some(Command::Posts {
            action: posts_cli::Action::Rerender { dry_run },
        }) => posts_cli::rerender(text, dry_run),
        None => return Outcome::Help(help::render(&cmd, &[], text)),
    };
    match result {
        Ok(out) => Outcome::Out(out),
        Err((code, msg)) => Outcome::Fail(code, msg),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if let Ok(exe) = real_exe().or_else(|_| std::env::current_exe()) {
        release::update::clean_old(&exe);
    }
    let lang = pick_lang(lang_arg(&args).as_deref(), &|k| std::env::var(k).ok());
    let text = Text::new(&lang);
    match run(&text, &args) {
        Outcome::Out(out) => {
            print!("{out}");
            ExitCode::SUCCESS
        }
        Outcome::Help(out) => {
            print!("{out}");
            ExitCode::FAILURE
        }
        // Exit 2 for bad arguments, as clap and most CLIs do.
        Outcome::Fail(Code::ArgsInvalid, msg) => {
            eprintln!("{}", text.error_line(Code::ArgsInvalid, &msg));
            ExitCode::from(2)
        }
        Outcome::Fail(code, msg) => {
            eprintln!("{}", text.error_line(code, &msg));
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::error::ErrorKind;
    use plumblog_cli::cloudflare::endpoint;
    use std::path::Path;

    fn en() -> Text {
        Text::new("en")
    }

    #[test]
    fn unknown_topic_errors_and_lists() {
        let (code, err) = guide_output(&en(), Some("no-such-topic")).unwrap_err();
        assert_eq!(code, Code::GuideUnknown);
        assert!(err.contains("Unknown guide topic: no-such-topic"));
        assert!(err.contains("getting-started"));
    }

    #[test]
    fn api_reference_lists_every_route() {
        let text = guide_output(&en(), Some("api")).unwrap();
        assert_eq!(
            text,
            guide_output(&en(), Some("api")).unwrap(),
            "deterministic"
        );
        for r in plumblog_model::api::ROUTES {
            let head = format!("\n## {} {}\n", r.method.as_str(), r.path);
            assert_eq!(text.matches(&head).count(), 1, "{head}");
            for f in r.fields {
                assert!(text.contains(&format!("- `{}` (", f.name)), "{}", f.name);
            }
        }
        assert_eq!(
            text.matches("\n## ").count(),
            plumblog_model::api::ROUTES.len()
        );
        assert!(text.contains(
            "body: original, limit 20971520 bytes\nanswer: 201 media\nvariants: admin_encoder\n\
             dedupe: uploader_sha256 on `sha256` (optional, verified by R2 against the body): \
             the caller's existing item, answer 200 media, unchanged\n"
        ));
        assert_eq!(
            text.matches(
                "session only (API tokens get 403) for keys: anonymity, \
                 admin_updates, package_auto_update, mail_comments, mail_to, mail_from, mail_replies, upload_daily_bytes, write_daily_rows, cloudflare_plan\n"
            )
            .count(),
            2
        );
        assert!(text.contains(
            "checked key `upload_daily_bytes`: integer 0..=1099511627776, default 2147483648 \
             while unset\n"
        ));
        assert!(guide_list(&en()).contains("api"));
    }

    #[test]
    fn options_reference_is_generated_from_the_schema() {
        let text = guide_output(&en(), Some("options")).unwrap();
        assert_eq!(text, plumblog_render::options::reference());
        for t in plumblog_render::options::FieldType::ALL {
            assert!(
                text.contains(&format!("### `{}`", t.name())),
                "{}",
                t.name()
            );
        }
        assert!(guide_list(&en()).contains("options"));
    }

    #[test]
    fn token_guide_is_generated_from_the_endpoint_table() {
        use plumblog_cli::cloudflare::{Endpoint, Permission};
        let text = guide_output(&en(), Some("token")).unwrap();
        assert_eq!(text, endpoint::token_guide(&en()));
        assert!(guide_list(&en()).contains("token"));
        assert!(text.contains("Never use the Global API Key"));
        // Every endpoint has a complete row, and every permission it needs is in the guide.
        for e in Endpoint::ALL {
            let s = e.spec();
            assert!(s.path.starts_with('/'), "{e:?}");
            assert!(
                s.doc.starts_with("https://developers.cloudflare.com/"),
                "{e:?}"
            );
            let summary = en().t(s.summary, &[]);
            assert!(!summary.starts_with("cli."), "{e:?}: missing locale text");
            if let Some(p) = s.permission {
                let (scope, group, access) = p.parts();
                let row = format!("| {} | {group} | {access} | ", scope.label());
                assert!(text.contains(&row), "{e:?}: {row}");
                assert!(text.contains(&summary), "{e:?}");
            }
        }
        // The labels the owner must pick, exactly as the dashboard shows them.
        for (p, label) in [
            (Permission::D1Edit, "Account | D1 | Edit"),
            (
                Permission::WorkersScriptsEdit,
                "Account | Workers Scripts | Edit",
            ),
            (
                Permission::WorkersR2StorageEdit,
                "Account | Workers R2 Storage | Edit",
            ),
            (Permission::TurnstileEdit, "Account | Turnstile | Edit"),
            (Permission::ZoneRead, "Zone | Zone | Read"),
        ] {
            assert_eq!(p.label(), label);
            assert!(text.contains(&format!("| {label} |")), "{label}");
        }
        // The blog keeps this same kind of token (#908): statistics read with it.
        assert!(
            text.contains("| Account | Account Analytics | Read |"),
            "{text}"
        );
        // Account rows come before the custom-domain-only Zone rows.
        assert!(text.find("| Account |").unwrap() < text.find("| Zone |").unwrap());
    }

    #[test]
    fn known_topic_prints_guide() {
        assert!(
            guide_output(&en(), Some("getting-started"))
                .unwrap()
                .starts_with("# ")
        );
    }

    /// Command text of a guide line, if it is a `blog` example (optional `$ ` prompt).
    fn command_of(line: &str) -> Option<&str> {
        let t = line.trim_start();
        let t = t.strip_prefix("$ ").unwrap_or(t).trim_end();
        let rest = t.strip_prefix("blog")?;
        (rest.is_empty() || rest.starts_with(' ')).then_some(t)
    }

    /// What MCP serves (`guides-text.mjs`) is, topic for topic, what `blog guide` prints.
    #[test]
    fn the_workers_guides_are_the_printed_ones() {
        let module = plumblog_cli::guides::module();
        let json = module
            .strip_prefix("export const GUIDES = ")
            .and_then(|m| m.strip_suffix(";\n"))
            .unwrap();
        let rows: Vec<[String; 4]> = serde_json::from_str(json).unwrap();
        let names = GUIDES
            .iter()
            .map(|g| g.0)
            .chain(GENERATED.iter().map(|g| g.0));
        assert!(rows.iter().map(|r| r[0].as_str()).eq(names));
        for [name, summary, title, body] in &rows {
            // `setup` may end with a note about the folder it is run in.
            let printed = guide_output(&en(), Some(name)).unwrap();
            assert!(printed.starts_with(body.as_str()), "{name}");
            assert!(name == "setup" || printed == *body, "{name}");
            assert!(
                guide_list(&en()).contains(summary.as_str()),
                "{name}: {summary}"
            );
            assert!(body.starts_with(&format!("# {title}")), "{name}: {title}");
        }
    }

    /// Every `blog ...` line in a guide's fenced blocks must be a command clap accepts,
    /// and every guide must show at least one.
    #[test]
    fn guide_commands_are_real() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../guides");
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|x| x != "md") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let mut fence: Option<&str> = None;
            let mut checked = 0;
            for line in text.lines() {
                let t = line.trim_start();
                let marker = ["```", "~~~"].into_iter().find(|m| t.starts_with(m));
                match (fence, marker) {
                    (None, Some(m)) => fence = Some(m),
                    (Some(open), Some(m)) if open == m => fence = None,
                    (Some(_), _) => {
                        let Some(cmd) = command_of(line) else {
                            continue;
                        };
                        let argv: Vec<&str> = cmd.split_whitespace().collect();
                        assert_eq!(argv[0], "blog");
                        let accepted = match command(&en()).try_get_matches_from(&argv) {
                            Ok(_) => true,
                            Err(e) => matches!(
                                e.kind(),
                                ErrorKind::DisplayVersion | ErrorKind::DisplayHelp
                            ),
                        };
                        assert!(accepted, "{}: not a valid command: {cmd}", path.display());
                        if let ["blog", "guide", topic] = argv[..] {
                            // A `<placeholder>` stands for any topic; real names must exist,
                            // as a file or a generated reference.
                            assert!(
                                topic.starts_with('<')
                                    || GUIDES.iter().any(|g| g.0 == topic)
                                    || GENERATED.iter().any(|g| g.0 == topic),
                                "{}: unknown guide topic in example: {cmd}",
                                path.display()
                            );
                        }
                        checked += 1;
                    }
                    _ => {}
                }
            }
            assert!(checked > 0, "{}: no `blog` command example", path.display());
        }
    }

    /// Every help text comes from the locale files, in every language: nothing clap could
    /// take from a doc comment, and nothing left as a bare key.
    #[test]
    fn help_text_comes_from_locale_keys() {
        for lang in ["en", "vi"] {
            let text = Text::new(lang);
            let mut cmd = command(&text);
            cmd.build();
            let mut seen = 0;
            let mut stack = vec![cmd];
            while let Some(c) = stack.pop() {
                if c.get_name() != "help" {
                    let about = c.get_about().map(ToString::to_string).unwrap_or_default();
                    assert!(
                        !about.is_empty() && !about.starts_with("cli."),
                        "{lang}: {}",
                        c.get_name()
                    );
                    for a in c.get_arguments() {
                        let help = a.get_help().map(ToString::to_string).unwrap_or_default();
                        assert!(
                            !help.is_empty() && !help.starts_with("cli."),
                            "{lang}: {}",
                            a.get_id()
                        );
                        seen += 1;
                    }
                }
                stack.extend(c.get_subcommands().cloned());
            }
            assert!(seen >= 3, "{lang}: {seen}");
        }
        assert_ne!(
            command(&Text::new("vi")).get_about().unwrap().to_string(),
            command(&en()).get_about().unwrap().to_string()
        );
    }

    #[test]
    fn lang_flag_is_read_before_clap() {
        let a = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(
            lang_arg(&a(&["blog", "--lang", "vi", "guide"])).as_deref(),
            Some("vi")
        );
        assert_eq!(
            lang_arg(&a(&["blog", "guide", "--lang=vi"])).as_deref(),
            Some("vi")
        );
        assert_eq!(lang_arg(&a(&["blog", "guide"])), None);
        // The token guide follows the language; permission names stay the dashboard's.
        let vi = guide_output(&Text::new("vi"), Some("token")).unwrap();
        assert!(vi.contains("Global API Key") && vi.contains("| Account | D1 | Edit |"));
        assert!(vi.contains("API token Cloudflare"));
    }

    fn argv(v: &[&str]) -> Vec<String> {
        v.iter().map(ToString::to_string).collect()
    }

    /// Unknown flags and missing values give our line with the argument as data, in each
    /// language, with no clap prose; the run ends with code 2.
    #[test]
    fn bad_arguments_get_our_message_in_each_language() {
        let mut seen = Vec::new();
        for lang in ["en", "vi"] {
            let text = Text::new(lang);
            for (args, sentence, arg) in [
                (
                    &["blog", "--bogus"][..],
                    key!("cli.args.unknown"),
                    "--bogus",
                ),
                (
                    &["blog", "guide", "--lang"][..],
                    key!("cli.args.missing_value"),
                    "--lang",
                ),
                (
                    &["blog", "setup", "--yes-i-understand"][..],
                    key!("cli.args.missing_required"),
                    "--no-turnstile",
                ),
            ] {
                let Outcome::Fail(code, msg) = run(&text, &argv(args)) else {
                    panic!("{lang} {args:?}: not a failure");
                };
                assert_eq!(code, Code::ArgsInvalid);
                let head = text.t(sentence, &[("arg", String::new())]);
                let head = head
                    .split("{arg}")
                    .next()
                    .unwrap_or(&head)
                    .trim_end_matches('.');
                assert!(msg.starts_with(head.trim_end()), "{lang}: {msg}");
                // An unknown argument is never repeated (it may be a pasted secret); a known
                // flag is named.
                let unknown = sentence == key!("cli.args.unknown");
                assert_eq!(msg.contains(arg), !unknown, "{lang}: {msg}");
                for prose in [
                    "unexpected argument",
                    "a value is required",
                    "tip:",
                    "Usage:",
                ] {
                    assert!(!msg.contains(prose), "{lang}: clap prose in {msg}");
                }
                seen.push(msg);
            }
        }
        // English and Vietnamese differ for every case.
        assert!((0..3).all(|i| seen[i] != seen[i + 3]));
    }

    /// A stray value on any command, a pasted token most likely, is refused without being
    /// repeated, whatever the command and whether it looks like a flag or a value.
    #[test]
    fn a_stray_argument_is_never_echoed() {
        const SECRET: &str = "tok_stray_secret_value";
        let flag = format!("--token={SECRET}");
        for lang in ["en", "vi"] {
            let text = Text::new(lang);
            for args in [
                &["blog", "stats", "connect", SECRET][..],
                &["blog", "stats", SECRET],
                &["blog", "setup", SECRET],
                &["blog", "token", SECRET],
                &["blog", "token", "create", "--name", "a", SECRET],
                &["blog", "deploy", SECRET],
                &["blog", SECRET],
                &["blog", "stats", "connect", &flag],
                &["blog", "setup", &flag],
            ] {
                let Outcome::Fail(code, msg) = run(&text, &argv(args)) else {
                    panic!("{lang} {args:?}: not a failure");
                };
                assert_eq!(code, Code::ArgsInvalid, "{lang} {args:?}");
                assert!(!msg.contains(SECRET), "{lang} {args:?}: {msg}");
            }
        }
    }

    /// Every `--expires` value reaches `blog token`'s own check (a translated error), not
    /// clap's English one.
    #[test]
    fn token_expires_is_parsed_by_blog_token() {
        for v in ["-1", "70000", "abc", "1.5", ""] {
            let argv = ["blog", "token", "create", "--name", "a", "--expires", v];
            assert!(command(&en()).try_get_matches_from(argv).is_ok(), "{v:?}");
        }
    }

    /// `--media` is its own mode: no `.sql` file, and none of the database restore's flags.
    #[test]
    fn restore_media_is_a_mode_of_its_own() {
        let parses = |argv: &[&str]| command(&en()).try_get_matches_from(argv).is_ok();
        assert!(parses(&["blog", "restore", "--media"]));
        assert!(parses(&[
            "blog", "restore", "--media", "--from", "/b", "--yes"
        ]));
        // The flags of the database restore are accepted (and ignored, with a note).
        let note = |given| media_flags_note(&en(), given);
        assert!(note(false).is_empty());
        assert!(note(true).contains("--bundle") && note(true).ends_with('\n'));
        assert!(parses(&["blog", "restore", "--media", "--bundle", "/b"]));
        assert!(parses(&["blog", "restore", "--media", "--build", "--yes"]));
        for bad in [
            &["blog", "restore", "x.sql", "--media"][..],
            &["blog", "restore", "--media", "--reset-credentials", "--yes"],
            &["blog", "restore", "--media", "--allow-other-site"],
            &["blog", "restore", "x.sql", "--from", "/b"],
            &["blog", "restore"],
        ] {
            assert!(!parses(bad), "{bad:?}");
        }
    }

    /// `--from-site-backup` takes an optional run and replaces the file.
    #[test]
    fn restore_from_site_backup_takes_an_optional_run() {
        let parses = |argv: &[&str]| command(&en()).try_get_matches_from(argv).is_ok();
        assert!(parses(&["blog", "restore", "--from-site-backup", "--yes"]));
        assert!(parses(&[
            "blog",
            "restore",
            "--from-site-backup",
            "20261206T030000Z",
            "--yes"
        ]));
        for bad in [
            &["blog", "restore", "x.sql", "--from-site-backup"][..],
            &["blog", "restore", "--from-site-backup", "--media"],
            &[
                "blog",
                "restore",
                "--from-site-backup",
                "--reset-credentials",
                "--yes",
            ],
        ] {
            assert!(!parses(bad), "{bad:?}");
        }
    }

    #[test]
    fn help_and_version_are_ours() {
        for lang in ["en", "vi"] {
            let text = Text::new(lang);
            let Outcome::Out(h) = run(&text, &argv(&["blog", "--help"])) else {
                panic!("--help");
            };
            for k in [
                key!("cli.about"),
                key!("cli.help.commands"),
                key!("cli.help.options"),
            ] {
                assert!(h.contains(&text.t(k, &[])), "{lang}: {h}");
            }
            assert!(h.contains("  guide  ") && h.contains("--lang") && h.contains("-h, --help"));
            // Help for a subcommand works even without its required flag.
            let Outcome::Out(h) = run(&text, &argv(&["blog", "--lang", lang, "setup", "-h"]))
            else {
                panic!("setup -h");
            };
            assert!(
                h.contains("--check-token")
                    && h.contains("--no-turnstile")
                    && h.contains(&text.t(key!("cli.setup.about"), &[]))
            );
            assert!(matches!(run(&text, &argv(&["blog"])), Outcome::Help(_)));
        }
        let Outcome::Out(v) = run(&en(), &argv(&["blog", "-V"])) else {
            panic!("-V");
        };
        assert_eq!(v.trim(), format!("blog {}", env!("CARGO_PKG_VERSION")));
    }
}
