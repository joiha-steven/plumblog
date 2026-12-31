//! `/api/v1`: the content API for the admin, the CLI and AI clients (docs/ARCHITECTURE.md,
//! AI surface). Routes come from [`plumblog_model::api::ROUTES`]: this module finds the
//! route, checks its access and input against the table, then calls the handler. Session
//! cookie or API token alike, except routes marked `session_only` (user admin).

mod backup;
// The file lives with the rest of the comment code (`comments/`); declared here so its private
// helpers (`super::`) resolve as before.
#[path = "../../comments/api.rs"]
mod comments;
mod export;
mod folder_redirects;
mod icons;
mod input;
mod lang_guard;
mod log;
mod mail_settings;
mod media;
mod media_uncleaned;
pub(crate) mod media_upload;
mod option_carry;
mod package_remove;
mod package_smoke;
pub(crate) mod package_update;
mod package_use;
mod packages;
mod plugin_deploy;
mod plugin_parts;
pub(crate) mod post_body;
mod posts;
mod redirects;
mod settings;
mod stats;
mod tag_update;
mod taxonomy;
mod theme_list;
pub(crate) mod update;
mod update_turnstile;
mod users;
#[cfg(test)]
mod version_moves;
mod webhooks;

use plumblog_auth::json;
use plumblog_model::api::{self, Access, Body, Field, Method as M, ROUTES, Route, RouteId};
use plumblog_model::{Error, ErrorCode, Result, Role, TokenScope};
use plumblog_store::{Counted, DayCap, LogStore, OptionOwner, WriteSlot};
use plumblog_syslog::EventKind;
use worker::Method;

use super::body::{Out, object, quote};
use super::{Ctx, Principal, Reply};
use crate::limits;
pub(crate) use input::invalid;
pub use input::{Input, Nullable, write_json};

pub const PREFIX: &str = "/api/v1/";

fn method(m: &Method) -> Option<M> {
    match m {
        Method::Get => Some(M::Get),
        Method::Post => Some(M::Post),
        Method::Put => Some(M::Put),
        Method::Patch => Some(M::Patch),
        Method::Delete => Some(M::Delete),
        _ => None,
    }
}

/// `POST /api/v1/media?scrubbed=true`: the same checks as [`dispatch`], then the body, as a stream
/// the Worker never reads, to [`media::upload_scrubbed`].
///
/// # Errors
/// As [`dispatch`], and what `upload_scrubbed` refuses.
pub async fn dispatch_scrubbed(
    ctx: &Ctx,
    p: &Principal,
    path: &str,
    query: &[(String, String)],
    stream: worker::web_sys::ReadableStream,
    len: usize,
) -> Result<Reply> {
    let not_found = || Error::new(ErrorCode::RouteNotFound, format!("no route POST {path}"));
    let (route, path_values) = api::find(api::Method::Post, path).map_err(|_| not_found())?;
    if route.id != RouteId::MediaUpload {
        return Err(not_found());
    }
    access(p, route)?;
    let input = Input::parse(route, &path_values, query, &[])?;
    media::upload_scrubbed(ctx, p, &input, stream, len).await
}

/// A route whose body is a stream the Worker never reads (`PUT
/// /api/v1/media/uploads/{id}/parts/{n}`, `POST /api/v1/packages/zip`): the same checks as
/// [`dispatch`], then the stream to [`media_upload::part`] or [`packages::zip`].
///
/// # Errors
/// As [`dispatch`], and what those refuse.
pub async fn dispatch_part(
    ctx: &Ctx,
    p: &Principal,
    (m, path): (&Method, &str),
    stream: worker::web_sys::ReadableStream,
    len: usize,
) -> Result<Reply> {
    let not_found = || Error::new(ErrorCode::RouteNotFound, format!("no route {m:?} {path}"));
    let (route, path_values) = method(m)
        .and_then(|m| api::find(m, path).ok())
        .ok_or_else(not_found)?;
    access(p, route)?;
    match route.id {
        RouteId::MediaUploadPart => {
            let input = Input::parse(route, &path_values, &[], &[])?;
            media_upload::part(ctx, p, &input, stream, len).await
        }
        RouteId::PackageZipInstall => packages::zip(ctx, p, stream).await,
        _ => Err(not_found()),
    }
}

/// Whether this request's body is a stream the Worker never reads: a part of an upload in parts
/// (to R2), or a package zip (to the packages module).
pub fn part_body(m: &Method, path: &str) -> bool {
    method(m)
        .and_then(|m| api::find(m, path).ok())
        .is_some_and(|(r, _)| matches!(r.body, Body::Part | Body::Stream))
}

