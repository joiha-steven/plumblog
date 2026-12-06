//! `/api/v1` site configuration: redirects, settings, theme and plugin options, plugin state.
//! Owner work (`settings.manage`, `theme.manage`, `plugin.manage`); reads are open to any
//! signed-in caller, as everything here but internal settings shows on reader pages anyway,
//! except plugin options, which may hold a plugin's secrets. The origin is session only.
//! Values are JSON, stored as re-serialised from the strict parse.

use plumblog_auth::base64url;
use plumblog_model::plan;
use plumblog_model::site_image::site_image_ok;
use plumblog_model::{Error, ErrorCode, Permission, Result, api};
use plumblog_render::PluginMeta;
use plumblog_store::{
    LAST_BACKUP_KEY, ORIGIN_KEY, OptionOwner, PluginState, RedirectStore, SITE_ID_KEY,
    SettingsStore, default_lang, is_internal_setting, normalize_from, other_spelling,
    public_settings,
};
use plumblog_store::{anonymity, comment};
use plumblog_syslog::EventKind;
use std::fmt::Write as _;

use super::{Input, Principal, changed, stored_json};
use crate::api::body::{Out, json_string, object};
use crate::api::{Ctx, Reply, site};
use crate::pages::reader_db::{SITE_ICON_KEY, SITE_IMAGE_KEY};

/// Longest redirect path; real URLs are far shorter.
const MAX_PATH: usize = 1000;

fn invalid(field: &str, why: &str) -> Error {
    Error::new(ErrorCode::InvalidInput, format!("{field}: {why}")).at(field)
}

/// A setting or option key, a theme or a plugin name: 1-64 of `a-z`, `0-9`, `_`, `-`,
/// starting with a letter (plugin folder names follow the same rule).
fn name(field: &str, v: &str) -> Result<()> {
    let ok = v.len() <= 64
        && v.starts_with(|c: char| c.is_ascii_lowercase())
        && v.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(invalid(field, "a-z, 0-9, _ or -, starting with a letter"))
    }
}

/// A site path: starts with one `/`, no backslash, whitespace or control characters, so it
/// can never become a link to another host (`//host`, `/\host`).
fn site_path(field: &str, v: &str) -> Result<()> {
    let ok = v.starts_with('/')
        && !v.starts_with("//")
        && v.len() <= MAX_PATH
        && !v
            .chars()
            .any(|c| c == '\\' || c.is_whitespace() || c.is_control());
    if ok {
        Ok(())
    } else {
        Err(invalid(field, "a path on this site"))
    }
}

/// `{"<key>":<value>,...}` under `wrap`.
fn values_json(ctx: &Ctx, wrap: &str, rows: &[(String, String)]) -> String {
    let fields: Vec<(&str, Out)> = rows
        .iter()
        .map(|(k, v)| (k.as_str(), stored_json(ctx, k, v)))
        .collect();
    object(&[(wrap, Out::Raw(object(&fields)))])
}

/// `GET /api/v1/redirects`: keyset pages by `from_path`, `limit` 1-100 (default 20) like
/// every other list, so one request never reads the whole table (a site that moved from
/// another platform can hold thousands of rows). Callers follow `next_cursor`.
pub async fn redirects(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let (limit, after) = super::taxonomy::page_args(input)?;
    // Only a stored path (it starts with `/`) is a cursor this list handed out.
    if after.as_deref().is_some_and(|a| !a.starts_with('/')) {
        return Err(invalid(
            "cursor",
            "not a cursor of this listing; start again from the first page (no cursor)",
        ));
    }
    let (rows, more) = ctx.store.redirects_page(after.as_deref(), limit).await?;
    let next = rows
        .last()
        .filter(|_| more)
        .map(|r| base64url::encode(r.from_path.as_bytes()));
    let items: Vec<String> = rows
        .iter()
        .map(|r| {
            object(&[
                ("from", Out::Str(r.from_path.clone())),
                ("to", Out::Str(r.to_path.clone())),
                ("created_at", Out::Int(r.created_at)),
            ])
        })
        .collect();
    Ok(Reply::json(
        200,
        object(&[
            ("redirects", Out::Raw(format!("[{}]", items.join(",")))),
            ("next_cursor", next.map_or(Out::Null, Out::Str)),
        ]),
    ))
}

/// Refuses `from -> to` when the rows already stored lead from `to` back to `from` (either
/// spelling), or into a loop or a chain the reader would not follow: the owner gets the
/// refusal instead of the store silently dropping the row that closes the loop. An edit
/// walks as if the row it `replaces` were gone, so reversing a row is not a loop.
async fn refuse_loop(
    ctx: &Ctx,
    lang: &str,
    from: &str,
    to: &str,
    replaces: Option<&str>,
) -> Result<()> {
    // The reader looks up the path only, without a trailing slash.
    let path = |p: &str| normalize_from(p.split(['?', '#']).next().unwrap_or(p));
    let hit = match replaces {
        Some(old) => {
            ctx.store
                .find_redirect_hit_except(&path(to), lang, old)
                .await?
        }
        None => ctx.store.find_redirect_hit(&path(to), lang).await?,
    };
    let Some(hit) = hit else {
        return Ok(());
    };
    let (end, from) = (path(&hit.to), normalize_from(from));
    if hit.refused || end == from || other_spelling(lang, &end) == from {
        // Refused too when the target's own chain is already broken (a cycle or too many hops,
        // rows an older build left): the new row would end in a 404 as well. The log says which.
        let why = if hit.refused {
            format!("to: the redirects from {to:?} already go in a circle or run too long")
        } else {
            format!("to: following the redirects from {to:?} leads back to {from:?}")
        };
        return Err(Error::new(ErrorCode::RedirectLoop, why).at("to"));
    }
    Ok(())
}

