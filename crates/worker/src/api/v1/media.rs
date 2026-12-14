//! `/api/v1/media`: the library. An upload stores the original bytes in R2 (`MEDIA`) and a
//! row in D1; the smaller AVIF/WebP sizes are made by the admin's encoder (issue #13) and
//! stored one per call by `POST /api/v1/media/<id>/variants`.
//!
//! R2 and D1 cannot share a transaction, so each write orders them to leave at worst an
//! unreferenced R2 object, never a row without its bytes: upload writes R2 first and removes
//! the object if the row fails; delete removes the row first and the object after. Any object
//! left behind is logged with its key.

use plumblog_model::api::MAX_STORED_OBJECT;
use plumblog_model::media_types::{self, Kind};
use plumblog_model::sizes::{self, Stored};
use plumblog_model::{Error, ErrorCode, MediaId, Permission, PostId, Result};
use plumblog_store::{Media, MediaStore, SITE_IMAGE_SETTINGS, SettingsStore, settings_naming};
use worker::Bucket;

use super::{Input, Principal, changed, stored_json};
use crate::api::body::{Out, object};
use crate::api::{Ctx, Raw, Reply};
use crate::media::variants;

mod cap;
mod list;
mod upload;
mod variant;
pub use cap::usage;
pub(in crate::api::v1) use cap::{file_max, release, reserve};
pub use list::{list, missing_sizes_of};
pub(crate) use upload::strip_mode;
use upload::{checksum_mismatch, clean};
pub(in crate::api::v1) use upload::{existing, sha256_field, stored_name};
pub use upload::{upload, upload_scrubbed};
pub use variant::{add_variant, owned};

// What the test modules below reach through `super`.
#[cfg(test)]
use {
    list::{SCAN_PAGE, SCAN_READS, decode_cursor, scan_missing},
    upload::{Inserted, insert_row},
    variant::{Slot, VARIANT_TYPES, slot, variant_key},
};

const MAX_ALT: usize = 1000;
/// Longest file name kept in the R2 key.
const MAX_NAME: usize = 100;
/// Largest side accepted, a sanity bound well past any camera.
const MAX_SIDE: i64 = 1 << 16;

pub(super) fn type_refused(field: &str, why: &str) -> Error {
    Error::new(ErrorCode::MediaTypeRefused, format!("{field}: {why}")).at(field)
}

pub(super) fn invalid(field: &str, why: &str) -> Error {
    Error::new(ErrorCode::InvalidInput, format!("{field}: {why}")).at(field)
}

pub(super) fn bucket(ctx: &Ctx) -> Result<Bucket> {
    ctx.env
        .bucket("MEDIA")
        .map_err(|e| Error::new(ErrorCode::Internal, format!("R2 binding MEDIA: {e}")))
}

pub(super) fn alt(v: &str) -> Result<()> {
    if v.chars().count() > MAX_ALT {
        return Err(invalid("alt", "too long"));
    }
    if v.chars().any(char::is_control) {
        return Err(invalid("alt", "control character"));
    }
    Ok(())
}

/// The file name as it goes in the R2 key: lowercase ASCII letters, digits, `.`, `_` and
/// `-`, anything else one `-`; no leading or trailing `.`/`-` (no `..`, no hidden names).
pub(super) fn key_name(name: &str) -> Result<String> {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        let c = if c.is_ascii_alphanumeric() || matches!(c, '.' | '_') {
            c
        } else {
            '-'
        };
        let last = out.chars().last();
        if (c == '-' || c == '.') && matches!(last, Some('-' | '.')) {
            continue;
        }
        out.push(c);
    }
    out.truncate(MAX_NAME);
    let out = out.trim_matches(|c| c == '-' || c == '.').to_owned();
    if out.is_empty() {
        return Err(invalid("name", "no usable characters"));
    }
    Ok(out)
}

fn ids_json(ids: &[PostId]) -> Out {
    let items: Vec<String> = ids.iter().map(|i| i.0.to_string()).collect();
    Out::Raw(format!("[{}]", items.join(",")))
}

fn pixels(kind: Kind, side: i64) -> Out {
    if kind == Kind::Picture {
        Out::Int(side)
    } else {
        Out::Null
    }
}

pub(super) fn media_json(ctx: &Ctx, m: &Media, usage: Option<&[PostId]>) -> String {
    media_object(ctx, m, usage, &[])
}