/// The body cap for this request: its route's, else the default.
pub fn max_body(m: &Method, path: &str) -> usize {
    method(m)
        .and_then(|m| api::find(m, path).ok())
        .map_or(api::MAX_BODY, |(r, _)| r.max_body)
}

/// Whether this request's body is raw bytes (a media upload): the gate then checks only its
/// declared length, and reads it after [`check_access`], so an anonymous or read-only caller
/// never makes the Worker take in 20 MiB.
pub fn raw_body(m: &Method, path: &str) -> bool {
    method(m)
        .and_then(|m| api::find(m, path).ok())
        .is_some_and(|(r, _)| r.body != Body::Json)
}

pub(super) fn access(p: &Principal, route: &Route) -> Result<()> {
    match route.access {
        Access::Read => p.require_read()?,
        Access::Require(perm) => p.require(perm)?,
    };
    if route.session_only {
        p.session_user()?;
    }
    Ok(())
}

/// The access check of the route this request names, if any (`dispatch` repeats it).
///
/// # Errors
///
/// `Unauthenticated` or `Forbidden`.
pub fn check_access(p: &Principal, m: &Method, path: &str) -> Result<()> {
    match method(m).and_then(|m| api::find(m, path).ok()) {
        Some((route, _)) => access(p, route),
        None => Ok(()),
    }
}

/// What must hold before a raw body is read: the route's access and, for a media item's new
/// size, ownership of the item (one D1 read), so a caller refused either way never makes the
/// Worker take the body in. `dispatch` repeats both.
///
/// # Errors
///
/// `Unauthenticated`, `Forbidden`, or `NotFound` for an unknown item or a path id that is not
/// one.
pub async fn check_before_body(
    ctx: &Ctx,
    p: &Principal,
    m: &Method,
    path: &str,
    content_type: Option<&str>,
) -> Result<()> {
    check_access(p, m, path)?;
    // A raw body is a write: its limit is checked here, so a refused upload is never read
    // (`dispatch` skips raw routes for that reason).
    if let Some((route, _)) = method(m).and_then(|m| api::find(m, path).ok())
        && is_write(route)
        && route.body != Body::Json
    {
        write_limit(ctx, p).await?;
    }
    // An icon is a PNG whatever its bytes say: refuse another declared type unread.
    if method(m)
        .and_then(|m| api::find(m, path).ok())
        .is_some_and(|(r, _)| r.id == RouteId::SiteIconPut)
    {
        icons::content_type(content_type)?;
    }
    if let Some(id) = owned_before_body(m, path)? {
        media::owned(ctx, p, plumblog_model::MediaId(id)).await?;
    }
    Ok(())
}

/// The media item a raw body would be added to (a new size), whose ownership is checked
/// before the body is read; `NotFound` when its path id is not one, so that body is not read.
fn owned_before_body(m: &Method, path: &str) -> Result<Option<i64>> {
    match method(m).and_then(|m| api::find(m, path).ok()) {
        Some((route, values)) if route.id == RouteId::MediaVariant => values
            .iter()
            .find(|(k, _)| *k == "id")
            .map(|(k, v)| input::path_id(k, v))
            .transpose(),
        _ => Ok(None),
    }
}

/// Anything but a read: every method but GET changes something.
fn is_write(route: &Route) -> bool {
    route.method != M::Get
}