/// `PUT /api/v1/redirects`: upsert; the store rewrites chains. A loop is refused. With
/// `replaces` (an edit: the row's `from` as listed) the old row goes in the same write, so
/// an edit never needs a separate delete that could hit the new row under another spelling.
pub async fn redirect_put(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::ManageSettings)?;
    let from = input.str("from").unwrap_or_default();
    let to = input.str("to").unwrap_or_default();
    let replaces = input.str("replaces");
    site_path("from", from)?;
    site_path("to", to)?;
    if let Some(old) = replaces {
        site_path("replaces", old)?;
    }
    // The reader matches the path only, so a row with a query or fragment could never fire.
    if from.contains(['?', '#']) {
        return Err(Error::new(
            ErrorCode::RedirectFromInvalid,
            "from: a path without ? or #",
        )
        .at("from"));
    }
    if from == to {
        return Err(invalid("to", "same as from"));
    }
    let lang = default_lang(ctx.store.get_setting("site_lang").await?.as_deref());
    refuse_loop(ctx, &lang, from, to, replaces).await?;
    // The same row in another spelling (a trailing slash, an encoding, the language prefix)
    // is a plain upsert: the store keys rows that way.
    let same = |old: &str| {
        let (old, new) = (normalize_from(old), normalize_from(from));
        old == new || other_spelling(&lang, &old) == new
    };
    match replaces {
        Some(old) if !same(old) => {
            ctx.store.replace_redirect(old, from, to, ctx.now).await?;
            changed(ctx, p, "redirect.delete", old).await;
        }
        _ => ctx.store.put_redirect(from, to, ctx.now).await?,
    }
    changed(ctx, p, "redirect.put", from).await;
    Ok(Reply::empty())
}

pub async fn redirect_delete(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::ManageSettings)?;
    let from = input.str("from").unwrap_or_default();
    site_path("from", from)?;
    ctx.store.delete_redirect(from).await?;
    changed(ctx, p, "redirect.delete", from).await;
    Ok(Reply::empty())
}

/// `GET /api/v1/settings`: every setting but the internal ones.
pub async fn list(ctx: &Ctx) -> Result<Reply> {
    let rows = public_settings(ctx.store.all_settings().await?);
    // The limits table beside the values, so the admin shows what each plan changes from the
    // one source (`plumblog_model::plan`).
    let mut body = values_json(ctx, "settings", &rows);
    body.pop();
    let _ = write!(body, ",\"plans\":{}}}", plan::plans_json());
    Ok(Reply::json(200, body))
}

/// A key the API may write. Internal keys are refused like a bad name, so the answer says
/// nothing about them; the site id is read-only, as every password's browser salt holds it,
/// and so is the last backup record, which only `blog backup` may write.
fn writable_key(key: &str) -> Result<()> {
    name("key", key)?;
    // The PNG icon hashes: only an upload may say which inputs a stored PNG was drawn from.
    if is_internal_setting(key)
        || key == SITE_ID_KEY
        || key == LAST_BACKUP_KEY
        // What `blog setup`/`blog deploy` read from Cloudflare: only they may say it.
        || key == plan::PLAN_DETECTED_SETTING
        || api::ICON_PNG_SETTINGS.contains(&key)
    {
        return Err(invalid("key", "not writable"));
    }
    Ok(())
}

/// Refuses an API token on a key in [`api::SESSION_ONLY_SETTINGS`], before its value is checked.
fn session_only(p: &Principal, key: &str) -> Result<()> {
    if api::SESSION_ONLY_SETTINGS.contains(&key) {
        p.session_user()?;
    }
    Ok(())
}

/// `GET /api/v1/timezones`: the names `site_timezone` accepts, sorted (the generated table in
/// `plumblog_model::zone`).
#[allow(clippy::unnecessary_wraps)] // the dispatcher's shape
pub fn timezones(input: &Input) -> Result<Reply> {
    let items: Vec<String> = plumblog_model::zone::names()
        .map(|n| format!("{n:?}"))
        .collect();
    // The admin asks what the browser's name is called here: browsers report old aliases.
    let resolved = input
        .str("resolve")
        .and_then(plumblog_model::zone::Zone::parse)
        .map_or_else(|| "null".to_owned(), |z| format!("{:?}", z.name()));
    Ok(Reply::json(
        200,
        format!(
            "{{\"timezones\":[{}],\"resolved\":{resolved}}}",
            items.join(",")
        ),
    ))
}

