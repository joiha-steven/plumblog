//! Before an uploaded theme's or plugin's code starts to run on the blog, the owner is told what
//! it can do and asked, once (decision 2026-12-31-package-code-consent). A theme runs from the
//! moment it is used; a plugin only while its switch is on. `--yes` is the answer of a script or
//! an AI whose owner has agreed.

use super::install::{failure, say};
use super::update::confirmed;
use crate::setup::{Failure, printable};
use crate::site_api::{SiteApi, SiteError};
use crate::text::{Code, Text};
use plumblog_i18n::key;
use plumblog_model::package_store::PackageKind;
use plumblog_model::plugin_server::{EventKind, ServerPermission};
use serde_json::Value;
use std::io::{BufRead, Write};

type Result<T> = std::result::Result<T, Failure>;

const PACKAGES: &str = "/api/v1/packages";
const PLUGINS: &str = "/api/v1/plugins";

/// How a question is answered: `yes` (the flag) without asking, else from `input`; `None` when
/// there is no one to ask.
#[derive(Default)]
pub struct Ask<'a> {
    pub yes: bool,
    pub input: Option<&'a mut dyn BufRead>,
}

/// The version about to be used. `document`: the package's own, when it comes from this computer;
/// `None` when it has to be on the site already.
pub(super) struct About<'a> {
    pub(super) id: &'a str,
    pub(super) version: &'a str,
    pub(super) document: Option<&'a [u8]>,
}

/// What a plugin says of its background part, as the site's lists and its package have it
/// (`server`, null without one), and the hosts its pages connect to.
#[derive(Default)]
pub(super) struct Background {
    server: Value,
    browser: Value,
}

impl Background {
    /// From a row of the site's plugin list.
    pub(super) fn of_plugin(row: &Value) -> Self {
        Self {
            server: row["server"].clone(),
            browser: row["server"]["browser_hosts"].clone(),
        }
    }

    /// From a row of its packages list.
    fn of_package(row: &Value) -> Self {
        Self {
            server: row["server"].clone(),
            browser: row["hosts"].clone(),
        }
    }

    /// From a package's document, which holds the manifest as text. The hosts are those the
    /// site lists for it: what its files load from and what it frames.
    fn of_document(document: &[u8]) -> Self {
        let v: Value = serde_json::from_slice(document).unwrap_or_default();
        let manifest = v["files"]["plugin.toml.json"].as_str().unwrap_or_default();
        let m: Value = serde_json::from_str(manifest).unwrap_or_default();
        let list = |k: &str| m["capabilities"][k].as_array().cloned().unwrap_or_default();
        let frames = list("frames").into_iter().map(|f| f["host"].clone());
        let mut browser = list("hosts");
        for host in frames {
            if !browser.contains(&host) {
                browser.push(host);
            }
        }
        Self {
            server: m["server"].clone(),
            browser: Value::Array(browser),
        }
    }

    /// Says when it works, what it reads and where it connects, in the admin's words for a
    /// plugin's row; nothing without a background part.
    fn say(&self, text: &Text, id: &str, out: &mut dyn Write) {
        if !self.server.is_object() {
            return;
        }
        let k = key!("admin.packages.code_background");
        say(out, text, k, &[("id", printable(id))]);
        let join = |v: &Value, word: &dyn Fn(&str) -> Option<String>| {
            let all = v.as_array().into_iter().flatten();
            let words: Vec<_> = all.filter_map(Value::as_str).filter_map(word).collect();
            words.join(", ")
        };
        let when = join(&self.server["events"], &|e| {
            EventKind::parse(e).and_then(|e| when(text, e))
        });
        if !when.is_empty() {
            let k = key!("admin.options.server_events");
            say(out, text, k, &[("when", when)]);
        }
        let what = join(&self.server["permissions"], &|p| {
            ServerPermission::parse(p).map(|p| reads(text, p))
        });
        if what.is_empty() {
            say(out, text, key!("admin.options.server_reads_nothing"), &[]);
        } else {
            let k = key!("admin.options.server_reads");
            say(out, text, k, &[("what", what)]);
        }
        let hosts =
            [&self.server["hosts"], &self.browser].map(|v| join(v, &|h| Some(printable(h))));
        if hosts.iter().all(String::is_empty) {
            say(out, text, key!("admin.options.server_hosts_none"), &[]);
        }
        let keys = [
            key!("admin.options.server_hosts"),
            key!("admin.options.server_browser_hosts"),
        ];
        for (k, list) in keys.into_iter().zip(hosts) {
            if !list.is_empty() {
                say(out, text, k, &[("hosts", list)]);
            }
        }
    }
}