/// The write limits of this caller's user, shared by all its tokens and, for a non-owner, its
/// sessions (tokens cost nothing to mint, #235); the owner's browser session counts its minute on its own
/// row (`write:user:<id>:session`) with no day cap, so a token can't block the owner's saves. Per minute (`RateLimit::write`, the plan's row): the binding first (free, and it
/// refuses on a paid plan and locally), then a D1 count per UTC minute
/// (`LogStore::count_write`), since the binding never refuses on the Free plan (issue #197).
/// Per day: the D1 rows its writes wrote today stay under the setting `write_daily_rows`; a
/// write reserves `api::WRITE_ROWS_ESTIMATE` rows in the same statement, traded for its real
/// rows after it ([`settle_writes`]); the owner's own session is not capped by the day (a long
/// day of autosaves may pass it). A D1 error allows the write, as a missing binding does: a
/// broken counter must not stop every write; a refusal D1 made stays one. A refusal is logged to the system log at most once a
/// minute per caller ([`log_refusal`]), so a client hammering past a limit does not turn each
/// refusal into a log row. Also counts the session-only auth writes (`api::counted_auth_write`).
///
/// # Errors
///
/// `RateLimited` over the minute's limit, `DailyWriteLimit` over the day's (with `resets_at`
/// only: the cap is not read again for the body); `Unauthenticated` for an anonymous caller
/// (never reached: access is checked first).
pub(super) async fn write_limit(ctx: &Ctx, p: &Principal) -> Result<()> {
    let key = caller_key(p)?;
    let rid = ctx.request_id.as_str();
    let plan = ctx.plan().await;
    let write = api::RateLimit::write(plan);
    let by = if limits::allows(&ctx.env, write, &key, rid).await {
        counted(ctx, p, &key, rid, plan).await
    } else {
        Counted::Minute
    };
    match by {
        Counted::Allowed => Ok(()),
        Counted::Minute => {
            worker::console_log!("[{rid}] api.rate_limited {key}");
            log_refusal(ctx, p, ErrorCode::RateLimited, write.binding).await;
            Err(Error::new(
                ErrorCode::RateLimited,
                format!("{key}: over {} writes in {} s", write.limit, write.period),
            ))
        }
        Counted::Day => {
            let day = ctx.now.div_euclid(DAY_MS);
            worker::console_log!("[{rid}] api.daily_write_limit {key}");
            log_refusal(
                ctx,
                p,
                ErrorCode::DailyWriteLimit,
                api::WRITE_DAILY_ROWS_SETTING,
            )
            .await;
            let limit = daily_rows_setting(plan);
            Err(Error::new(
                ErrorCode::DailyWriteLimit,
                format!(
                    "{key}: its writes reached today's D1 row budget (setting {})",
                    limit.key
                ),
            )
            .with_number("resets_at", (day + 1).saturating_mul(DAY_MS)))
        }
    }
}

/// The read limit of an API token (REST `GET` and MCP read tools, which run through the same
/// dispatch): the plan's write numbers (`RateLimit::write`) on their own key per user
/// (`limits::read_key`), so all of a user's tokens share one count. Sessions are not limited
/// here: the admin loads many lists at once and a session is not a standing credential. The
/// rate limit binding alone counts (D1 would cost a row written per read), so, like search, it
/// does not refuse on the Free plan (#197) and a missing binding allows. Refusal: 429
/// `api.rate_limited`, logged at most once a minute per caller ([`log_refusal`]).
///
/// # Errors
///
/// `RateLimited` over the minute's limit.
pub(crate) async fn read_limit(ctx: &Ctx, p: &Principal) -> Result<()> {
    let Principal::Token { user, .. } = p else {
        return Ok(());
    };
    let key = limits::read_key(user.id.0);
    let rid = ctx.request_id.as_str();
    let read = api::RateLimit::write(ctx.plan().await);
    if limits::allows(&ctx.env, read, &key, rid).await {
        return Ok(());
    }
    worker::console_log!("[{rid}] api.rate_limited {key}");
    log_refusal(ctx, p, ErrorCode::RateLimited, "reads").await;
    Err(Error::new(
        ErrorCode::RateLimited,
        format!("{key}: over {} reads in {} s", read.limit, read.period),
    ))
}

/// One UTC day, the period of the daily write budget.
const DAY_MS: i64 = 86_400_000;

/// The `write_daily_rows` declaration with `plan`'s default and range.
fn daily_rows_setting(plan: plumblog_model::plan::Plan) -> api::IntSetting {
    api::INT_SETTINGS
        .iter()
        .find(|s| s.key == api::WRITE_DAILY_ROWS_SETTING)
        .copied()
        .unwrap_or(api::IntSetting {
            key: api::WRITE_DAILY_ROWS_SETTING,
            min: 0,
            max: i64::MAX,
            default: plan.limits().write_daily_rows,
        })
        .for_plan(plan)
}

/// Whether the owner's own signed-in session writes: not capped by the day.
fn day_exempt(p: &Principal) -> bool {
    matches!(p, Principal::Session { user, .. } if user.role == Role::Owner)
}