pub async fn put(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::ManageSettings)?;
    let key = input.str("key").unwrap_or_default();
    writable_key(key)?;
    session_only(p, key)?;
    let mut value = input.json("value").unwrap_or_default();
    // Anything but a JSON bool would read as off (`anonymity::is_on`): refuse it, so a typo
    // never leaves the owner believing the mode is on.
    if key == api::ANONYMITY_SETTING && value != "true" && value != "false" {
        return Err(invalid("value", "true or false"));
    }
    if key == plumblog_model::zone::SETTING {
        // While anonymity mode is on the write itself is refused (migration 0027's trigger):
        // the site runs on UTC, as a stored zone says where the owner lives.
        // An alias is stored as its canonical name, so the table is the only list there is.
        // A value never reaches the system log (it records the key), nor a webhook.
        let zone = json_string(&value)
            .and_then(|n| plumblog_model::zone::Zone::parse(&n))
            .ok_or_else(|| invalid("value", "a time zone name from GET /api/v1/timezones"))?;
        value = format!("{:?}", zone.name());
    }
    if key == ORIGIN_KEY {
        // The same rule the sign-in code reads it with, so a stored origin always loads.
        let text = json_string(&value).ok_or_else(|| invalid("value", "a string"))?;
        site::parse(&text).map_err(|why| invalid("value", &why))?;
    }
    if key == SITE_ICON_KEY || key == SITE_IMAGE_KEY {
        // The rule the reader reads them with, so what is stored is always shown.
        let text = json_string(&value).ok_or_else(|| invalid("value", "a string"))?;
        if !site_image_ok(&text) {
            return Err(invalid("value", "a /media/... path or an https URL"));
        }
    }
    if key == plan::PLAN_SETTING {
        let word = json_string(&value)
            .and_then(|w| plan::Plan::parse(&w))
            .ok_or_else(|| invalid("value", "\"free\" or \"paid\""))?;
        // The account said it is free: it cannot spend more than the free plan allows.
        let detected = ctx.store.get_setting(plan::PLAN_DETECTED_SETTING).await?;
        if word == plan::Plan::Paid && detected.as_deref() == Some("\"free\"") {
            return Err(invalid(
                "value",
                "your Cloudflare account was detected as free, so the site cannot be set to paid",
            ));
        }
    }
    if let Some(decl) = api::INT_SETTINGS.iter().find(|d| d.key == key) {
        let decl = decl.for_plan(ctx.plan().await);
        let n = value
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|n| (decl.min..=decl.max).contains(n));
        if n.is_none() {
            let why = format!("an integer from {} to {}", decl.min, decl.max);
            return Err(invalid("value", &why));
        }
    }
    // Anything else would read as off (`parse_settings`), so a typo never switches a site.
    if key == api::MULTILANG_SETTING
        && json_string(&value)
            .and_then(|m| api::Multilang::parse(&m))
            .is_none()
    {
        return Err(Error::new(
            ErrorCode::MultilangInvalid,
            format!("multilang: {value:?} is not \"off\" or \"by_lang\""),
        )
        .at("value"));
    }
    // Anything but a JSON bool would read as "on" (see `comment::site_enabled`), so refuse it.
    if key == comment::SETTING_ENABLED && value != "true" && value != "false" {
        return Err(invalid("value", "true or false"));
    }
    // Last check before the write: a language change that does not fit today writes nothing.
    super::lang_budget::check(ctx, p, key, Some(&value)).await?;
    ctx.store
        .put_setting(key, &value, ctx.now)
        .await
        .map_err(|e| {
            if e.code == ErrorCode::AnonymityOn {
                Error::new(
                    ErrorCode::AnonymityOn,
                    "site_timezone: anonymity mode is on, so the site runs on UTC; turn the mode off first",
                )
                .at("value")
            } else {
                e
            }
        })?;
    changed(ctx, p, "setting.put", key).await;
    if key == api::ANONYMITY_SETTING && value == "true" {
        // Turning on clears what was stored while off. The switch is already saved; a failed
        // sweep is reported (the daily run repeats it), never undone.
        let now_ms = u64::try_from(ctx.now).unwrap_or(0);
        anonymity::sweep(&ctx.store, now_ms).await.map_err(|e| {
            worker::console_error!(
                "[{}] anonymity sweep after switching on failed: {e}",
                ctx.request_id.as_str()
            );
            e
        })?;
    }
    Ok(Reply::empty())
}

pub async fn delete(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::ManageSettings)?;
    let key = input.str("key").unwrap_or_default();
    writable_key(key)?;
    session_only(p, key)?;
    super::lang_budget::check(ctx, p, key, None).await?;
    ctx.store.delete_setting(key).await?;
    changed(ctx, p, "setting.delete", key).await;
    Ok(Reply::empty())
}

fn manage(owner: OptionOwner) -> Permission {
    match owner {
        OptionOwner::Theme => Permission::ManageThemes,
        OptionOwner::Plugin => Permission::ManagePlugins,
    }
}

/// The theme or plugin a route names. Names are checked by shape only: options of a theme
/// or plugin that is not installed are kept and simply not read.
fn owner_name(input: &Input) -> Result<&str> {
    let n = input.str("name").unwrap_or_default();
    if n == ACTIVE {
        return Err(invalid(
            "name",
            "_active is read-only; write under the theme's own name",
        ));
    }
    name("name", n)?;
    Ok(n)
}

/// A reserved theme name for the two read routes (declarations, options): the theme that
/// renders now. Real names start with a letter ([`name`]), so it can never be one. It lets the
/// admin ask for a theme's options in parallel with the theme list instead of after it.
const ACTIVE: &str = "_active";

/// The name a theme read route addresses: `_active` resolved to the theme that renders (the
/// pushed one, else the embedded default), any other name checked as before. A bound pushed
/// theme that did not load is 409 `theme.unavailable`, as for its own name.
async fn read_name(ctx: &Ctx, owner: OptionOwner, input: &Input) -> Result<String> {
    use crate::theme_runtime as rt;
    if owner != OptionOwner::Theme || input.str("name") != Some(ACTIVE) {
        return Ok(owner_name(input)?.to_owned());
    }
    rt::prepare(&ctx.env).await;
    if let Some(t) = rt::pushed() {
        return Ok(t.name().to_owned());
    }
    let bound = rt::bound(&ctx.env);
    if !bound.is_empty() {
        return Err(Error::new(
            ErrorCode::ThemeUnavailable,
            format!("theme {bound} is the pushed theme but did not load; push it again"),
        ));
    }
    let embedded = rt::embedded().map_err(|e| {
        Error::new(
            ErrorCode::Internal,
            format!("the theme did not load: {}", e.detail),
        )
    })?;
    Ok(embedded.name().to_owned())
}

/// Theme options are read by any signed-in caller; plugin options only like they are written,
/// as a plugin may keep secrets there.
pub async fn options(ctx: &Ctx, p: &Principal, owner: OptionOwner, input: &Input) -> Result<Reply> {
    match owner {
        OptionOwner::Theme => p.require_read()?,
        OptionOwner::Plugin => p.require(manage(owner))?,
    };
    let n = read_name(ctx, owner, input).await?;
    let rows = ctx.store.options(owner, &n).await?;
    Ok(Reply::json(200, values_json(ctx, "options", &rows)))
}

