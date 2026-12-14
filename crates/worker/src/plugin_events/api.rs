//! Answers one API call from a server part (docs/architecture/plugin-server.md, "API v1"). The
//! handle is bound to one plugin, so the caller is known; every check is made here, in the blog
//! Worker, never trusted from the plugin Worker: the `op`, the permission, the allowances, sizes.

use std::cell::Cell;

use plumblog_model::plugin_server::{
    ApiError, ApiErrorCode, ApiRequest, ApiResponse, MAX_CALLS_PER_EVENT, MAX_LOG_CODE,
    MAX_LOG_DETAIL, MAX_LOGS_PER_EVENT, MAX_RESULT_BYTES, ServerPermission,
};
use plumblog_syslog::Scope;
use worker::console_error;

use super::log;
use super::store::{self, Put, page_len};
use crate::d1::D1Store;
use crate::pages::PostUrls;

/// Who is calling, and what it may do, for one event.
pub struct Grant {
    pub plugin: String,
    pub event: &'static str,
    pub permissions: Vec<ServerPermission>,
    /// During `uninstall` only `log` is answered.
    pub uninstalling: bool,
    /// Calls this event may make: `MAX_CALLS_PER_EVENT`, or fewer when the invocation's
    /// subrequest budget has less left (each call is counted as two D1 calls).
    pub max_calls: u32,
}

/// Calls and log lines used so far in this event.
#[derive(Default)]
pub struct Used {
    pub calls: Cell<u32>,
    pub logs: Cell<u32>,
}

fn refuse(code: ApiErrorCode) -> ApiResponse {
    ApiResponse::Error(ApiError { code, detail: None })
}

fn refuse_with(code: ApiErrorCode, detail: &str) -> ApiResponse {
    ApiResponse::Error(ApiError {
        code,
        detail: Some(detail.to_owned()),
    })
}

/// Storage failed: logged for the next agent; the plugin is told to try a later event.
fn unavailable(op: &str, e: &plumblog_model::Error) -> ApiResponse {
    console_error!(
        "plugin.api op={op} failed: {} {}",
        e.code.as_str(),
        e.detail
    );
    refuse(ApiErrorCode::Unavailable)
}

/// A cursor `a.b` of two integers, as `next` writes it.
fn cursor(c: Option<&str>) -> Result<Option<(i64, i64)>, ApiResponse> {
    let Some(c) = c else { return Ok(None) };
    let bad = || refuse_with(ApiErrorCode::BadRequest, "cursor");
    let (a, b) = c.split_once('.').ok_or_else(bad)?;
    Ok(Some((
        a.parse().map_err(|_| bad())?,
        b.parse().map_err(|_| bad())?,
    )))
}

fn page(limit: Option<u32>) -> Result<u32, ApiResponse> {
    match limit {
        Some(0) => Err(refuse_with(ApiErrorCode::BadRequest, "limit")),
        Some(n) if n > plumblog_model::plugin_server::MAX_PAGE => {
            Err(refuse_with(ApiErrorCode::BadRequest, "limit"))
        }
        n => Ok(page_len(n)),
    }
}

/// A plugin's own log code: `[a-z0-9._-]`, 1 to `MAX_LOG_CODE` long.
fn code_ok(code: &str) -> bool {
    (1..=MAX_LOG_CODE).contains(&code.len())
        && code
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-_".contains(&b))
}