/// What the D1 counter says of this write (see [`write_limit`]); `Allowed` on a D1 error. An
/// allowed write under the day cap reserved its estimate and is noted in `ctx`, so
/// [`settle_writes`] trades that for its rows.
async fn counted(
    ctx: &Ctx,
    p: &Principal,
    key: &str,
    rid: &str,
    plan: plumblog_model::plan::Plan,
) -> Counted {
    let write = api::RateLimit::write(plan);
    let day = ctx.now.div_euclid(DAY_MS);
    let exempt = day_exempt(p);
    let slot = WriteSlot {
        key,
        minute: ctx.now.div_euclid(i64::from(write.period) * 1000),
        minute_limit: write.limit,
        day,
        day_cap: if exempt {
            DayCap::None
        } else {
            DayCap::Setting(daily_rows_setting(plan))
        },
        reserve: api::WRITE_ROWS_ESTIMATE,
    };
    // A failed count reserved nothing, so settle adds all of the write's rows.
    let (by, reserved) = match ctx.store.count_write(&slot).await {
        Ok(by) => (by, slot.reserve),
        Err(e) => {
            worker::console_error!("[{rid}] write count for {key} failed, allowing: {e}");
            (Counted::Allowed, 0)
        }
    };
    if by == Counted::Allowed && !exempt {
        ctx.write_day.replace(Some((key.to_owned(), day, reserved)));
    }
    by
}

/// Runs `answer`, then [`settle_writes`].
pub async fn settled<T>(ctx: &Ctx, answer: impl Future<Output = T>) -> T {
    let out = answer.await;
    settle_writes(ctx).await;
    out
}

/// After a capped write: trades its reservation (`api::WRITE_ROWS_ESTIMATE`, or 0 when the
/// count failed) for every D1 row
/// this request wrote (D1's own `rows_written` of each statement, the counter's included), plus
/// the one this adds, in the caller's day. Runs once per request, whatever it answered: a write
/// that failed half-way still spent its rows. A D1 error is logged; the reservation then stays
/// in place of the rows.
async fn settle_writes(ctx: &Ctx) {
    let Some((key, day, reserved)) = ctx.write_day.take() else {
        return;
    };
    let rows = i64::try_from(ctx.store.rows_written())
        .unwrap_or(i64::MAX)
        .saturating_add(1);
    #[cfg(feature = "contract-tests")]
    worker::console_log!("write_rows {key} day={day} rows={rows}");
    let more = rows.saturating_sub(reserved);
    if let Err(e) = ctx.store.add_day_rows(&key, day, more).await {
        worker::console_error!(
            "[{}] adding {rows} written rows to {key}'s day failed, not counted (its {reserved}-row \
             reservation stays): {e}",
            ctx.request_id.as_str()
        );
    }
}

/// The limit key of a caller: its user's, whatever token or session it writes with, except
/// the owner's own signed-in session, which counts its minute on a row of its own (never
/// day-capped), so the owner's tokens at the limit (an agent, an import) never block the editor.
fn caller_key(p: &Principal) -> Result<String> {
    let user = p
        .caller()
        .ok_or_else(|| Error::new(ErrorCode::Unauthenticated, "no valid session"))?;
    let key = limits::write_key(user.id.0);
    Ok(if day_exempt(p) {
        format!("{key}:session")
    } else {
        key
    })
}

/// One `api.limit_refused` system log entry for a refusal with `code`, at most once a minute
/// per caller, whatever the code: a client retrying past a limit (an encoder backfilling
/// hundreds of sizes after the daily cap) must not turn each refusal into a log row. The
/// minute is claimed in D1 (`LogStore::claim_log_minute`, an `INSERT OR IGNORE` that writes
/// nothing for a minute already claimed), not with a rate limiting binding, which does not
/// refuse on the Free plan (issue #197). The Worker log has every refusal.
pub(super) async fn log_refusal(ctx: &Ctx, p: &Principal, code: ErrorCode, limit: &str) {
    let rid = ctx.request_id.as_str();
    let Ok(key) = caller_key(p) else {
        return;
    };
    let minute = ctx.now.div_euclid(60_000);
    let claimed = match ctx.store.claim_log_minute(&key, minute).await {
        Ok(c) => c,
        Err(e) => {
            worker::console_error!("[{rid}] refusal log claim for {key}: {e}; not logged");
            false
        }
    };
    if claimed {
        ctx.syslog(
            p.event(ctx, EventKind::LimitRefused)
                .error(code)
                .field("limit", limit),
        )
        .await;
    }
}

/// A content write in the system log: who, how (session or token), what.
async fn changed(ctx: &Ctx, p: &Principal, action: &str, subject: &str) {
    ctx.syslog(
        p.event(ctx, EventKind::ContentChanged)
            .subject(subject)
            .field("action", action),
    )
    .await;
}