pub async fn option_put(
    ctx: &Ctx,
    p: &Principal,
    owner: OptionOwner,
    input: &Input,
) -> Result<Reply> {
    p.require(manage(owner))?;
    let n = owner_name(input)?;
    let key = input.str("key").unwrap_or_default();
    name("key", key)?;
    let value = input.json("value").unwrap_or_default();
    check_option(ctx, owner, n, key, &value).await?;
    ctx.store.put_option(owner, n, key, &value, ctx.now).await?;
    changed(
        ctx,
        p,
        "option.put",
        &format!("{}:{n}:{key}", owner.as_str()),
    )
    .await;
    Ok(Reply::empty())
}

/// A value its declaration refuses would only be replaced by the default at render time:
/// refuse it here instead. Theme options are checked against the active theme (a pushed
/// one included) or the embedded default when the name is the default's; plugin options
/// against the bundled plugin. Undeclared keys and other themes have nothing to check
/// against, so they are kept as before.
async fn check_option(
    ctx: &Ctx,
    owner: OptionOwner,
    name: &str,
    key: &str,
    value: &str,
) -> Result<()> {
    crate::theme_runtime::prepare(&ctx.env).await;
    if owner == OptionOwner::Theme && crate::theme_runtime::unavailable(&ctx.env, name) {
        return Err(Error::new(
            ErrorCode::ThemeUnavailable,
            format!("theme {name} is the pushed theme but did not load; push it again"),
        ));
    }
    let themes = [
        crate::theme_runtime::current(),
        crate::theme_runtime::embedded(),
    ];
    let mut loaded = themes.iter().filter_map(|t| t.ok());
    // The route admits a large body for code fields only; any other value keeps the usual cap.
    if owner == OptionOwner::Plugin
        && value.len() > crate::api::body::MAX_BODY
        && !themes
            .iter()
            .filter_map(|t| t.as_ref().ok())
            .any(|t| t.plugin_option_format(name, key).is_some())
    {
        return Err(Error::new(
            ErrorCode::BodyTooLarge,
            format!("plugin {name} option {key}: value of {} bytes", value.len()),
        ));
    }
    let verdict = match owner {
        OptionOwner::Theme => loaded
            .find(|t| t.name() == name)
            .and_then(|t| t.check_option(None, key, value)),
        OptionOwner::Plugin => loaded
            .next()
            .and_then(|t| t.check_option(Some(name), key, value)),
    };
    match verdict {
        Some(Err(why)) => Err(invalid("value", &why)),
        _ => Ok(()),
    }
}

/// `GET /api/v1/themes`: the embedded default and the theme `PLUMBLOG_THEME` binds, if any.
/// Only these two can render, so only they are installed; a pushed theme that did not load
/// is listed unavailable, with the default active.
pub async fn themes(ctx: &Ctx, input: &Input) -> Result<Reply> {
    use crate::theme_runtime as rt;
    rt::prepare(&ctx.env).await;
    let lang = input.str("lang").unwrap_or("en");
    let entry = |t: Option<&plumblog_render::Theme>, name: &str, active: bool, source: &str| {
        let opt = |v: Option<String>| v.map_or(Out::Null, Out::Str);
        object(&[
            ("name", Out::Str(name.to_owned())),
            ("title", opt(t.and_then(|t| t.title(lang)))),
            (
                "version",
                opt(t.and_then(|t| t.version()).map(str::to_owned)),
            ),
            ("description", opt(t.and_then(|t| t.description(lang)))),
            ("author", opt(t.and_then(|t| t.author()).map(str::to_owned))),
            ("active", Out::Bool(active)),
            ("source", Out::Str(source.to_owned())),
            ("available", Out::Bool(t.is_some())),
        ])
    };
    let mut items = Vec::new();
    let pushed = rt::pushed();
    if let Some(t) = pushed {
        items.push(entry(Some(t), t.name(), true, "pushed"));
    } else {
        let bound = rt::bound(&ctx.env);
        if !bound.is_empty() {
            items.push(entry(None, &bound, false, "pushed"));
        }
    }
    let embedded = rt::embedded().map_err(|e| {
        Error::new(
            ErrorCode::Internal,
            format!("the embedded theme did not load: {}", e.detail),
        )
    })?;
    // A pushed theme may reuse the default's name; it is the one that renders.
    if pushed.is_none_or(|t| t.name() != embedded.name()) {
        items.push(entry(
            Some(embedded),
            embedded.name(),
            pushed.is_none(),
            "embedded",
        ));
    }
    Ok(Reply::json(
        200,
        object(&[("themes", Out::Raw(format!("[{}]", items.join(","))))]),
    ))
}

/// `GET /api/v1/{themes,plugins}/<name>/declarations`: the option declarations the admin
/// builds a settings tab from, from the theme loaded once per isolate (no parsing here).
/// Plugins come from the theme that renders, as option checks do. A bound pushed theme that
/// did not load is 409 `theme.unavailable` (its declarations are unknown); a theme or plugin
/// that is not installed is 404.
pub async fn declarations(
    ctx: &Ctx,
    p: &Principal,
    owner: OptionOwner,
    input: &Input,
) -> Result<Reply> {
    use crate::theme_runtime as rt;
    // The route table gates this too; checked again here like the option values beside it, so a
    // change to the table alone never opens plugin declarations (a plugin's secrets live there).
    match owner {
        OptionOwner::Theme => p.require_read()?,
        OptionOwner::Plugin => p.require(manage(owner))?,
    };
    let n = read_name(ctx, owner, input).await?;
    let n = n.as_str();
    // Tags are case-insensitive (BCP 47) and often written with `_` (vi_VN).
    let lang = input
        .str("lang")
        .unwrap_or("en")
        .to_ascii_lowercase()
        .replace('_', "-");
    let lang = lang.as_str();
    let not_loaded = |e: &plumblog_render::ThemeError| {
        Error::new(
            ErrorCode::Internal,
            format!("the theme did not load: {}", e.detail),
        )
    };
    rt::prepare(&ctx.env).await;
    let found = match owner {
        OptionOwner::Theme => {
            if rt::unavailable(&ctx.env, n) {
                return Err(Error::new(
                    ErrorCode::ThemeUnavailable,
                    format!("theme {n} is the pushed theme but did not load; push it again"),
                ));
            }
            // A theme that failed to load is a server fault, not a theme that is not installed.
            let embedded = rt::embedded().map_err(not_loaded)?;
            [rt::pushed(), Some(embedded)]
                .into_iter()
                .flatten()
                .find(|t| t.name() == n)
                .and_then(|t| t.declarations(None, lang))
        }
        OptionOwner::Plugin => rt::current()
            .map_err(not_loaded)?
            .declarations(Some(n), lang),
    };
    let what = owner.as_str();
    match found {
        Some(Ok(json)) => Ok(Reply::json(200, json)),
        Some(Err(detail)) => Err(Error::new(ErrorCode::Internal, detail)),
        None => Err(Error::new(
            ErrorCode::NotFound,
            format!("no installed {what} named {n}"),
        )
        .at("name")),
    }
}

