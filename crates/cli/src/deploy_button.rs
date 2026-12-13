//! The `wrangler.jsonc` of the `deploy` branch, the tree the "Deploy to Cloudflare" button
//! clones (docs/decisions/2026-12-08-deploy-button.md). Built from the same constants
//! `blog deploy` uploads with, so the two declare the same Worker.
//!
//! What it leaves out, and why:
//! - ids of any kind (account, D1): the button provisions D1 and R2 and writes their ids back.
//! - `PLUMBLOG_SITE_ID`, `CF_ACCOUNT_ID`, `CF_SCRIPT_NAME`: they name one site and account. The
//!   Worker runs without them; the admin updater and analytics then ask for one `blog deploy`.
//! - secrets: the button asks for `SETUP_SECRET` (package.json); the Worker makes its own
//!   `WEBHOOK_KEY` and `LIMIT_KEY` (docs/decisions/2026-12-08-first-run-setup.md).

use crate::deploy::{COMPATIBILITY_DATE, CRON, VERSION_BINDING, ratelimit_namespace};
use plumblog_model::api::RateLimit;
use plumblog_model::plan::Plan;
use serde_json::{Value, json};

/// The default Worker and D1 name; the R2 bucket is `<name>-media`, as `blog setup` names them.
pub const DEFAULT_NAME: &str = "plumblog";
/// Folders of the branch, as the release bundle lays them out.
pub const WORKER_DIR: &str = "worker";
pub const ASSETS_DIR: &str = "assets";
pub const MIGRATIONS_DIR: &str = "migrations";

/// The config as JSON. `main` is the bundle's main module (worker/package.json `main`).
#[must_use]
pub fn wrangler_config(main_module: &str) -> Value {
    // A button install has no script marker yet, so the counters' namespace comes from the
    // default name; a later `blog deploy` moves them to its own marker (fresh counters, harmless).
    let limits: Vec<Value> = RateLimit::all(Plan::Free)
        .iter()
        .map(|l| {
            json!({
                "name": l.binding,
                "namespace_id": ratelimit_namespace(DEFAULT_NAME, l.binding),
                "simple": {"limit": l.limit, "period": l.period},
            })
        })
        .collect();
    json!({
        "$schema": "node_modules/wrangler/config-schema.json",
        "name": DEFAULT_NAME,
        "main": format!("{WORKER_DIR}/{main_module}"),
        "compatibility_date": COMPATIBILITY_DATE,
        // The bundle is already built (wasm-bindgen, wasm-opt): upload the files as they are.
        // Top-level modules only, typed as `blog deploy` sends them (crates/cli bundle.rs); the
        // nested worker/shim.mjs is never uploaded by either. No fallthrough to wrangler's
        // default `**/*` rules, which would reach into subfolders.
        "no_bundle": true,
        "base_dir": WORKER_DIR,
        "find_additional_modules": true,
        "rules": [
            {"type": "ESModule", "globs": ["*.js", "*.mjs"], "fallthrough": false},
            {"type": "CompiledWasm", "globs": ["*.wasm"], "fallthrough": false},
        ],
        "workers_dev": true,
        // wrangler turns version preview URLs on unless told: every uploaded version would get a
        // public address of its own. A blog has no use for them, and anonymity mode turns them off.
        "preview_urls": false,
        "assets": {"directory": ASSETS_DIR, "binding": "ASSETS"},
        "triggers": {"crons": [CRON]},
        "d1_databases": [{
            "binding": "DB",
            "database_name": DEFAULT_NAME,
            "migrations_dir": MIGRATIONS_DIR,
        }],
        "r2_buckets": [{"binding": "MEDIA", "bucket_name": format!("{DEFAULT_NAME}-media")}],
        "version_metadata": {"binding": VERSION_BINDING},
        "ratelimits": limits,
    })
}

