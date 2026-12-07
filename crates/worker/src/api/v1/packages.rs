//! Installing themes into R2 and activating them without a deploy (issue #456; owner only,
//! `theme.manage`). Files go first (`PUT .../blobs/<sha256>`), then the document (`POST
//! .../themes`), which is stored only once every file it lists is present and it loads as the
//! site would load it; so a half-sent package can never be activated. Activation (`PUT
//! .../themes/active`) moves the statuses, `site.theme_package` and the content version in one
//! batch. Nothing here deletes: old versions stay installed for rollback.

use plumblog_auth::Crypto;
use plumblog_auth::base64url::hex;
use plumblog_model::package_store::{MAX_THEME_UPLOAD, ThemeRef, blob_key, is_sha256};
use plumblog_model::{Error, ErrorCode, Result};
use plumblog_render::PushedTheme;
use plumblog_render::pushed::MAX_DOCUMENT;
use plumblog_syslog::EventKind;
use worker::{Bucket, HttpMetadata};

use super::{Input, invalid};
use crate::api::body::{Out, object, quote};
use crate::api::{Ctx, Principal, Reply};
use crate::d1::packages::PackageRow;

const _: () = assert!(MAX_DOCUMENT < MAX_THEME_UPLOAD);

/// R2 list calls an install may spend finding its files: 30,000 stored files.
const MAX_LIST_PAGES: usize = 30;

fn bucket(ctx: &Ctx) -> Result<Bucket> {
    ctx.env
        .bucket(crate::theme_package::BUCKET)
        .map_err(|e| Error::new(ErrorCode::Internal, format!("R2 binding MEDIA: {e}")))
}

fn storage(what: &str, e: impl std::fmt::Display) -> Error {
    Error::new(ErrorCode::Storage, format!("{what}: {e}"))
}

fn package_invalid(detail: impl Into<String>) -> Error {
    Error::new(ErrorCode::PackageInvalid, detail)
}

fn row_json(r: &PackageRow) -> String {
    object(&[
        ("kind", Out::Str(r.kind.clone())),
        ("id", Out::Str(r.id.clone())),
        ("version", Out::Str(r.version.clone())),
        ("hash", Out::Str(r.hash.clone())),
        ("status", Out::Str(r.status.clone())),
        ("installed_at", Out::Int(r.installed_at)),
    ])
}

async fn list_json(ctx: &Ctx) -> Result<String> {
    let rows = ctx.store.packages().await?;
    let items: Vec<String> = rows.iter().map(row_json).collect();
    Ok(object(&[(
        "packages",
        Out::Raw(format!("[{}]", items.join(","))),
    )]))
}

async fn logged(ctx: &Ctx, p: &Principal, action: &str, subject: &str) {
    ctx.syslog(
        p.event(ctx, EventKind::ThemeChanged)
            .subject(subject)
            .field("action", action),
    )
    .await;
}

/// `GET /api/v1/packages`.
pub async fn list(ctx: &Ctx) -> Result<Reply> {
    Ok(Reply::json(200, list_json(ctx).await?))
}

/// `PUT /api/v1/packages/blobs/{sha}`: stores the body when its SHA-256 is `sha`. Bytes
/// already stored are not written again (the key names them).
pub async fn blob_put(ctx: &Ctx, input: &Input, body: Vec<u8>) -> Result<Reply> {
    let sha = input.str("sha").unwrap_or_default();
    if !is_sha256(sha) {
        return Err(invalid("sha", "64 lowercase hex digits"));
    }
    let got = hex(&ctx.crypto.sha256(&body).await?);
    if got != sha {
        return Err(package_invalid(format!(
            "the body's SHA-256 is {got}, not {sha}; nothing was stored"
        )));
    }
    let r2 = bucket(ctx)?;
    let key = blob_key(sha);
    crate::subrequests::count();
    if r2
        .head(key.clone())
        .await
        .map_err(|e| storage(&key, e))?
        .is_some()
    {
        return Ok(Reply::empty());
    }
    crate::subrequests::count();
    r2.put(key.clone(), body)
        .http_metadata(HttpMetadata {
            content_type: Some("application/octet-stream".to_owned()),
            ..HttpMetadata::default()
        })
        .execute()
        .await
        .map_err(|e| storage(&key, e))?;
    Ok(Reply::empty())
}