/// Resets every option of one theme or plugin to its declared default.
pub async fn options_delete(
    ctx: &Ctx,
    p: &Principal,
    owner: OptionOwner,
    input: &Input,
) -> Result<Reply> {
    p.require(manage(owner))?;
    let n = owner_name(input)?;
    ctx.store.delete_options(owner, n).await?;
    changed(ctx, p, "option.reset", &format!("{}:{n}", owner.as_str())).await;
    Ok(Reply::empty())
}

/// One row of `GET /api/v1/plugins`.
#[derive(Debug, PartialEq, Eq)]
struct PluginRow {
    name: String,
    meta: Option<PluginMeta>,
    state: Option<PluginState>,
    /// Worker bindings its plugin.toml `requires` that this deployment lacks; with any, the
    /// plugin is not active even when enabled (the admin says to redeploy).
    missing: Vec<String>,
}

/// Every bundled plugin with its stored state (none: disabled), then stored states of
/// plugins that are no longer bundled. Each group is ordered by name.
fn merge_plugins(bundled: Vec<PluginMeta>, mut stored: Vec<PluginState>) -> Vec<PluginRow> {
    stored.sort_by(|a, b| a.id.cmp(&b.id));
    let mut rows: Vec<PluginRow> = bundled
        .into_iter()
        .map(|m| PluginRow {
            name: m.name.clone(),
            state: stored
                .iter()
                .position(|s| s.id == m.name)
                .map(|i| stored.remove(i)),
            meta: Some(m),
            missing: Vec::new(),
        })
        .collect();
    rows.extend(stored.into_iter().map(|s| PluginRow {
        name: s.id.clone(),
        meta: None,
        state: Some(s),
        missing: Vec::new(),
    }));
    rows
}

impl PluginRow {
    fn json(&self) -> String {
        let opt = |v: Option<&String>| v.cloned().map_or(Out::Null, Out::Str);
        let meta = self.meta.as_ref();
        let state = self.state.as_ref();
        object(&[
            ("name", Out::Str(self.name.clone())),
            ("title", opt(meta.and_then(|m| m.title.as_ref()))),
            ("version", opt(meta.map(|m| &m.version))),
            (
                "description",
                opt(meta.and_then(|m| m.description.as_ref())),
            ),
            ("author", opt(meta.and_then(|m| m.author.as_ref()))),
            ("enabled", Out::Bool(state.is_some_and(|s| s.enabled))),
            (
                "disabled_reason",
                opt(state.and_then(|s| s.disabled_reason.as_ref())),
            ),
            (
                "updated_at",
                state.map_or(Out::Null, |s| Out::Int(s.updated_at)),
            ),
            ("available", Out::Bool(meta.is_some())),
            // Binding names are A-Z, 0-9 and _ (checked at load): nothing to escape.
            (
                "missing",
                Out::Raw(format!(
                    "[{}]",
                    self.missing
                        .iter()
                        .map(|b| format!("\"{b}\""))
                        .collect::<Vec<_>>()
                        .join(",")
                )),
            ),
        ])
    }
}

/// `GET /api/v1/plugins`: every bundled plugin, switched on or not, with its metadata in
/// `?lang=`, then stored states whose plugin is gone (`available: false`).
pub async fn plugins(ctx: &Ctx, input: &Input) -> Result<Reply> {
    use crate::theme_runtime as rt;
    rt::prepare(&ctx.env).await;
    let theme = rt::current().map_err(|e| {
        Error::new(
            ErrorCode::Internal,
            format!("the theme did not load: {}", e.detail),
        )
    })?;
    let bundled = theme.plugin_meta(input.str("lang").unwrap_or("en"));
    let mut rows = merge_plugins(bundled, ctx.store.list_plugins().await?);
    for row in &mut rows {
        row.missing = rt::missing(theme.plugin_requires(&row.name));
    }
    let items: Vec<String> = rows.iter().map(PluginRow::json).collect();
    Ok(Reply::json(
        200,
        object(&[("plugins", Out::Raw(format!("[{}]", items.join(","))))]),
    ))
}

