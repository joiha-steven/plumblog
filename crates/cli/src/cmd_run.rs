//! What each `blog` command does once parsed: deploy, rollback, restore, admin, stats, token, backup.

use plumblog_cli::admin_two_step;

use super::{
    AdminAction, Code, Command, Path, StatsAction, Text, TokenAction, admin, api_token_cmd, backup,
    backup_cli, connect, deploy, migrations, narrow_secrets, now_ms, release, restore, setup,
    stats, theme,
};

/// The commands that make or switch Worker versions.
pub(super) enum Versions {
    Deploy(deploy::Options),
    Rollback(deploy::RollbackOptions),
    ThemePush(theme::push::PushOptions),
    ThemeRollback(theme::push::RollbackOptions),
}

/// `blog deploy`, `blog rollback`, `blog theme push | rollback`: progress to stdout as each
/// step finishes.
pub(super) fn deploy_or_rollback(text: &Text, action: Versions) -> Result<String, (Code, String)> {
    let cf = connect(Path::new("."), text)?;
    let mut client = cf.client;
    let migrations = migrations::bundled();
    let cx = setup::Context {
        dir: Path::new("."),
        migrations: &migrations,
        now_ms: now_ms(),
        text,
    };
    let clock = deploy::RealClock::new();
    let rt = deploy::Runtime {
        clock: &clock,
        smoke_base: std::env::var(deploy::SMOKE_BASE_ENV)
            .ok()
            .filter(|v| !v.is_empty()),
        smoke_budget: deploy::SMOKE_BUDGET,
        site: theme::install::Env::from_process(),
    };
    let mut out = std::io::stdout().lock();
    let account = cf.account_id.as_deref();
    let baked = |opts: &mut deploy::Options| -> Result<(), (Code, String)> {
        if opts.bundle.is_none() && !opts.build {
            opts.release = release::baked(text).map_err(|f| (f.code, f.message))?;
        }
        Ok(())
    };
    match action {
        Versions::Deploy(mut opts) => {
            baked(&mut opts)?;
            // Before the upload, which keeps the secrets; after it would be one more version.
            narrow_secrets::sync(&mut client, account, &cx, &mut out);
            deploy::run(&mut client, account, &opts, &cx, &rt, &mut out)
        }
        Versions::Rollback(opts) => {
            deploy::rollback(&mut client, account, &opts, &cx, &rt, &mut out)
        }
        Versions::ThemePush(mut opts) => {
            baked(&mut opts.source)?;
            theme::push::push(&mut client, account, &opts, &cx, &rt, &mut out)
        }
        Versions::ThemeRollback(opts) => {
            theme::push::rollback(&mut client, account, &opts, &cx, &rt, &mut out)
        }
    }
    .map_err(|f| (f.code, f.message))?;
    Ok(String::new())
}

/// `blog restore`: progress to stdout as each step finishes.
pub(super) fn restore(text: &Text, mut opts: restore::Options) -> Result<String, (Code, String)> {
    let cf = connect(Path::new("."), text)?;
    let mut client = cf.client;
    let migrations = migrations::bundled();
    let cx = setup::Context {
        dir: Path::new("."),
        migrations: &migrations,
        now_ms: now_ms(),
        text,
    };
    if opts.bundle.is_none() && !opts.build {
        opts.release = release::baked(text).map_err(|f| (f.code, f.message))?;
    }
    let clock = deploy::RealClock::new();
    let mut out = std::io::stdout().lock();
    restore::run(
        &mut client,
        cf.account_id.as_deref(),
        &opts,
        &cx,
        &clock,
        &mut out,
    )
    .map_err(|f| (f.code, f.message))?;
    Ok(String::new())
}

/// `blog restore --reset-credentials --yes`: only the restore's credential reset.
pub(super) fn restore_reset(text: &Text) -> Result<String, (Code, String)> {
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
    restore::reset_credentials(&mut client, cf.account_id.as_deref(), &cx, &mut out)
        .map_err(|f| (f.code, f.message))?;
    Ok(String::new())
}

