//! `/api/v1/posts`: list, read, create, update (optimistic `expected_version`), trash,
//! restore and delete. Markdown is rendered here on save; the store keeps the result.

use plumblog_auth::base64url;
use plumblog_model::api::MAX_POST_SEARCH;
use plumblog_model::sizes;
use plumblog_model::{
    Error, ErrorCode, MediaId, Permission, PostId, Result, SeriesId, TagId, UserId,
};
use plumblog_store::{
    MAX_WORD_GOAL, MediaStore, NewRevision, Post, PostCursor, PostKind, PostOrder, PostQuery,
    PostStatus, PostStore, PostSummary, SavePost, Saved, SettingsStore, TaxonomyStore,
    valid_client_id,
};
use plumblog_syslog::EventKind;

use super::{Input, Nullable, Principal, invalid};
use super::{media, post_body};
use crate::api::body::{Out, json_string, object, quote};
use crate::api::{Ctx, Reply};
use crate::d1::{ANY_KIND, PostDelivery, SlugProbe, slug_clash_error};
use crate::pages::reader_db::{MULTILANG_KEY, SITE_LANG_KEY, parse_settings};
use crate::pages::routes::RESERVED;
use crate::webhooks;
use plumblog_model::api::Multilang;
use plumblog_webhook::PostInfo;

mod edit;
mod json;
mod read;
mod validate;
pub use edit::update;
use edit::{check_restore, owned_or_any, stored_is_auto};
use json::{answer, answer_again, answer_with, missing_sizes, post_fields, summary_fields};
pub use read::{get, list};
// Only the tests below name these through `super`.
use validate::{
    LangRule, MAX_EXCERPT, MAX_TITLE, goes_live, kind, kind_and_group, lang, lang_rule,
    not_reserved, not_router_owned, plain, positive, published_at, refuse_slug_clash, slug, status,
    word_goal,
};
#[cfg(test)]
use {
    edit::body_for_update,
    json::{post_json_with, unsized_shown},
    read::{decode_cursor, encode_cursor},
};

/// The fields a create and an update share, checked.
struct Common {
    title: Option<String>,
    excerpt: Option<String>,
    tags: Option<Vec<TagId>>,
    cover: Nullable,
    series: Nullable,
    series_position: Nullable,
    word_goal: Nullable,
}

fn common(input: &Input) -> Result<Common> {
    if let Some(m) = input.str("markdown") {
        post_body::markdown_fits(m)?;
    }
    if let Some(l) = input.str("lang") {
        lang(l)?;
    }
    // The shape a stored slug can have; a new or changed one is checked in full by the
    // caller (`create`, `update`), so an unchanged old-rule slug can be sent back.
    if let Some(s) = input.str("slug")
        && !plumblog_model::slug::is_legacy_or_valid(s, plumblog_model::slug::MAX_POST)
    {
        slug(s)?;
    }
    if let Some(t) = input.str("title") {
        plain("title", t, MAX_TITLE, false)?;
    }
    if let Some(e) = input.str("excerpt") {
        plain("excerpt", e, MAX_EXCERPT, true)?;
    }
    let tags = input
        .ints("tags")
        .map(|ids| {
            ids.into_iter()
                .map(|i| positive("tags", Some(i)).map(|_| TagId(i)))
                .collect::<Result<Vec<_>>>()
        })
        .transpose()?;
    let id_or_null = |name: &str| -> Result<Nullable> {
        let v = input.int_or_null(name);
        if let Nullable::Value(n) = v {
            positive(name, Some(n))?;
        }
        Ok(v)
    };
    Ok(Common {
        title: input.str("title").map(str::to_owned),
        excerpt: input.str("excerpt").map(str::to_owned),
        tags,
        cover: id_or_null("cover_media_id")?,
        series: id_or_null("series_id")?,
        series_position: input.int_or_null("series_position"),
        word_goal: word_goal(input)?,
    })
}

fn render(markdown: &str) -> plumblog_markdown::Rendered {
    plumblog_markdown::render(markdown, plumblog_markdown::Options::default())
}