/// `PUT /api/v1/plugins/<name>`: enable or disable; clears an automatic disable's reason.
/// Only a bundled plugin can be enabled; a stored state of a removed one can still be
/// switched off.
pub async fn plugin_put(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    use crate::theme_runtime as rt;
    p.require(Permission::ManagePlugins)?;
    let n = owner_name(input)?;
    let enabled = input.bool("enabled").unwrap_or(false);
    if enabled {
        rt::prepare(&ctx.env).await;
        let bundled = rt::current().is_ok_and(|t| t.plugin_names().contains(&n));
        if !bundled {
            return Err(Error::new(
                ErrorCode::NotFound,
                format!("no installed plugin named {n}"),
            )
            .at("name"));
        }
    }
    let state = PluginState {
        id: n.to_owned(),
        enabled,
        disabled_reason: None,
        updated_at: ctx.now,
    };
    // The R2 marker mirrors the state for code that never reads D1 (the stats hit endpoint).
    // Ordered so a failure leaves at worst "on in D1, off in R2": a beacon may render while
    // the endpoint refuses, never the endpoint counting for a plugin that is off. A failure
    // before anything changed just returns; later ones: `failed_enable`, `failed_disable`.
    if enabled {
        // What a failed enable puts back, if D1 still holds this request's write.
        let was = ctx
            .store
            .list_plugins()
            .await?
            .into_iter()
            .find(|s| s.id == n);
        let written = ctx.store.toggle_plugin(&state).await?;
        pause(ctx, "enable:before_marker").await;
        // Then the marker converges on D1 whatever toggle overlaps this one (`converge`).
        if let Err(f) = converge(ctx, n, true).await {
            return Err(failed_enable(ctx, p, n, was, written, f).await);
        }
    } else {
        marker(ctx, n, false).await?;
        pause(ctx, "disable:before_d1").await;
        ctx.store.toggle_plugin(&state).await?;
        pause(ctx, "disable:before_marker").await;
        if let Err(f) = converge(ctx, n, false).await {
            failed_disable(ctx, p, n, f).await?;
        }
    }
    let action = if enabled {
        "plugin.enable"
    } else {
        "plugin.disable"
    };
    changed(ctx, p, action, n).await;
    Ok(Reply::empty())
}

/// A step of `converge` that failed, and why.
struct Failed {
    step: &'static str,
    error: Error,
}

/// An enable whose D1 write landed but whose marker did not converge. The marker is deleted
/// (the safe direction), then the enable is undone only while D1 still holds this request's
/// own write (`enabled = 1` and the `updated_at` it stored, unique per row: `toggle_plugin`),
/// so it never turns off a plugin another request has just enabled with a 204. Either way the
/// marker then converges on what D1 says. One log line and one system log entry; returns the
/// error to answer (503 `plugin.marker_failed`: the admin re-reads the row).
async fn failed_enable(
    ctx: &Ctx,
    p: &Principal,
    id: &str,
    was: Option<PluginState>,
    written: i64,
    f: Failed,
) -> Error {
    let cleanup = outcome(cleanup(ctx, id, "enable:cleanup").await);
    let back = PluginState {
        id: id.to_owned(),
        enabled: was.as_ref().is_some_and(|s| s.enabled),
        disabled_reason: was.and_then(|s| s.disabled_reason),
        updated_at: ctx.now,
    };
    let undone = match fail_at(ctx, "enable:undo").await {
        Ok(()) => ctx.store.undo_enable(&back, written).await,
        Err(e) => Err(e),
    };
    let undo = match undone {
        Ok(true) => match converge(ctx, id, back.enabled).await {
            Ok(()) => "undone".to_owned(),
            Err(g) => format!("undone, marker {} failed: {}", g.step, g.error.detail),
        },
        Ok(false) => match converge(ctx, id, false).await {
            Ok(()) => "kept: D1 changed since this write".to_owned(),
            Err(g) => format!("kept, marker {} failed: {}", g.step, g.error.detail),
        },
        // D1 is out of reach, and another request may have switched it off meanwhile: one
        // more delete, so a failed cleanup cannot leave the marker on against its 204.
        Err(e) => {
            let again = outcome(marker(ctx, id, false).await);
            format!("failed: {}; marker delete {again}", e.detail)
        }
    };
    report(ctx, p, id, Toggle::Enable, &f, &cleanup, &undo).await;
    f.error
}

/// A disable whose D1 write landed but whose marker did not converge. Never undone: off is
/// the safe side, and an undo could turn on a plugin another request has just switched off.
/// The marker delete is tried once more; if that works, the disable stands: 204, a warning
/// line, and no error entry (the caller writes the usual "changed" one). If not, D1 is read
/// again: still off (or unreadable), the answer is 503 `plugin.cleanup_pending`, off in
/// settings with the marker still to remove, so the plugin may act until the next toggle or
/// `blog deploy`; on (another request enabled it meanwhile), the step's own error.
async fn failed_disable(ctx: &Ctx, p: &Principal, id: &str, f: Failed) -> Result<()> {
    let retried = match cleanup(ctx, id, "disable:cleanup").await {
        Ok(()) => {
            worker::console_warn!(
                "plugin.toggle_retried id={id} on=false step={} error={} cleanup=done",
                f.step,
                f.error.detail
            );
            return Ok(());
        }
        Err(e) => format!("failed: {}", e.detail),
    };
    let seen = ctx
        .store
        .list_plugins()
        .await
        .ok()
        .map(|all| all.iter().any(|s| s.id == id && s.enabled));
    let undo = "never (off is the safe side)";
    report(ctx, p, id, Toggle::Disable(seen), &f, &retried, undo).await;
    if seen == Some(true) {
        return Err(f.error);
    }
    Err(Error::new(
        ErrorCode::PluginCleanupPending,
        format!("plugin {id}: off in settings; its R2 marker is still to be removed"),
    ))
}

/// One more marker delete after a failure (the safe direction); `point` is a test hook.
async fn cleanup(ctx: &Ctx, id: &str, point: &str) -> Result<()> {
    fail_at(ctx, point).await?;
    marker(ctx, id, false).await
}

fn outcome(r: Result<()>) -> String {
    r.map_or_else(|e| format!("failed: {}", e.detail), |()| "done".to_owned())
}

/// Which toggle failed; a disable carries its re-read of D1 (`None`: that failed too).
#[derive(Clone, Copy, PartialEq)]
enum Toggle {
    Enable,
    Disable(Option<bool>),
}