/// The answer to `raw` (the request as JSON) from the plugin `g`, at `now`.
pub async fn answer(
    store: &D1Store,
    scope: &Scope,
    urls: &PostUrls,
    g: &Grant,
    used: &Used,
    raw: serde_json::Value,
    now: i64,
) -> ApiResponse {
    let req = match super::request::parse(raw) {
        Ok(r) => r,
        Err(code) => return refuse(code),
    };
    if g.uninstalling && !matches!(req, ApiRequest::Log { .. }) {
        return refuse(ApiErrorCode::PermissionDenied);
    }
    used.calls.set(used.calls.get() + 1);
    if used.calls.get() > g.max_calls.min(MAX_CALLS_PER_EVENT) {
        return refuse(ApiErrorCode::OverBudget);
    }
    if let Some(p) = req.needs()
        && !g.permissions.contains(&p)
    {
        return refuse(ApiErrorCode::PermissionDenied);
    }
    match req {
        ApiRequest::PostsList {
            cursor: c,
            limit,
            updated_since,
        } => posts_list(store, urls, c.as_deref(), limit, updated_since).await,
        ApiRequest::PostsGet { id } => match store::get_post(store, urls, id).await {
            Ok(Some(post)) => ApiResponse::Post(post),
            Ok(None) => refuse(ApiErrorCode::NotFound),
            Err(e) => unavailable("posts.get", &e),
        },
        ApiRequest::CommentsList {
            post_id,
            cursor: c,
            limit,
        } => comments_list(store, post_id, c.as_deref(), limit).await,
        ApiRequest::ResultsPut { key, value } => {
            let json = value.to_string();
            if json.len() > MAX_RESULT_BYTES {
                return refuse(ApiErrorCode::TooLarge);
            }
            let key = String::from(key);
            match store::put_result(store, &g.plugin, &key, &json, now).await {
                Ok(Put::Written | Put::Unchanged) => ApiResponse::Done,
                Ok(Put::Full) => refuse_with(ApiErrorCode::TooLarge, "rows"),
                Err(e) => unavailable("results.put", &e),
            }
        }
        ApiRequest::ResultsDelete { key } => {
            match store::delete_results(store, &g.plugin, Some(&String::from(key))).await {
                Ok(()) => ApiResponse::Done,
                Err(e) => unavailable("results.delete", &e),
            }
        }
        ApiRequest::Log {
            level,
            code,
            detail,
        } => log_line(store, scope, g, used, level, &code, detail.as_deref()).await,
    }
}

