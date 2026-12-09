//! `POST /api/preview`: the page a draft would publish as, rendered with the site's theme and
//! options (docs/ARCHITECTURE.md, Editor, Preview). The editor posts its unsaved text as a form
//! into a sandboxed frame, so nothing is saved and the answer is a page, not JSON.

use plumblog_model::api::{MAX_POST_BODY, MAX_POST_REQUEST};
use plumblog_model::{Error, ErrorCode, MediaId, Permission, PostId, Result, SeriesId, TagId};
use plumblog_store::{
    MediaStore, PostKind, PostStore, ReaderCover, TAGS_BY_IDS_MAX, TaxonomyStore, UserStore,
};
use worker::url::form_urlencoded;

use crate::pages::{Draft, source};

use super::{Ctx, Principal, Raw, Reply};

pub const PATH: &str = "/api/preview";

/// A form body percent-encodes every non-ASCII byte as three, so a post that fits
/// [`MAX_POST_BODY`] (a Vietnamese one is mostly multi-byte letters) fits the save's request cap.
pub const MAX_BODY: usize = MAX_POST_REQUEST;

/// The preview page runs the theme's scripts, as the reader's page does, but never with the
/// site's origin: `sandbox allow-scripts` (no `allow-same-origin`) gives it an opaque one even
/// if opened outside the editor's frame, so it holds no cookie and cannot call the admin or the
/// API as the writer. Only the admin may frame it. The theme's fonts and scripts pass their CORS
/// check because `/theme/*`, `/plugin/*` and `/_pkg/*` answer `Access-Control-Allow-Origin: *`.
/// The draft is unpublished, so a theme or plugin script must not be able to send it elsewhere:
/// `connect-src 'self'` and `form-action 'none'` (reader pages keep their own policy).
pub const CSP: &str = "sandbox allow-scripts; object-src 'none'; base-uri 'none'; connect-src 'self'; form-action 'none'; frame-ancestors 'self'";

/// Renders the form: `nonce` (the editor's channel to the frame, see `pages::preview_boot`; empty: none), `title`, `body`, `lang` (empty: the site's language), `excerpt` (empty: the
/// automatic one), and the post's settings as ids, `tags` (comma-separated), `series_id` and
/// `cover_media_id`; `id` names the saved post, whose author, publish date, kind, slug and
/// series position the page shows (none: a new post by the caller, dated now). Anyone who may
/// write a post may preview one; a reader or anonymous caller gets the API's JSON error.
///
/// # Errors
/// `Unauthenticated`/`Forbidden` without `post.write`; `BodyTooLarge` past the post cap once
/// decoded; `InvalidInput` for an id that is not a number; a missing post, tag, series or
/// picture as its not-found code; `Internal` when the theme or a store read fails (the detail
/// is logged with the request id).
pub async fn handle(ctx: &Ctx, p: &Principal, body: &[u8]) -> Result<Reply> {
    let me = p.require(Permission::WritePost)?;
    let mut f = Form::default();
    for (k, v) in form_urlencoded::parse(body) {
        let v = v.into_owned();
        match k.as_ref() {
            "title" => f.title = v,
            "body" => f.markdown = v,
            "lang" => f.lang = v,
            "excerpt" => f.excerpt = v,
            "id" => f.id = v,
            "nonce" => f.nonce = v,
            "tags" => f.tags = v,
            "series_id" => f.series_id = v,
            "cover_media_id" => f.cover_media_id = v,
            _ => {}
        }
    }
    // The form's encoding may take three bytes per one; the text itself is held to what a
    // save accepts, so the preview is no way around the post cap.
    let size = f.markdown.len() + f.title.len() + f.excerpt.len();
    if size > MAX_POST_BODY {
        return Err(Error::new(
            ErrorCode::BodyTooLarge,
            format!("preview text of {size} bytes > {MAX_POST_BODY}"),
        )
        .with_number(
            "max_bytes",
            i64::try_from(MAX_POST_BODY).unwrap_or(i64::MAX),
        ));
    }
    crate::pages::preview_boot::check(&f.nonce)?;
    let nonce = std::mem::take(&mut f.nonce);
    let draft = draft(ctx, me, f).await?;
    crate::theme_package::prepare(&ctx.env, &ctx.store).await;
    let db = crate::pages::db_source(&ctx.store);
    let started = worker::Date::now().as_millis();
    let html = crate::pages::preview(&db, &db, draft)
        .await
        .map_err(|d| Error::new(ErrorCode::Internal, format!("preview: {d}")))?;
    // As on reader pages: the render cost of a long draft, for measurement.
    let ms = worker::Date::now().as_millis().saturating_sub(started);
    let bytes = crate::pages::preview_boot::inject(html, &nonce).into_bytes();
    Ok(Reply::raw(Raw {
        length: bytes.len() as u64,
        body: worker::ResponseBody::Body(bytes),
        mime: "text/html; charset=utf-8".to_owned(),
        page: Some(ms),
    }))
}

