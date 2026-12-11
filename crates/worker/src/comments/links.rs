//! The pages behind a reply subscription mail's links (docs/architecture/mail.md, links):
//! `/comments/subscription/confirm?t=..` and `/comments/subscription/unsubscribe?t=..`.
//! GET shows one button and changes nothing (mail scanners open links); POST does it. A mail
//! client's one-click unsubscribe (RFC 8058) is a POST to the same URL and needs nothing more.
//! No cookie and no same-origin check: mail clients post cross-site, and a request can only
//! change the one row its signed token names. Every link that does not work gets the same
//! neutral page, so a link never tells whether an address is subscribed.

use plumblog_mail::token::{Kind, parse, same_mac, signed_text};
use plumblog_syslog::request_id;
use worker::{Env, Request, Response, Result, console_error};

use crate::d1::D1Store;
use crate::d1::subscriptions::PENDING_TTL_MS;
use crate::keys;
use crate::mail::subscribe::{CONFIRM_PATH, UNSUBSCRIBE_PATH};
use crate::pages::{SubscriptionWords, core_text, subscription_page};

/// The largest POST body accepted; only a one-click body is ever read.
const MAX_BODY: u64 = 1024;

/// What the link does, by its path; `None` for any other path.
#[must_use]
pub fn kind_of(path: &str) -> Option<Kind> {
    match path {
        CONFIRM_PATH => Some(Kind::Confirm),
        UNSUBSCRIBE_PATH => Some(Kind::Unsubscribe),
        _ => None,
    }
}

/// What the page says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    /// The button (GET of a working link).
    Ask,
    /// The button was pressed.
    Done,
    /// Anything that does not work.
    Gone,
}

