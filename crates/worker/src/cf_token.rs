//! The one place the wasm reads a Cloudflare token (decision `2026-12-14-one-token`, issue
//! #908): the owner's one token, the narrow ones `blog` minted before it (read only when the
//! one is absent, so a blog from before keeps working), and taking a token out of a text. The JS
//! twin is `js/update-cf-token.mjs`.

use worker::Env;

/// The one Cloudflare token (`TOKEN_SECRET` in cf-secrets.mjs).
pub(crate) const TOKEN_SECRET: &str = plumblog_model::CLOUDFLARE_TOKEN;
/// The updater's old minted token (`UPDATE_SECRET` in cf-secrets.mjs).
pub(crate) const UPDATE_SECRET: &str = "UPDATE_TOKEN";

/// The secret `name`, unless it is missing or blank.
fn secret(env: &Env, name: &str) -> Option<String> {
    env.secret(name)
        .ok()
        .map(|s| s.to_string())
        .filter(|s| !s.trim().is_empty())
}

/// The secret (or, in a test build, var) `name`, trimmed, unless it is missing or blank.
fn stored(env: &Env, name: &str) -> Option<String> {
    let var = || env.var(name).ok().map(|v| v.to_string());
    env.secret(name)
        .ok()
        .map(|s| s.to_string())
        .or_else(var)
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
}

/// The stats pair: the account id and the token (the one, else the old read token), or the
/// name of the first one missing.
pub(crate) fn stats(env: &Env) -> Result<(String, String), &'static str> {
    let account =
        secret(env, plumblog_model::STATS_ACCOUNT_ID).ok_or(plumblog_model::STATS_ACCOUNT_ID)?;
    let token = stored(env, TOKEN_SECRET)
        .or_else(|| secret(env, plumblog_model::STATS_READ_TOKEN))
        .ok_or(plumblog_model::STATS_READ_TOKEN)?;
    Ok((account, token))
}

/// The remembered token: the one, else the old updater token.
pub(crate) fn remembered(env: &Env) -> Option<String> {
    stored(env, TOKEN_SECRET).or_else(|| stored(env, UPDATE_SECRET))
}

/// Whether an old minted token (updater or stats) waits next to the one for the cron to retire
/// it (`hasOldToken` in cf-secrets.mjs; `api::v1::update::old_token`).
pub(crate) fn old_token_waits(env: &Env) -> bool {
    stored(env, TOKEN_SECRET).is_some()
        && (stored(env, UPDATE_SECRET).is_some()
            || stored(env, plumblog_model::STATS_READ_TOKEN).is_some())
}

/// The bindings the lazy `update` module gets (`lazy_js::MODULES`): its state and migrations,
/// the one token and the old updater token (its fallback, and asked its own id when the one
/// replaces it), the old stats token and its account id (the cron retires that token:
/// `update-old-token.mjs`), and this Worker's account and script.
pub(crate) const UPDATE_BINDINGS: &[&str] = &[
    "MEDIA",
    "DB",
    TOKEN_SECRET,
    UPDATE_SECRET,
    plumblog_model::STATS_READ_TOKEN,
    plumblog_model::STATS_ACCOUNT_ID,
    "CF_ACCOUNT_ID",
    "CF_SCRIPT_NAME",
];

/// Every Cloudflare token this Worker holds, for scrubbing a text of them.
pub(crate) fn held(env: &Env) -> Vec<String> {
    [
        TOKEN_SECRET,
        UPDATE_SECRET,
        plumblog_model::STATS_READ_TOKEN,
    ]
    .into_iter()
    .filter_map(|n| stored(env, n))
    .collect()
}

/// The header a Cloudflare token is sent in.
pub(crate) fn authorization(token: &str) -> String {
    format!("Bearer {token}")
}

/// `text` with every one of `secrets` replaced by `[token]`.
pub(crate) fn scrub(text: &str, secrets: &[String]) -> String {
    secrets
        .iter()
        .fold(text.to_owned(), |t, s| t.replace(s.as_str(), "[token]"))
}

#[cfg(test)]
mod tests;
