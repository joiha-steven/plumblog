//! Updating a post: the derived body, published date, goal-only saves and conflicts.

use super::{
    Ctx, Error, ErrorCode, Input, MediaId, NewRevision, Out, Permission, Post, PostId, PostKind,
    PostStatus, PostStore, Principal, Reply, Result, SavePost, SeriesId, SlugProbe, answer,
    answer_again, answer_with, common, goes_live, kind, lang_rule, log_moved, not_reserved,
    not_router_owned, object, post_body, published_at, refuse_slug_clash, render, save, slug,
    status, update_lang,
};

/// The derived body of an updated post.
pub(super) struct Body {
    pub(super) html: String,
    pub(super) toc_json: String,
    pub(super) word_count: i64,
    pub(super) reading_minutes: i64,
    pub(super) excerpt: String,
    pub(super) excerpt_auto: Option<bool>,
    pub(super) warnings: Vec<&'static str>,
}

/// Whether a stored excerpt is automatic. A row not yet decided (`None`, from before migration
/// 0017) is automatic iff it equals the automatic excerpt of its stored Markdown, the rule
/// `blog` backfills with; `auto_of_old` renders that Markdown only when it is asked for.
pub(super) fn stored_is_auto(old: &Post, auto_of_old: impl FnOnce() -> String) -> bool {
    old.excerpt_auto
        .unwrap_or_else(|| old.excerpt == auto_of_old())
}

/// A new Markdown body is rendered; without one the stored rendering stays (it may not come
/// from this renderer, e.g. imported HTML). `excerpt`: `""` is the automatic excerpt, any other
/// text a written one; absent keeps what the post has, so a written excerpt survives a new body
/// (the admin's autosave sends only the body) and an automatic one follows it.
pub(super) fn body_for_update(old: &Post, markdown: Option<&str>, excerpt: Option<&str>) -> Body {
    let Some(md) = markdown else {
        let (excerpt, excerpt_auto) = match excerpt {
            Some("") => (render(&old.markdown).excerpt, Some(true)),
            Some(e) => (e.to_owned(), Some(false)),
            // Neither the body nor the excerpt changes: an undecided row stays undecided
            // rather than spend a render on it (Workers Free allows 10 ms of CPU).
            None => (old.excerpt.clone(), old.excerpt_auto),
        };
        return Body {
            html: old.html.clone(),
            toc_json: old.toc_json.clone(),
            word_count: old.word_count,
            reading_minutes: old.reading_minutes,
            excerpt,
            excerpt_auto,
            warnings: Vec::new(),
        };
    };
    let r = render(md);
    let (excerpt, excerpt_auto) = match excerpt {
        Some("") => (r.excerpt.clone(), true),
        Some(e) => (e.to_owned(), false),
        None => {
            // An unchanged body needs no second render.
            let auto = stored_is_auto(old, || {
                if md == old.markdown {
                    r.excerpt.clone()
                } else {
                    render(&old.markdown).excerpt
                }
            });
            if auto {
                (r.excerpt.clone(), true)
            } else {
                (old.excerpt.clone(), false)
            }
        }
    };
    Body {
        toc_json: post_body::toc_json(&r.toc),
        word_count: post_body::word_count(&post_body::plain_text(&r.html)),
        reading_minutes: i64::from(r.reading_minutes),
        excerpt,
        excerpt_auto: Some(excerpt_auto),
        warnings: post_body::warning_codes(&r),
        html: r.html,
    }
}

/// [`not_reserved`] for an update that changes the address; an old post stays editable.
pub(super) async fn not_reserved_if_moved(ctx: &Ctx, input: &Input, old: &Post) -> Result<()> {
    if !(input.has("lang") || input.has("slug")) {
        return Ok(());
    }
    let lang = input.str("lang").unwrap_or(&old.lang);
    let slug = input.str("slug").unwrap_or(&old.slug);
    not_reserved(ctx, lang, slug).await
}

/// The `published_at` an update saves. Publishing a scheduled post without a date means now,
/// not its scheduled time.
pub(super) fn update_published_at(
    input: &Input,
    old: &Post,
    status: PostStatus,
    status_sent: bool,
    now: i64,
) -> Result<Option<i64>> {
    let publish_now = status == PostStatus::Published
        && old.status == PostStatus::Scheduled
        && !input.has("published_at");
    let at = input
        .int_or_null("published_at")
        .or(old.published_at.filter(|_| !publish_now));
    let checked = status_sent || input.has("published_at");
    published_at(status, at, now, checked)
}

