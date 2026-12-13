//! Core pages outside the reader routes that the theme still lays out: a reply subscription
//! mail link's page (`crate::comments::links`). Same theme, options, menus and script policy as
//! a reader 404; never cached, so nothing here needs a page key or an `ETag`.

use super::db::{Db, ExtSource};
use super::source::ReaderSource;
use super::{HTML, Pages, configured, core_text, err, public_origin, script_policy, site};
use crate::d1::D1Store;
use plumblog_i18n::Key;
use plumblog_render::{Body, PageInfo, SubscriptionPage, Theme};
use std::cell::{Cell, RefCell};
use worker::{Env, Headers, Response};

/// What a subscription link's page says, as core locale keys. `ask` is the button and the
/// link it posts to, set only while the link still works.
pub struct Words {
    pub title: Key,
    pub text: Key,
    pub ask: Option<(Key, String)>,
}

/// A failed render: whether the theme's templates failed (a pushed theme may then fall back
/// to the embedded default), and the detail for the log.
type Failed = (bool, String);

/// The page in the site's language through the site's theme; a pushed theme whose templates
/// fail falls back to the embedded default, as any reader page does. The answer carries the
/// reader pages' script policy (entry.mjs makes it their CSP); cache and robots headers are
/// the caller's.
///
/// # Errors
/// A storage or template failure, as a detail for the log.
pub async fn subscription(
    env: &Env,
    d1: &D1Store,
    path: &str,
    words: &Words,
) -> std::result::Result<Response, String> {
    let year = crate::theme_package::prepare(env, d1).await;
    let choice = crate::theme_runtime::choose(year);
    let base = choice.theme.clone().map_err(|e| format!("theme: {e}"))?;
    let db = Db(d1);
    let (html, served) = match render(&base, year, &db, path, words).await {
        Ok(html) => (html, choice.served()),
        Err((true, detail)) => {
            let Some(fallback) = crate::theme_runtime::fallback(path, &detail) else {
                return Err(detail);
            };
            let html = render(fallback, year, &db, path, words)
                .await
                .map_err(|(_, d)| d)?;
            (html, None)
        }
        Err((false, detail)) => return Err(detail),
    };
    respond(path, html, served).map_err(|e| e.to_string())
}

async fn render(
    base: &Theme,
    year: &'static str,
    db: &(impl ReaderSource + ExtSource),
    path: &str,
    words: &Words,
) -> std::result::Result<String, Failed> {
    let (theme, _) = configured(base, db).await.map_err(|e| (false, e))?;
    let (settings, footer) = db
        .settings_and_presence(None)
        .await
        .map_err(|e| (false, err(e)))?;
    let failed = Cell::new(false);
    let origin = public_origin(&settings);
    let mut p = Pages {
        src: db,
        theme,
        site: site(&settings, &settings.lang, year),
        info: PageInfo {
            lang: settings.lang.clone(),
            // The path only: the token stays out of every link but the form's.
            canonical: format!("{origin}{path}"),
            origin: origin.to_owned(),
        },
        per: settings.per_page.max(1),
        settings: &settings,
        complete: Cell::new(true),
        theme_failed: &failed,
        footer: Some(footer),
        menu: RefCell::new(None),
        menu_read: Cell::new(false),
        sections: RefCell::new((String::new(), Vec::new())),
        all_presence: RefCell::new(None),
        results: RefCell::new(None),
    };
    p.site.touch_icon_url = p.touch_icon_url();
    p.ensure_menu().await;
    let page = words_in(&settings.lang, words);
    p.render(&Body::Subscription { page: &page })
        .map_err(|d| (failed.get(), d))
}

fn words_in(lang: &str, words: &Words) -> SubscriptionPage {
    let say = |k: Key| core_text(lang, k);
    let (button, action) = words
        .ask
        .as_ref()
        .map_or_else(Default::default, |(k, to)| (say(*k), to.clone()));
    SubscriptionPage {
        title: say(words.title),
        text: say(words.text),
        button,
        action,
    }
}

fn respond(path: &str, html: String, served: Option<&str>) -> worker::Result<Response> {
    let h = Headers::new();
    let (body, _) = script_policy::prepare(path, HTML, html, &h)?;
    crate::theme_runtime::set_served(&h, served)?;
    Ok(Response::ok(body)?.with_headers(h))
}
