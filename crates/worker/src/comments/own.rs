//! The two read-mostly routes the comments script uses (C3b of #621): `GET <post>/comments/mine`
//! (this browser's own pending and approved comments on the post) and `POST
//! <post>/comments/preview` (the server's Markdown for a draft). Neither stores anything, both
//! answer JSON with `nosniff` and no CORS headers, so no other site can read them.

use super::same_origin;
use crate::d1::D1Store;
use crate::keys;
use crate::pages::core_text;
use plumblog_comments::{MINE_PER_WINDOW, PREVIEWS_PER_WINDOW, trust};
use plumblog_model::{Error, ErrorCode};
use plumblog_store::comment;
use worker::{Env, Request, Response, Result, console_error};

thread_local! {
    static PREVIEWS: std::cell::RefCell<plumblog_comments::CheckCounts> = std::cell::RefCell::default();
    static MINES: std::cell::RefCell<plumblog_comments::CheckCounts> = std::cell::RefCell::default();
}

/// JSON, never a page: `nosniff`, no store, and `Vary: Cookie` because `mine` depends on it.
fn json(body: &serde_json::Value, status: u16) -> Result<Response> {
    let mut res = Response::from_json(body)?.with_status(status);
    let h = res.headers_mut();
    h.set("cache-control", "no-store")?;
    h.set("x-content-type-options", "nosniff")?;
    h.set("vary", "Cookie")?;
    Ok(res)
}

fn nothing() -> Result<Response> {
    let mut res = Response::empty()?.with_status(204);
    let h = res.headers_mut();
    h.set("cache-control", "no-store")?;
    h.set("vary", "Cookie")?;
    Ok(res)
}

fn refusal(e: &Error) -> Result<Response> {
    let status = match e.code {
        ErrorCode::CommentRateLimited => 429,
        ErrorCode::Forbidden => 403,
        ErrorCode::CommentsUnavailable => 503,
        _ => 400,
    };
    json(&serde_json::json!({ "code": e.code.as_str() }), status)
}

async fn post_of(
    store: &D1Store,
    lang: Option<&str>,
    slug: &str,
) -> std::result::Result<Option<(plumblog_model::PostId, bool)>, Response> {
    super::comment_target(store, lang, slug).await.map_err(|e| {
        console_error!("comments: post lookup failed: {e}");
        Response::error(core_text("en", keys::PAGE_NOT_FOUND), 503)
            .unwrap_or_else(|_| Response::empty().unwrap())
    })
}

/// `GET <post>/comments/mine`: the comments this browser wrote on the post, or 204 (no key, an
/// unknown key, a blocked browser: all the same empty answer). Only that browser's own rows,
/// never another commenter's, an address or the key.
pub async fn mine(req: &Request, env: &Env, lang: Option<&str>, slug: &str) -> Result<Response> {
    // A cross-site request has no business here; the cookie is `SameSite=Lax` and the answer
    // carries no CORS header either, so this is a third lock.
    let fetch_site = req.headers().get("sec-fetch-site").ok().flatten();
    if fetch_site.as_deref() == Some("cross-site") {
        return nothing();
    }
    let Some(key) = req
        .headers()
        .get("cookie")
        .ok()
        .flatten()
        .and_then(|c| trust::key_from_cookie_header(&c).map(str::to_owned))
    else {
        return nothing();
    };
    // A cheap per-address cap before D1, like preview's: a script in a loop costs memory, not reads.
    let now = i64::try_from(worker::Date::now().as_millis()).unwrap_or(i64::MAX);
    let ip = req.headers().get("cf-connecting-ip").ok().flatten();
    let allowed = match ip.as_deref().map(plumblog_auth::ratelimit::ip_key) {
        Some(Ok(k)) => MINES.with(|c| c.borrow_mut().take_up_to(&k, now, MINE_PER_WINDOW)),
        _ => true,
    };
    if !allowed {
        return refusal(&Error::new(
            ErrorCode::CommentRateLimited,
            "too many lookups",
        ));
    }
    let Ok(d1) = env.d1("DB") else {
        return nothing();
    };
    let store = D1Store::new(d1);
    let post = match post_of(&store, lang, slug).await {
        Ok(Some((id, _))) => id,
        Ok(None) => return nothing(),
        Err(res) => return Ok(res),
    };
    let Ok(hash) = super::key_hash(&key).await else {
        return nothing();
    };
    let own = match comment::own_on_post(&store, &hash, post).await {
        Ok(Some(rows)) if !rows.is_empty() => rows,
        Ok(_) => return nothing(),
        Err(e) => {
            console_error!("comments: own comments failed: {e}");
            return nothing();
        }
    };
    let rows: Vec<_> = own
        .iter()
        .map(|c| {
            let live = !c.edit_locked && trust::may_edit(c.created_at, now);
            serde_json::json!({
                "id": c.id.0,
                "status": c.status.as_str(),
                "parent_id": c.parent_id.map(|p| p.0),
                "reply_to_id": c.links.reply_to_id.map(|p| p.0),
                "author": c.author_name,
                "body": c.body,
                "html": c.body_html.clone().unwrap_or_default(),
                "created_at": c.created_at,
                "edited": c.edited_at.is_some(),
                "edit_until": live.then_some(c.created_at + trust::EDIT_WINDOW_MS),
            })
        })
        .collect();
    json(&serde_json::json!({ "now": now, "comments": rows }), 200)
}

/// `POST <post>/comments/preview`: `body=` in, `{html}` out, from the one renderer a stored
/// comment goes through. Same-origin only, per-address cap in memory, no token, no D1 write.
pub async fn preview(
    req: &mut Request,
    env: &Env,
    lang: Option<&str>,
    slug: &str,
) -> Result<Response> {
    if !same_origin(req) {
        return refusal(&Error::new(
            ErrorCode::Forbidden,
            "cross-site or unmarked request",
        ));
    }
    let form = match super::read_form(req).await {
        Ok(f) => f,
        Err(e) => return refusal(&e),
    };
    let now = i64::try_from(worker::Date::now().as_millis()).unwrap_or(i64::MAX);
    let allowed = match form
        .remote_ip
        .as_deref()
        .map(plumblog_auth::ratelimit::ip_key)
    {
        Some(Ok(k)) => PREVIEWS.with(|c| c.borrow_mut().take_up_to(&k, now, PREVIEWS_PER_WINDOW)),
        _ => true,
    };
    if !allowed {
        return refusal(&Error::new(
            ErrorCode::CommentRateLimited,
            "too many previews",
        ));
    }
    let Ok(d1) = env.d1("DB") else {
        return refusal(&Error::new(ErrorCode::CommentsUnavailable, "no D1"));
    };
    match post_of(&D1Store::new(d1), lang, slug).await {
        Ok(Some((_, true))) => {}
        Ok(Some((_, false))) => return refusal(&Error::new(ErrorCode::CommentsClosed, "closed")),
        Ok(None) => return nothing_found(),
        Err(res) => return Ok(res),
    }
    match comment::preview_html(&form.body) {
        Ok(html) => json(&serde_json::json!({ "html": html }), 200),
        Err(e) => refusal(&e),
    }
}

fn nothing_found() -> Result<Response> {
    json(&serde_json::json!({ "code": "not_found" }), 404)
}
