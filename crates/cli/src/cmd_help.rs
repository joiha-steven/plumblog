//! The help texts of the nested `blog` commands, in the language of the run.

use super::{Key, Text, key, leak};

/// `blog admin`'s help texts.
pub(super) fn admin_help(c: clap::Command, text: &Text) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);
    c.about(t(key!("cli.admin.about")))
        .mut_subcommand("reset", |c| {
            c.about(t(key!("cli.admin.reset_about")))
                .mut_arg("login", |a| {
                    a.help(t(key!("cli.admin.login_help")))
                        .value_name(leak(t(key!("cli.admin.login_value"))))
                })
                .mut_arg("yes", |a| a.help(t(key!("cli.admin.yes_help"))))
                .mut_arg("keep_tokens", |a| {
                    a.help(t(key!("cli.admin.keep_tokens_help")))
                })
        })
        .mut_subcommand("two-step-off", |c| {
            c.about(t(key!("cli.admin.two_step_off_about")))
                .mut_arg("login", |a| {
                    a.help(t(key!("cli.admin.two_step_off_login_help")))
                        .value_name(leak(t(key!("cli.admin.login_value"))))
                })
                .mut_arg("yes", |a| {
                    a.help(t(key!("cli.admin.two_step_off_yes_help")))
                })
        })
}

/// `blog stats`'s help texts.
pub(super) fn stats_help(c: clap::Command, text: &Text) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);
    c.about(t(key!("cli.stats.about")))
        .mut_subcommand("connect", |c| c.about(t(key!("cli.stats.connect_about"))))
        .mut_subcommand("show", |c| {
            c.about(t(key!("cli.stats.show_about")))
                .mut_arg("from", |a| a.help(t(key!("cli.stats.from_help"))))
                .mut_arg("to", |a| a.help(t(key!("cli.stats.to_help"))))
                .mut_arg("post", |a| a.help(t(key!("cli.stats.post_help"))))
                .mut_arg("json", |a| a.help(t(key!("cli.stats.json_help"))))
        })
}

/// `blog token`'s help texts.
pub(super) fn token_help(c: clap::Command, text: &Text) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);
    let login = |a: clap::Arg, help: Key| {
        a.help(t(help))
            .value_name(leak(t(key!("cli.token.login_value"))))
    };
    c.about(t(key!("cli.token.about")))
        .mut_subcommand("create", |c| {
            c.about(t(key!("cli.token.create_about")))
                .mut_arg("name", |a| {
                    a.help(t(key!("cli.token.name_help")))
                        .value_name(leak(t(key!("cli.token.name_value"))))
                })
                .mut_arg("scope", |a| {
                    a.help(t(key!("cli.token.scope_help")))
                        .value_name(leak(t(key!("cli.token.scope_value"))))
                })
                .mut_arg("login", |a| login(a, key!("cli.token.login_help")))
                .mut_arg("expires", |a| {
                    a.help(t(key!("cli.token.expires_help")))
                        .value_name(leak(t(key!("cli.token.expires_value"))))
                })
        })
        .mut_subcommand("list", |c| {
            c.about(t(key!("cli.token.list_about")))
                .mut_arg("login", |a| login(a, key!("cli.token.list_login_help")))
        })
        .mut_subcommand("revoke", |c| {
            c.about(t(key!("cli.token.revoke_about")))
                .mut_arg("id", |a| {
                    a.help(t(key!("cli.token.id_help")))
                        .value_name(leak(t(key!("cli.token.id_value"))))
                })
                .mut_arg("yes", |a| a.help(t(key!("cli.token.yes_help"))))
        })
}

