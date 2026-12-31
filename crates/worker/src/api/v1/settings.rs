//! `/api/v1` site configuration: settings, theme and plugin options, plugin state.
//! Owner work (`settings.manage`, `theme.manage`, `plugin.manage`); reads are open to any
//! signed-in caller, as everything here but internal settings shows on reader pages anyway,
//! except plugin options, which may hold a plugin's secrets. Only `blog setup` writes the origin.
//! Values are JSON, stored as re-serialised from the strict parse.

use plumblog_model::logo::{LOGO_SETTINGS, LOGO_SIZE_SETTINGS};
use plumblog_model::plan;
use plumblog_model::{Error, ErrorCode, Permission, Result, api};
use plumblog_render::PluginMeta;
use plumblog_store::{
    LAST_BACKUP_KEY, OptionOwner, PluginState, SITE_ID_KEY, SettingsStore, is_internal_setting,
    public_settings,
};
use plumblog_store::{anonymity, comment};
use plumblog_syslog::EventKind;
use std::fmt::Write as _;

mod logo;
mod plugins;
#[cfg(test)]
use plugins::{PluginRow, merge_plugins};
pub use plugins::{plugin_put, plugins};

use super::{Input, Principal, changed, invalid, stored_json};
use crate::api::body::{Fields, Out, json_string, object};
use crate::api::{Ctx, Reply, passkey};
use crate::pages::reader_db::{SITE_ICON_KEY, SITE_IMAGE_KEY};
use crate::test_hooks::pause;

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

/// `{"<key>":<value>,...}` under `wrap`.
fn values_json(ctx: &Ctx, wrap: &str, rows: &[(String, String)]) -> String {
    let fields: Vec<(&str, Out)> = rows
        .iter()
        .map(|(k, v)| (k.as_str(), stored_json(ctx, k, v)))
        .collect();
    object(&[(wrap, Out::Raw(object(&fields)))])
}

