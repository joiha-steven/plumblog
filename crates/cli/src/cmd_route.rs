//! Maps a parsed `restore`, `deploy` or `theme` command to the function that runs it.

use super::cmd_run::{Versions, deploy_or_rollback, restore, restore_media, restore_reset};
use super::{Code, Command, Path, PluginAction, Text, ThemeAction, deploy, key, restore, theme};

/// `blog restore` in its three modes: a `.sql` file, `--reset-credentials`, `--media`.
pub(super) fn restore_command(text: &Text, command: Command) -> Result<String, (Code, String)> {
    let Command::Restore {
        file,
        yes,
        reset_credentials,
        media,
        from,
        bundle,
        build,
        allow_other_site,
        from_site_backup,
        key_file,
    } = command
    else {
        return Ok(String::new());
    };
    if reset_credentials {
        return restore_reset(text);
    }
    if media {
        // Accepted so a command line written for the database restore still runs; they are
        // not used (no migrations run when media is put back), and the owner is told once.
        print!("{}", media_flags_note(text, bundle.is_some() || build));
        return restore_media(text, &restore::media::Options { from, yes });
    }
    restore(
        text,
        restore::Options {
            file: file.unwrap_or_default(),
            yes,
            bundle,
            build,
            release: None,
            allow_other_site,
            from_site_backup,
            key_file,
            // The key itself, for a scheduled restore check; never printed or saved.
            key_text: std::env::var(restore::KEY_ENV)
                .ok()
                .filter(|v| !v.trim().is_empty()),
        },
    )
}

/// The line saying `--bundle` / `--build` do nothing with `--media`; empty when neither was given.
pub(super) fn media_flags_note(text: &Text, given: bool) -> String {
    if given {
        format!("{}\n", text.t(key!("cli.restore.media_flags_unused"), &[]))
    } else {
        String::new()
    }
}

pub(super) fn deploy_command(text: &Text, command: Command) -> Result<String, (Code, String)> {
    let Command::Deploy {
        export,
        bundle,
        build,
        allow_older,
        theme_default,
    } = command
    else {
        return Ok(String::new());
    };
    let theme = if theme_default {
        deploy::ThemeCarry::Drop
    } else {
        deploy::ThemeCarry::Keep
    };
    deploy_or_rollback(
        text,
        Versions::Deploy(deploy::Options {
            export,
            bundle,
            build,
            allow_older,
            release: None,
            theme,
        }),
    )
}

pub(super) fn theme_command(text: &Text, command: Command) -> Result<String, (Code, String)> {
    match command {
        Command::Theme {
            action: ThemeAction::New { dir, name },
        } => theme::new(text, &dir, name.as_deref()),
        Command::Theme {
            action: ThemeAction::Check { dir },
        } => theme::check_theme(text, &dir),
        Command::Theme {
            action: ThemeAction::Dev { dir, port },
        } => theme::dev(text, &dir, port),
        Command::Theme {
            action:
                ThemeAction::Push {
                    dir,
                    default: _,
                    bundle,
                    build,
                },
        } => deploy_or_rollback(
            text,
            Versions::ThemePush(theme::push::PushOptions {
                dir,
                source: deploy::Options {
                    bundle,
                    build,
                    ..deploy::Options::default()
                },
            }),
        ),
        Command::Theme {
            action: ThemeAction::Rollback { to, allow_older },
        } => deploy_or_rollback(
            text,
            Versions::ThemeRollback(theme::push::RollbackOptions { to, allow_older }),
        ),
        Command::Theme {
            action: ThemeAction::List,
        } => theme::push::list(text, Path::new(".")),
        Command::Plugin {
            action: PluginAction::Check { dir },
        } => theme::check_plugin(text, &dir),
        Command::Plugin {
            action: PluginAction::Pkg(a),
        } => a.run(text),
        Command::Plugin {
            action: PluginAction::Install(a),
        } => a.run(text),
        Command::Theme {
            action: ThemeAction::Pkg(a),
        } => a.run(text),
        _ => Ok(String::new()),
    }
}