/// `blog restore --media [--from <dir>] [--yes]`: the backup's media back into R2.
pub(super) fn restore_media(
    text: &Text,
    opts: &restore::media::Options,
) -> Result<String, (Code, String)> {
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
    restore::media::run(&mut client, cf.account_id.as_deref(), opts, &cx, &mut out)
        .map_err(|f| (f.code, f.message))?;
    Ok(String::new())
}

/// `blog admin reset`: the plan, then the code, to stdout.
pub(super) fn admin_reset(text: &Text, action: AdminAction) -> Result<String, (Code, String)> {
    let (login, yes, keep_tokens) = match action {
        AdminAction::Reset {
            login,
            yes,
            keep_tokens,
        } => (login, yes, keep_tokens),
        AdminAction::TwoStepOff { login, yes } => {
            return admin_two_step_off(text, &admin_two_step::Options { login, yes });
        }
    };
    let opts = &admin::Options {
        login,
        yes,
        keep_tokens,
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
    let mut out = std::io::stdout().lock();
    admin::run(&mut client, cf.account_id.as_deref(), opts, &cx, &mut out)
        .map_err(|f| (f.code, f.message))?;
    Ok(String::new())
}

/// `blog admin two-step-off`: the user's two-step state, then what was cleared, to stdout.
fn admin_two_step_off(
    text: &Text,
    opts: &admin_two_step::Options,
) -> Result<String, (Code, String)> {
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
    admin_two_step::run(&mut client, cf.account_id.as_deref(), opts, &cx, &mut out)
        .map_err(|f| (f.code, f.message))?;
    Ok(String::new())
}

/// `blog stats connect`: the check and the secret put, to stdout. The token is read from the
/// environment or `.env`, never from the command line.
pub(super) fn stats_command(text: &Text, action: StatsAction) -> Result<String, (Code, String)> {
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
    if let StatsAction::Show {
        from,
        to,
        post,
        json,
    } = action
    {
        let opts = stats::Show {
            from,
            to,
            post,
            json,
        };
        stats::show(&mut client, cf.account_id.as_deref(), &opts, &cx, &mut out)
            .map_err(|f| (f.code, f.message))?;
        return Ok(String::new());
    }
    let token = stats::read_token(Path::new("."), &|k| std::env::var(k).ok(), &cx)
        .map_err(|f| (f.code, f.message))?;
    let account = cf.account_id.as_deref();
    match token {
        Some(token) => stats::connect(&mut client, account, &token, &cx, &mut out),
        None => narrow_secrets::connect_stats(&mut client, account, &cx, &mut out),
    }
    .map_err(|f| (f.code, f.message))?;
    Ok(String::new())
}

/// `blog token`: the result, and a new token once, to stdout.
pub(super) fn token_command(text: &Text, action: TokenAction) -> Result<String, (Code, String)> {
    let action = match action {
        TokenAction::Create {
            name,
            scope,
            login,
            expires,
        } => api_token_cmd::Action::Create(api_token_cmd::Create {
            name,
            scope,
            login,
            expires,
        }),
        TokenAction::List { login } => api_token_cmd::Action::List { login },
        TokenAction::Revoke { id, yes } => api_token_cmd::Action::Revoke { id, yes },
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
    let mut out = std::io::stdout().lock();
    api_token_cmd::run(
        &mut client,
        cf.account_id.as_deref(),
        &action,
        &cx,
        &mut out,
    )
    .map_err(|f| (f.code, f.message))?;
    Ok(String::new())
}

/// `blog backup`, or `blog backup key ...`.
pub(super) fn backup_command(text: &Text, command: Command) -> Result<String, (Code, String)> {
    let Command::Backup {
        action,
        no_media,
        out,
    } = command
    else {
        return Ok(String::new());
    };
    match action {
        Some(a) => backup_cli::command(text, a),
        None => backup(text, &backup::Options { no_media, out }),
    }
}

/// `blog backup`: progress to stdout as each step finishes.
pub(super) fn backup(text: &Text, opts: &backup::Options) -> Result<String, (Code, String)> {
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
    backup::run(&mut client, cf.account_id.as_deref(), opts, &cx, &mut out)
        .map_err(|f| (f.code, f.message))?;
    Ok(String::new())
}
