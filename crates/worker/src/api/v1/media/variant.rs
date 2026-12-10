//! Smaller sizes of an item: `POST /api/v1/media/<id>/variants`.

use plumblog_model::image_strip::Mode;
use plumblog_model::media_types::{self, Kind};
use plumblog_model::sizes::{self};
use plumblog_model::{Error, ErrorCode, MediaId, Permission, Result, image};
use plumblog_store::{Media, MediaStore};
use worker::HttpMetadata;

use super::super::{Input, Principal, changed};
use super::{
    MAX_SIDE, bucket, checksum_mismatch, clean, invalid, media_json, release, reserve,
    sha256_field, strip_mode, type_refused,
};
use crate::api::body::{Out, object};
use crate::api::{Ctx, Reply};
use crate::media::variants;

/// Most sizes one item keeps: four widths in two formats.
pub(super) const MAX_VARIANTS: usize = 8;
/// The types a size may be, with the extension its R2 key gets.
pub(super) const VARIANT_TYPES: &[(&str, &str)] = &[("image/avif", "avif"), ("image/webp", "webp")];

/// Where a new size would go in an item's list.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Slot {
    /// Not there yet: the `variants_json` with it appended.
    Free(String),
    /// The same bytes are there already (a retry).
    Same,
    /// This (mime, width) holds other bytes.
    Taken,
    Full,
}

/// Where `entry` (one encoded JSON object) for (mime, width, sha256) goes in `text`.
pub(super) fn slot(text: &str, mime: &str, width: i64, sha: &str, entry: &str) -> Result<Slot> {
    let list = variants(text).map_err(|why| Error::new(ErrorCode::Storage, why))?;
    if let Some(v) = list.iter().find(|v| v.mime == mime && v.width == width) {
        return Ok(if v.sha256 == sha {
            Slot::Same
        } else {
            Slot::Taken
        });
    }
    if list.len() >= MAX_VARIANTS {
        return Ok(Slot::Full);
    }
    // Appended as text, so fields this code does not know are kept as stored.
    Ok(Slot::Free(match text.trim().strip_suffix(']') {
        Some(head) if !list.is_empty() => format!("{head},{entry}]"),
        _ => format!("[{entry}]"),
    }))
}

/// `media/<random>/heron.jpg` -> `media/<random>/heron-480-<sha256>.avif`. The full hash keeps
/// two encodings of one (mime, width) in separate objects, so a lost race removes only its own
/// (a shorter prefix can be made to collide).
pub(super) fn variant_key(original: &str, width: i64, sha: &str, ext: &str) -> String {
    let (dir, name) = original.rsplit_once('/').unwrap_or(("", original));
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let dir = if dir.is_empty() {
        String::new()
    } else {
        format!("{dir}/")
    };
    format!("{dir}{stem}-{width}-{sha}.{ext}")
}

/// The item, when the caller may change it (delete it, add a size): their own upload, else
/// `media.delete_any`, which an item whose uploader was deleted needs too.
pub async fn owned(ctx: &Ctx, p: &Principal, id: MediaId) -> Result<Media> {
    let user = p.require(Permission::UploadMedia)?;
    let m = ctx.store.get_media(id).await?;
    // The row may change after this read, but harmlessly: ids are AUTOINCREMENT (never
    // reused) and `uploaded_by` only ever changes to NULL (user deletion), which would only
    // have made this check stricter.
    if m.uploaded_by != Some(user.id) {
        p.require(Permission::DeleteAnyMedia)?;
    }
    Ok(m)
}

pub(super) fn taken() -> Error {
    Error::new(
        ErrorCode::Conflict,
        "this mime and width already hold other bytes",
    )
    .at("width")
}

pub(super) fn full() -> Error {
    Error::new(
        ErrorCode::Conflict,
        format!("an item keeps at most {MAX_VARIANTS} sizes"),
    )
    .at("variants")
}

/// A size as checked against its original, ready to store.
pub(super) struct NewVariant {
    mime: &'static str,
    width: i64,
    key: String,
    /// Its `variants_json` entry.
    entry: String,
    hex: String,
    sum: Vec<u8>,
}