/// JSON text from storage as a value to write: `null` (logged) when it is not one JSON value,
/// so a bad row cannot break the response around it.
fn stored_json(ctx: &Ctx, what: &str, text: &str) -> Out {
    let wrapped = format!("{{\"v\":{text}}}");
    match json::parse_document(wrapped.as_bytes(), usize::MAX) {
        Ok(members) if members.len() == 1 => Out::Raw(text.to_owned()),
        _ => {
            worker::console_error!(
                "[{}] {what}: stored value is not JSON",
                ctx.request_id.as_str()
            );
            Out::Null
        }
    }
}

/// Finds the route, checks access then the write limit, and parses the input.
async fn route_input(
    ctx: &Ctx,
    p: &Principal,
    m: &Method,
    path: &str,
    query: &[(String, String)],
    body: &[u8],
) -> Result<(&'static api::Route, Input)> {
    let not_found = || no_route(m, path);
    let (route, path_values) = method(m)
        .ok_or_else(not_found)
        .and_then(|m| api::find(m, path).map_err(|_| not_found()))?;
    // Access first: an anonymous or read-only caller learns nothing from input checks.
    access(p, route)?;
    // Before input checks and side effects; raw bodies were limited in `check_before_body`.
    if is_write(route) && route.body == Body::Json {
        write_limit(ctx, p).await?;
    } else if !is_write(route) {
        read_limit(ctx, p).await?;
    }
    Ok((route, Input::parse(route, &path_values, query, body)?))
}

/// Finds the route, checks access then input, and runs the handler.
///
/// # Errors
///
/// `RouteNotFound` for a path or method outside the table; the access and input errors of
/// [`Input`]; whatever the handler returns.
pub async fn dispatch(
    ctx: &Ctx,
    p: &Principal,
    m: &Method,
    path: &str,
    query: &[(String, String)],
    body: Vec<u8>,
) -> Result<Reply> {
    let (route, input) = route_input(ctx, p, m, path, query, &body).await?;
    match route.id {
        RouteId::Reference => Ok(Reply::json(200, reference())),
        RouteId::Me => me(p),
        RouteId::PostList => posts::list(ctx, &input).await,
        RouteId::PostGet => posts::get(ctx, &input).await,
        RouteId::PostCreate => posts::create(ctx, p, &input).await,
        RouteId::PostUpdate => posts::update(ctx, p, &input).await,
        RouteId::PostTrash => posts::trash(ctx, p, &input, true).await,
        RouteId::PostRestore => posts::trash(ctx, p, &input, false).await,
        RouteId::PostDelete => posts::delete(ctx, p, &input).await,
        RouteId::TagList => taxonomy::tag_list(ctx, &input).await,
        RouteId::TagTop => taxonomy::tag_top(ctx).await,
        RouteId::TagSections => taxonomy::section_list(ctx).await,
        RouteId::TagSectionsSet => taxonomy::section_set(ctx, p, &input).await,
        RouteId::TagGet => taxonomy::tag_get(ctx, &input).await,
        RouteId::TagCreate => taxonomy::tag_create(ctx, p, &input).await,
        RouteId::TagUpdate => tag_update::tag_update(ctx, p, &input).await,
        RouteId::TagDelete => taxonomy::tag_delete(ctx, p, &input).await,
        RouteId::TagUsage => taxonomy::tag_usage(ctx, &input).await,
        RouteId::TagMerge => taxonomy::tag_merge(ctx, p, &input).await,
        RouteId::SeriesList => taxonomy::series_list(ctx, &input).await,
        RouteId::SeriesGet => taxonomy::series_get(ctx, &input).await,
        RouteId::SeriesCreate => taxonomy::series_create(ctx, p, &input).await,
        RouteId::SeriesUpdate => taxonomy::series_update(ctx, p, &input).await,
        RouteId::SeriesDelete => taxonomy::series_delete(ctx, p, &input).await,
        RouteId::SeriesUsage => taxonomy::series_usage(ctx, &input).await,
        RouteId::SeriesMerge => taxonomy::series_merge(ctx, p, &input).await,
        RouteId::MediaList => media::list(ctx, &input).await,
        RouteId::MediaGet => media::get(ctx, &input).await,
        RouteId::MediaUsage => media::usage(ctx).await,
        RouteId::MediaUpload => media::upload(ctx, p, &input, body).await,
        RouteId::MediaUploadStart
        | RouteId::MediaUploadGet
        | RouteId::MediaUploadPart
        | RouteId::MediaUploadComplete
        | RouteId::MediaUploadAbort => media_upload::route(ctx, p, route.id, &input).await,
        RouteId::MediaUpdate => media::update(ctx, p, &input).await,
        RouteId::MediaDelete => media::delete(ctx, p, &input).await,
        RouteId::MediaOriginal => media::original(ctx, &input).await,
        RouteId::MediaVariant => media::add_variant(ctx, p, &input, body).await,
        RouteId::MediaUncleaned => media_uncleaned::count(ctx).await,
        rest => dispatch_admin(ctx, p, rest, &input, body).await,
    }
}