async fn posts_list(
    store: &D1Store,
    urls: &PostUrls,
    c: Option<&str>,
    limit: Option<u32>,
    since: Option<i64>,
) -> ApiResponse {
    let (after, n) = match (cursor(c), page(limit)) {
        (Ok(a), Ok(n)) => (a, n),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    match store::list_posts(store, urls, after, since, n).await {
        Ok(mut posts) => {
            let next = (posts.len() > n as usize).then(|| {
                posts.truncate(n as usize);
                posts
                    .last()
                    .map(|p| format!("{}.{}", p.updated_at, p.id))
                    .unwrap_or_default()
            });
            ApiResponse::Posts { posts, next }
        }
        Err(e) => unavailable("posts.list", &e),
    }
}

async fn comments_list(
    store: &D1Store,
    post: i64,
    c: Option<&str>,
    limit: Option<u32>,
) -> ApiResponse {
    let (after, n) = match (cursor(c), page(limit)) {
        (Ok(a), Ok(n)) => (a, n),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    match store::is_published(store, post).await {
        Ok(true) => {}
        Ok(false) => return refuse(ApiErrorCode::NotFound),
        Err(e) => return unavailable("comments.list", &e),
    }
    match crate::comments::plugin_reads::list_comments(store, post, after, n).await {
        Ok(mut comments) => {
            let next = (comments.len() > n as usize).then(|| {
                comments.truncate(n as usize);
                comments
                    .last()
                    .map(|c| format!("{}.{}", c.created_at, c.id))
                    .unwrap_or_default()
            });
            ApiResponse::Comments { comments, next }
        }
        Err(e) => unavailable("comments.list", &e),
    }
}

/// One `plugin.log` line, at most `MAX_LOGS_PER_EVENT` an event: the first one over writes one
/// `plugin.over_budget` line (`allowance` `logs`), later ones nothing.
async fn log_line(
    store: &D1Store,
    scope: &Scope,
    g: &Grant,
    used: &Used,
    level: plumblog_model::plugin_server::LogLevel,
    code: &str,
    detail: Option<&str>,
) -> ApiResponse {
    if !code_ok(code) {
        return refuse_with(ApiErrorCode::BadRequest, "code");
    }
    used.logs.set(used.logs.get() + 1);
    if used.logs.get() > MAX_LOGS_PER_EVENT {
        if used.logs.get() == MAX_LOGS_PER_EVENT + 1 {
            log::over_budget(store, scope, &g.plugin, g.event, "logs").await;
        }
        return refuse(ApiErrorCode::OverBudget);
    }
    let level = match level {
        plumblog_model::plugin_server::LogLevel::Info => "info",
        plumblog_model::plugin_server::LogLevel::Warn => "warn",
        plumblog_model::plugin_server::LogLevel::Error => "error",
    };
    let detail: Option<String> = detail.map(|d| d.chars().take(MAX_LOG_DETAIL).collect());
    log::plugin_line(store, scope, &g.plugin, level, code, detail.as_deref()).await;
    ApiResponse::Done
}

/// The lines leaving parts wrote during `uninstall` in a plugin Worker deploy, which ran no
/// dispatch of the blog Worker's (`lines`: the jobs module's `logs`; `known`: the plugins
/// still present, which get no `uninstall`). Checked again here, as for `log` above.
/// Details never pass through, so anonymity mode has nothing to drop.
pub(crate) async fn deploy_lines(
    store: &D1Store,
    scope: &Scope,
    lines: &serde_json::Value,
    known: &[String],
) {
    let (kept, dropped) = kept_lines(lines, known);
    if dropped > 0 {
        let id = scope.request_id().as_str();
        console_error!("[{id}] plugin.deploy_lines: {dropped} dropped");
    }
    for (plugin, level, entry) in kept {
        log::plugin_line(store, scope, plugin, level, entry, None).await;
    }
}

/// The `(plugin, level, entry)` lines [`deploy_lines`] writes, and how many it drops: a plugin
/// still present or badly named, a bad level or code, past `MAX_LOGS_PER_EVENT` a plugin.
fn kept_lines<'a>(
    lines: &'a serde_json::Value,
    known: &[String],
) -> (Vec<(&'a str, &'a str, &'a str)>, usize) {
    let mut per: std::collections::HashMap<&str, u32> = std::collections::HashMap::new();
    let (mut kept, mut dropped) = (Vec::new(), 0);
    for l in lines.as_array().map_or(&[][..], Vec::as_slice) {
        let field = |k: &str| l.get(k).and_then(serde_json::Value::as_str).unwrap_or("");
        let (plugin, level, entry) = (field("plugin"), field("level"), field("entry"));
        // A plugin name is within `code_ok`'s alphabet.
        let leaving = code_ok(plugin) && !known.iter().any(|k| k == plugin);
        let n = per.entry(plugin).or_default();
        *n += 1;
        if leaving
            && ["info", "warn", "error"].contains(&level)
            && code_ok(entry)
            && *n <= MAX_LOGS_PER_EVENT
        {
            kept.push((plugin, level, entry));
        } else {
            dropped += 1;
        }
    }
    (kept, dropped)
}

#[cfg(test)]
mod tests {
    use super::{code_ok, cursor, kept_lines, page};

    #[test]
    fn cursors_limits_and_codes() {
        assert_eq!(cursor(Some("12.3")).ok(), Some(Some((12, 3))));
        assert!(cursor(Some("12")).is_err() && cursor(Some("a.b")).is_err());
        assert_eq!(cursor(None).ok(), Some(None));
        assert!(page(Some(0)).is_err() && page(Some(51)).is_err());
        assert_eq!(page(None).ok(), Some(50));
        assert!(code_ok("feed.down_2") && !code_ok("Feed") && !code_ok(""));
        assert!(!code_ok(&"a".repeat(65)));
    }

    #[test]
    fn deploy_lines_keep_ten_a_plugin_and_drop_bad_ones() {
        let line =
            |p: &str, l: &str, e: &str| serde_json::json!({"plugin": p, "level": l, "entry": e});
        let mut all: Vec<_> = (0..11)
            .map(|i| line("gone", "warn", &format!("n.{i}")))
            .collect();
        all.push(line("other", "info", "ok"));
        all.push(line("still", "info", "present"));
        all.push(line("Bad Name", "info", "x"));
        all.push(line("other", "shout", "x"));
        all.push(line("other", "info", "Bad code!"));
        let known = vec!["still".to_owned()];
        let lines = serde_json::Value::Array(all);
        let (kept, dropped) = kept_lines(&lines, &known);
        let gone = kept.iter().filter(|k| k.0 == "gone").count();
        assert_eq!(gone, 10, "the 11th of one plugin is dropped");
        assert_eq!(
            kept.iter().filter(|k| k.0 != "gone").collect::<Vec<_>>(),
            vec![&("other", "info", "ok")]
        );
        assert_eq!(dropped, 1 + 4);
        assert_eq!(kept_lines(&serde_json::Value::Null, &known), (vec![], 0));
    }
}