/// The input checks of a new size: an upload's (type, magic bytes, header size, `sha256`),
/// then in the original's aspect within one pixel of rounding, at a width it allows.
pub(super) fn new_variant(
    m: &Media,
    input: &Input,
    body: &[u8],
    (hex, sum): (String, Vec<u8>),
) -> Result<NewVariant> {
    let want = input.str("mime").unwrap_or_default();
    let (mime, ext) = *VARIANT_TYPES
        .iter()
        .find(|(t, _)| *t == want)
        .ok_or_else(|| invalid("mime", "image/avif or image/webp"))?;
    let width = input.int("width").unwrap_or(0);
    let height = input.int("height").unwrap_or(0);
    for (field, v) in [("width", width), ("height", height)] {
        if !(1..=MAX_SIDE).contains(&v) {
            return Err(invalid(field, "1-65536"));
        }
    }
    if image::sniff(body) != Some(mime) {
        return Err(invalid("mime", "the bytes are not this type"));
    }
    if !image::size_matches(mime, body, width, height) {
        return Err(invalid("width", "not the size in the image header"));
    }
    // A JPEG or AVIF original (EXIF orientation, `irot`) may be stored in header order, a
    // quarter turn from the display order the browser encodes in: either orientation's
    // aspect then, within 1 px. The width is a standard one no wider than that orientation,
    // or exactly its width (a format conversion).
    let turns = if matches!(m.mime.as_str(), "image/jpeg" | "image/avif") {
        2
    } else {
        1
    };
    let max = [(m.width, m.height), (m.height, m.width)]
        .into_iter()
        .take(turns)
        .filter(|&(w, h)| (height * w - h * width).abs() <= w)
        .map(|(w, _)| w)
        .max()
        .ok_or_else(|| invalid("height", "not the original's aspect"))?;
    if width > max || (width != max && !sizes::WIDTHS.contains(&width)) {
        return Err(invalid(
            "width",
            "480, 960, 1600 or 2400, at most the original's width, or exactly it",
        ));
    }
    let key = variant_key(&m.r2_key, width, &hex, ext);
    let bytes = i64::try_from(body.len()).unwrap_or(i64::MAX);
    let entry = object(&[
        ("key", Out::Str(key.clone())),
        ("width", Out::Int(width)),
        ("height", Out::Int(height)),
        ("bytes", Out::Int(bytes)),
        ("mime", Out::Str(mime.to_owned())),
        ("sha256", Out::Str(hex.clone())),
    ]);
    Ok(NewVariant {
        mime,
        width,
        key,
        entry,
        hex,
        sum,
    })
}

/// Only a picture has sizes, and the bytes are the declared type: this answer comes before the
/// scrub, which reads the bytes as the declared type.
pub(super) fn variant_type(m: &Media, want: &str, body: &[u8]) -> Result<()> {
    if media_types::kind_of(&m.mime) != Kind::Picture {
        return Err(type_refused("mime", "only a picture has sizes"));
    }
    if VARIANT_TYPES.iter().any(|(t, _)| *t == want) && image::sniff(body) != Some(want) {
        return Err(invalid("mime", "the bytes are not this type"));
    }
    Ok(())
}

