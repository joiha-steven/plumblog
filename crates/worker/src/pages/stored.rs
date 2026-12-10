//! The R2 copy of a rendered page: what a miss puts there and what the pre-render stores.

use super::{
    D1Store, Db, Env, Outcome, RenderError, Request, Result, cache, docs, etag, policy_for,
    render_in,
};

/// The R2 copy of a page the Cache API is about to keep, or `None` when the guards
/// ([`cache::may_store`]) or a missing version id keep it local.
#[expect(clippy::too_many_arguments, reason = "the parts of one rendered page")]
pub(super) fn stored_copy(
    req: &Request,
    env: &Env,
    version: u64,
    path: &str,
    body: &str,
    content_type: &'static str,
    etag: &str,
    cache_control: &'static str,
    choice: &crate::theme_runtime::Choice,
    script_src: Option<String>,
) -> Result<Option<cache::Stored>> {
    // A PNG outcome's body is a hash, not the icon (see `icon_answer`): R2 has the icon already.
    let Some(id) = crate::version_id(env).filter(|_| content_type != docs::PNG) else {
        return Ok(None);
    };
    if super::script_policy::too_long_for_r2(script_src.as_ref()) {
        return Ok(None);
    }
    let headers = req.headers();
    let credentials = headers.has("cookie")? || headers.has("authorization")?;
    let key = cache::store_key(&id, version, &choice.key_tag(), path);
    let get = req.method() == worker::Method::Get;
    if !cache::may_store(get, credentials, body.len(), &key, cache::store_limit(env)) {
        return Ok(None);
    }
    Ok(Some(cache::Stored {
        key,
        version_id: id,
        body: body.as_bytes().to_vec(),
        content_type,
        etag: etag.to_owned(),
        cache_control,
        theme: choice.served(),
        path: path.to_owned(),
        cf_ray: headers.get("cf-ray")?,
        script_src,
    }))
}

/// `path` as a reader miss renders it, for the cron to store in R2 under version id `id`:
/// the same render, cache policy and store guards (an anonymous GET), so the object is the
/// one a miss would have put. `None` when a miss would not store it either: a redirect, a
/// page the Cache API would not keep, or one the active theme's templates fail on (readers
/// get the default theme's uncached fallback, which never goes to R2).
///
/// # Errors
/// A storage failure, as a detail for the log.
pub(super) async fn render_stored(
    env: &Env,
    d1: &D1Store,
    id: &str,
    (version, year): (u64, &'static str),
    path: &str,
) -> std::result::Result<Option<cache::Stored>, String> {
    let db = Db(d1);
    let choice = crate::theme_runtime::choose(year);
    let outcome = match render_in(&choice, &db, &db, &db, path, "").await {
        Ok(o) => o,
        Err(RenderError::Theme(_)) => return Ok(None),
        Err(RenderError::Other(d)) => return Err(d),
    };
    let Outcome::Page {
        status,
        content_type,
        body,
        cacheable,
    } = outcome
    else {
        return Ok(None);
    };
    let (body, script_src) =
        super::script_policy::prepare(path, content_type, body, &worker::Headers::new())
            .map_err(|e| e.to_string())?;
    if super::script_policy::too_long_for_r2(script_src.as_ref()) {
        return Ok(None);
    }
    let (store, cache_control) = policy_for(content_type, status, cacheable);
    // A PNG outcome's body is a hash, not the icon (see `icon_answer`): R2 has the icon already.
    if content_type == docs::PNG {
        return Ok(None);
    }
    let key = cache::store_key(id, version, &choice.key_tag(), path);
    if !store || !cache::may_store(true, false, body.len(), &key, cache::store_limit(env)) {
        return Ok(None);
    }
    Ok(Some(cache::Stored {
        key,
        version_id: id.to_owned(),
        body: body.into_bytes(),
        content_type,
        etag: etag(version, &choice.key_tag(), Some(id)),
        cache_control,
        theme: choice.served(),
        path: path.to_owned(),
        cf_ray: None,
        script_src,
    }))
}