/// `blog restore`'s help texts.
pub(super) fn restore_help(c: clap::Command, text: &Text) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);
    c.about(t(key!("cli.restore.about")))
        .mut_arg("file", |a| {
            a.help(t(key!("cli.restore.file_help")))
                .value_name(leak(t(key!("cli.restore.file_value"))))
        })
        .mut_arg("yes", |a| a.help(t(key!("cli.restore.yes_help"))))
        .mut_arg("bundle", |a| {
            a.help(t(key!("cli.restore.bundle_help")))
                .value_name(leak(t(key!("cli.deploy.bundle_value"))))
        })
        .mut_arg("build", |a| a.help(t(key!("cli.restore.build_help"))))
        .mut_arg("allow_other_site", |a| {
            a.help(t(key!("cli.restore.allow_other_site_help")))
        })
        .mut_arg("reset_credentials", |a| {
            a.help(t(key!("cli.restore.reset_credentials_help")))
        })
        .mut_arg("media", |a| a.help(t(key!("cli.restore.media_help"))))
        .mut_arg("from", |a| {
            a.help(t(key!("cli.restore.from_help")))
                .value_name(leak(t(key!("cli.restore.from_value"))))
        })
        .mut_arg("key_file", |a| {
            a.help(t(key!("cli.restore.key_file_help")))
                .value_name(leak(t(key!("cli.restore.key_file_value"))))
        })
        .mut_arg("from_site_backup", |a| {
            a.help(t(key!("cli.restore.from_site_backup_help")))
                .value_name(leak(t(key!("cli.restore.from_site_backup_value"))))
        })
}

/// `blog theme`'s help texts.
pub(super) fn theme_help(c: clap::Command, text: &Text) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);

    c.about(t(key!("cli.theme.about")))
        .mut_subcommand("new", |c| {
            c.about(t(key!("cli.theme.new.about")))
                .mut_arg("dir", |a| {
                    a.help(t(key!("cli.theme.new.dir_help")))
                        .value_name(leak(t(key!("cli.theme.dir_value"))))
                })
                .mut_arg("name", |a| {
                    a.help(t(key!("cli.theme.new.name_help")))
                        .value_name(leak(t(key!("cli.theme.name_value"))))
                })
        })
        .mut_subcommand("check", |c| {
            c.about(t(key!("cli.theme.check.about")))
                .mut_arg("dir", |a| {
                    a.help(t(key!("cli.theme.check.dir_help")))
                        .value_name(leak(t(key!("cli.theme.dir_value"))))
                })
        })
        .mut_subcommand("dev", |c| {
            c.about(t(key!("cli.theme.dev.about")))
                .mut_arg("dir", |a| {
                    a.help(t(key!("cli.theme.dev.dir_help")))
                        .value_name(leak(t(key!("cli.theme.dir_value"))))
                })
                .mut_arg("port", |a| {
                    a.help(t(key!("cli.theme.dev.port_help")))
                        .value_name(leak(t(key!("cli.theme.port_value"))))
                })
        })
        .mut_subcommand("push", |c| {
            c.about(t(key!("cli.theme.push.about")))
                .mut_arg("dir", |a| {
                    a.help(t(key!("cli.theme.push.dir_help")))
                        .value_name(leak(t(key!("cli.theme.dir_value"))))
                })
                .mut_arg("default", |a| {
                    a.help(t(key!("cli.theme.push.default_help")))
                })
                .mut_arg("bundle", |a| {
                    a.help(t(key!("cli.deploy.bundle_help")))
                        .value_name(leak(t(key!("cli.deploy.bundle_value"))))
                })
                .mut_arg("build", |a| a.help(t(key!("cli.deploy.build_help"))))
        })
        .mut_subcommand("rollback", |c| {
            c.about(t(key!("cli.theme.rollback.about")))
                .mut_arg("to", |a| {
                    a.help(t(key!("cli.theme.rollback.to_help")))
                        .value_name(leak(t(key!("cli.rollback.to_value"))))
                })
                .mut_arg("allow_older", |a| {
                    a.help(t(key!("cli.rollback.allow_older_help")))
                })
        })
        .mut_subcommand("list", |c| c.about(t(key!("cli.theme.list.about"))))
}

/// `blog plugin`'s help texts.
pub(super) fn plugin_help(c: clap::Command, text: &Text) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);

    let c = c
        .about(t(key!("cli.plugin.about")))
        .mut_subcommand("check", |c| {
            c.about(t(key!("cli.plugin.check.about")))
                .mut_arg("dir", |a| {
                    a.help(t(key!("cli.plugin.check.dir_help")))
                        .value_name(leak(t(key!("cli.plugin.dir_value"))))
                })
        });
    let c = plumblog_cli::package::pack::plugin_help(c, text);
    plumblog_cli::theme::plugin::help(c, text)
}