/// `PATCH /api/v1/posts/<id>`: changes only the fields given. `expected_version` must be
/// the stored one, else 409 `store.conflict` with the current `version`, so a client never
/// overwrites changes it did not see. Another author's post needs `post.edit_any`; making
/// or keeping a post live needs `post.publish`.
pub async fn update(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let user = p.require(Permission::WritePost)?;
    let c = common(input)?;
    let id = PostId(input.id());
    let expected = input.int("expected_version").unwrap_or(0);
    let old = ctx.store.get_post(id).await?;
    if old.author_id != user.id {
        p.require(Permission::EditAnyPost)?;
    }
    if let Some(s) = input.str("slug").filter(|s| *s != old.slug) {
        slug(s)?;
    }
    let new_status = status(input)?;
    let status = new_status.unwrap_or(old.status);
    if status != PostStatus::Draft
        || matches!(old.status, PostStatus::Published | PostStatus::Scheduled)
    {
        p.require(Permission::PublishPost)?;
    }
    let at = update_published_at(input, &old, status, new_status.is_some(), ctx.now)?;
    not_reserved_if_moved(ctx, input, &old).await?;
    let post_kind = kind(input)?.unwrap_or(old.kind);
    let moved = kind_followers(ctx, &old, post_kind).await?;
    let post_slug = input.str("slug").unwrap_or(&old.slug).to_owned();
    let post_lang = update_lang(ctx, input, &old, status, post_kind, &post_slug).await?;
    let new_markdown = input.str("markdown");
    let Body {
        html,
        toc_json,
        word_count,
        reading_minutes,
        excerpt,
        excerpt_auto,
        warnings,
    } = body_for_update(&old, new_markdown, c.excerpt.as_deref());
    let title = c.title.unwrap_or_else(|| old.title.clone());
    let markdown = new_markdown.map_or_else(|| old.markdown.clone(), str::to_owned);
    let revised = title != old.title || markdown != old.markdown;
    let text = post_body::plain_text(&html);
    let save_post = SavePost {
        id: Some(id),
        expected_version: Some(expected),
        translation_group: None,
        kind: post_kind,
        lang: post_lang,
        slug: post_slug,
        status,
        published_at: at,
        author_id: old.author_id,
        title,
        markdown,
        media_ids: post_body::media_ids(&html)
            .into_iter()
            .map(MediaId)
            .collect(),
        search_text: text,
        html,
        toc_json,
        excerpt,
        excerpt_auto,
        word_count,
        reading_minutes,
        pinned: input.bool("pinned").unwrap_or(old.pinned),
        comments_enabled: input
            .bool("comments_enabled")
            .unwrap_or(old.comments_enabled),
        cover_media_id: c.cover.or(old.cover_media_id.map(|m| m.0)).map(MediaId),
        series_id: c.series.or(old.series_id.map(|s| s.0)).map(SeriesId),
        series_position: c.series_position.or(old.series_position),
        word_goal: c.word_goal.or(old.word_goal),
        tag_ids: c.tags.unwrap_or_else(|| old.tag_ids.clone()),
        revision: revised.then_some(NewRevision {
            author_id: Some(user.id),
            created_at: ctx.now,
        }),
        client_id: None,
        now: ctx.now,
    };
    if goal_only(&save_post, &old) {
        return set_goal(ctx, p, (id, expected), save_post.word_goal, &warnings).await;
    }
    match save(ctx, save_post, Some(&old)).await {
        // Stale but equal: this same update landed before and its answer was lost (or another
        // save of the same content won meanwhile); the store wrote nothing, so nothing to log.
        Ok(s) if !s.wrote => return replayed(ctx, id, expected, &warnings).await,
        Ok(_) => {}
        Err(e) if e.code == ErrorCode::Conflict => return conflict(ctx, id, expected, e).await,
        Err(e) => return Err(e),
    }
    let (post, names) = ctx.store.get_post_with_tag_names(id).await?;
    log_update(ctx, p, old.status, &post, moved.as_deref().unwrap_or(&[])).await;
    answer_with(
        ctx,
        p,
        200,
        (&post, &names),
        &warnings,
        moved.map(|m| m.len()),
    )
    .await
}

/// The answer to an update the store already holds (its first answer was lost): nothing was
/// written, so nothing is logged.
async fn replayed(ctx: &Ctx, id: PostId, expected: i64, warnings: &[&str]) -> Result<Reply> {
    worker::console_log!(
        "[{}] PATCH post {}: version {expected} is stale, but the stored post already holds \
         this update",
        ctx.request_id.as_str(),
        id.0
    );
    let (post, names) = ctx.store.get_post_with_tag_names(id).await?;
    Ok(answer_again(ctx, 200, (&post, &names), warnings).await)
}