/// The site image settings naming item `id`.
async fn site_uses(ctx: &Ctx, id: MediaId) -> Result<Vec<&'static str>> {
    let values = ctx.store.get_settings(&SITE_IMAGE_SETTINGS).await?;
    Ok(settings_naming(&values, id))
}

/// `"settings"` as the answers carry it; nothing when no setting names the item.
fn settings_field(settings: &[&str]) -> Option<(&'static str, Out)> {
    let mut list = String::new();
    for key in settings {
        list.push_str(if list.is_empty() { "[\"" } else { "\",\"" });
        list.push_str(key);
    }
    (!list.is_empty()).then(|| {
        list.push_str("\"]");
        ("settings", Out::Raw(list))
    })
}

fn media_object(ctx: &Ctx, m: &Media, usage: Option<&[PostId]>, settings: &[&str]) -> String {
    let name = m.r2_key.rsplit('/').next().unwrap_or_default();
    let kind = media_types::kind_of(&m.mime);
    let mut fields = vec![
        ("id", Out::Int(m.id.0)),
        ("src", Out::Str(format!("/media/{}/{name}", m.id.0))),
        ("mime", Out::Str(m.mime.clone())),
        ("bytes", Out::Int(m.bytes)),
        ("kind", Out::Str(kind.as_str().to_owned())),
        // Files and video have no pixel size: the row keeps 1 x 1 (its CHECKs) and the API says null.
        ("width", pixels(kind, m.width)),
        ("height", pixels(kind, m.height)),
        ("alt", Out::Str(m.alt.clone())),
        (
            "variants",
            stored_json(ctx, "media.variants_json", &m.variants_json),
        ),
        (
            "uploaded_by",
            m.uploaded_by.map_or(Out::Null, |u| Out::Int(u.0)),
        ),
        ("created_at", Out::Int(m.created_at)),
        // Computed from `variants`, never stored: the rule is `plumblog_model::sizes`.
        ("missing_sizes", Out::Bool(lacks_sizes(m))),
    ];
    if let Some(ids) = usage {
        fields.push(("usage", ids_json(ids)));
    }
    fields.extend(settings_field(settings));
    object(&fields)
}

/// Whether the item lacks sizes by the shared rule. A `variants_json` this code cannot read
/// counts as lacking (the response shows it as `null` and logs it): the owner can make sizes again.
pub(crate) fn lacks_sizes(m: &Media) -> bool {
    // A file or video has no pixels and never gets sizes; its 1 x 1 row is not a tiny picture.
    if media_types::kind_of(&m.mime) != Kind::Picture {
        return false;
    }
    match variants(&m.variants_json) {
        Ok(list) => {
            let stored: Vec<Stored> = list
                .iter()
                .map(|v| Stored {
                    mime: &v.mime,
                    width: v.width,
                    height: (v.height > 0).then_some(v.height),
                })
                .collect();
            sizes::lacks_sizes(m.width, m.height, &stored)
        }
        Err(_) => true,
    }
}

/// `GET /api/v1/media/<id>`, with the posts that use it and the site image settings naming it.
pub async fn get(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let m = ctx.store.get_media(MediaId(input.id())).await?;
    let usage = ctx.store.media_usage(m.id).await?;
    let settings = site_uses(ctx, m.id).await?;
    let body = media_object(ctx, &m, Some(&usage), &settings);
    Ok(Reply::json(200, body))
}

