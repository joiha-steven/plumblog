//! `/api/v1/site/icons`: the PNG renderings of the site icon (apple-touch-icon, manifest PNGs).
//! The Worker cannot draw them (no font, no rasterizer, 10 ms of CPU), so the owner's admin
//! draws them on a canvas and uploads them here; the reader serves and links each size only
//! while it was drawn from the current inputs (docs/ARCHITECTURE.md, Installable web apps).

use std::collections::HashMap;

use plumblog_model::api::{ICON_PNG_SETTINGS, ICON_PNG_SIZES};
use plumblog_model::{Error, ErrorCode, Permission, Result, image};
use plumblog_store::SettingsStore;
use worker::{Bucket, HttpMetadata};

use super::{Input, Principal, changed};
use crate::api::body::{Out, object, quote};
use crate::api::{Ctx, Reply};
use crate::pages::{ICON_HASH_META, icon_png_key, icon_status, routes};

const PNG: &str = "image/png";

fn invalid(field: &str, why: &str) -> Error {
    Error::new(ErrorCode::InvalidInput, format!("{field}: {why}")).at(field)
}

fn bucket(ctx: &Ctx) -> Result<Bucket> {
    ctx.env
        .bucket("MEDIA")
        .map_err(|e| Error::new(ErrorCode::Internal, format!("R2 binding MEDIA: {e}")))
}

/// Refuses an upload that is not declared `image/png`, before its body is read.
///
/// # Errors
/// `InvalidInput` on `content_type`.
pub fn content_type(value: Option<&str>) -> Result<()> {
    let mime = value
        .and_then(|v| v.split(';').next())
        .map(str::trim)
        .unwrap_or_default();
    if mime.eq_ignore_ascii_case(PNG) {
        Ok(())
    } else {
        Err(invalid("content_type", "must be image/png"))
    }
}

/// `GET /api/v1/site/icons`: the current inputs hash and, per size, whether the stored PNG is
/// current and what to draw. A size counts as fresh only when both its hash row and its R2
/// object carry the hash, so an upload cut off between the two is drawn again.
pub async fn status(ctx: &Ctx, p: &Principal) -> Result<Reply> {
    p.require(Permission::ManageSettings)?;
    let (pngs, settings) = icon_status(&ctx.store)
        .await
        .map_err(|e| Error::new(ErrorCode::Storage, format!("icon status: {e}")))?;
    let r2 = bucket(ctx)?;
    let mut sizes = Vec::new();
    for (i, size) in ICON_PNG_SIZES.into_iter().enumerate() {
        let fresh = pngs.fresh[i] && stored_hash(&r2, size).await?.as_deref() == Some(&pngs.hash);
        // 180 is opaque on the plate: iOS fills transparency with black. The others may keep
        // transparent corners (manifest `purpose: any`).
        // The marks carry the hash as a query (the reader ignores it): browsers keep `/icon.svg`
        // for 5 minutes, and a just-changed title must not be drawn from the old letter.
        let mark = |path: &str| format!("{path}?v={}", pngs.hash);
        let (src, plate) = match (&settings.icon, size) {
            (Some(icon), 180) => (icon.clone(), Out::Str(pngs.plate.clone())),
            (None, 180) => (mark(routes::ICON_MASKABLE), Out::Str(pngs.plate.clone())),
            (Some(icon), _) => (icon.clone(), Out::Null),
            (None, _) => (mark(routes::ICON), Out::Null),
        };
        sizes.push(object(&[
            ("size", Out::Int(i64::from(size))),
            ("fresh", Out::Bool(fresh)),
            ("src", Out::Str(src)),
            ("plate", plate),
        ]));
    }
    Ok(Reply::json(
        200,
        object(&[
            ("hash", Out::Str(pngs.hash)),
            ("sizes", Out::Raw(format!("[{}]", sizes.join(",")))),
        ]),
    ))
}

/// Whether `png` (signature already checked) is a whole chunk stream: every chunk's length
/// fits, IHDR comes first, there is image data, and IEND ends the body exactly. Not a decode
/// (CRCs and pixels are the browser's), but it refuses a truncated or header-only upload,
/// which iOS and install prompts would otherwise be served as a broken icon. Linear in the
/// number of chunks, so cheap at the 512 KiB cap.
fn png_complete(png: &[u8]) -> bool {
    let mut at = 8;
    let (mut first, mut idat) = (true, false);
    while let Some(head) = png.get(at..at + 8) {
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let kind = &head[4..8];
        let Some(end) = at.checked_add(12).and_then(|n| n.checked_add(len)) else {
            return false;
        };
        if end > png.len() || (first && kind != b"IHDR") {
            return false;
        }
        first = false;
        idat |= kind == b"IDAT";
        if kind == b"IEND" {
            return idat && len == 0 && end == png.len();
        }
        at = end;
    }
    false
}

/// The inputs hash the stored PNG of `size` carries, if there is one.
async fn stored_hash(r2: &Bucket, size: u16) -> Result<Option<String>> {
    let key = icon_png_key(size);
    let head = r2
        .head(&key)
        .await
        .map_err(|e| Error::new(ErrorCode::Storage, format!("R2 head {key}: {e}")))?;
    Ok(head.and_then(|o| {
        o.custom_metadata()
            .ok()
            .and_then(|m| m.get(ICON_HASH_META).cloned())
    }))
}

