//! `blog theme use` and `blog theme installed`: switch to an installed theme (or the bundled
//! one) and list them, through the site client of [`super::install`]. `blog plugin installed`
//! shares the list.

use super::consent::{About, Ask, before_use};
use super::install::{Env, UseArgs, activate, failure, open, say};
use crate::setup::Failure;
use crate::text::{Code, Text};
use plumblog_i18n::key;
use plumblog_model::package_store::PackageKind;
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::Path;

type Result<T> = std::result::Result<T, Failure>;

/// `blog theme use`, with the state folder, environment and where an answer is read from given.
///
/// # Errors
/// As [`super::install::install_to`].
pub fn use_to(
    text: &Text,
    site: &Path,
    env: &Env,
    a: &UseArgs,
    input: Option<&mut dyn BufRead>,
    out: &mut dyn Write,
) -> Result<()> {
    let body = match a.target.as_deref().map(|t| t.rsplit_once('@')) {
        None => json!({"default": true}),
        Some(Some((id, version))) if !id.is_empty() && !version.is_empty() => {
            json!({"id": id, "version": version})
        }
        Some(_) => {
            let t = a.target.clone().unwrap_or_default();
            return Err(Failure::new(
                Code::SiteApi,
                text,
                key!("cli.theme.use.err_target"),
                &[("target", crate::setup::printable(&t))],
            ));
        }
    };
    let api = open(text, site, env)?;
    if let (Some(id), Some(version)) = (body["id"].as_str(), body["version"].as_str()) {
        let ask = Ask { yes: a.yes, input };
        let v = About {
            id,
            version,
            document: None,
        };
        if !before_use(&api, text, PackageKind::Theme, &v, ask, out)? {
            return Ok(());
        }
    }
    activate(&api, text, &body)?;
    let k = if a.default {
        key!("cli.theme.use.default")
    } else {
        key!("cli.theme.install.active")
    };
    say(out, text, k, &[]);
    Ok(())
}

fn status_words(text: &Text, status: &str) -> String {
    match status {
        "active" => text.t(key!("cli.theme.installed.status_active"), &[]),
        "previous" => text.t(key!("cli.theme.installed.status_previous"), &[]),
        "installed" => text.t(key!("cli.theme.installed.status_installed"), &[]),
        other => other.to_string(),
    }
}

/// `blog theme installed`, with the state folder and environment given.
///
/// # Errors
/// As [`super::install::install_to`].
pub fn installed_to(text: &Text, site: &Path, env: &Env, out: &mut dyn Write) -> Result<()> {
    list_to(text, site, env, PackageKind::Theme, out)
}

/// `blog theme installed` or `blog plugin installed`: the site's packages of `kind`.
///
/// # Errors
/// As [`super::install::install_to`].
pub fn list_to(
    text: &Text,
    site: &Path,
    env: &Env,
    kind: PackageKind,
    out: &mut dyn Write,
) -> Result<()> {
    let v = open(text, site, env)?
        .get("/api/v1/packages")
        .map_err(|e| failure(text, &e))?;
    let field = |p: &Value, k: &str| p.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let (empty, col_id) = match kind {
        PackageKind::Theme => (
            key!("cli.theme.installed.empty"),
            key!("cli.theme.installed.col_id"),
        ),
        PackageKind::Plugin => (
            key!("cli.plugin.installed.empty"),
            key!("cli.plugin.installed.col_id"),
        ),
    };
    let mut rows: Vec<[String; 3]> = v
        .get("packages")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|p| {
                    p.get("kind").and_then(Value::as_str).unwrap_or("theme") == kind.as_str()
                })
                .map(|p| {
                    [
                        field(p, "id"),
                        field(p, "version"),
                        status_words(text, &field(p, "status")),
                    ]
                })
                .collect()
        })
        .unwrap_or_default();
    if rows.is_empty() {
        say(out, text, empty, &[]);
        return Ok(());
    }
    rows.insert(
        0,
        [
            text.t(col_id, &[]),
            text.t(key!("cli.theme.installed.col_version"), &[]),
            text.t(key!("cli.theme.installed.col_status"), &[]),
        ],
    );
    let width = |i: usize| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0);
    let (w0, w1) = (width(0), width(1));
    for r in &rows {
        let _ = writeln!(out, "{:<w0$}  {:<w1$}  {}", r[0], r[1], r[2]);
    }
    Ok(())
}