/// `GET /api/v1/media/<id>/original`: the stored bytes, streamed from R2 to the client by the
/// runtime. An object whose size is not the row's, or over the largest stored object, is refused: it was
/// not written by this API, so it is not served as if it were.
pub async fn original(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let m = ctx.store.get_media(MediaId(input.id())).await?;
    let rid = ctx.request_id.as_str();
    // Uploads only accept the types of `media_types::TYPES`; a row holding anything else (HTML)
    // was written around the API and must never be served from the site's origin.
    if media_types::find(&m.mime).is_none() {
        return Err(Error::new(
            ErrorCode::Storage,
            format!(
                "media {}: stored mime {:?} is not an accepted media type",
                m.id.0, m.mime
            ),
        ));
    }
    let obj = bucket(ctx)?
        .get(m.r2_key.clone())
        .execute()
        .await
        .map_err(|e| Error::new(ErrorCode::Storage, format!("R2 get {}: {e}", m.r2_key)))?;
    let Some(obj) = obj else {
        // The row points at bytes that are gone (removed outside the API): log the key so
        // the next agent can find the object.
        worker::console_error!(
            "[{rid}] media {}: R2 object {} is missing",
            m.id.0,
            m.r2_key
        );
        return Err(Error::new(
            ErrorCode::NotFound,
            format!("media {} has no R2 object", m.id.0),
        ));
    };
    let size = obj.size();
    let cap = u64::try_from(MAX_STORED_OBJECT).unwrap_or(u64::MAX);
    if u64::try_from(m.bytes).ok() != Some(size) || size > cap {
        return Err(Error::new(
            ErrorCode::Storage,
            format!(
                "media {}: R2 object {} is {size} bytes, row says {} (cap {cap})",
                m.id.0, m.r2_key, m.bytes
            ),
        ));
    }
    let body = obj
        .body()
        .ok_or_else(|| {
            Error::new(
                ErrorCode::Storage,
                format!("media {}: R2 object {} has no body", m.id.0, m.r2_key),
            )
        })?
        .response_body()
        .map_err(|e| Error::new(ErrorCode::Storage, format!("R2 body {}: {e}", m.r2_key)))?;
    Ok(Reply::raw(Raw {
        body,
        mime: m.mime,
        length: size,
        page: None,
    }))
}

/// `PATCH /api/v1/media/<id>`: the alt text (`""` marks it missing).
pub async fn update(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::UploadMedia)?;
    let text = input.str("alt").unwrap_or_default();
    alt(text)?;
    let id = MediaId(input.id());
    ctx.store.set_media_alt(id, text).await?;
    changed(ctx, p, "media.alt", &id.0.to_string()).await;
    get(ctx, input).await
}

/// `DELETE /api/v1/media/<id>`: another uploader's (or an orphan's) needs `media.delete_any`;
/// refused while posts use it (409 with their ids) or a site image setting names it (409 with
/// `settings`).
pub async fn delete(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    // Ownership before the in-use check, so a refused caller learns nothing about usage.
    let m = owned(ctx, p, MediaId(input.id())).await?;
    let variants = match ctx.store.delete_media(m.id).await {
        Ok(text) => text,
        Err(e) if e.code != ErrorCode::Conflict => return Err(e),
        Err(_) => {
            let usage = ctx.store.media_usage(m.id).await?;
            let settings = site_uses(ctx, m.id).await?;
            worker::console_warn!(
                "[{}] media {} in use by {} posts and {} settings",
                ctx.request_id.as_str(),
                m.id.0,
                usage.len(),
                settings.len()
            );
            let mut body = vec![
                ("error", Out::Str(ErrorCode::Conflict.as_str().to_owned())),
                ("posts", ids_json(&usage)),
            ];
            body.extend(settings_field(&settings));
            return Ok(Reply::json(409, object(&body)));
        }
    };
    // The sizes as the delete found them, so one added after the read above goes too.
    let mut keys = vec![m.r2_key.clone()];
    let mut left = Vec::new();
    match crate::media::variants(&variants) {
        Ok(list) => keys.extend(list.into_iter().map(|v| v.key)),
        Err(why) => left.push(format!("its sizes ({why}): {variants}")),
    }
    match bucket(ctx) {
        Ok(r2) => {
            for key in keys {
                if let Err(e) = r2.delete(key.clone()).await {
                    left.push(format!("{key}: {e}"));
                }
            }
        }
        Err(e) => left.push(format!("{}: {e}", keys.join(", "))),
    }
    let action = if left.is_empty() {
        "media.delete"
    } else {
        // The row is gone, so the objects are unreachable: log the keys for a cleanup.
        worker::console_error!(
            "[{}] media {} deleted but R2 objects are left behind: {}",
            ctx.request_id.as_str(),
            m.id.0,
            left.join("; ")
        );
        "media.delete_r2_left"
    };
    changed(ctx, p, action, &m.id.0.to_string()).await;
    Ok(Reply::empty())
}

#[cfg(test)]
mod tests {
    use super::{Slot, VARIANT_TYPES, decode_cursor, key_name, slot, variant_key};

