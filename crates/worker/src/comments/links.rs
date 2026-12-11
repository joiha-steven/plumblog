//! The pages behind a reply subscription mail's links (docs/architecture/mail.md, links):
//! `/comments/subscription/confirm?t=..` and `/comments/subscription/unsubscribe?t=..`.
//! GET shows one button and changes nothing (mail scanners open links); POST does it. A mail
//! client's one-click unsubscribe (RFC 8058) is a POST to the same URL and needs nothing more.
//! No cookie and no same-origin check: mail clients post cross-site, and a request can only
//! change the one row its signed token names. Every link that does not work gets the same
//! neutral page, so a link never tells whether an address is subscribed.

use plumblog_i18n::Key;
use plumblog_mail::token::{Kind, parse, same_mac, signed_text};
use plumblog_syslog::request_id;
use worker::{Env, Request, Response, Result, console_error};

use crate::d1::D1Store;
use crate::d1::subscriptions::PENDING_TTL_MS;
use crate::keys;
use crate::mail::subscribe::{CONFIRM_PATH, UNSUBSCRIBE_PATH};
use crate::pages::{core_text, refusal_lang};

/// The largest POST body accepted. The body is never read: the token is in the URL.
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

fn now_ms() -> i64 {
    i64::try_from(worker::Date::now().as_millis()).unwrap_or(i64::MAX)
}

/// Handles GET, HEAD and POST of a link page (`kind` from [`kind_of`]).
pub async fn handle(req: &Request, env: &Env, kind: Kind) -> Result<Response> {
    let rid = request_id(req.headers().get("cf-ray")?.as_deref(), super::random_id);
    let post = req.method() == worker::Method::Post;
    let too_big = req
        .headers()
        .get("content-length")?
        .and_then(|v| v.trim().parse::<u64>().ok())
        .is_some_and(|n| n > MAX_BODY);
    if post && too_big {
        return Ok(Response::empty()?.with_status(413));
    }
    let url = req.url()?;
    let t = url
        .query_pairs()
        .find(|(k, _)| k == "t")
        .map(|(_, v)| v.into_owned())
        .unwrap_or_default();
    // Junk costs no D1 read: its page speaks the reader's language instead of the site's.
    let Some((id, mac)) = parse(&t) else {
        let accept = req.headers().get("accept-language")?;
        return page(
            &refusal_lang(None, accept.as_deref()),
            kind,
            Shown::Gone,
            "",
        );
    };
    let failed = |what: &str, code: &str| {
        console_error!("[{}] subscription.{what} failed: {code}", rid.as_str());
        Response::error(core_text("en", keys::PAGE_FAILED), 503)
    };
    let store = match env.d1("DB") {
        Ok(d) => D1Store::new(d),
        Err(_) => return failed("d1", "no binding"),
    };
    let found = match store.subs_link_row(id).await {
        Ok(r) => r,
        Err(e) => return failed("read", e.code.as_str()),
    };
    let lang = found.site_lang.unwrap_or_else(|| "en".to_owned());
    let now = now_ms();
    let Some((email, active, created)) = found.row else {
        return page(&lang, kind, Shown::Gone, "");
    };
    // An unconfirmed row past its 7 days cannot be confirmed (the job deletes it soon); it can
    // still be unsubscribed.
    if kind == Kind::Confirm && !active && created < now - PENDING_TTL_MS {
        return page(&lang, kind, Shown::Gone, "");
    }
    let key = match crate::limit_key::mail_link_key(env, now, rid.as_str()).await {
        Ok(k) => k,
        Err(e) => return failed("key", e.code.as_str()),
    };
    let want = match crate::limit_key::mac(&key, &signed_text(kind, id, &email, created)).await {
        Ok(m) => m,
        Err(e) => return failed("mac", e.code.as_str()),
    };
    if !same_mac(&want, mac) {
        return page(&lang, kind, Shown::Gone, "");
    }
    if !post {
        return page(&lang, kind, Shown::Ask, &t);
    }
    let done = match kind {
        Kind::Confirm => store.subs_activate(id).await,
        Kind::Unsubscribe => store.subs_delete(id).await,
    };
    match done {
        Ok(()) => page(&lang, kind, Shown::Done, ""),
        Err(e) => failed("write", e.code.as_str()),
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The page's markup: the words from `lang`'s core locale; a form only for [`Shown::Ask`],
/// posting to the same link (`t`, already checked to be digits, a dot and hex).
fn markup(lang: &str, kind: Kind, shown: Shown, t: &str) -> String {
    let say = |k: Key| escape(&core_text(lang, k));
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
    let body = match shown {
        Shown::Ask => format!(
            "<p>{}</p><form method=\"post\" action=\"{path}?t={}\"><button type=\"submit\">{}</button></form>",
            say(text),
            escape(t),
            say(button)
        ),
        Shown::Done => format!("<p>{}</p>", say(done)),
        Shown::Gone => format!("<p>{}</p>", say(keys::SUB_GONE)),
    };
    format!(
        "<!doctype html><html lang=\"{}\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<meta name=\"robots\" content=\"noindex\"><title>{t0}</title>\
<style>body{{font:1.125rem/1.5 system-ui,sans-serif;max-width:34rem;margin:3rem auto;padding:0 1.25rem}}\
button{{font:inherit;padding:.5rem 1.25rem;min-height:2.75rem}}</style></head>\
<body><main><h1>{t0}</h1>{body}</main></body></html>",
        escape(lang),
        t0 = say(title),
    )
}

/// The answer: never stored, never indexed, no referrer, nothing loaded from anywhere.
fn page(lang: &str, kind: Kind, shown: Shown, t: &str) -> Result<Response> {
    let mut res = Response::from_html(markup(lang, kind, shown, t))?;
    let h = res.headers_mut();
    h.set("content-type", "text/html; charset=utf-8")?;
    h.set("cache-control", "no-store")?;
    h.set("x-robots-tag", "noindex")?;
    h.set("referrer-policy", "no-referrer")?;
    h.set("x-content-type-options", "nosniff")?;
    h.set(
        "content-security-policy",
        "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'",
    )?;
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::{Kind, Shown, kind_of, markup};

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
    fn only_the_ask_page_has_a_form_and_it_posts_to_the_same_link() {
        let ask = markup("en", Kind::Unsubscribe, Shown::Ask, "7.ab");
        assert!(
            ask.contains("action=\"/comments/subscription/unsubscribe?t=7.ab\""),
            "{ask}"
        );
        for shown in [Shown::Done, Shown::Gone] {
            assert!(!markup("en", Kind::Confirm, shown, "").contains("<form"));
        }
        assert!(!ask.contains("<script"));
    }
}