/// The routes of [`dispatch`] from comments on: moderation, webhooks, users, the log, stats,
/// redirects, settings, themes, plugins, packages and updates (a function of its own, which
/// clippy bounds at 100 lines).
async fn dispatch_admin(
    ctx: &Ctx,
    p: &Principal,
    id: RouteId,
    input: &Input,
    body: Vec<u8>,
) -> Result<Reply> {
    let (theme, plugin) = (OptionOwner::Theme, OptionOwner::Plugin);
    match id {
        RouteId::CommentList => export::comments(ctx, input).await,
        RouteId::CommentQueue => comments::queue(ctx, input).await,
        RouteId::CommentCounts => comments::counts(ctx).await,
        RouteId::CommentReply => comments::reply(ctx, p, input).await,
        RouteId::CommentSetup => comments::setup(ctx, p, input).await,
        RouteId::CommenterShow => comments::commenter(ctx, p, input).await,
        RouteId::CommenterSetStatus => comments::set_commenter(ctx, p, input).await,
        RouteId::CommentModerate => comments::set_status(ctx, p, input).await,
        RouteId::CommentDelete => comments::delete(ctx, p, input).await,
        RouteId::WebhookList => webhooks::list(ctx).await,
        RouteId::WebhookCreate => webhooks::create(ctx, p, input).await,
        RouteId::WebhookUpdate => webhooks::update(ctx, p, input).await,
        RouteId::WebhookDelete => webhooks::delete(ctx, p, input).await,
        RouteId::WebhookRotateSecret => webhooks::rotate(ctx, p, input).await,
        RouteId::UserList => export::users(ctx, input).await,
        RouteId::LogList => log::list(ctx, input).await,
        RouteId::StatsGet => stats::get(ctx, input).await,
        RouteId::StatsPost => stats::post(ctx, input).await,
        RouteId::UserRole => users::set_role(ctx, p, input).await,
        RouteId::UserDisabled => users::set_disabled(ctx, p, input).await,
        RouteId::UserDelete => users::delete(ctx, p, input).await,
        RouteId::InviteList => users::invite_list(ctx).await,
        RouteId::InviteCreate => users::invite_create(ctx, p, input).await,
        RouteId::InviteRevoke => users::invite_revoke(ctx, p, input).await,
        RouteId::RedirectList => redirects::redirects(ctx, input).await,
        RouteId::RedirectPut => redirects::redirect_put(ctx, p, input).await,
        RouteId::RedirectDelete => redirects::redirect_delete(ctx, p, input).await,
        RouteId::SettingList => settings::list(ctx, p).await,
        RouteId::SettingPut => settings::put(ctx, p, input).await,
        RouteId::SettingDelete => settings::delete(ctx, p, input).await,
        RouteId::SiteIcons => icons::status(ctx, p).await,
        RouteId::SiteIconPut => icons::put(ctx, p, input, body).await,
        RouteId::TimezoneList => settings::timezones(input),
        RouteId::ThemeList => theme_list::themes(ctx, input).await,
        RouteId::ThemeDeclarations => settings::declarations(ctx, p, theme, input).await,
        RouteId::ThemeOptions => settings::options(ctx, p, theme, input).await,
        RouteId::ThemeOptionPut => settings::option_put(ctx, p, theme, input).await,
        RouteId::ThemeOptionsDelete => settings::options_delete(ctx, p, theme, input).await,
        RouteId::PluginList => settings::plugins(ctx, input).await,
        RouteId::PluginPut => settings::plugin_put(ctx, p, input).await,
        RouteId::PluginUninstall => crate::plugin_events::uninstall(ctx, p, input).await,
        RouteId::PluginDeclarations => settings::declarations(ctx, p, plugin, input).await,
        RouteId::PluginOptions => settings::options(ctx, p, plugin, input).await,
        RouteId::PluginOptionPut => settings::option_put(ctx, p, plugin, input).await,
        RouteId::PluginOptionsDelete => settings::options_delete(ctx, p, plugin, input).await,
        id @ (RouteId::PackageList
        | RouteId::PackageBlobPut
        | RouteId::PackageThemeInstall
        | RouteId::PackageZipInstall
        | RouteId::PackageThemeActivate
        | RouteId::PackagePluginActivate
        | RouteId::PackageThemeRemove
        | RouteId::PackagePluginRemove) => packages::handle(ctx, p, id, input, body).await,
        RouteId::PackagePluginRemoveAll | RouteId::PackagePluginRemoveWithToken => {
            package_remove::remove_plugin(ctx, p, input).await
        }
        RouteId::PackageUpdateInstall => package_update::install(ctx, p, input).await,
        RouteId::PluginJobsDeploy => plugin_deploy::route(ctx, p, input).await,
        RouteId::UpdateStatus => update::handle(ctx, p, "status", input).await,
        RouteId::UpdateToken => update::handle(ctx, p, "token", input).await,
        RouteId::UpdateTokenView => update::handle(ctx, p, "token_view", input).await,
        RouteId::UpdateTurnstile => update::handle(ctx, p, "turnstile", input).await,
        RouteId::UpdateRun => update::handle(ctx, p, "run", input).await,
        RouteId::UpdateProbe => update::handle(ctx, p, "probe", input).await,
        RouteId::BackupStatus => backup::status(ctx, p).await,
        _ => Err(Error::new(ErrorCode::RouteNotFound, "not an admin route")),
    }
}

