//! The last step of `blog deploy`: the blog makes its plugin Worker `<name>-jobs` with the
//! server parts of the plugins that are on (`POST /api/v1/plugins/jobs/deploy`, #723 part A).
//! The blog is live and its deploy recorded by then, so nothing is rolled back; but a failure
//! fails the command ([`Code::PluginsIncomplete`]), since a plugin that is on would otherwise
//! silently not run. `blog deploy` again finishes it.
//! The call carries the owner token ([`TOKEN_ENV`]) and this folder's Cloudflare token, the
//! latter in the body to the blog's own `https://` origin only (`site_api::connect`).

use super::Site;
use crate::setup::{Failure, Run};
use crate::site_api::{self, SiteApi, SiteError};
use crate::text::Code;
use crate::theme::embed::{BUNDLED_PLUGINS, BUNDLED_SERVER_PLUGINS};
use crate::theme::install::{Env, TOKEN_ENV};
use plumblog_auth::api_token::ApiTokenSecret;
use plumblog_i18n::{Key, key};
use plumblog_model::ErrorCode;
use serde_json::{Value, json};

const ROUTE: &str = "/api/v1/plugins/jobs/deploy";

type Args = Vec<(&'static str, String)>;

/// Whether a plugin in `on` (enabled in D1) may have a server part: a bundled one that
/// declares it, or any installed one (its package is not read here: that needs the owner token).
fn needs_parts(on: &[String]) -> bool {
    on.iter().any(|id| {
        BUNDLED_SERVER_PLUGINS.contains(&id.as_str()) || !BUNDLED_PLUGINS.contains(&id.as_str())
    })
}

/// Asks the blog at `site` to deploy its plugin Worker; `on`: the plugins enabled in D1.
///
/// # Errors
/// [`Code::PluginsIncomplete`] when the step did not finish, or could not run while a plugin
/// that may have a server part is on.
pub(super) fn deploy(run: &mut Run, site: &Site, env: &Env, on: &[String]) -> Result<(), Failure> {
    let var = || vec![("var", TOKEN_ENV.to_string())];
    let Some(raw) = env.token.as_deref() else {
        if !needs_parts(on) {
            return Ok(());
        }
        return Err(fail(
            run,
            "",
            key!("cli.deploy.plugins_no_token"),
            &var(),
            None,
        ));
    };
    // Not a `plb_` token: never sent, since the blog would only refuse it.
    let Some(secret) = ApiTokenSecret::parse(raw) else {
        return Err(fail(
            run,
            raw,
            key!("cli.deploy.plugins_token_malformed"),
            &var(),
            None,
        ));
    };
    let answer = SiteApi::new(
        &site.origin,
        env.base.as_deref(),
        secret,
        site_api::CALL_TIMEOUT,
    )
    .and_then(|api| {
        let cf = run.client.token().expose();
        let body = json!({"token": cf});
        api.hide(cf).post(ROUTE, Some(&body))
    });
    match answer {
        Ok(v) => {
            let args = deployed(run, raw, &v).map_err(|detail| {
                let args = vec![("detail", detail)];
                fail(run, raw, key!("cli.deploy.plugins_failed"), &args, None)
            })?;
            run.line(key!("cli.deploy.plugins_deployed"), &args);
            Ok(())
        }
        Err(e) => match route_missing(&e) {
            // An older bundle: nothing to deploy unless a plugin that is on needs the step.
            Some(_) if !needs_parts(on) => {
                run.line(key!("cli.deploy.plugins_route_missing"), &[]);
                Ok(())
            }
            Some(code) => {
                let k = key!("cli.deploy.plugins_blog_too_old");
                Err(fail(run, raw, k, &[], Some(&code)))
            }
            None => Err(refused(run, raw, &e)),
        },
    }
}

/// The code to show when the blog has no such route (an older bundle): 404 `api.not_found`,
/// or 405 / an unreadable 404 from something in front of it.
fn route_missing(e: &SiteError) -> Option<String> {
    match e {
        SiteError::RouteMissing => Some(ErrorCode::RouteNotFound.as_str().to_owned()),
        SiteError::Refused { status: 405, .. }
        | SiteError::BadReply {
            status: 404 | 405, ..
        } => Some(e.to_string()),
        _ => None,
    }
}

/// The failure the command ends with: `reason` inside the line that says the blog is deployed,
/// with the blog's error `code` when it gave one, and the command that finishes the step.
fn fail(
    run: &Run,
    owner: &str,
    reason: Key,
    args: &[(&str, String)],
    code: Option<&str>,
) -> Failure {
    let mut outer = vec![("reason", run.t(reason, args))];
    let k = match code {
        Some(c) => {
            outer.push(("code", shown(run, owner, c)));
            key!("cli.deploy.plugins_incomplete")
        }
        None => key!("cli.deploy.plugins_incomplete_local"),
    };
    Failure::new(Code::PluginsIncomplete, run.cx.text, k, &outer)
}

/// The blog's text, safe to print: no token of this run (the owner token included), no
/// control characters.
fn shown(run: &Run, owner: &str, s: &str) -> String {
    let s = if owner.is_empty() {
        s.to_string()
    } else {
        s.replace(owner, "[hidden]")
    };
    run.client.scrub(&s, &[])
}

/// `items` joined for one line, or the word for none.
fn list(run: &Run, owner: &str, items: &[String]) -> String {
    if items.is_empty() {
        return run.t(key!("cli.deploy.plugins_none"), &[]);
    }
    shown(run, owner, &items.join(", "))
}

fn field<'v>(v: &'v Value, k: &str) -> &'v str {
    v.get(k).and_then(Value::as_str).unwrap_or("?")
}