    /// An upload or size stored while the mode is on is marked `stripped` from the mode alone,
    /// so every accepted type must have a `Mode::All` walker: an unknown type passes through
    /// unchanged (`Ok`), a known one refuses bytes it cannot walk.
    #[test]
    fn every_upload_type_is_stripped_whole() {
        use plumblog_model::image_strip::{Mode, strip_with};
        let types = plumblog_model::api::MEDIA_MIMES
            .iter()
            .chain(VARIANT_TYPES.iter().map(|(t, _)| t));
        for mime in types {
            assert!(strip_with(mime, b"", Mode::All).is_err(), "{mime}");
        }
        assert!(strip_with("image/x-new", b"", Mode::All).is_ok());
    }

    #[test]
    fn key_names() {
        assert_eq!(key_name("Heron.JPG").unwrap(), "heron.jpg");
        assert_eq!(key_name("../../etc/passwd").unwrap(), "etc-passwd");
        assert_eq!(key_name("a b  \u{1ea3}nh.png").unwrap(), "a-b-nh.png");
        assert_eq!(key_name(".hidden").unwrap(), "hidden");
        assert!(key_name("...").is_err());
        assert!(key_name("").is_err());
        assert_eq!(key_name(&"x".repeat(300)).unwrap().len(), 100);
    }

    #[test]
    fn variant_keys() {
        let h = "0123456789abcdef";
        assert_eq!(
            variant_key("media/abc/heron.jpg", 480, h, "avif"),
            "media/abc/heron-480-0123456789abcdef.avif"
        );
        assert_eq!(
            variant_key("media/abc/a.b.png", 960, h, "webp"),
            "media/abc/a.b-960-0123456789abcdef.webp"
        );
        assert_eq!(
            variant_key("media/abc/raw", 480, h, "avif"),
            "media/abc/raw-480-0123456789abcdef.avif"
        );
        assert_eq!(
            variant_key("o/1.jpg", 2, h, "avif"),
            "o/1-2-0123456789abcdef.avif"
        );
    }

    /// The loser of a race for one (mime, width) removes its own object, so its key must
    /// never be the winner's: hashes sharing a prefix (made to, or by chance) still differ.
    #[test]
    fn keys_of_other_bytes_never_collide() {
        let a = format!("deadbeef{}", "0".repeat(56));
        let b = format!("deadbeef{}", "1".repeat(56));
        assert_ne!(
            variant_key("media/abc/heron.jpg", 480, &a, "avif"),
            variant_key("media/abc/heron.jpg", 480, &b, "avif")
        );
    }

