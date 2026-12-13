//! The System log lines of server parts (docs/architecture/plugin-server.md, "Budgets and the
//! System log"). The subject is always the plugin's name. Fields are `reason`, `entry` and
//! `allowance`, never `code`: the log's redactor masks a field of that name.

use plumblog_syslog::{EventKind, Scope};
use worker::console_error;

use crate::d1::D1Store;

/// Why the plugin Worker could not be asked (`plugin.unavailable`'s `reason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// No answer within `EVENT_TIMEOUT_MS`.
    Timeout,
    /// The call threw: the plugin Worker is down or refused.
    Down,
}

impl Unavailable {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::Down => "down",
        }
    }
}

fn at() -> u64 {
    worker::Date::now().as_millis()
}

async fn write(store: &D1Store, event: plumblog_syslog::Event) {
    plumblog_syslog::record(store, event, |m| console_error!("{m}")).await;
}

pub async fn unavailable(
    store: &D1Store,
    scope: &Scope,
    plugin: &str,
    event: &str,
    why: Unavailable,
) {
    let e = scope
        .event(EventKind::PluginUnavailable, at())
        .subject(plugin)
        .field("event", event)
        .field("reason", why.as_str());
    write(store, e).await;
}

pub async fn event_failed(store: &D1Store, scope: &Scope, plugin: &str, event: &str, code: &str) {
    let e = scope
        .event(EventKind::PluginEventFailed, at())
        .subject(plugin)
        .field("event", event)
        .field("reason", code);
    write(store, e).await;
}

pub async fn over_budget(
    store: &D1Store,
    scope: &Scope,
    plugin: &str,
    event: &str,
    allowance: &str,
) {
    let e = scope
        .event(EventKind::PluginOverBudget, at())
        .subject(plugin)
        .field("event", event)
        .field("allowance", allowance);
    write(store, e).await;
}

/// A line the plugin wrote with `log`. Anonymity mode drops `detail` inside the insert.
pub async fn plugin_line(
    store: &D1Store,
    scope: &Scope,
    plugin: &str,
    level: &str,
    entry: &str,
    detail: Option<&str>,
) {
    let mut e = scope
        .event(EventKind::PluginLog, at())
        .subject(plugin)
        .field("level", level)
        .field("entry", entry);
    if let Some(d) = detail {
        e = e.field("detail", d);
    }
    write(store, e).await;
}

pub async fn install_failed(
    store: &D1Store,
    scope: &Scope,
    plugin: &str,
    version: &str,
    code: &str,
    failures: u32,
) {
    let e = scope
        .event(EventKind::PluginInstallFailed, at())
        .subject(plugin)
        .field("version", version)
        .field("reason", code)
        .field("failures", &failures.to_string());
    write(store, e).await;
}

/// `plugin.changed` for an install that worked after failing, or an uninstall
/// (`action` `installed`, `uninstalled`, or `forgotten`: data dropped without an answer to `uninstall`), by `actor` (`None`: the cron).
pub async fn changed(store: &D1Store, scope: &Scope, plugin: &str, action: &str, version: &str) {
    let e = scope
        .event(EventKind::PluginChanged, at())
        .subject(plugin)
        .field("action", action)
        .field("version", version);
    write(store, e).await;
}