/// Saves and maps a refused save: `Conflict` names `slug` or `lang` (the pair another post
/// holds), and a bad reference (tag, series, cover, body media) stays `InvalidInput`, naming
/// `series_id`, `cover_media_id` or `tags` when one of those is gone (deleted elsewhere while
/// an editor held its id), so the admin can say which field to fix.
/// The post's webhook events go in the same batch: built first from `before` (the post as
/// read, `None` for a create) and the save.
async fn save(ctx: &Ctx, mut post: SavePost, before: Option<&Post>) -> Result<Saved> {
    drop_dead_links(ctx, &mut post).await?;
    let (lang_v, slug_v, id) = (post.lang.clone(), post.slug.clone(), post.id);
    let group_v = post.translation_group;
    let live = post.kind == PostKind::Post && post.status == PostStatus::Published;
    let first = !before.is_some_and(|b| b.status == PostStatus::Published);
    let refs = (post.series_id, post.cover_media_id, post.tag_ids.clone());
    cover_is_picture(ctx, &post, before).await?;
    let deliveries = save_deliveries(ctx, &post, before).await?;
    match ctx.store.save_post_queued(post, &deliveries).await {
        Err(e) if e.code == ErrorCode::InvalidInput && e.field.is_none() => {
            Err(match missing_ref(ctx, refs).await {
                Some(field) => e.at(field),
                None => e,
            })
        }
        Err(e) if e.code == ErrorCode::Conflict => {
            // The unique pair that failed: `lang` + `slug` (another post has this address) or
            // the group's `lang` (it already has a version in this language). Either way the
            // client learns which post is in the way.
            // A failed read only loses the `post_id` hint: the 409 still stands, but the log
            // must say why the hint is missing.
            let other = match ctx.store.find_post(&lang_v, &slug_v).await {
                Ok(o) => o,
                Err(read) => {
                    conflict_read_failed(ctx, "find_post", &read);
                    None
                }
            };
            if let Some(o) = other.filter(|o| Some(o.id) != id) {
                return Err(e.at("slug").with_number("post_id", o.id.0));
            }
            let group = group_v.or_else(|| before.map(|b| b.translation_group));
            let taken = match group {
                Some(g) => match ctx.store.list_translations(g).await {
                    Ok(v) => v
                        .into_iter()
                        .find(|t| t.lang == lang_v && Some(t.id) != id)
                        .map(|t| t.id.0),
                    Err(read) => {
                        conflict_read_failed(ctx, "list_translations", &read);
                        None
                    }
                },
                None => None,
            };
            let e = e.at("lang");
            Err(match taken {
                Some(n) => e.with_number("post_id", n),
                None => e,
            })
        }
        Ok(saved) => {
            if live && saved.wrote {
                let scope = plumblog_syslog::Scope::new(ctx.request_id.clone(), None);
                let what = crate::plugin_events::Saved::Post {
                    id: saved.id.0,
                    first,
                };
                crate::plugin_events::after(&ctx.env, &scope, what, ctx.now, ctx.store.calls());
            }
            Ok(saved)
        }
        r => r,
    }
}

/// A store read behind a 409's `post_id` hint failed; the 409 goes out without the hint.
fn conflict_read_failed(ctx: &Ctx, what: &str, e: &Error) {
    worker::console_error!(
        "[{}] post save 409: {what} for the post_id hint failed: {e}",
        ctx.request_id.as_str()
    );
}