/// `GET /api/v1/settings`: every setting but the internal ones.
pub async fn list(ctx: &Ctx, p: &Principal) -> Result<Reply> {
    let mut rows = public_settings(ctx.store.all_settings().await?);
    // The owner's mail addresses go to the owner's session only, not to a read token or a lower role.
    if p.session_user().is_err() || p.require(Permission::ManageSettings).is_err() {
        rows.retain(|(k, _)| k != api::MAIL_TO_SETTING && k != api::MAIL_FROM_SETTING);
    }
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
    if api::SETUP_ONLY_SETTINGS.contains(&key) {
        return Err(Error::new(
            ErrorCode::SettingSetupOnly,
            format!("{key}: only `blog setup` writes this setting"),
        )
        .at("key"));
    }
    // The PNG icon hashes: only an upload may say which inputs a stored PNG was drawn from.
    if is_internal_setting(key)
        || key == SITE_ID_KEY
        || key == LAST_BACKUP_KEY
        // What `blog setup`/`blog deploy` read from Cloudflare: only they may say it.
        || key == plan::PLAN_DETECTED_SETTING
        // The calendar's, kept by the daily job: a hand-set year would hide the wrong one.
        || key == api::THIS_YEAR_SETTING
        || api::ICON_PNG_SETTINGS.contains(&key)
        // Read from the logo itself on save; a hand-set size would misshape it.
        || LOGO_SIZE_SETTINGS.contains(&key)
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

/// Turning anonymity mode on deletes for good, so the session alone is not enough: the password
/// or a passkey, as for adding a passkey. Off deletes nothing and asks nothing.
async fn confirm_anonymity(ctx: &Ctx, p: &Principal, input: &Input) -> Result<()> {
    let proof = Fields::from_strings(
        passkey::REAUTH_FIELDS
            .iter()
            .filter_map(|n| input.str(n).map(|v| ((*n).to_owned(), v.to_owned()))),
    );
    passkey::reauthenticate(ctx, p.session_user()?, &proof, "anonymity on").await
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

/// The automatic package updates' list (`plumblog_model::package_auto`), refused when it is not one.
fn package_auto_value(key: &str, value: &str) -> Result<()> {
    if key == plumblog_model::package_auto::SETTING
        && plumblog_model::package_auto::parse(value).is_none()
    {
        return Err(invalid(
            "value",
            "a JSON list of at most 64 entries like \"theme:<author>/<name>\" or \"plugin:<author>/<name>\"",
        ));
    }
    Ok(())
}

pub async fn put(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::ManageSettings)?;
    let key = input.str("key").unwrap_or_default();
    writable_key(key)?;
    session_only(p, key)?;
    let mut value = input.json("value").unwrap_or_default();
    // Anything but a JSON bool would read as off (`anonymity::is_on`): refuse it, so a typo
    // never leaves the owner believing the mode is on.
    if (key == api::ANONYMITY_SETTING || key == api::ADMIN_UPDATES_SETTING)
        && value != "true"
        && value != "false"
    {
        return Err(invalid("value", "true or false"));
    }
    package_auto_value(key, &value)?;
    crate::pages::menu::bad_value(key, &value).map_or(Ok(()), |why| Err(invalid("value", why)))?;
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
    if key == SITE_ICON_KEY || key == SITE_IMAGE_KEY || LOGO_SETTINGS.contains(&key) {
        value = logo::image_value(ctx, &value).await?;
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
    super::mail_settings::check(ctx, key, &value).await?;
    // Last check before the write: a language change that does not fit today writes nothing.
    super::lang_guard::check(ctx, p, key, Some(&value)).await?;
    if key == api::ANONYMITY_SETTING && value == "true" {
        confirm_anonymity(ctx, p, input).await?;
    }
    // Before the logo itself, so its write is the one that moves the content version last.
    logo::record_size(ctx, key, &value).await?;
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
    super::mail_settings::after(ctx, key, &value).await?;
    if key == api::ANONYMITY_SETTING && value == "true" {
        super::mail_settings::forget(ctx).await?;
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
    super::lang_guard::check(ctx, p, key, None).await?;
    ctx.store.delete_setting(key).await?;
    logo::forget_size(ctx, key).await?;
    changed(ctx, p, "setting.delete", key).await;
    super::mail_settings::dropped(ctx, key).await?;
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
    crate::theme_package::prepare(&ctx.env, &ctx.store).await;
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
    let rows = super::option_carry::with_carried(ctx, owner, &n, rows).await;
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
    crate::theme_package::prepare(&ctx.env, &ctx.store).await;
    if owner == OptionOwner::Theme && crate::theme_runtime::unavailable(&ctx.env, name) {
        return Err(Error::new(
            ErrorCode::ThemeUnavailable,
            format!("theme {name} is the pushed theme but did not load; push it again"),
        ));
    }
    let themes = [
        crate::theme_runtime::current(),
        crate::theme_runtime::embedded().map(crate::theme_runtime::ActiveTheme::Static),
    ];
    let mut loaded = themes.iter().filter_map(|t| t.as_ref().ok());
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
    crate::theme_package::prepare(&ctx.env, &ctx.store).await;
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

#[cfg(test)]
mod tests {
    use super::{PluginRow, merge_plugins, name, writable_key};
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
        for key in plumblog_store::INTERNAL_SETTING_KEYS.iter().chain(&[
            plumblog_store::SITE_ID_KEY,
            plumblog_store::LAST_BACKUP_KEY,
            plumblog_store::BACKUP_RECIPIENT_KEY,
            plumblog_model::api::THIS_YEAR_SETTING,
        ]) {
            assert!(writable_key(key).is_err(), "{key}");
        }
        assert!(writable_key("title").is_ok());
        for key in [
            plumblog_store::ORIGIN_KEY,
            plumblog_store::TURNSTILE_SITE_KEY,
        ] {
            let e = writable_key(key).unwrap_err();
            assert_eq!(e.code.as_str(), "settings.setup_only", "{key}");
        }
        // The save takes exactly the proof fields the passkey routes check.
        let put = plumblog_model::api::ROUTES
            .iter()
            .find(|r| r.id == plumblog_model::api::RouteId::SettingPut)
            .unwrap();
        let sent: Vec<&str> = put.fields.iter().map(|f| f.name).skip(2).collect();
        assert_eq!(sent, crate::api::passkey::REAUTH_FIELDS);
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
    }
}