/// The one Worker log line and the one system log entry (seen in the admin's log, with the
/// error code's plain message) for a toggle that failed after its D1 write.
async fn report(
    ctx: &Ctx,
    p: &Principal,
    id: &str,
    toggle: Toggle,
    f: &Failed,
    cleanup: &str,
    undo: &str,
) {
    let on = toggle == Toggle::Enable;
    let d1 = match toggle {
        Toggle::Enable => "",
        Toggle::Disable(None) => " d1=unread",
        Toggle::Disable(Some(true)) => " d1=on",
        Toggle::Disable(Some(false)) => " d1=off",
    };
    worker::console_error!(
        "plugin.toggle_failed id={id} on={on} step={} error={} cleanup={cleanup} undo={undo}{d1}",
        f.step,
        f.error.detail
    );
    // Pending only while the plugin is still off (or D1 cannot say): an enable that came in
    // between owns the marker now.
    let code = if matches!(toggle, Toggle::Disable(None | Some(false))) {
        ErrorCode::PluginCleanupPending
    } else {
        f.error.code
    };
    ctx.syslog(
        p.event(ctx, EventKind::PluginChanged)
            .subject(id)
            .field(
                "action",
                if on {
                    "plugin.enable"
                } else {
                    "plugin.disable"
                },
            )
            .field("step", f.step)
            .field("cleanup", cleanup)
            .field("undo", undo)
            .error(code),
    )
    .await;
}

/// After this request's D1 write: writes the marker as `on`, re-reads D1, and while the two
/// differ writes the marker again from what it read. Why any overlap of toggles converges:
/// the last marker write overall, by some request R, is followed by R's own read, and R stops
/// only when that read equals what it wrote. The last D1 write comes before that marker
/// write, since its own request writes the marker after it, so R's read sees D1's final
/// state and the marker matches it. Reading D1 only before the write would not do: two
/// requests may both read, then write in the reverse order. Logs nothing: the caller does.
async fn converge(ctx: &Ctx, id: &str, mut on: bool) -> std::result::Result<(), Failed> {
    let failed = |step, error| Failed { step, error };
    for round in 0..4 {
        let point = if on {
            "enable:marker"
        } else {
            "disable:marker"
        };
        fail_at(ctx, point).await.map_err(|e| failed("marker", e))?;
        marker(ctx, id, on).await.map_err(|e| failed("marker", e))?;
        if round == 0 && on {
            pause(ctx, "enable:before_check").await;
        }
        let point = if on { "enable:check" } else { "disable:check" };
        fail_at(ctx, point).await.map_err(|e| failed("check", e))?;
        let now = ctx
            .store
            .list_plugins()
            .await
            .map_err(|e| failed("check", e))?
            .iter()
            .any(|p| p.id == id && p.enabled);
        if now == on {
            return Ok(());
        }
        on = now;
    }
    // Only a storm of toggles gets here; the next toggle or `blog deploy` sets it right.
    Err(failed(
        "unsettled",
        Error::new(
            ErrorCode::PluginMarkerFailed,
            format!(
                "plugin {id}: its state kept changing while its R2 marker was written; try again"
            ),
        ),
    ))
}

/// Puts (`on`) or deletes the plugin's marker `plugins/on/<id>` in the MEDIA bucket.
async fn marker(ctx: &Ctx, id: &str, on: bool) -> Result<()> {
    let key = format!("{}{id}", plumblog_model::PLUGIN_ON_PREFIX);
    let done = match ctx.env.bucket(&marker_bucket(&ctx.env)) {
        Ok(b) if on => b.put(&key, Vec::<u8>::new()).execute().await.map(|_| ()),
        Ok(b) => b.delete(&key).await,
        Err(e) => Err(e),
    };
    done.map_err(|e| {
        Error::new(
            ErrorCode::PluginMarkerFailed,
            format!("plugin {id}: its R2 marker {key} (on={on}) was not changed: {e}"),
        )
    })
}

/// Test builds only (the cargo feature, `PLUMBLOG_CONTRACT_TESTS` and `PLUMBLOG_TEST_PAUSES`):
/// whether `sql` (bound to `point` and this request's id) returns a row; a missing test table
/// returns none.
#[cfg(feature = "contract-tests")]
async fn test_row(ctx: &Ctx, sql: &str, point: &str) -> bool {
    let env = &ctx.env;
    let unlocked = env
        .var("PLUMBLOG_CONTRACT_TESTS")
        .is_ok_and(|v| v.to_string() == "wipe-db")
        && env.var("PLUMBLOG_TEST_PAUSES").is_ok();
    let Ok(db) = env.d1("DB") else { return false };
    if !unlocked {
        return false;
    }
    match db
        .prepare(sql)
        .bind(&[point.into(), ctx.request_id.as_str().into()])
    {
        Ok(q) => matches!(q.first::<i64>(Some("held")).await, Ok(Some(_))),
        Err(_) => false,
    }
}

/// Test builds only: the first toggle to reach `point` while the table `test_pause` names it
/// claims the row and is held there until the test sets `released`, so the test can run a
/// whole other toggle in between (tools/worker-test/plugin-marker.test.mjs). Bounded at ~10 s.
#[cfg(feature = "contract-tests")]
async fn pause(ctx: &Ctx, point: &str) {
    let claim = "UPDATE test_pause SET holder = ?2 WHERE point = ?1 AND holder IS NULL \
                 RETURNING 1 AS held";
    if !test_row(ctx, claim, point).await {
        return;
    }
    let held = "SELECT 1 AS held FROM test_pause WHERE point = ?1 AND holder = ?2 AND released = 0";
    for _ in 0..400 {
        worker::Delay::from(std::time::Duration::from_millis(25)).await;
        if !test_row(ctx, held, point).await {
            return;
        }
    }
}