#[derive(Default)]
struct Form {
    title: String,
    markdown: String,
    lang: String,
    excerpt: String,
    id: String,
    nonce: String,
    tags: String,
    series_id: String,
    cover_media_id: String,
}

/// An optional id field: empty is none.
fn id_of(field: &'static str, v: &str) -> Result<Option<i64>> {
    let v = v.trim();
    if v.is_empty() {
        return Ok(None);
    }
    v.parse::<i64>().map(Some).map_err(|_| {
        let mut e = Error::new(
            ErrorCode::InvalidInput,
            format!("{field}: {v:?} is not an id"),
        );
        e.field = Some(field.to_owned());
        e
    })
}

/// The `tags` field: ids, duplicates dropped, read in one query and kept in the form's order.
/// A post has no tag cap of its own, so the preview takes as many as one query reads
/// ([`TAGS_BY_IDS_MAX`]): more is 400, a missing one 404.
async fn tags(ctx: &Ctx, field: &str) -> Result<Vec<source::Tag>> {
    let mut ids: Vec<TagId> = Vec::new();
    for t in field.split(',').filter(|t| !t.trim().is_empty()) {
        if let Some(id) = id_of("tags", t)?.map(TagId)
            && !ids.contains(&id)
        {
            if ids.len() == TAGS_BY_IDS_MAX {
                let mut e = Error::new(
                    ErrorCode::InvalidInput,
                    format!("tags: more than {TAGS_BY_IDS_MAX}"),
                );
                e.field = Some("tags".to_owned());
                return Err(e);
            }
            ids.push(id);
        }
    }
    let found = ctx.store.tags_by_ids(&ids).await?;
    ids.iter()
        .map(|id| {
            found
                .iter()
                .find(|t| t.id == *id)
                .map(|t| source::Tag {
                    id: t.id,
                    slug: t.slug.clone(),
                    name: t.name.clone(),
                })
                .ok_or_else(|| Error::new(ErrorCode::NotFound, format!("tag {} not found", id.0)))
        })
        .collect()
}

/// The form's ids read from the store, as the post page will show them.
async fn draft(ctx: &Ctx, me: &plumblog_store::User, f: Form) -> Result<Draft> {
    let store = &ctx.store;
    let saved = match id_of("id", &f.id)? {
        Some(id) => Some(store.get_post(PostId(id)).await?),
        None => None,
    };
    let author_id = saved.as_ref().map_or(me.id, |p| p.author_id);
    let author = if author_id == me.id {
        me.clone()
    } else {
        store.get_user(author_id).await?
    };
    // The store keeps milliseconds; pages use seconds. A draft shows today, as it would if
    // published now; a published or scheduled post its own date.
    let published_at = saved
        .as_ref()
        .and_then(|p| p.published_at)
        .unwrap_or(ctx.now)
        .div_euclid(1000);
    let tags = tags(ctx, &f.tags).await?;
    let series = match id_of("series_id", &f.series_id)? {
        Some(id) => {
            let s = store.get_series(SeriesId(id)).await?;
            // The position is the saved post's while it stays in that series.
            let position = saved
                .as_ref()
                .filter(|p| p.series_id == Some(s.id))
                .and_then(|p| p.series_position);
            Some(source::PostSeries {
                slug: s.slug,
                title: s.title,
                position,
            })
        }
        None => None,
    };
    let cover = match id_of("cover_media_id", &f.cover_media_id)? {
        Some(id) => {
            let m = store.get_media(MediaId(id)).await?;
            if plumblog_model::media_types::kind_of(&m.mime)
                != plumblog_model::media_types::Kind::Picture
            {
                return Err(
                    Error::new(ErrorCode::InvalidInput, "cover_media_id: not a picture")
                        .at("cover_media_id"),
                );
            }
            Some(ReaderCover {
                id: m.id,
                r2_key: m.r2_key,
                width: m.width,
                height: m.height,
                alt: m.alt,
                variants_json: m.variants_json,
                mime: m.mime,
                bytes: m.bytes,
            })
        }
        None => None,
    };
    Ok(Draft {
        title: f.title,
        markdown: f.markdown,
        lang: f.lang,
        excerpt: f.excerpt,
        slug: saved.as_ref().map(|p| p.slug.clone()).unwrap_or_default(),
        is_page: saved.as_ref().is_some_and(|p| p.kind == PostKind::Page),
        published_at,
        tags,
        cover,
        series,
        author: Some(source::PostAuthor {
            slug: author.slug,
            name: author.display_name,
        }),
    })
}