/// The file's text: pretty JSON (valid JSONC), one trailing newline.
#[must_use]
pub fn wrangler_jsonc(main_module: &str) -> String {
    format!("{:#}\n", wrangler_config(main_module))
}

/// The placeholder `scripts/build-deploy-branch` fills with the bundle's main module.
pub const MAIN_PLACEHOLDER: &str = "@MAIN@";
/// The checked-in template (repo-relative). The release job's write side builds nothing, so it
/// takes this file as it is; the test below keeps it equal to [`wrangler_jsonc`].
pub const TEMPLATE: &str = "release/deploy-branch/wrangler.jsonc";

#[cfg(test)]
mod tests {
    use super::*;

    /// The template is this module's output; `PLUMBLOG_BLESS_FIXTURES=1` rewrites it.
    #[test]
    fn template_is_generated() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(TEMPLATE);
        let want = wrangler_jsonc(MAIN_PLACEHOLDER);
        if std::env::var("PLUMBLOG_BLESS_FIXTURES").is_ok_and(|v| v == "1") {
            std::fs::write(&path, &want).unwrap();
        }
        let got = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            got == want,
            "{TEMPLATE} is stale: run PLUMBLOG_BLESS_FIXTURES=1 cargo test -p plumblog-cli deploy_button"
        );
    }

    /// The names `blog deploy`'s upload binds (deploy.rs `upload_version`) are all declared.
    #[test]
    fn declares_what_blog_deploy_binds() {
        let c = wrangler_config("entry.mjs");
        assert_eq!(c["main"], "worker/entry.mjs");
        assert_eq!(c["compatibility_date"], COMPATIBILITY_DATE);
        assert_eq!(c["triggers"]["crons"], json!([CRON]));
        assert_eq!(c["d1_databases"][0]["binding"], "DB");
        assert_eq!(c["r2_buckets"][0]["binding"], "MEDIA");
        assert_eq!(c["r2_buckets"][0]["bucket_name"], "plumblog-media");
        assert_eq!(c["assets"]["binding"], "ASSETS");
        assert_eq!(c["version_metadata"]["binding"], VERSION_BINDING);
        assert_eq!(c["workers_dev"], true);
        assert_eq!(c["preview_urls"], false);
        let limits = c["ratelimits"].as_array().unwrap();
        let want = RateLimit::all(Plan::Free);
        assert_eq!(limits.len(), want.len());
        for (got, w) in limits.iter().zip(want) {
            assert_eq!(got["name"], w.binding);
            assert_eq!(got["simple"]["limit"], w.limit);
            assert_eq!(got["simple"]["period"], w.period);
        }
        // The free plan's numbers, as docs/decisions/2026-12-08-first-run-setup.md names them.
        assert_eq!(limits[0]["simple"], json!({"limit": 30, "period": 60}));
        assert_eq!(limits[1]["simple"], json!({"limit": 300, "period": 60}));
    }

    /// Cloudflare's button deploys one Worker, so a button-made blog has no plugin Worker to
    /// bind; the admin adds `<name>-jobs` and `JOBS` later (decision 2026-12-13-plugin-worker).
    #[test]
    fn binds_no_plugin_worker() {
        let c = wrangler_config("entry.mjs");
        assert!(c.get("services").is_none(), "{c}");
        let text = wrangler_jsonc("entry.mjs");
        assert!(
            !text.contains(crate::names::PLUGIN_WORKER_BINDING),
            "{text}"
        );
        assert!(!text.contains("-jobs"), "{text}");
    }

    /// No id or site-specific value: the button provisions and names them.
    #[test]
    fn carries_no_ids_or_site_values() {
        let text = wrangler_jsonc("entry.mjs");
        for bad in [
            "account_id",
            "database_id",
            "PLUMBLOG_SITE_ID",
            "CF_ACCOUNT_ID",
            "CF_SCRIPT_NAME",
            "vars",
        ] {
            assert!(!text.contains(bad), "{bad} in {text}");
        }
        assert!(text.ends_with("}\n"));
    }
}