/// Test builds only: fails this step while the table `test_fail` names `point`, for the
/// toggle that claimed a pause (or any toggle if none did).
#[cfg(feature = "contract-tests")]
async fn fail_at(ctx: &Ctx, point: &str) -> Result<()> {
    let sql = "SELECT 1 AS held FROM test_fail WHERE point = ?1 AND \
               (NOT EXISTS (SELECT 1 FROM test_pause WHERE holder IS NOT NULL) \
                OR EXISTS (SELECT 1 FROM test_pause WHERE holder = ?2))";
    if test_row(ctx, sql, point).await {
        return Err(Error::new(
            ErrorCode::PluginMarkerFailed,
            format!("test: a failure injected at {point}"),
        ));
    }
    Ok(())
}

#[cfg(not(feature = "contract-tests"))]
fn pause(_: &Ctx, _: &str) -> std::future::Ready<()> {
    std::future::ready(())
}

#[cfg(not(feature = "contract-tests"))]
fn fail_at(_: &Ctx, _: &str) -> std::future::Ready<Result<()>> {
    std::future::ready(Ok(()))
}

/// The marker's bucket; a test build may name a missing binding to make every marker write
/// fail (same locks as the other test hooks: the cargo feature and `PLUMBLOG_CONTRACT_TESTS`).
fn marker_bucket(env: &worker::Env) -> String {
    #[cfg(feature = "contract-tests")]
    if env
        .var("PLUMBLOG_CONTRACT_TESTS")
        .is_ok_and(|v| v.to_string() == "wipe-db")
        && let Ok(v) = env.var("PLUMBLOG_TEST_MARKER_BUCKET")
    {
        return v.to_string();
    }
    let _ = env;
    "MEDIA".to_owned()
}

#[cfg(test)]
mod tests {
    use super::{PluginRow, merge_plugins, name, site_path, writable_key};
    use plumblog_render::PluginMeta;
    use plumblog_store::PluginState;

    fn meta(name: &str) -> PluginMeta {
        PluginMeta {
            name: name.into(),
            title: Some(format!("{name} title")),
            version: "1.0.0".into(),
            description: Some(format!("{name} text")),
            author: None,
        }
    }

    fn state(id: &str, enabled: bool) -> PluginState {
        PluginState {
            id: id.into(),
            enabled,
            disabled_reason: None,
            updated_at: 7,
        }
    }

    #[test]
    fn plugin_list_merges_bundled_and_stored() {
        // Bundled and never stored: listed, disabled, no update time.
        let rows = merge_plugins(vec![meta("toc")], vec![]);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].state.is_none() && rows[0].meta.is_some());
        let json = rows[0].json();
        assert!(json.contains(r#""enabled":false"#), "{json}");
        assert!(json.contains(r#""updated_at":null"#), "{json}");
        assert!(json.contains(r#""available":true"#), "{json}");
        assert!(json.contains(r#""description":"toc text""#), "{json}");
        assert!(json.contains(r#""title":"toc title""#), "{json}");
        assert!(json.contains(r#""author":null"#), "{json}");
        assert!(json.contains(r#""missing":[]"#), "{json}");
        let mut lacking = rows.into_iter().next().unwrap();
        lacking.missing = vec!["STATS".into()];
        assert!(lacking.json().contains(r#""missing":["STATS"]"#));
        // Stored and bundled: one row with both; stored but gone: after, unavailable.
        let rows = merge_plugins(
            vec![meta("a"), meta("toc")],
            vec![state("zzz", true), state("toc", true)],
        );
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["a", "toc", "zzz"]);
        assert!(rows[1].json().contains(r#""enabled":true"#));
        assert!(rows[1].json().contains(r#""updated_at":7"#));
        let gone: &PluginRow = &rows[2];
        let json = gone.json();
        assert!(json.contains(r#""available":false"#), "{json}");
        assert!(json.contains(r#""version":null"#), "{json}");
        assert!(json.contains(r#""description":null"#), "{json}");
        assert!(json.contains(r#""title":null"#), "{json}");
        assert!(json.contains(r#""enabled":true"#), "{json}");
    }

    #[test]
    fn rules() {
        for ok in ["title", "excerpt_words", "a-b", "x1"] {
            assert!(name("key", ok).is_ok(), "{ok}");
        }
        for bad in ["", "1a", "Title", "a.b", "a/b", "_a", &"a".repeat(65)] {
            assert!(name("key", bad).is_err(), "{bad}");
        }
        // The alias must never be a real theme name.
        assert!(name("name", super::ACTIVE).is_err());
        for ok in ["/", "/old", "/en/a-b?x=1", "/%20"] {
            assert!(site_path("from", ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "old",
            "//evil.test",
            "/\\evil.test",
            "/a b",
            "/a\n",
            "https://x.test",
        ] {
            assert!(site_path("from", bad).is_err(), "{bad}");
        }
        for key in plumblog_store::INTERNAL_SETTING_KEYS
            .iter()
            .chain(&[plumblog_store::SITE_ID_KEY, plumblog_store::LAST_BACKUP_KEY])
        {
            assert!(writable_key(key).is_err(), "{key}");
        }
        assert!(writable_key("origin").is_ok());
        // The model spells the render crate's field types by hand for the admin's shapes.
        let types: Vec<&str> = plumblog_render::options::FieldType::ALL
            .iter()
            .map(|t| t.name())
            .collect();
        assert_eq!(types, plumblog_model::shape::OPTION_TYPES);
        // Any code value the declaration accepts fits the route: six bytes a character in JSON.
        assert!(
            plumblog_model::api::MAX_CODE_OPTION_BODY
                >= 6 * plumblog_render::options::CODE_MAX + "{\"value\":\"\"}".len()
        );
        // The model's list spells the store's keys by hand; keep them bound together.
        for key in [
            plumblog_store::ORIGIN_KEY,
            plumblog_store::TURNSTILE_SITE_KEY,
        ] {
            assert!(super::api::SESSION_ONLY_SETTINGS.contains(&key), "{key}");
        }
    }
}