/// Of `want` (SHA-256s), those with no blob in R2: one list call per 1,000 stored files,
/// stopping once all are seen, rather than one head per file (a theme may list hundreds).
/// A plain `Vec`, not a set: another `BTreeSet` instance costs the wasm more than this loop.
async fn missing_blobs(r2: &Bucket, mut left: Vec<&str>) -> Result<Vec<String>> {
    let prefix = blob_key("");
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_LIST_PAGES {
        if left.is_empty() {
            break;
        }
        let mut q = r2.list().prefix(prefix.clone());
        if let Some(c) = cursor.take() {
            q = q.cursor(c);
        }
        crate::subrequests::count();
        let page = q.execute().await.map_err(|e| storage(&prefix, e))?;
        for o in page.objects() {
            let key = o.key();
            let sha = key.trim_start_matches(&prefix);
            left.retain(|w| *w != sha);
        }
        match page.cursor() {
            Some(c) if page.truncated() => cursor = Some(c),
            _ => return Ok(left.into_iter().map(str::to_owned).collect()),
        }
    }
    if left.is_empty() {
        return Ok(Vec::new());
    }
    Err(storage(
        &prefix,
        format!("more than {MAX_LIST_PAGES} list pages of files"),
    ))
}

/// The document as sent: the push document plus `id`, checked as a push and as a package.
async fn checked(ctx: &Ctx, body: &[u8]) -> Result<(ThemeRef, PushedTheme)> {
    let text = std::str::from_utf8(body).map_err(|_| package_invalid("the body is not UTF-8"))?;
    let v: serde_json::Value =
        serde_json::from_str(text).map_err(|e| package_invalid(format!("theme.json: {e}")))?;
    let id = v
        .get("id")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let pid = plumblog_model::package::PackageId::parse(id)
        .map_err(|e| package_invalid(format!("id {id:?} is not <author>/<name>: {e:?}")))?;
    let doc = PushedTheme::parse(text, &pid.name).map_err(package_invalid)?;
    let r = ThemeRef::new(id, &doc.version, &doc.hash)
        .ok_or_else(|| package_invalid(format!("version {:?} is not semver", doc.version)))?;
    manifest_matches(&doc, id)?;
    let hash = hex(&ctx.crypto.sha256(&doc.hash_input()).await?);
    if hash != doc.hash {
        return Err(package_invalid(format!(
            "hash {} does not match the content ({hash})",
            doc.hash
        )));
    }
    // Stored as sent (the reader ignores `id`), so it must fit the reader's cap as it is.
    if body.len() > MAX_DOCUMENT {
        return Err(package_invalid(format!("over {MAX_DOCUMENT} bytes")));
    }
    crate::theme_runtime::load_theme(&pid.name, &doc, &r.assets_url()).map_err(package_invalid)?;
    Ok((r, doc))
}

/// The contract fields an install needs in `theme.toml` (a push does without them): `id` and
/// `version` as sent, and an `api` range (`Theme::load` checks it covers this core).
fn manifest_matches(doc: &PushedTheme, id: &str) -> Result<()> {
    let m: serde_json::Value = doc
        .files
        .get("theme.toml.json")
        .and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_default();
    let field = |k: &str| m.get(k).and_then(serde_json::Value::as_str);
    if field("id") != Some(id) {
        return Err(package_invalid(format!(
            "theme.toml id {:?} is not {id:?}",
            field("id")
        )));
    }
    if field("version") != Some(doc.version.as_str()) {
        return Err(package_invalid(format!(
            "theme.toml version {:?} is not {:?}",
            field("version"),
            doc.version
        )));
    }
    if m.get("api").is_none() {
        return Err(package_invalid("theme.toml has no api range"));
    }
    Ok(())
}

