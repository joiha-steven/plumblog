//! `blog setup`'s flags as the binary reads them: help texts and the workers.dev choice. Kept out
//! of `main.rs` so that file does not grow with each new setup flag.

use crate::leak;
use plumblog_cli::region;
use plumblog_cli::setup::WorkersDev;
use plumblog_cli::text::Text;
use plumblog_i18n::{Key, key};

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
        .mut_arg("check_token", |a| {
            a.help(t(key!("cli.setup.check_token_help")))
        })
        .mut_arg("name", |a| {
            a.help(t(key!("cli.setup.name_help")))
                .value_name(leak(t(key!("cli.setup.name_value"))))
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