    #[test]
    fn slots() {
        let e = r#"{"key":"k","mime":"image/avif","width":480,"sha256":"aa"}"#;
        let one = format!("[{e}]");
        assert_eq!(
            slot("[]", "image/avif", 480, "aa", e).unwrap(),
            Slot::Free(one.clone())
        );
        assert_eq!(
            slot("{}", "image/avif", 480, "aa", e).unwrap(),
            Slot::Free(one.clone())
        );
        assert_eq!(slot(&one, "image/avif", 480, "aa", e).unwrap(), Slot::Same);
        assert_eq!(slot(&one, "image/avif", 480, "bb", e).unwrap(), Slot::Taken);
        let w = r#"{"key":"w","mime":"image/webp","width":480,"x":[1]}"#;
        assert_eq!(
            slot(&format!("[ {w} ]"), "image/avif", 480, "aa", e).unwrap(),
            Slot::Free(format!("[ {w} ,{e}]"))
        );
        let eight: Vec<String> = (1..=8)
            .map(|i| format!(r#"{{"key":"k{i}","mime":"image/avif","width":{i}}}"#))
            .collect();
        let full = format!("[{}]", eight.join(","));
        assert_eq!(slot(&full, "image/avif", 480, "aa", e).unwrap(), Slot::Full);
        assert_eq!(slot(&full, "image/avif", 3, "", e).unwrap(), Slot::Same);
        for bad in ["", "3", r#"["x"]"#, r#"[{"key":"k"}]"#] {
            assert!(slot(bad, "image/avif", 480, "aa", e).is_err(), "{bad}");
        }
    }

    #[test]
    fn cursors() {
        let c = plumblog_auth::base64url::encode(b"17.4");
        assert_eq!(decode_cursor(&c).unwrap().1.0, 4);
        for bad in ["", "!", "MTc", "MTcuMA"] {
            assert!(decode_cursor(bad).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod insert_tests {
    use std::cell::Cell;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use plumblog_model::ErrorCode;
    use plumblog_store::memory::MemoryStore;
    use plumblog_store::{MediaStore, NewMedia, NewUser, UserStore};

    use super::{Inserted, SCAN_PAGE, SCAN_READS, insert_row, missing_sizes_of, scan_missing};
    use plumblog_model::MediaId;
    use plumblog_store::MediaQuery;

    /// The memory store never awaits, so one poll finishes.
    fn run<F: Future>(f: F) -> F::Output {
        match pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(v) => v,
            Poll::Pending => panic!("memory store future was pending"),
        }
    }

    fn upload(key: &str, user: plumblog_model::UserId, sha256: Option<&str>) -> NewMedia {
        NewMedia {
            r2_key: key.to_owned(),
            mime: "image/png".to_owned(),
            bytes: 1,
            width: 1,
            height: 1,
            alt: String::new(),
            variants_json: "[]".to_owned(),
            uploaded_by: Some(user),
            created_at: 1,
            sha256: sha256.map(str::to_owned),
            stripped: false,
        }
    }

    fn store() -> (MemoryStore, plumblog_model::UserId) {
        let db = MemoryStore::default();
        let user = run(db.create_user(NewUser {
            login: "w".to_owned(),
            slug: "w".to_owned(),
            display_name: "W".to_owned(),
            bio: String::new(),
            role: plumblog_model::Role::Writer,
            password_hash: None,
            created_at: 1,
        }))
        .unwrap();
        (db, user)
    }

    /// The loser of two identical uploads: its insert conflicts on `sha256`, its own object
    /// is removed and the winner's item comes back.
    #[test]
    fn a_lost_race_removes_the_object_and_returns_the_winner() {
        let (db, user) = store();
        let hash = "ab".repeat(32);
        let won = run(db.create_media(upload("media/a/x.png", user, Some(&hash)))).unwrap();
        let removed = Cell::new(0);
        let got = run(insert_row(
            &db,
            &upload("media/b/x.png", user, Some(&hash)),
            || async { removed.set(removed.get() + 1) },
        ))
        .unwrap();
        assert_eq!(removed.get(), 1, "the loser's R2 object is deleted");
        match got {
            Inserted::Winner(m) => assert_eq!((m.id, m.r2_key.as_str()), (won, "media/a/x.png")),
            Inserted::New(id) => panic!("expected the winner, got a new item {id:?}"),
        }
    }

    #[test]
    fn a_new_row_keeps_its_object() {
        let (db, user) = store();
        let removed = Cell::new(0);
        let got = run(insert_row(
            &db,
            &upload("media/a/x.png", user, Some(&"cd".repeat(32))),
            || async { removed.set(removed.get() + 1) },
        ))
        .unwrap();
        assert!(matches!(got, Inserted::New(_)), "{got:?}");
        assert_eq!(removed.get(), 0);
    }

    /// Any other failure (here a duplicate R2 key, no hash) removes the object and is the error.
    #[test]
    fn another_failure_removes_the_object_and_is_returned() {
        let (db, user) = store();
        run(db.create_media(upload("media/a/x.png", user, None))).unwrap();
        let removed = Cell::new(0);
        let err = run(insert_row(
            &db,
            &upload("media/a/x.png", user, None),
            || async {
                removed.set(removed.get() + 1);
            },
        ))
        .unwrap_err();
        assert_eq!((err.code, err.field), (ErrorCode::Conflict, None));
        assert_eq!(removed.get(), 1);
    }

    /// A 1000 x 700 item at `at`, sized (480 and 960, both types) or not.
    fn sized_item(key: &str, at: i64, sized: bool) -> NewMedia {
        let mut m = upload(key, plumblog_model::UserId(1), None);
        (m.width, m.height, m.created_at) = (1000, 700, at);
        if sized {
            let one = |mime: &str, w: i64, h: i64| {
                format!(r#"{{"key":"k","mime":"{mime}","width":{w},"height":{h}}}"#)
            };
            m.variants_json = format!(
                "[{}]",
                [
                    one("image/avif", 480, 336),
                    one("image/webp", 480, 336),
                    one("image/avif", 960, 672),
                    one("image/webp", 960, 672),
                ]
                .join(",")
            );
        }
        m
    }

    fn idx(i: usize) -> i64 {
        i64::try_from(i).unwrap()
    }

    fn all() -> MediaQuery {
        MediaQuery {
            before: None,
            missing_alt_only: false,
            unused_only: false,
            kinds: None,
            limit: 0,
        }
    }

    /// Following the cursor lists every unsized item once, in order, however the pages fall.
    #[test]
    fn missing_sizes_pages_follow_the_cursor() {
        let (db, _) = store();
        // Newest first: S U S U U S U (S = sized, U = unsized).
        let pattern = [true, false, true, false, false, true, false];
        let mut unsized_ids = Vec::new();
        for (i, sized) in pattern.iter().enumerate() {
            let at = 100 - idx(i);
            let id = run(db.create_media(sized_item(&format!("m/{i}.png"), at, *sized))).unwrap();
            if !sized {
                unsized_ids.push(id);
            }
        }
        for limit in [1, 2, 3, 10] {
            let (mut seen, mut before, mut pages) = (Vec::new(), None, 0);
            loop {
                let q = MediaQuery { before, ..all() };
                let (items, next) = run(scan_missing(&db, q, limit)).unwrap();
                assert!(
                    items.len() <= limit,
                    "limit {limit}: page of {}",
                    items.len()
                );
                seen.extend(items.iter().map(|m| m.id));
                pages += 1;
                match next {
                    Some(c) => before = Some(c),
                    None => break,
                }
                assert!(pages < 20, "limit {limit}: the cursor does not advance");
            }
            assert_eq!(seen, unsized_ids, "limit {limit}");
        }
    }

    /// A request reads at most `SCAN_READS` pages of rows: a sea of sized items gives a short
    /// (here empty) page with a cursor at the last row scanned, and the next call goes on.
    #[test]
    fn missing_sizes_scan_is_bounded() {
        let (db, _) = store();
        let sized = SCAN_PAGE as usize * SCAN_READS + 50;
        for i in 0..sized {
            run(db.create_media(sized_item(&format!("s/{i}.png"), 10_000 - idx(i), true))).unwrap();
        }
        let old = run(db.create_media(sized_item("u/old.png", 1, false))).unwrap();
        let (items, next) = run(scan_missing(&db, all(), 5)).unwrap();
        assert!(items.is_empty(), "the unsized one is past the bound");
        let (at, id) = next.expect("more rows follow, so a cursor");
        assert_eq!(
            at,
            10_000 - (i64::from(SCAN_PAGE) * idx(SCAN_READS) - 1),
            "last row scanned"
        );
        assert!(id.0 > 0);
        let (items, next) = run(scan_missing(
            &db,
            MediaQuery {
                before: next,
                ..all()
            },
            5,
        ))
        .unwrap();
        assert_eq!(items.iter().map(|m| m.id).collect::<Vec<_>>(), vec![old]);
        assert_eq!(next, None);
    }

    /// Stopping at `limit` inside a page continues right after the last item returned.
    #[test]
    fn missing_sizes_cursor_is_the_last_item_returned() {
        let (db, _) = store();
        let ids: Vec<MediaId> = (0..4usize)
            .map(|i| {
                run(db.create_media(sized_item(&format!("m/{i}.png"), 50 - idx(i), false))).unwrap()
            })
            .collect();
        let (items, next) = run(scan_missing(&db, all(), 2)).unwrap();
        assert_eq!(items.iter().map(|m| m.id).collect::<Vec<_>>(), ids[..2]);
        assert_eq!(next, Some((49, ids[1])));
        let (items, next) = run(scan_missing(
            &db,
            MediaQuery {
                before: next,
                ..all()
            },
            2,
        ))
        .unwrap();
        assert_eq!(items.iter().map(|m| m.id).collect::<Vec<_>>(), ids[2..]);
        assert_eq!(next, None, "the second page ends the list");
    }

    /// Only the unsized among the asked ids come back; unknown ids are skipped.
    #[test]
    fn the_unsized_among_a_posts_media() {
        let (db, _) = store();
        let a = run(db.create_media(sized_item("a.png", 3, true))).unwrap();
        let b = run(db.create_media(sized_item("b.png", 2, false))).unwrap();
        let c = run(db.create_media(sized_item("c.png", 1, false))).unwrap();
        let got = run(missing_sizes_of(&db, &[c.0, 9_999, a.0, b.0])).unwrap();
        assert_eq!(got, vec![b.0, c.0]);
        assert!(run(missing_sizes_of(&db, &[a.0])).unwrap().is_empty());
        assert!(run(missing_sizes_of(&db, &[])).unwrap().is_empty());
    }
}
