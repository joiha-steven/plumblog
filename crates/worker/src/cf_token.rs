//! The one place the wasm reads a Cloudflare token (decision `2026-12-14-one-token`): the
//! updater's remembered one, the stats read token's pair, and taking a token out of a text. The
//! JS twin is `js/update-cf-token.mjs`.

use worker::Env;

/// The updater's remembered token (`TOKEN_SECRET` in update-cf-token.mjs).
pub(crate) const UPDATE_SECRET: &str = "UPDATE_TOKEN";

/// The secret `name`, unless it is missing or blank.
fn secret(env: &Env, name: &str) -> Option<String> {
    env.secret(name)
        .ok()
        .map(|s| s.to_string())
        .filter(|s| !s.trim().is_empty())
}

/// The stats pair: the account id and the read token, or the name of the first one missing.
pub(crate) fn stats(env: &Env) -> Result<(String, String), &'static str> {
    let get = |name: &'static str| secret(env, name).ok_or(name);
    Ok((
        get(plumblog_model::STATS_ACCOUNT_ID)?,
        get(plumblog_model::STATS_READ_TOKEN)?,
    ))
}

/// The remembered updater token, trimmed (a test build may set it as a var).
pub(crate) fn remembered(env: &Env) -> Option<String> {
    let stored = env.secret(UPDATE_SECRET).ok().map(|s| s.to_string());
    let var = || env.var(UPDATE_SECRET).ok().map(|v| v.to_string());
    stored
        .or_else(var)
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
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