fn no_route(m: &Method, path: &str) -> Error {
    if old_clean_route(path) {
        return Error::new(
            ErrorCode::MediaCleanUpdateBlog,
            format!("{} {path}: blog media clean runs in blog now", m.as_ref()),
        );
    }
    Error::new(
        ErrorCode::RouteNotFound,
        format!("no route {} {path}", m.as_ref()),
    )
}

/// The routes `blog` before 0.1.2 called for `blog media clean` (removed with #617): answered
/// 410 `media.clean_update_blog` instead of a bare 404, so an old CLI says what to do.
fn old_clean_route(path: &str) -> bool {
    path.starts_with("/api/v1/media/clean/")
        || path
            .strip_prefix("/api/v1/media/")
            .and_then(|r| r.strip_suffix("/clean/stage"))
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
}

pub(super) fn access_text(a: Access) -> &'static str {
    match a {
        Access::Read => "read",
        Access::Require(p) => p.as_str(),
    }
}

fn field_json(f: &Field) -> String {
    object(&[
        ("name", Out::Str(f.name.to_owned())),
        ("type", Out::Str(f.ty.as_str().to_owned())),
        ("in", Out::Str(f.at.as_str().to_owned())),
        ("required", Out::Bool(f.required)),
    ])
}

fn route_json(r: &Route) -> String {
    let list = |items: Vec<String>| Out::Raw(format!("[{}]", items.join(",")));
    object(&[
        ("method", Out::Str(r.method.as_str().to_owned())),
        ("path", Out::Str(r.path.to_owned())),
        ("access", Out::Str(access_text(r.access).to_owned())),
        (
            "also",
            list(r.also.iter().map(|p| quote(p.as_str())).collect()),
        ),
        (
            "session_only_keys",
            list(r.session_only_keys.iter().map(|k| quote(k)).collect()),
        ),
        ("session_only", Out::Bool(r.session_only)),
        ("note", Out::Str(r.note.to_owned())),
        ("fields", list(r.fields.iter().map(field_json).collect())),
        (
            "max_body",
            Out::Int(i64::try_from(r.documented_max_body()).unwrap_or(i64::MAX)),
        ),
        ("body", Out::Str(r.body.as_str().to_owned())),
        (
            "variants",
            r.variants
                .map_or(Out::Null, |v| Out::Str(v.as_str().to_owned())),
        ),
        (
            "dedupe",
            r.dedupe.map_or(Out::Null, |d| {
                Out::Raw(object(&[
                    ("by", Out::Str(d.as_str().to_owned())),
                    ("field", Out::Str(d.field().to_owned())),
                    ("status", Out::Int(i64::from(d.status()))),
                ]))
            }),
        ),
        ("status", Out::Int(i64::from(r.status))),
        ("response", Out::Str(r.response.to_owned())),
    ])
}

