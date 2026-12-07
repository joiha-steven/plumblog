//! The new version's upload metadata, from the pack and the running version's bindings, as
//! `blog deploy` (crates/cli `deploy::upload_version`) and the drill sent it.

use crate::pack::Index;
use serde_json::{Value, json};

/// Plain-text binding with the site's Cloudflare account id; with [`SCRIPT_BINDING`] it lets
/// the Worker's updater call the API about itself. Set by `blog deploy`.
pub const ACCOUNT_BINDING: &str = "CF_ACCOUNT_ID";
/// Plain-text binding with the Worker's script name.
pub const SCRIPT_BINDING: &str = "CF_SCRIPT_NAME";
/// Secret binding types: never sent back, inherited by name (as wrangler's `keepSecrets`).
pub const KEEP_BINDINGS: [&str; 2] = ["secret_text", "secret_key"];
/// Query of `POST .../versions`: with `keep_bindings`, a missing secret fails the upload
/// instead of shipping a version without it.
pub const UPLOAD_QUERY: (&str, &str) = ("bindings_inherit", "strict");
/// `(type, name)` a plumblog version cannot run without: refused before upload when the
/// running version lacks one (never ship a blog without its database).
pub const REQUIRED: [(&str, &str); 4] = [
    ("d1", "DB"),
    ("r2_bucket", "MEDIA"),
    ("assets", "ASSETS"),
    ("version_metadata", "CF_VERSION_METADATA"),
];

/// Why no metadata can be built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MetaError {
    /// A binding without a string `type` or `name`.
    Malformed,
    /// A [`REQUIRED`] binding is missing: `(type, name)`.
    Missing(&'static str, &'static str),
}

fn field<'v>(b: &'v Value, k: &str) -> Option<&'v str> {
    b.get(k).and_then(Value::as_str)
}

/// `metadata` of `POST .../versions?bindings_inherit=strict`:
/// - `main_module` and `compatibility_date` from the pack;
/// - every binding of the running version (`result.resources.bindings` of `GET
///   .../versions/<id>`: database, bucket, assets, marker, theme, rate limits, stats...) as
///   is, except secrets, which become `{"type": "inherit", "name"}`;
/// - [`ACCOUNT_BINDING`] and [`SCRIPT_BINDING`] set to `account` and `script` (added when the
///   running version predates them);
/// - `keep_bindings`, and `assets` with the completion JWT and the pack's `_headers`.
///
/// # Errors
/// [`MetaError`].
pub fn metadata(
    index: &Index,
    running: &[Value],
    account: &str,
    script: &str,
    completion_jwt: &str,
) -> Result<Value, MetaError> {
    let mut bindings = Vec::with_capacity(running.len() + 2);
    for b in running {
        let (Some(ty), Some(name)) = (field(b, "type"), field(b, "name")) else {
            return Err(MetaError::Malformed);
        };
        if name == ACCOUNT_BINDING || name == SCRIPT_BINDING {
            continue;
        }
        if KEEP_BINDINGS.contains(&ty) {
            bindings.push(json!({"type": "inherit", "name": name}));
        } else {
            bindings.push(b.clone());
        }
    }
    for (ty, name) in REQUIRED {
        if !running
            .iter()
            .any(|b| field(b, "type") == Some(ty) && field(b, "name") == Some(name))
        {
            return Err(MetaError::Missing(ty, name));
        }
    }
    bindings.push(json!({"type": "plain_text", "name": ACCOUNT_BINDING, "text": account}));
    bindings.push(json!({"type": "plain_text", "name": SCRIPT_BINDING, "text": script}));
    let mut assets = json!({"jwt": completion_jwt});
    if let Some(h) = &index.assets.headers {
        // wrangler sends `_headers` text as `assets.config._headers`.
        assets["config"] = json!({"_headers": h});
    }
    Ok(json!({
        "main_module": index.worker.main_module,
        "compatibility_date": index.worker.compatibility_date,
        "bindings": bindings,
        "keep_bindings": KEEP_BINDINGS,
        "assets": assets,
    }))
}
