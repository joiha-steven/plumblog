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

/// `text` with every one of `secrets` replaced by `[token]`.
pub(crate) fn scrub(text: &str, secrets: &[String]) -> String {
    secrets
        .iter()
        .fold(text.to_owned(), |t, s| t.replace(s.as_str(), "[token]"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn the_js_twin_names_the_same_secret() {
        let js = include_str!("../js/update-cf-token.mjs");
        assert!(js.contains(&format!("TOKEN_SECRET = \"{UPDATE_SECRET}\"")));
    }

    fn sources(dir: &Path, out: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs" || e == "mjs") {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                out.push((name, std::fs::read_to_string(&path).unwrap()));
            }
        }
    }

    /// A token is read through this module or its JS twin, never beside them.
    #[test]
    fn no_other_file_reads_a_token() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = Vec::new();
        sources(&root.join("src"), &mut files);
        sources(&root.join("js"), &mut files);
        let reads = [
            "env.UPDATE_TOKEN",
            "secret(\"UPDATE_TOKEN",
            "var(\"UPDATE_TOKEN",
            "get(plumblog_model::STATS_",
        ];
        let found: Vec<String> = files
            .iter()
            .filter(|(name, _)| name != "cf_token.rs" && name != "update-cf-token.mjs")
            .flat_map(|(name, text)| {
                reads
                    .iter()
                    .filter(|r| text.contains(**r))
                    .map(move |r| format!("{name}: {r}"))
            })
            .collect();
        assert!(files.len() > 50 && found.is_empty(), "{found:?}");
    }
}