/// `GET /api/v1/reference`: the route table as JSON.
#[must_use]
pub fn reference() -> String {
    let routes: Vec<String> = ROUTES.iter().map(route_json).collect();
    // The numbers every site shares: the free plan's range and default (a paid site takes more).
    let settings: Vec<String> = api::INT_SETTINGS
        .iter()
        .map(|s| s.for_plan(plumblog_model::plan::Plan::Free))
        .map(|s| {
            object(&[
                ("key", Out::Str(s.key.to_owned())),
                ("type", Out::Str(api::Type::Int.as_str().to_owned())),
                ("min", Out::Int(s.min)),
                ("max", Out::Int(s.max)),
                ("default", Out::Int(s.default)),
            ])
        })
        .collect();
    object(&[
        ("version", Out::Str("v1".to_owned())),
        ("max_limit", Out::Int(i64::from(api::MAX_LIMIT))),
        ("routes", Out::Raw(format!("[{}]", routes.join(",")))),
        ("settings", Out::Raw(format!("[{}]", settings.join(",")))),
    ])
}

/// `GET /api/v1/me`: the caller and what it may do right now.
fn me(p: &Principal) -> Result<Reply> {
    let user = p.require_read()?;
    let (via, scope) = match p {
        Principal::Token { scope, .. } => ("token", scope.effective(user.role)),
        _ => ("session", TokenScope::from(user.role)),
    };
    let permissions: Vec<String> = plumblog_model::Permission::ALL
        .iter()
        .filter(|perm| scope.can(**perm))
        .map(|perm| quote(perm.as_str()))
        .collect();
    let u = object(&[
        ("id", Out::Int(user.id.0)),
        ("login", Out::Str(user.login.clone())),
        ("slug", Out::Str(user.slug.clone())),
        ("display_name", Out::Str(user.display_name.clone())),
        ("role", Out::Str(user.role.as_str().to_owned())),
    ]);
    Ok(Reply::json(
        200,
        object(&[
            ("user", Out::Raw(u)),
            ("via", Out::Str(via.to_owned())),
            ("scope", Out::Str(scope.as_str().to_owned())),
            (
                "permissions",
                Out::Raw(format!("[{}]", permissions.join(","))),
            ),
        ]),
    ))
}

#[cfg(test)]
mod tests {
    use super::{no_route, owned_before_body, reference};
    use plumblog_model::ErrorCode;
    use plumblog_model::api::ROUTES;
    use worker::Method;

    /// A new size's item is known before its body is read; a path id that is not one is 404
    /// then too, never a body read first.
    #[test]
    fn owned_before_the_body() {
        let at = |m: Method, p: &str| owned_before_body(&m, p);
        assert_eq!(
            at(Method::Post, "/api/v1/media/7/variants").unwrap(),
            Some(7)
        );
        for bad in ["abc", "0", "-1", "07"] {
            let e = at(Method::Post, &format!("/api/v1/media/{bad}/variants")).unwrap_err();
            assert_eq!(e.code, ErrorCode::NotFound, "{bad}");
        }
        assert_eq!(at(Method::Post, "/api/v1/media").unwrap(), None);
        assert_eq!(at(Method::Delete, "/api/v1/media/7").unwrap(), None);
    }

    /// An old `blog media clean` gets 410 with a code that says to update `blog`; any other
    /// missing route stays a plain 404.
    #[test]
    fn old_clean_routes_say_update_blog() {
        for (m, p) in [
            (Method::Get, "/api/v1/media/clean/status"),
            (Method::Post, "/api/v1/media/clean/commit"),
            (Method::Post, "/api/v1/media/clean/discard"),
            (Method::Post, "/api/v1/media/clean/trash"),
            (Method::Post, "/api/v1/media/12/clean/stage"),
        ] {
            assert_eq!(no_route(&m, p).code, ErrorCode::MediaCleanUpdateBlog, "{p}");
        }
        for p in [
            "/api/v1/media/x/clean/stage",
            "/api/v1/media//clean/stage",
            "/api/v1/nope",
        ] {
            assert_eq!(
                no_route(&Method::Post, p).code,
                ErrorCode::RouteNotFound,
                "{p}"
            );
        }
    }

    /// The served reference lists every route of the table, and only those.
    #[test]
    fn reference_lists_every_route() {
        let r = reference();
        for route in ROUTES {
            let entry = format!(
                "\"method\":\"{}\",\"path\":\"{}\"",
                route.method.as_str(),
                route.path
            );
            assert_eq!(r.matches(&entry).count(), 1, "{entry}");
        }
        assert_eq!(r.matches("\"method\":").count(), ROUTES.len());
    }
}