/// `PUT /api/v1/site/icons/{size}?hash=`: stores the PNG at the size's fixed key, then the
/// hash row (one settings write, which moves the content version so cached pages pick up the
/// link). Content type and access were checked before the body was read.
pub async fn put(ctx: &Ctx, p: &Principal, input: &Input, body: Vec<u8>) -> Result<Reply> {
    p.require(Permission::ManageSettings)?;
    let size = input.int("size").unwrap_or(0);
    let Some(i) = ICON_PNG_SIZES.iter().position(|s| i64::from(*s) == size) else {
        return Err(invalid("size", "180, 192 or 512"));
    };
    let hash = input.str("hash").unwrap_or_default();
    if hash.len() != 64 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(invalid("hash", "64 lowercase hex digits"));
    }
    if image::sniff(&body) != Some(PNG) {
        return Err(invalid("body", "not a PNG"));
    }
    if !image::size_matches(PNG, &body, size, size) {
        return Err(invalid("body", "not the size in the path"));
    }
    if !png_complete(&body) {
        return Err(invalid("body", "not a complete PNG"));
    }
    // No checksum on this put, so removing location (every metadata block while anonymity
    // mode is on) changes nothing else.
    let mode = super::media::strip_mode(ctx).await?;
    let body = match plumblog_model::image_strip::strip_with(PNG, &body, mode) {
        Ok(s) => s.bytes.unwrap_or(body),
        Err(plumblog_model::image_strip::Unreadable(why)) => {
            worker::console_warn!(
                "[{}] site icon refused (image/png): {why}",
                ctx.request_id.as_str()
            );
            return Err(invalid("body", "the image metadata could not be read"));
        }
    };
    let key = icon_png_key(ICON_PNG_SIZES[i]);
    // The hash goes on the object too: the reader serves it only when object and row agree,
    // so two uploads racing can never leave one's bytes under the other's hash.
    let meta = HashMap::from([(ICON_HASH_META.to_owned(), hash.to_owned())]);
    bucket(ctx)?
        .put(key.clone(), body)
        .http_metadata(HttpMetadata {
            content_type: Some(PNG.to_owned()),
            ..HttpMetadata::default()
        })
        .custom_metadata(meta)
        .execute()
        .await
        .map_err(|e| Error::new(ErrorCode::Storage, format!("R2 put {key}: {e}")))?;
    ctx.store
        .put_setting(ICON_PNG_SETTINGS[i], &quote(hash), ctx.now)
        .await?;
    changed(ctx, p, "site_icon_png.put", ICON_PNG_SETTINGS[i]).await;
    Ok(Reply::empty())
}

#[cfg(test)]
mod tests {
    use super::{content_type, png_complete};

    fn chunk(kind: &[u8], data: &[u8]) -> Vec<u8> {
        let mut c = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
        c.extend_from_slice(kind);
        c.extend_from_slice(data);
        c.extend_from_slice(&[0; 4]); // CRC: not checked here
        c
    }

    fn png(parts: &[Vec<u8>]) -> Vec<u8> {
        let mut p = b"\x89PNG\r\n\x1a\n".to_vec();
        for c in parts {
            p.extend_from_slice(c);
        }
        p
    }

    #[test]
    fn only_whole_chunk_streams_are_complete() {
        let (ihdr, idat, iend) = (
            chunk(b"IHDR", &[0; 13]),
            chunk(b"IDAT", &[1, 2, 3]),
            chunk(b"IEND", &[]),
        );
        assert!(png_complete(&png(&[
            ihdr.clone(),
            idat.clone(),
            iend.clone()
        ])));
        assert!(
            !png_complete(&png(std::slice::from_ref(&ihdr))),
            "header only"
        );
        assert!(
            !png_complete(&png(&[ihdr.clone(), iend.clone()])),
            "no image data"
        );
        assert!(
            !png_complete(&png(&[idat.clone(), ihdr.clone(), iend.clone()])),
            "IHDR not first"
        );
        let mut cut = png(&[ihdr.clone(), idat.clone(), iend.clone()]);
        cut.truncate(cut.len() - 3);
        assert!(!png_complete(&cut), "truncated");
        let mut extra = png(&[ihdr.clone(), idat.clone(), iend.clone()]);
        extra.push(0);
        assert!(!png_complete(&extra), "bytes after IEND");
        let mut huge = png(&[ihdr, idat]);
        huge.extend_from_slice(&[0xff, 0xff, 0xff, 0xff, b'I', b'D', b'A', b'T']);
        assert!(!png_complete(&huge), "a length past the end");
    }

    #[test]
    fn only_png_is_accepted() {
        assert!(content_type(Some("image/png")).is_ok());
        assert!(content_type(Some("IMAGE/PNG; x=1")).is_ok());
        assert!(content_type(Some("image/jpeg")).is_err());
        assert!(content_type(Some("")).is_err());
        assert!(content_type(None).is_err());
    }
}