/// A step that could not run: what, and the error code, for the log.
type Failed = (&'static str, String);

fn now_ms() -> i64 {
    i64::try_from(worker::Date::now().as_millis()).unwrap_or(i64::MAX)
}

/// Handles GET, HEAD and POST of a link page (`kind` from [`kind_of`]). The page is the
/// theme's (`subscription.html`); a mail client's one-click POST gets an empty 200 instead, so
/// unsubscribing never waits on, or fails with, the theme.
pub async fn handle(req: &Request, env: &Env, kind: Kind) -> Result<Response> {
    let rid = request_id(req.headers().get("cf-ray")?.as_deref(), super::random_id);
    let post = req.method() == worker::Method::Post;
    let length = req
        .headers()
        .get("content-length")?
        .and_then(|v| v.trim().parse::<u64>().ok());
    if post && length.is_some_and(|n| n > MAX_BODY) {
        return Ok(Response::empty()?.with_status(413));
    }
    let one_click =
        post && length.is_some() && is_one_click(&req.clone()?.text().await.unwrap_or_default());
    let url = req.url()?;
    let t = url
        .query_pairs()
        .find(|(k, _)| k == "t")
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default();
    // The failure page speaks the reader's language: the site's when D1 answers (one read), else
    // the browser's `Accept-Language`, else English.
    let accept = req.headers().get("accept-language")?;
    let failed = async |what: &str, code: &str, store: Option<&D1Store>| {
        console_error!("[{}] subscription.{what} failed: {code}", rid.as_str());
        let site = match store {
            Some(s) => plumblog_store::SettingsStore::get_setting(s, "site_lang")
                .await
                .ok()
                .flatten()
                .and_then(|j| serde_json::from_str::<String>(&j).ok()),
            None => None,
        };
        let lang = site.unwrap_or_else(|| crate::pages::refusal_lang(None, accept.as_deref()));
        Response::error(core_text(&lang, keys::PAGE_FAILED), 503)
    };
    let store = match env.d1("DB") {
        Ok(d) => D1Store::new(d),
        Err(_) => return failed("d1", "no binding", None).await,
    };
    let shown = match act(&store, env, kind, &t, post, rid.as_str()).await {
        Ok(s) => s,
        Err((what, code)) => return failed(what, &code, Some(&store)).await,
    };
    if one_click {
        return private(Response::empty()?);
    }
    match subscription_page(env, &store, url.path(), &words(kind, shown, &t)).await {
        Ok(res) => private(res),
        Err(detail) => failed("render", &detail, Some(&store)).await,
    }
}

/// RFC 8058's body, urlencoded or multipart: `List-Unsubscribe=One-Click`. The page's own
/// button posts an empty body.
fn is_one_click(body: &str) -> bool {
    body.contains("List-Unsubscribe") && body.contains("One-Click")
}

/// Checks the link and, on a POST, does what it says. Junk reads no row.
async fn act(
    store: &D1Store,
    env: &Env,
    kind: Kind,
    t: &str,
    post: bool,
    rid: &str,
) -> std::result::Result<Shown, Failed> {
    let code =
        |what: &'static str| move |e: plumblog_model::Error| (what, e.code.as_str().to_owned());
    let Some((id, mac)) = parse(t) else {
        return Ok(Shown::Gone);
    };
    let found = store.subs_link_row(id).await.map_err(code("read"))?;
    let now = now_ms();
    let Some((email, active, created)) = found.row else {
        return Ok(Shown::Gone);
    };
    // An unconfirmed row past its 7 days cannot be confirmed (the job deletes it soon); it can
    // still be unsubscribed.
    if kind == Kind::Confirm && !active && created < now - PENDING_TTL_MS {
        return Ok(Shown::Gone);
    }
    let key = crate::limit_key::mail_link_key(env, now, rid)
        .await
        .map_err(code("key"))?;
    let want = crate::limit_key::mac(&key, &signed_text(kind, id, &email, created))
        .await
        .map_err(code("mac"))?;
    if !same_mac(&want, mac) {
        return Ok(Shown::Gone);
    }
    if !post {
        return Ok(Shown::Ask);
    }
    match kind {
        Kind::Confirm => store.subs_activate(&email, now).await,
        Kind::Unsubscribe => store.subs_delete(&email).await,
    }
    .map_err(code("write"))?;
    Ok(Shown::Done)
}

/// The page's words as core locale keys; a button only for [`Shown::Ask`], posting to the
/// same link (`t`, already checked to be digits, a dot and hex).
fn words(kind: Kind, shown: Shown, t: &str) -> SubscriptionWords {
    let (title, text, button, done, path) = match kind {
        Kind::Confirm => (
            keys::SUB_CONFIRM_TITLE,
            keys::SUB_CONFIRM_TEXT,
            keys::SUB_CONFIRM_BUTTON,
            keys::SUB_CONFIRMED,
            CONFIRM_PATH,
        ),
        Kind::Unsubscribe => (
            keys::SUB_STOP_TITLE,
            keys::SUB_STOP_TEXT,
            keys::SUB_STOP_BUTTON,
            keys::SUB_STOPPED,
            UNSUBSCRIBE_PATH,
        ),
    };
    let (text, ask) = match shown {
        Shown::Ask => (text, Some((button, format!("{path}?t={t}")))),
        Shown::Done => (done, None),
        Shown::Gone => (keys::SUB_GONE, None),
    };
    SubscriptionWords { title, text, ask }
}

/// Never stored, never indexed, no referrer. The CSP is the reader pages' (entry.mjs, from
/// the script policy the page carries).
fn private(mut res: Response) -> Result<Response> {
    let h = res.headers_mut();
    h.set("cache-control", "no-store")?;
    h.set("x-robots-tag", "noindex")?;
    h.set("referrer-policy", "no-referrer")?;
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::{Kind, Shown, is_one_click, kind_of, words};

    #[test]
    fn only_the_two_paths_are_links() {
        assert_eq!(
            kind_of("/comments/subscription/confirm"),
            Some(Kind::Confirm)
        );
        assert_eq!(
            kind_of("/comments/subscription/unsubscribe"),
            Some(Kind::Unsubscribe)
        );
        assert_eq!(kind_of("/comments/subscription"), None);
    }

    #[test]
    fn only_the_ask_page_has_a_button_and_it_posts_to_the_same_link() {
        let ask = words(Kind::Unsubscribe, Shown::Ask, "7.ab");
        assert_eq!(
            ask.ask.map(|(_, to)| to).as_deref(),
            Some("/comments/subscription/unsubscribe?t=7.ab")
        );
        for shown in [Shown::Done, Shown::Gone] {
            assert!(words(Kind::Confirm, shown, "7.ab").ask.is_none());
        }
    }

    #[test]
    fn one_click_is_the_rfc_8058_body_in_either_encoding() {
        assert!(is_one_click("List-Unsubscribe=One-Click"));
        assert!(is_one_click(
            "--b\r\nContent-Disposition: form-data; name=\"List-Unsubscribe\"\r\n\r\nOne-Click\r\n--b--"
        ));
        assert!(!is_one_click(""));
    }
}