/// The other versions of the group that a change to `kind` takes along (#911): `None`
/// when the kind stays. The store changes them in the same write as the post. No extra permission:
/// writers already hold `post.edit_any` and `post.publish`, the only roles there are.
async fn kind_followers(ctx: &Ctx, old: &Post, kind: PostKind) -> Result<Option<Vec<PostId>>> {
    if kind == old.kind {
        return Ok(None);
    }
    let others = ctx
        .store
        .list_translations(old.translation_group)
        .await?
        .into_iter()
        .filter(|t| t.id != old.id && t.kind != kind)
        .map(|t| t.id)
        .collect();
    Ok(Some(others))
}

/// The editor's autosave of a draft arrives every few seconds; a log row each (5 D1 rows) would
/// drown the log and spend the Free plan's writes. So a browser session saving its own post,
/// draft to draft, is not logged. Everything else is: going live, edits to a live post,
/// unpublishing, and any save through an API token or MCP or by another user, so an agent
/// changing someone's draft leaves a trace (issue #251), and a kind change that took
/// translations along (`moved`): those are other posts, maybe live ones.
pub(super) async fn log_update(
    ctx: &Ctx,
    p: &Principal,
    was: PostStatus,
    post: &Post,
    moved: &[PostId],
) {
    let own_session_draft = matches!(p, Principal::Session { user, .. } if user.id == post.author_id)
        && was == PostStatus::Draft
        && post.status == PostStatus::Draft;
    if !own_session_draft || !moved.is_empty() {
        log_moved(ctx, p, "post.update", post, moved).await;
    }
}

/// True when an update changes only the word goal.
pub(super) fn goal_only(save_post: &SavePost, old: &Post) -> bool {
    save_post.word_goal != old.word_goal
        && SavePost {
            word_goal: old.word_goal,
            ..save_post.clone()
        }
        .matches(old)
}

/// Sets only the goal: one row by id, so the post keeps its `updated_at` (readers see no edit)
/// and the listing, search index and media rows are not rewritten.
pub(super) async fn set_goal(
    ctx: &Ctx,
    p: &Principal,
    (id, expected): (PostId, i64),
    goal: Option<i64>,
    warnings: &[&str],
) -> Result<Reply> {
    match ctx.store.set_word_goal(id, expected, goal).await {
        Ok(()) => {}
        Err(e) if e.code == ErrorCode::Conflict => return conflict(ctx, id, expected, e).await,
        Err(e) => return Err(e),
    }
    let (post, names) = ctx.store.get_post_with_tag_names(id).await?;
    // A goal change keeps the status: the post was what it is now.
    log_update(ctx, p, post.status, &post, &[]).await;
    answer(ctx, p, 200, (&post, &names), warnings).await
}

/// A refused update: a stale version (another save won, maybe at the same moment) is a 409
/// with the version to merge against; otherwise the slug or lang is taken (`e`).
pub(super) async fn conflict(ctx: &Ctx, id: PostId, expected: i64, e: Error) -> Result<Reply> {
    let current = ctx.store.get_post(id).await?;
    if current.version == expected {
        return Err(e);
    }
    worker::console_warn!(
        "[{}] PATCH post {}: version {expected} is stale, stored {}",
        ctx.request_id.as_str(),
        id.0,
        current.version
    );
    Ok(Reply::json(
        409,
        object(&[
            ("error", Out::Str(ErrorCode::Conflict.as_str().to_owned())),
            ("field", Out::Str("expected_version".to_owned())),
            ("version", Out::Int(current.version)),
        ]),
    ))
}

/// The post a trash, restore or delete acts on; another author's needs `post.delete_any`.
pub(super) async fn owned_or_any(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Post> {
    let user = p.require(Permission::WritePost)?;
    let post = ctx.store.get_post(PostId(input.id())).await?;
    if post.author_id != user.id {
        p.require(Permission::DeleteAnyPost)?;
    }
    Ok(post)
}

/// While off, restoring a post to a live status (published or scheduled) is a save like going
/// live: the same router-owned (400) and clash (409) refusals, the post staying in the trash.
pub(super) async fn check_restore(ctx: &Ctx, post: &Post) -> Result<()> {
    let after = post.trashed_from.unwrap_or(PostStatus::Draft);
    if !goes_live(after) || !lang_rule(ctx).await?.off {
        return Ok(());
    }
    not_router_owned(&post.slug)?;
    let probe = SlugProbe {
        id: post.id.0,
        group: post.translation_group.0,
        kind: post.kind.as_str(),
        slug: &post.slug,
    };
    refuse_slug_clash(ctx, probe).await
}
