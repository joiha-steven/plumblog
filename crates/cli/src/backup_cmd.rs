//! `blog backup check`: its arguments, help texts and the call into the library.

use plumblog_cli::backup::check;
use plumblog_cli::cloudflare::{Client, Credentials};
use plumblog_cli::deploy::RealClock;
use plumblog_cli::text::{Code, Text};
use plumblog_cli::{migrations, setup};
use plumblog_i18n::{Key, key};
use std::path::Path;

use super::{leak, now_ms};

pub fn check_help(c: clap::Command, text: &Text) -> clap::Command {
    let t = |k: Key| text.t(k, &[]);
    c.about(t(key!("cli.backup_check.about")))
        .mut_arg("run", |a| {
            a.help(t(key!("cli.backup_check.run_help")))
                .value_name(leak(t(key!("cli.backup_check.run_value"))))
        })
        .mut_arg("key_file", |a| {
            a.help(t(key!("cli.restore.key_file_help")))
                .value_name(leak(t(key!("cli.restore.key_file_value"))))
        })
}

/// Progress to stdout as each step finishes.
pub fn run(
    text: &Text,
    run: Option<&str>,
    key_file: Option<std::path::PathBuf>,
) -> Result<String, (Code, String)> {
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
    check::run(
        &mut client,
        creds.account_id.as_deref(),
        run.unwrap_or(""),
        check::Key {
            file: key_file,
            // The key itself, for a scheduled check; never printed or saved.
            text: std::env::var(plumblog_cli::restore::KEY_ENV)
                .ok()
                .filter(|v| !v.trim().is_empty()),
        },
        &cx,
        &RealClock::new(),
        &mut out,
    )
    .map_err(|f| (f.code, f.message))?;
    Ok(String::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_is_a_subcommand_and_plain_backup_still_works() {
        let parses = |argv: &[&str]| {
            super::super::command(&Text::new("en"))
                .try_get_matches_from(argv)
                .is_ok()
        };
        assert!(parses(&["blog", "backup"]));
        assert!(parses(&["blog", "backup", "--no-media", "--out", "x"]));
        assert!(parses(&["blog", "backup", "check"]));
        assert!(parses(&["blog", "backup", "check", "20261206T030000Z"]));
        assert!(!parses(&["blog", "backup", "--no-media", "check"]));
    }
}