/// A cover has a size and sizes, so only a picture may be one (a file or video row holds 1 x 1).
/// One read, only when the cover is new or changed; a gone item is left to the save, which names it.
async fn cover_is_picture(ctx: &Ctx, post: &SavePost, before: Option<&Post>) -> Result<()> {
    let Some(cover) = post.cover_media_id else {
        return Ok(());
    };
    if before.and_then(|b| b.cover_media_id) == Some(cover) {
        return Ok(());
    }
    match ctx.store.get_media(cover).await {
        Ok(m)
            if plumblog_model::media_types::kind_of(&m.mime)
                != plumblog_model::media_types::Kind::Picture =>
        {
            Err(
                Error::new(ErrorCode::InvalidInput, "cover_media_id: not a picture")
                    .at("cover_media_id"),
            )
        }
        Ok(_) => Ok(()),
        // Gone: the save names it. Any other failure (D1 down) is the caller's to see.
        Err(e) if e.code == ErrorCode::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// A link to a media item that no longer exists (deleted back when a link held nothing, or a
/// typo) stays in the body but is not recorded as media: the `post_media` foreign key would fail
/// the whole save, on every autosave, with no field to name. An embedded image keeps the strict
/// rule. One read, only when the body links media it does not embed.
async fn drop_dead_links(ctx: &Ctx, post: &mut SavePost) -> Result<()> {
    let linked: Vec<MediaId> = post_body::linked_only_ids(&post.html)
        .into_iter()
        .map(MediaId)
        .collect();
    if linked.is_empty() {
        return Ok(());
    }
    let alive: Vec<MediaId> = ctx
        .store
        .media_by_ids(&linked)
        .await?
        .into_iter()
        .map(|m| m.id)
        .collect();
    post.media_ids
        .retain(|m| !linked.contains(m) || alive.contains(m));
    Ok(())
}

/// What a webhook payload says about the post as `p` saves it (the URL is added later). A
/// create's id is not known yet: 0, which the store replaces in the same batch.
fn saved_info(p: &SavePost) -> PostInfo {
    PostInfo {
        post_id: p.id.unwrap_or(PostId(0)),
        slug: p.slug.clone(),
        lang: p.lang.clone(),
        title: p.title.clone(),
        url: String::new(),
        status: p.status,
        published_at: p.published_at,
        updated_at: p.now,
        previous_url: None,
    }
}

/// The deliveries a save queues. An update builds them only when it edits the stored
/// version: otherwise the store writes nothing (a replay, or `Conflict`).
async fn save_deliveries(
    ctx: &Ctx,
    p: &SavePost,
    before: Option<&Post>,
) -> Result<Vec<PostDelivery>> {
    if let Some(old) = before
        && p.expected_version != Some(old.version)
    {
        return Ok(Vec::new());
    }
    let body_changed = before.is_some_and(|old| old.markdown != p.markdown);
    webhooks::post_write_deliveries(
        &ctx.store,
        before.map(|old| PostInfo::from_post(old, String::new())),
        Some(saved_info(p)),
        body_changed,
        ctx.now,
    )
    .await
}

/// Tags read to find a deleted one after a refused save; past them the error names no field
/// (the plain message), so a post with many tags stays inside the subrequest cap.
const PROBE_TAGS: usize = 20;

/// Which of a refused save's references no longer exists. Only on that failure path, so a save
/// that goes through spends no read; reads stop at the first one found gone.
async fn missing_ref(
    ctx: &Ctx,
    (series, cover, tags): (Option<SeriesId>, Option<MediaId>, Vec<TagId>),
) -> Option<&'static str> {
    let gone = |r: Result<()>| matches!(r, Err(e) if e.code == ErrorCode::NotFound);
    if let Some(s) = series
        && gone(ctx.store.get_series(s).await.map(drop))
    {
        return Some("series_id");
    }
    if let Some(m) = cover
        && gone(ctx.store.get_media(m).await.map(drop))
    {
        return Some("cover_media_id");
    }
    for t in tags.into_iter().take(PROBE_TAGS) {
        if gone(ctx.store.get_tag(t).await.map(drop)) {
            return Some("tags");
        }
    }
    None
}

async fn log(ctx: &Ctx, p: &Principal, action: &str, post: &Post) {
    log_moved(ctx, p, action, post, &[]).await;
}

/// [`log`], with the translations (`moved`) a kind change took along (#911).
async fn log_moved(ctx: &Ctx, p: &Principal, action: &str, post: &Post, moved: &[PostId]) {
    let mut e = p
        .event(ctx, EventKind::ContentChanged)
        .subject(&post.title)
        .field("action", action)
        .field("post", &post.id.0.to_string())
        .field("status", post.status.as_str());
    if !moved.is_empty() {
        let ids: Vec<String> = moved.iter().map(|id| id.0.to_string()).collect();
        e = e
            .field("kind", post.kind.as_str())
            .field("translations", &ids.join(","));
    }
    ctx.syslog(e).await;
}

/// A new post's language ([`LangRule::for_create`]) once its address passes: not reserved,
/// and while off, when it goes live, not router-owned and not another group's live `/<slug>`.
async fn create_lang(
    ctx: &Ctx,
    input: &Input,
    status: PostStatus,
    kind: PostKind,
    group: Option<PostId>,
) -> Result<String> {
    let rule = lang_rule(ctx).await?;
    let lang = rule.for_create(input.str("lang"));
    let slug = input.str("slug").unwrap_or_default();
    not_reserved(ctx, &lang, slug).await?;
    if rule.off && goes_live(status) {
        not_router_owned(slug)?;
        let probe = SlugProbe {
            id: 0,
            group: group.map_or(0, |g| g.0),
            kind: kind.as_str(),
            slug,
        };
        refuse_slug_clash(ctx, probe).await?;
    }
    Ok(lang)
}

/// An updated post's language ([`LangRule::for_update`]), and while off the checks that it does
/// not go live at a router-owned slug or at another listed post's `/<slug>`. Reads the settings only when the update can
/// change either: a new language, going live, or a live post's slug or kind; a body edit reads
/// nothing more.
async fn update_lang(
    ctx: &Ctx,
    input: &Input,
    old: &Post,
    status: PostStatus,
    kind: PostKind,
    slug: &str,
) -> Result<String> {
    let lang_moves = input.str("lang").is_some_and(|l| l != old.lang);
    let moves = goes_live(status)
        && (!goes_live(old.status) || slug != old.slug || lang_moves || kind != old.kind);
    if !(lang_moves || moves) {
        return Ok(old.lang.clone());
    }
    let rule = lang_rule(ctx).await?;
    let lang = LangRule::for_update(input.str("lang"), &old.lang);
    if rule.off && moves {
        // Off serves a stored post of any language at `/<slug>` (a new one is in the main
        // language, where `not_reserved` already refuses these). Every live one, not only its
        // group's listed one: a sibling taken down later makes it the listed one.
        not_router_owned(slug)?;
        // A kind change takes the whole group along, so none of its versions is a clash.
        let probe = SlugProbe {
            id: old.id.0,
            group: old.translation_group.0,
            kind: if kind == old.kind {
                kind.as_str()
            } else {
                ANY_KIND
            },
            slug,
        };
        refuse_slug_clash(ctx, probe).await?;
    }
    Ok(lang)
}

/// `POST /api/v1/posts`: 201 with the saved post and the renderer's warnings. With a
/// `client_id` this user already created a post with, the same 201 with that post as stored
/// now, whatever the body says, and nothing written or logged: the client retried a create
/// whose answer it lost, and may have edited the text since (its next PATCH sends that).
pub async fn create(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let user = p.require(Permission::WritePost)?;
    let status = status(input)?.unwrap_or(PostStatus::Draft);
    if status != PostStatus::Draft {
        p.require(Permission::PublishPost)?;
    }
    let client_id = input.str("client_id");
    if let Some(k) = client_id {
        if !valid_client_id(k) {
            return Err(invalid("client_id", "1-64 of A-Z, a-z, 0-9, - and _"));
        }
        if let Some(id) = ctx.store.find_client_post(user.id, k).await? {
            return replay(ctx, id, input.str("title")).await;
        }
    }
    let c = common(input)?;
    if let Some(s) = input.str("slug") {
        slug(s)?;
    }
    let at = published_at(
        status,
        input.int_or_null("published_at").or(None),
        ctx.now,
        true,
    )?;
    let (post_kind, translation_group) = kind_and_group(ctx, input).await?;
    let markdown = input.str("markdown").unwrap_or_default().to_owned();
    let r = render(&markdown);
    let text = post_body::plain_text(&r.html);
    let written = c.excerpt.filter(|e| !e.is_empty());
    let excerpt_auto = Some(written.is_none());
    let excerpt = written.unwrap_or_else(|| r.excerpt.clone());
    let post_slug = input.str("slug").unwrap_or_default();
    let post_lang = create_lang(ctx, input, status, post_kind, translation_group).await?;
    let new = SavePost {
        id: None,
        expected_version: None,
        translation_group,
        kind: post_kind,
        lang: post_lang.clone(),
        slug: post_slug.to_owned(),
        status,
        published_at: at,
        author_id: user.id,
        title: c.title.unwrap_or_default(),
        markdown,
        toc_json: post_body::toc_json(&r.toc),
        excerpt,
        excerpt_auto,
        word_count: post_body::word_count(&text),
        reading_minutes: i64::from(r.reading_minutes),
        pinned: input.bool("pinned").unwrap_or(false),
        comments_enabled: input.bool("comments_enabled").unwrap_or(false),
        cover_media_id: c.cover.or(None).map(MediaId),
        series_id: c.series.or(None).map(SeriesId),
        series_position: c.series_position.or(None),
        word_goal: c.word_goal.or(None),
        tag_ids: c.tags.unwrap_or_default(),
        media_ids: post_body::media_ids(&r.html)
            .into_iter()
            .map(MediaId)
            .collect(),
        search_text: text,
        html: r.html.clone(),
        revision: Some(NewRevision {
            author_id: Some(user.id),
            created_at: ctx.now,
        }),
        client_id: client_id.map(str::to_owned),
        now: ctx.now,
    };
    let saved = match save(ctx, new.clone(), None).await {
        // The group changed kind after it was read above (#911): read again, once.
        Err(e) if e.code == ErrorCode::Conflict && e.field.as_deref() == Some("translation_of") => {
            let (kind, translation_group) = kind_and_group(ctx, input).await?;
            let again = SavePost {
                kind,
                translation_group,
                ..new
            };
            save(ctx, again, None).await?
        }
        r => r?,
    };
    // Not inserted by this request: it lost a race to a create with the same client id, and
    // the store returned the winner.
    if !saved.wrote {
        return replay(ctx, saved.id, input.str("title")).await;
    }
    let (post, names) = ctx.store.get_post_with_tag_names(saved.id).await?;
    log(ctx, p, "post.create", &post).await;
    answer(ctx, p, 201, (&post, &names), &post_body::warning_codes(&r)).await
}

/// The answer to a repeated `client_id`: the post as the first create's 201 would show it
/// now, its warnings from its stored Markdown. `title`: the request's, to spot a client that
/// reused an id for another post (it gets the old post back, never a new one).
async fn replay(ctx: &Ctx, id: PostId, title: Option<&str>) -> Result<Reply> {
    let (post, names) = ctx.store.get_post_with_tag_names(id).await?;
    if title.is_some_and(|t| t != post.title) {
        worker::console_warn!(
            "[{}] POST post: client_id repeated with another title; answering post {} \
             (version {}) as stored. A client reusing an id for a new post gets this one back",
            ctx.request_id.as_str(),
            id.0,
            post.version
        );
    } else {
        worker::console_log!(
            "[{}] POST post: client_id repeated, answering post {} (version {})",
            ctx.request_id.as_str(),
            id.0,
            post.version
        );
    }
    let r = render(&post.markdown);
    Ok(answer_again(ctx, 201, (&post, &names), &post_body::warning_codes(&r)).await)
}

/// Reads and tries of a trash or restore racing other writes to the same post.
const MOVE_TRIES: u32 = 3;

/// `POST /api/v1/posts/<id>/trash` and `.../restore`: the post afterwards.
pub async fn trash(ctx: &Ctx, p: &Principal, input: &Input, to_trash: bool) -> Result<Reply> {
    let mut post = owned_or_any(ctx, p, input).await?;
    // The move is made from the version read, with the event built from it; a post changed
    // in between is read again (it may have been published or unpublished meanwhile).
    for attempt in 1..=MOVE_TRIES {
        // Each read is checked: a post read again may have been trashed from another status.
        if !to_trash {
            check_restore(ctx, &post).await?;
        }
        let after = if to_trash {
            PostStatus::Trashed
        } else {
            post.trashed_from.unwrap_or(PostStatus::Draft)
        };
        let before = PostInfo::from_post(&post, String::new());
        let deliveries = webhooks::post_write_deliveries(
            &ctx.store,
            Some(before.clone()),
            Some(PostInfo {
                status: after,
                updated_at: ctx.now,
                ..before
            }),
            false,
            ctx.now,
        )
        .await?;
        // Back to a live status, the write checks the address again (issue #304).
        let probe = (!to_trash && goes_live(after)).then(|| SlugProbe {
            id: post.id.0,
            group: post.translation_group.0,
            kind: post.kind.as_str(),
            slug: &post.slug,
        });
        let moved = if to_trash {
            ctx.store
                .trash_post_queued(post.id, ctx.now, Some(post.version), &deliveries)
                .await
        } else {
            ctx.store
                .restore_post_queued(post.id, ctx.now, Some(post.version), &deliveries, probe)
                .await
        };
        match moved {
            Ok(()) => break,
            Err(e) if e.code == ErrorCode::Conflict && attempt < MOVE_TRIES => {
                // Checked again: the post may have been given to another author meanwhile.
                post = owned_or_any(ctx, p, input).await?;
            }
            Err(e) => return Err(e),
        }
    }
    let (post, names) = ctx.store.get_post_with_tag_names(post.id).await?;
    let action = if to_trash {
        "post.trash"
    } else {
        "post.restore"
    };
    log(ctx, p, action, &post).await;
    Ok(answer_again(ctx, 200, (&post, &names), &[]).await)
}

/// `DELETE /api/v1/posts/<id>`: permanent, only from the trash.
pub async fn delete(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let post = owned_or_any(ctx, p, input).await?;
    if post.status != PostStatus::Trashed {
        return Err(invalid("status", "only a trashed post can be deleted"));
    }
    ctx.store.delete_post(post.id).await?;
    log(ctx, p, "post.delete", &post).await;
    Ok(Reply::empty())
}

#[cfg(test)]
mod tests {
    use super::{
        LangRule, body_for_update, decode_cursor, encode_cursor, goes_live, lang, not_router_owned,
        post_json_with, published_at, render, slug, unsized_shown,
    };
    use plumblog_model::ErrorCode;
    use plumblog_model::PostId;
    use plumblog_store::memory::MemoryStore;
    use plumblog_store::{MediaStore, NewMedia, Post, PostKind};
    use plumblog_store::{PostCursor, PostOrder, PostStatus};

    #[test]
    fn cursors_round_trip_and_refuse_others() {
        for (o, key) in [
            (PostOrder::UpdatedDesc, Some(5)),
            (PostOrder::PublishedDesc, Some(-1)),
            (PostOrder::SeriesAsc, None),
        ] {
            let c = PostCursor { key, id: PostId(9) };
            assert_eq!(decode_cursor(o, &encode_cursor(o, c)).unwrap(), c);
        }
        let upd = encode_cursor(
            PostOrder::UpdatedDesc,
            PostCursor {
                key: Some(1),
                id: PostId(2),
            },
        );
        let e = decode_cursor(PostOrder::PublishedDesc, &upd).unwrap_err();
        assert_eq!(e.field.as_deref(), Some("cursor"));
        for bad in ["", "!!", "dXBkYXRlZA", "dXBkYXRlZC4tLjE"] {
            assert!(decode_cursor(PostOrder::UpdatedDesc, bad).is_err(), "{bad}");
        }
    }

    fn rule(off: bool) -> LangRule {
        LangRule {
            off,
            main: "en".to_owned(),
        }
    }

    /// Any language is allowed while off, as under `by_lang`: without `lang` a new post takes
    /// the main one, an update keeps the stored one.
    #[test]
    fn lang_is_free_while_off() {
        for off in [true, false] {
            let r = rule(off);
            assert_eq!(r.for_create(None), "en");
            assert_eq!(r.for_create(Some("vi")), "vi");
            assert_eq!(LangRule::for_update(None, "vi"), "vi");
            assert_eq!(LangRule::for_update(Some("fr"), "vi"), "fr");
        }
    }

    /// While off a live post of any language is at `/<slug>`: every router-owned word is
    /// refused, not only `search`.
    #[test]
    fn router_owned_slugs_are_refused() {
        for s in ["tag", "series", "page", "search", "admin", "api"] {
            let e = not_router_owned(s).unwrap_err();
            assert_eq!(
                (e.code, e.field.as_deref()),
                (ErrorCode::InvalidInput, Some("slug"))
            );
        }
        assert!(not_router_owned("tags").is_ok());
    }

    #[test]
    fn scheduled_and_published_go_live() {
        assert!(goes_live(PostStatus::Published) && goes_live(PostStatus::Scheduled));
        assert!(!goes_live(PostStatus::Draft) && !goes_live(PostStatus::Trashed));
    }

    #[test]
    fn field_rules() {
        assert!(slug("2026-11-hello").is_ok());
        assert!(slug("Hello").is_err());
        for ok in [
            "\u{65e5}\u{672c}\u{8a9e}",
            "\u{43f}\u{440}\u{438}\u{432}\u{435}\u{442}-\u{43c}\u{438}\u{440}",
            "\u{928}\u{92e}\u{938}\u{94d}\u{924}\u{947}",
            &"\u{8a9e}".repeat(100),
        ] {
            assert!(slug(ok).is_ok(), "{ok:?}");
        }
        for bad in ["a--b", "e\u{301}", "\u{1f389}", &"a".repeat(101)] {
            assert!(slug(bad).is_err(), "{bad:?}");
        }
        for ok in ["en", "vi", "pt-br", "zh-hant"] {
            assert!(lang(ok).is_ok(), "{ok}");
        }
        for bad in ["", "e", "EN", "en-", "en_us", "english"] {
            assert!(lang(bad).is_err(), "{bad}");
        }
        assert_eq!(
            published_at(PostStatus::Published, None, 7, true).unwrap(),
            Some(7)
        );
        // Published in the future is refused with its own code, not silently scheduled.
        let early = published_at(PostStatus::Published, Some(9), 7, true).unwrap_err();
        assert_eq!(early.code, ErrorCode::PostPublishedInFuture);
        assert_eq!(early.field.as_deref(), Some("published_at"));
        assert_eq!(
            published_at(PostStatus::Published, Some(7), 7, true).unwrap(),
            Some(7)
        );
        assert!(published_at(PostStatus::Scheduled, Some(5), 7, true).is_err());
        assert_eq!(
            published_at(PostStatus::Scheduled, Some(5), 7, false).unwrap(),
            Some(5)
        );
        assert!(published_at(PostStatus::Draft, Some(5), 7, true).is_err());
        assert_eq!(
            published_at(PostStatus::Draft, Some(5), 7, false).unwrap(),
            None
        );
    }

    fn post_with(status: PostStatus, html: &str, cover: Option<i64>) -> Post {
        Post {
            id: PostId(1),
            kind: PostKind::Post,
            translation_group: PostId(1),
            lang: "en".to_owned(),
            slug: "p".to_owned(),
            status,
            trashed_from: None,
            published_at: None,
            author_id: plumblog_model::UserId(1),
            title: "P".to_owned(),
            markdown: String::new(),
            html: html.to_owned(),
            toc_json: "[]".to_owned(),
            excerpt: String::new(),
            excerpt_auto: Some(true),
            word_count: 0,
            reading_minutes: 0,
            pinned: false,
            comments_enabled: true,
            cover_media_id: cover.map(plumblog_model::MediaId),
            series_id: None,
            series_position: None,
            word_goal: None,
            created_at: 1,
            updated_at: 1,
            version: 1,
            tag_ids: Vec::new(),
        }
    }

    /// A stored post whose excerpt is `excerpt` and whose flag is `auto`.
    fn with_excerpt(markdown: &str, excerpt: &str, auto: Option<bool>) -> Post {
        let mut p = post_with(PostStatus::Draft, "<p>old</p>", None);
        p.markdown = markdown.to_owned();
        p.excerpt = excerpt.to_owned();
        p.excerpt_auto = auto;
        p
    }

    fn excerpt_after(
        old: &Post,
        md: Option<&str>,
        excerpt: Option<&str>,
    ) -> (String, Option<bool>) {
        let b = body_for_update(old, md, excerpt);
        (b.excerpt, b.excerpt_auto)
    }

    #[test]
    fn update_keeps_a_written_excerpt_and_lets_an_automatic_one_follow() {
        let auto_old = render("Old body.").excerpt;
        let written = with_excerpt("Old body.", "Mine.", Some(false));
        let auto = with_excerpt("Old body.", &auto_old, Some(true));
        let new = Some("New body.");
        let w = |s: &str| (s.to_owned(), Some(false));
        let a = |s: &str| (s.to_owned(), Some(true));

        // Markdown only (the admin's autosave): written survives, automatic follows.
        assert_eq!(excerpt_after(&written, new, None), w("Mine."));
        assert_eq!(excerpt_after(&auto, new, None), a("New body."));
        // "" is automatic, from the new body or else the stored one.
        assert_eq!(excerpt_after(&written, new, Some("")), a("New body."));
        assert_eq!(excerpt_after(&written, None, Some("")), a("Old body."));
        // Text is written, whatever the post had.
        assert_eq!(excerpt_after(&auto, new, Some("X.")), w("X."));
        assert_eq!(excerpt_after(&auto, None, Some("X.")), w("X."));
        // Neither given: nothing about the excerpt changes.
        assert_eq!(excerpt_after(&written, None, None), w("Mine."));
        assert_eq!(excerpt_after(&auto, None, None), a(&auto_old));
    }

    #[test]
    fn an_undecided_row_is_decided_against_its_stored_markdown() {
        let auto_old = render("Old body.").excerpt;
        let was_auto = with_excerpt("Old body.", &auto_old, None);
        let was_written = with_excerpt("Old body.", "Mine.", None);
        // A new body: decided and written back (self-heal).
        assert_eq!(
            excerpt_after(&was_auto, Some("New body."), None),
            ("New body.".to_owned(), Some(true))
        );
        assert_eq!(
            excerpt_after(&was_written, Some("New body."), None),
            ("Mine.".to_owned(), Some(false))
        );
        // The same body again: decided from the one render.
        assert_eq!(
            excerpt_after(&was_written, Some("Old body."), None),
            ("Mine.".to_owned(), Some(false))
        );
        assert_eq!(
            excerpt_after(&was_auto, Some("Old body."), None),
            (auto_old.clone(), Some(true))
        );
        // Nothing about the excerpt changes: stays undecided, no render spent.
        assert_eq!(
            excerpt_after(&was_written, None, None),
            ("Mine.".to_owned(), None)
        );
        // An explicit excerpt decides it without looking at the old one.
        assert_eq!(
            excerpt_after(&was_written, None, Some("")),
            (auto_old, Some(true))
        );
    }

    #[test]
    fn json_reads_an_undecided_excerpt_as_written() {
        for (stored, shown) in [(Some(true), true), (Some(false), false), (None, false)] {
            let p = with_excerpt("x", "x", stored);
            let fields = super::summary_fields(&plumblog_store::PostSummary::from(&p));
            let got = fields
                .iter()
                .find(|(k, _)| *k == "excerpt_auto")
                .map(|(_, v)| v);
            assert!(
                matches!(got, Some(super::Out::Bool(b)) if *b == shown),
                "{stored:?}"
            );
        }
    }

    fn png(id: i64, alt: &str) -> String {
        format!(r#"<img src="/media/{id}/x.png" alt="{alt}">"#)
    }

    fn new_media(key: &str) -> NewMedia {
        NewMedia {
            r2_key: key.to_owned(),
            mime: "image/png".to_owned(),
            bytes: 1,
            width: 1000,
            height: 700,
            alt: String::new(),
            variants_json: "[]".to_owned(),
            uploaded_by: None,
            created_at: 1,
            sha256: None,
            stripped: false,
        }
    }

    fn run<F: std::future::Future>(f: F) -> F::Output {
        use std::task::{Context, Poll, Waker};
        match std::pin::pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(v) => v,
            Poll::Pending => panic!("memory store future was pending"),
        }
    }

    /// The one rule behind a fresh save, its replays, the stale-but-equal answer and GET: a
    /// live post's body and cover media without sizes; drafts and trash are never checked.
    #[test]
    fn a_live_posts_unsized_media_are_found_for_every_answer() {
        let db = MemoryStore::default();
        let a = run(db.create_media(new_media("a.png"))).unwrap().0;
        let b = run(db.create_media(new_media("b.png"))).unwrap().0;
        let html = format!("{}{}", png(a, ""), png(a, "again"));
        for (status, want) in [
            (PostStatus::Published, vec![a, b]),
            (PostStatus::Scheduled, vec![a, b]),
            (PostStatus::Draft, vec![]),
            (PostStatus::Trashed, vec![]),
        ] {
            let post = post_with(status, &html, Some(b));
            assert_eq!(run(unsized_shown(&db, &post)).unwrap(), want, "{status:?}");
        }
        let none = post_with(PostStatus::Published, "<p>text</p>", None);
        assert!(run(unsized_shown(&db, &none)).unwrap().is_empty());
    }

    /// An answer that names the notice is the same JSON on every path; none means `[]`.
    #[test]
    fn notices_are_in_the_json_when_there_are_any() {
        let post = post_with(PostStatus::Published, "", None);
        assert!(post_json_with(&post, &[], &[], &[]).contains(r#""notices":[]"#));
        assert!(
            post_json_with(&post, &[], &[], &[3, 5])
                .contains(r#""notices":[{"code":"media.missing_sizes","ids":[3,5]}]"#)
        );
    }
}
