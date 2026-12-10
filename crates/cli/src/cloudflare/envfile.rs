//! Warnings about the `.env` file that holds the Cloudflare token (issue #677). The token is
//! the site: whoever reads it can replace the code and read the database and every upload, so
//! `blog` says so when the file is open to other users of the machine or could be committed.
//! A warning only: a shared folder or a CI checkout is the owner's call, and refusing would
//! stop a deploy over a file mode.

use super::token::{Credentials, TOKEN_VAR, parse_dotenv};
use crate::text::Text;
use plumblog_i18n::key;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What is wrong with the env file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    /// Group or others can read or change it (any of the mode bits `0o077`). Unix only.
    ReadableByOthers,
    /// It sits in a git work tree and git does not ignore it, so `git add .` would take it.
    CouldBeCommitted,
}

/// The risks of `dir/.env`, empty when there is no such file, it holds no token, or all is well.
/// A question git cannot answer (no `git`, an error) is not a risk: nothing to say for sure.
#[must_use]
pub fn risks(dir: &Path) -> Vec<Risk> {
    risks_with(dir, false)
}

/// [`risks`]; `isolated` runs git without the machine's own git configuration (tests: a global
/// ignore file that names `.env` must not change the answer).
fn risks_with(dir: &Path, isolated: bool) -> Vec<Risk> {
    let path = dir.join(".env");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    // Only a file that holds the token: a `.env` for something else is not ours to judge.
    if !parse_dotenv(&text).is_ok_and(|p| p.iter().any(|(k, v)| k == TOKEN_VAR && !v.is_empty())) {
        return Vec::new();
    }
    let mut out = Vec::new();
    if readable_by_others(&path) {
        out.push(Risk::ReadableByOthers);
    }
    if not_ignored_in_git(dir, isolated) {
        out.push(Risk::CouldBeCommitted);
    }
    out
}

#[cfg(unix)]
fn readable_by_others(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o077 != 0)
}

/// Windows has no mode bits to read here; its folder ACLs are the owner's to keep.
#[cfg(not(unix))]
fn readable_by_others(_path: &Path) -> bool {
    false
}

/// `git -C dir`, without the repository variables a git hook sets (they would point at the
/// hook's repository, not the folder asked about).
fn git(dir: &Path, isolated: bool) -> Command {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir);
    if isolated {
        let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
        c.env("GIT_CONFIG_GLOBAL", null)
            .env("GIT_CONFIG_NOSYSTEM", "1");
    }
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    c
}

/// Whether `dir` is inside a git work tree whose rules do not ignore `.env`.
fn not_ignored_in_git(dir: &Path, isolated: bool) -> bool {
    let start: PathBuf = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    if !start.ancestors().any(|d| d.join(".git").exists()) {
        return false;
    }
    // Exit 0: ignored. Exit 1: not ignored (a tracked file too). Anything else: unknown.
    git(&start, isolated)
        .args(["check-ignore", "-q", "--", ".env"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.code() == Some(1))
}

/// The warning lines for `risks`, one per risk, translated.
#[must_use]
pub fn warnings(risks: &[Risk], text: &Text) -> Vec<String> {
    risks
        .iter()
        .map(|r| match r {
            Risk::ReadableByOthers => text.t(key!("cli.warn.env_readable"), &[]),
            Risk::CouldBeCommitted => text.t(key!("cli.warn.env_in_git"), &[]),
        })
        .collect()
}

impl Credentials {
    /// [`Credentials::load`], after a warning on stderr for each risk of the `.env` file.
    ///
    /// # Errors
    /// As [`Credentials::load`].
    pub fn load_warn(dir: &Path, text: &Text) -> Result<Self, super::token::TokenError> {
        for line in warnings(&risks(dir), text) {
            eprintln!("{line}");
        }
        Self::load(dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let p =
            std::env::temp_dir().join(format!("plumblog-envfile-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    /// Writes `.env` at `mode` (the mode only means something on Unix).
    fn write(dir: &Path, mode: u32, body: &str) {
        let f = dir.join(".env");
        let _ = std::fs::remove_file(&f);
        std::fs::write(&f, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(mode)).unwrap();
        }
        #[cfg(not(unix))]
        let _ = mode;
    }

    #[cfg(unix)]
    #[test]
    fn a_file_open_to_group_or_others_is_a_risk_and_0600_is_not() {
        let d = temp("mode");
        for (mode, bad) in [
            (0o600, false),
            (0o400, false),
            (0o640, true),
            (0o604, true),
            (0o602, true),
            (0o644, true),
            (0o660, true),
        ] {
            write(&d, mode, "CLOUDFLARE_API_TOKEN=abc\n");
            let r = risks_with(&d, true);
            assert_eq!(r.contains(&Risk::ReadableByOthers), bad, "{mode:o}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn no_file_or_no_token_is_nothing_to_say() {
        let d = temp("none");
        assert!(risks_with(&d, true).is_empty());
        write(&d, 0o644, "SOMETHING_ELSE=1\n");
        assert!(risks_with(&d, true).is_empty());
        write(&d, 0o644, "CLOUDFLARE_API_TOKEN=\n");
        assert!(risks_with(&d, true).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn in_a_git_repo_only_an_unignored_env_is_a_risk() {
        let d = temp("git");
        let run = |args: &[&str]| {
            git(&d, true)
                .args(args)
                .output()
                .map(|o| o.status.success())
        };
        if run(&["init", "-q"]).ok() != Some(true) {
            // CI and developer machines have git; say so loudly rather than pass unseen.
            eprintln!("SKIPPED in_a_git_repo_only_an_unignored_env_is_a_risk: no working git");
            return;
        }
        write(&d, 0o600, "CLOUDFLARE_API_TOKEN=abc\n");
        assert_eq!(risks_with(&d, true), [Risk::CouldBeCommitted]);
        std::fs::write(d.join(".gitignore"), ".env\n").unwrap();
        assert!(risks_with(&d, true).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn warnings_are_translated_and_never_hold_the_token() {
        let en = Text::new("en");
        let w = warnings(&[Risk::ReadableByOthers, Risk::CouldBeCommitted], &en);
        assert_eq!(w.len(), 2);
        assert!(w[0].contains("chmod 600"), "{}", w[0]);
        assert!(w[1].contains(".gitignore"), "{}", w[1]);
    }
}