/// `POST /api/v1/packages/themes`: installs a theme version (never activates it). The same
/// version sent again with the same content answers as the first time.
pub async fn theme_install(ctx: &Ctx, p: &Principal, body: Vec<u8>) -> Result<Reply> {
    let (r, doc) = checked(ctx, &body).await?;
    let id = r.id();
    if let Some(row) = ctx.store.package("theme", &id, &r.version).await? {
        return same_version(&row, &doc.hash);
    }
    let r2 = bucket(ctx)?;
    let mut want: Vec<&str> = doc.assets.values().map(String::as_str).collect();
    want.sort_unstable();
    want.dedup();
    let missing = missing_blobs(&r2, want).await?;
    if !missing.is_empty() {
        let list: Vec<String> = missing.iter().map(|s| quote(s)).collect();
        return Ok(Reply::json(
            409,
            object(&[
                (
                    "error",
                    Out::Str(ErrorCode::PackageIncomplete.as_str().to_owned()),
                ),
                ("missing", Out::Raw(format!("[{}]", list.join(",")))),
            ]),
        ));
    }
    let key = r.doc_key();
    crate::subrequests::count();
    // The bytes as sent: serializing the document again would link a serializer for it.
    r2.put(key.clone(), body)
        .http_metadata(HttpMetadata {
            content_type: Some("application/json".to_owned()),
            ..HttpMetadata::default()
        })
        .execute()
        .await
        .map_err(|e| storage(&key, e))?;
    if !ctx
        .store
        .insert_package("theme", &id, &r.version, &doc.hash, ctx.now)
        .await?
    {
        // Another install of this version won the race; its row decides.
        let row = ctx.store.package("theme", &id, &r.version).await?;
        return row.map_or_else(
            || Err(storage("insert_package", "row vanished")),
            |row| same_version(&row, &doc.hash),
        );
    }
    logged(ctx, p, "install", &r.value()).await;
    let row = ctx.store.package("theme", &id, &r.version).await?;
    let row = row.ok_or_else(|| storage("package", "row missing after insert"))?;
    Ok(Reply::json(201, row_json(&row)))
}

fn same_version(row: &PackageRow, hash: &str) -> Result<Reply> {
    if row.hash == hash {
        Ok(Reply::json(201, row_json(row)))
    } else {
        Err(Error::new(
            ErrorCode::Conflict,
            format!(
                "{}@{} is installed with other content; give the new one another version",
                row.id, row.version
            ),
        ))
    }
}

/// `PUT /api/v1/packages/themes/active`: `{id, version}` or `{"default": true}`.
pub async fn theme_activate(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let default = input.bool("default") == Some(true);
    let (id, version) = (input.str("id"), input.str("version"));
    let subject = match (default, id, version) {
        (true, None, None) => {
            ctx.store.activate_theme(None).await?;
            "default".to_owned()
        }
        (false, Some(id), Some(version)) => {
            let row = ctx
                .store
                .package("theme", id, version)
                .await?
                .ok_or_else(|| {
                    Error::new(
                        ErrorCode::NotFound,
                        format!("theme {id}@{version} is not installed"),
                    )
                })?;
            let r = ThemeRef::new(&row.id, &row.version, &row.hash)
                .ok_or_else(|| storage("package", format!("bad row {id}@{version}")))?;
            ctx.store
                .activate_theme(Some((&row.id, &row.version, &r.value())))
                .await?;
            r.value()
        }
        _ => {
            return Err(invalid(
                "id",
                "send id and version of an installed theme, or default: true alone",
            ));
        }
    };
    logged(ctx, p, "activate", &subject).await;
    Ok(Reply::json(200, list_json(ctx).await?))
}
