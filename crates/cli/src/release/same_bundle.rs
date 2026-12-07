//! The update pack against the release bundle archive: the same Worker modules, migrations,
//! `_headers` and assets, byte for byte. Used by `blog update --verify` and, before signing,
//! by `blog-release pack --bundle`.

use super::archive::Files;
use super::reason::Reason;
use crate::bundle;
use crate::setup::Failure;
use crate::text::{Code, Text};
use plumblog_i18n::key;
use plumblog_release::base64;
use plumblog_release::pack::Index;
use std::collections::BTreeMap;
use std::path::Path;

pub(crate) fn pack_bundle_failure(text: &Text, file: &str, at: &str, why: &Reason) -> Failure {
    Failure::new(
        Code::VerifyPackInvalid,
        text,
        key!("cli.error.verify_pack_invalid"),
        &[
            ("file", file.into()),
            (
                "at",
                at.chars().filter(|c| !c.is_control()).take(200).collect(),
            ),
            ("reason", why.render(text)),
        ],
    )
}

/// The pack holds exactly the bundle's Worker modules, migrations, `_headers` and assets
/// (as `bundle::load` reads a bundle folder), byte for byte.
pub(crate) fn same_as_bundle(
    index: &Index,
    blob: &[u8],
    files: &Files,
) -> Result<(), (String, Reason)> {
    let differs = |at: String| (at, Reason::PackBundleDiffers);
    let only_in_bundle = |at: String| (at, Reason::PackNotInPack);
    let part = |offset, length| Index::part(blob, offset, length);
    let main = match files.get("worker/package.json") {
        Some(pkg) => serde_json::from_slice::<serde_json::Value>(pkg)
            .ok()
            .and_then(|v| v.get("main").and_then(|m| m.as_str()).map(str::to_string))
            .unwrap_or_default(),
        None => "index.js".into(),
    };
    if index.worker.main_module != main {
        return Err(differs("worker.main_module".into()));
    }
    let mut modules = BTreeMap::new();
    let mut migrations = BTreeMap::new();
    let mut assets = BTreeMap::new();
    let mut headers = None;
    for (path, bytes) in files {
        if let Some(name) = path.strip_prefix("worker/") {
            let module = !name.contains('/')
                && Path::new(name)
                    .extension()
                    .is_some_and(|e| e == "js" || e == "mjs" || e == "wasm");
            if module {
                modules.insert(name, bytes);
            }
        } else if let Some(name) = path.strip_prefix("migrations/") {
            // As `bundle::load`: the extension exactly.
            if !name.contains('/') && Path::new(name).extension().is_some_and(|x| x == "sql") {
                migrations.insert(name, bytes);
            }
        } else if let Some(rest) = path.strip_prefix("assets/") {
            if rest == "_headers" {
                headers = Some(bytes);
            } else if !bundle::ASSET_META_FILES.contains(&rest) {
                assets.insert(format!("/{rest}"), bytes);
            }
        }
    }
    for m in &index.worker.modules {
        if modules.remove(m.name.as_str()).map(Vec::as_slice) != Some(part(m.offset, m.length)) {
            return Err(differs(format!("module {}", m.name)));
        }
    }
    for m in &index.migrations {
        if migrations.remove(m.name.as_str()).map(Vec::as_slice) != Some(part(m.offset, m.length)) {
            return Err(differs(format!("migration {}", m.name)));
        }
    }
    if index.assets.headers.as_deref().map(str::as_bytes) != headers.map(Vec::as_slice) {
        return Err(differs("assets.headers".into()));
    }
    for f in &index.assets.files {
        let decoded = std::str::from_utf8(part(f.offset, f.length))
            .ok()
            .and_then(base64::decode)
            .unwrap_or_default();
        let same = assets.remove(&f.path).is_some_and(|b| *b == decoded)
            && f.content_type == bundle::content_type(&f.path);
        if !same {
            return Err(differs(format!("asset {}", f.path)));
        }
    }
    if let Some(name) = modules.keys().next() {
        return Err(only_in_bundle(format!("module {name}")));
    }
    if let Some(name) = migrations.keys().next() {
        return Err(only_in_bundle(format!("migration {name}")));
    }
    if let Some(path) = assets.keys().next() {
        return Err(only_in_bundle(format!("asset {path}")));
    }
    Ok(())
}