/// `POST /api/v1/media/<id>/variants`: one smaller AVIF or WebP of the original, made by the
/// admin's encoder, checked by [`new_variant`]. One size per (mime, width): the same bytes
/// again answer 200 with the item, other bytes 409. The key is the original's with
/// `-<width>-<sha256>.<ext>`, so a retry overwrites its own object with the same bytes.
///
/// R2 first, then the row by compare and swap ([`MediaStore::replace_media_variants`]), so two
/// sizes added at once are both kept. An object is removed only when no row can name it.
pub async fn add_variant(ctx: &Ctx, p: &Principal, input: &Input, body: Vec<u8>) -> Result<Reply> {
    let m = owned(ctx, p, MediaId(input.id())).await?;
    // Before the checks, so the size entry records the bytes that are stored.
    let sha = sha256_field(input.str("sha256").unwrap_or_default())?;
    variant_type(&m, input.str("mime").unwrap_or_default(), &body)?;
    let mode = strip_mode(ctx).await?;
    // A size not stripped whole clears the row's `stripped` mark when it lands.
    let whole = mode == Mode::All;
    let (body, sha, _) = clean(
        ctx,
        mode,
        input.str("mime").unwrap_or_default(),
        body,
        Some(sha),
    )
    .await?;
    let sha = sha.ok_or_else(|| invalid("sha256", "64 lowercase hex characters"))?;
    let NewVariant {
        mime,
        width,
        key,
        entry,
        hex,
        sum,
    } = new_variant(&m, input, &body, sha)?;
    // Refused before the put where the row already says so, so nothing is written.
    match slot(&m.variants_json, mime, width, &hex, &entry)? {
        Slot::Free(_) => {}
        Slot::Same => return answer(ctx, &m, 200).await,
        Slot::Taken => return Err(taken()),
        Slot::Full => return Err(full()),
    }
    let r2 = bucket(ctx)?;
    let rid = ctx.request_id.as_str();
    let bytes = i64::try_from(body.len()).unwrap_or(i64::MAX);
    let day = reserve(ctx, p, bytes).await?;
    let put = r2
        .put(key.clone(), body)
        .http_metadata(HttpMetadata {
            content_type: Some(mime.to_owned()),
            ..HttpMetadata::default()
        })
        .sha256(sum)
        .execute()
        .await;
    if let Err(e) = put {
        release(&ctx.store, rid, day, bytes).await;
        return Err(if checksum_mismatch(&e) {
            invalid("sha256", "not the SHA-256 of the body")
        } else {
            Error::new(ErrorCode::Storage, format!("R2 put {key}: {e}"))
        });
    }
    let remove = || async {
        if let Err(e) = r2.delete(key.clone()).await {
            worker::console_error!(
                "[{rid}] media {}: R2 object {key} is left behind: {e}",
                m.id.0
            );
        }
    };
    let mut cur = m.clone();
    // Each lost swap means another size was added, and there are at most MAX_VARIANTS.
    for _ in 0..=MAX_VARIANTS {
        let next = match slot(&cur.variants_json, mime, width, &hex, &entry)? {
            Slot::Free(next) => next,
            // A retry of these bytes won the race: the object holds them either way.
            Slot::Same => return answer(ctx, &cur, 200).await,
            // Other bytes won this (mime, width), or the list filled up. Entries are never
            // removed while the item exists, and the key holds this request's full hash, which
            // the winner's other bytes cannot share, so no row can come to name this object.
            Slot::Taken => {
                remove().await;
                return Err(taken());
            }
            Slot::Full => {
                remove().await;
                return Err(full());
            }
        };
        crate::test_hooks::pause(ctx, "variant:before_swap").await;
        match ctx
            .store
            .replace_media_variants_at(m.id, &m.r2_key, &cur.variants_json, &next, whole)
            .await
        {
            Ok(()) => {
                changed(ctx, p, "media.variant", &m.id.0.to_string()).await;
                cur.variants_json = next;
                return answer(ctx, &cur, 201).await;
            }
            Err(e) if e.code == ErrorCode::Conflict => {
                cur = match ctx.store.get_media(m.id).await {
                    Ok(row) => row,
                    Err(e) => return Err(gone(e, remove, rid, &key).await),
                };
            }
            Err(e) => return Err(gone(e, remove, rid, &key).await),
        }
    }
    Err(Error::new(
        ErrorCode::Storage,
        format!("media {}: variants kept changing", m.id.0),
    ))
}

/// A failed row write: the object goes only when the row is gone or was cleaned meanwhile
/// (`replace_media_variants_at`): nothing can name the key then. On any other failure the row
/// may still come to name it, so it stays and is logged.
pub(super) async fn gone<F: Future<Output = ()>>(
    e: Error,
    remove: impl FnOnce() -> F,
    rid: &str,
    key: &str,
) -> Error {
    if matches!(e.code, ErrorCode::NotFound | ErrorCode::MediaCleanConflict) {
        remove().await;
    } else {
        worker::console_error!(
            "[{rid}] media variant: row write failed, R2 object {key} kept: {}",
            e.detail
        );
    }
    e
}

/// The item with its usage, as a variant add answers it.
pub(super) async fn answer(ctx: &Ctx, m: &Media, status: u16) -> Result<Reply> {
    let usage = ctx.store.media_usage(m.id).await?;
    Ok(Reply::json(status, media_json(ctx, m, Some(&usage))))
}