fn when(text: &Text, event: EventKind) -> Option<String> {
    let k = match event {
        EventKind::Hourly => key!("admin.options.server_on_hourly"),
        EventKind::Daily => key!("admin.options.server_on_daily"),
        EventKind::PostPublished => key!("admin.options.server_on_publish"),
        EventKind::PostUpdated => key!("admin.options.server_on_update"),
        EventKind::CommentApproved => key!("admin.options.server_on_comment"),
        _ => return None,
    };
    Some(text.t(k, &[]))
}

fn reads(text: &Text, permission: ServerPermission) -> String {
    let k = match permission {
        ServerPermission::PostsRead => key!("admin.options.server_read_posts"),
        ServerPermission::CommentsRead => key!("admin.options.server_read_comments"),
    };
    text.t(k, &[])
}

/// Whether to go on making `v` the version in use. Nothing is said about a version the
/// blog has run before; a switched-off plugin gets the words without the question, which
/// `blog plugin on` asks.
///
/// # Errors
/// The site's lists cannot be read or do not have the version, or there is no one to ask.
pub(super) fn before_use(
    api: &SiteApi,
    text: &Text,
    kind: PackageKind,
    v: &About,
    ask: Ask,
    out: &mut dyn Write,
) -> Result<bool> {
    let refused = |e: SiteError| match e {
        SiteError::Refused {
            status: 401 | 403, ..
        } if kind == PackageKind::Plugin => {
            let k = key!("cli.plugin.install.err_forbidden");
            Failure::new(Code::SiteApi, text, k, &[])
        }
        e => failure(text, &e),
    };
    let listed = api.get(PACKAGES).map_err(refused)?;
    let id = v.id;
    let row = rows(&listed, "packages")
        .find(|r| r["kind"] == kind.as_str() && r["id"] == id && r["version"] == v.version);
    if row.is_some_and(|r| {
        r["status"] == "active" || r["status"] == "previous" || r["stopped"] == true
    }) {
        return Ok(true);
    }
    // Nothing to agree to: the question would only be followed by this refusal.
    if v.document.is_none() && row.is_none() && listed["packages"].is_array() {
        let k = match kind {
            PackageKind::Theme => key!("cli.theme.use.err_not_installed"),
            PackageKind::Plugin => key!("cli.plugin.use.err_not_installed"),
        };
        return Err(Failure::new(Code::SiteApi, text, k, &[]));
    }
    if kind == PackageKind::Plugin {
        let name = id.split_once('/').map_or(id, |(_, n)| n);
        let plugins = api.get(PLUGINS).map_err(refused)?;
        if !rows(&plugins, "plugins").any(|p| p["name"] == name && p["enabled"] == true) {
            let args = [("id", printable(id))];
            say(out, text, key!("cli.package.code.warning"), &args);
            say(out, text, key!("cli.package.code.off"), &args);
            return Ok(true);
        }
    }
    let part = match (kind, v.document, row) {
        (PackageKind::Plugin, Some(d), _) => Background::of_document(d),
        (PackageKind::Plugin, None, Some(r)) => Background::of_package(r),
        _ => Background::default(),
    };
    question(text, id, &part, ask, out)
}

/// Whether the plugin in `row` of the site's plugin list came as a package. A site from before
/// the list said so (`uploaded`) is asked for its packages.
///
/// # Errors
/// The packages list cannot be read.
pub(super) fn uploaded(api: &SiteApi, text: &Text, row: &Value) -> Result<bool> {
    if let Some(known) = row["uploaded"].as_bool() {
        return Ok(known);
    }
    let listed = api.get(PACKAGES).map_err(|e| failure(text, &e))?;
    Ok(rows(&listed, "packages").any(|r| {
        r["kind"] == "plugin"
            && r["status"] == "active"
            && r["id"]
                .as_str()
                .and_then(|id| id.split_once('/'))
                .map(|(_, n)| n)
                == row["name"].as_str()
    }))
}

/// Says what `id`'s code can do, in the background too, and asks.
///
/// # Errors
/// There is no one to ask and no `--yes`.
pub(super) fn question(
    text: &Text,
    id: &str,
    part: &Background,
    ask: Ask,
    out: &mut dyn Write,
) -> Result<bool> {
    say(
        out,
        text,
        key!("cli.package.code.warning"),
        &[("id", printable(id))],
    );
    part.say(text, id, out);
    if ask.yes {
        return Ok(true);
    }
    if ask.input.is_none() {
        let k = key!("cli.package.code.need_yes");
        return Err(Failure::new(Code::SiteApi, text, k, &[]));
    }
    let yes = confirmed(text, key!("cli.package.code.ask"), ask.input, out)?;
    if !yes {
        say(out, text, key!("cli.package.update.declined"), &[]);
    }
    Ok(yes)
}

fn rows<'a>(v: &'a Value, list: &str) -> impl Iterator<Item = &'a Value> {
    v.get(list).and_then(Value::as_array).into_iter().flatten()
}