/// The 200 answer `{parts:[{name,version}], skipped:[{name,reason}], created}` as the line's
/// arguments; any other shape is an error with an excerpt.
fn deployed(run: &Run, owner: &str, v: &Value) -> Result<Args, String> {
    let (Some(parts), Some(skipped)) = (
        v.get("parts").and_then(Value::as_array),
        v.get("skipped").and_then(Value::as_array),
    ) else {
        // Scrubbed whole, then cut: a cut first could keep half of a token.
        let excerpt: String = shown(run, owner, &v.to_string())
            .chars()
            .take(120)
            .collect();
        return Err(format!("200: {excerpt}"));
    };
    let parts: Vec<String> = parts
        .iter()
        .map(|p| format!("{}@{}", field(p, "name"), field(p, "version")))
        .collect();
    let skipped: Vec<String> = skipped
        .iter()
        .map(|s| format!("{} ({})", field(s, "name"), field(s, "reason")))
        .collect();
    Ok(vec![
        ("parts", list(run, owner, &parts)),
        ("skipped", list(run, owner, &skipped)),
    ])
}

/// One step id of `update.partial` in plain words; an id this `blog` does not know, as it is.
fn step(run: &Run, owner: &str, id: &str) -> String {
    let k = match id {
        "d1_created" => key!("cli.deploy.plugins_step_d1_created"),
        "worker_uploaded" => key!("cli.deploy.plugins_step_worker_uploaded"),
        "address_off" => key!("cli.deploy.plugins_step_address_off"),
        _ => match id.strip_prefix("uninstalled:") {
            Some(name) => {
                let name = shown(run, owner, name);
                return run.t(
                    key!("cli.deploy.plugins_step_uninstalled"),
                    &[("name", name)],
                );
            }
            None => return shown(run, owner, id),
        },
    };
    run.t(k, &[])
}

fn refused(run: &Run, owner: &str, e: &SiteError) -> Failure {
    let detail = || vec![("detail", shown(run, owner, &e.to_string()))];
    let code = match e {
        SiteError::Partial { done } => {
            let done: Vec<String> = done.iter().map(|id| step(run, owner, id)).collect();
            let args = vec![("done", list(run, owner, &done))];
            let code = ErrorCode::UpdatePartial.as_str();
            return fail(
                run,
                owner,
                key!("cli.deploy.plugins_partial"),
                &args,
                Some(code),
            );
        }
        SiteError::Network(_) => {
            return fail(
                run,
                owner,
                key!("cli.deploy.plugins_no_answer"),
                &detail(),
                None,
            );
        }
        SiteError::Refused { code, .. } => code.as_str(),
        _ => "",
    };
    let k = match ErrorCode::parse(code) {
        Some(ErrorCode::UpdateRunBusy) => key!("cli.deploy.plugins_busy"),
        Some(ErrorCode::UpdateTokenRejected) => key!("cli.deploy.plugins_token_rejected"),
        Some(ErrorCode::UpdateTokenInvalid) => key!("cli.deploy.plugins_token_invalid"),
        Some(ErrorCode::UpdateAccountMismatch) => key!("cli.deploy.plugins_account_mismatch"),
        Some(ErrorCode::UpdateCloudflareError) => key!("cli.deploy.plugins_cloudflare_error"),
        _ if code.starts_with("auth.") => {
            let args = vec![("var", TOKEN_ENV.to_string())];
            return fail(
                run,
                owner,
                key!("cli.deploy.plugins_forbidden"),
                &args,
                Some(code),
            );
        }
        _ => {
            return fail(
                run,
                owner,
                key!("cli.deploy.plugins_failed"),
                &detail(),
                None,
            );
        }
    };
    fail(run, owner, k, &[], Some(code))
}

#[cfg(test)]
mod tests {
    use super::{BUNDLED_PLUGINS, BUNDLED_SERVER_PLUGINS};
    use crate::theme::files::DirFiles;
    use plumblog_render::Plugin;
    use std::path::Path;

    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/build_scan.rs"));

    #[test]
    fn the_build_scan_sees_every_way_to_write_a_server_table() {
        for toml in [
            "name = \"a\"\n[server]\nentry = \"server/index.mjs\"",
            "[ server ]\nentry = \"x\"",
            "[\"server\"]",
            "[server.hosts]",
            "name = \"a\"\nserver = { entry = \"x\" }\n[options.x]",
            "server.entry = \"x\"",
            "  server . entry = \"x\"",
        ] {
            assert!(declares_server(toml), "{toml}");
        }
        for toml in [
            "name = \"a\"",
            "[options.server]\ntype = \"bool\"",
            "[capabilities]\nserver = true",
            "# server = 1",
            "servers = 1",
            "[servers]",
        ] {
            assert!(!declares_server(toml), "{toml}");
        }
    }

    /// `build.rs` reads `plugin.toml` without a TOML parser: it must agree with the real loader.
    #[test]
    fn bundled_server_plugins_match_the_loader() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
        let mut want = Vec::new();
        for name in BUNDLED_PLUGINS {
            let files = DirFiles::read(&root.join(name)).unwrap();
            let plugin = Plugin::load(name, &files, &format!("/plugin/{name}")).unwrap();
            if plugin.declared_server().is_some() {
                want.push(*name);
            }
        }
        assert_eq!(BUNDLED_SERVER_PLUGINS, want.as_slice());
    }
}
