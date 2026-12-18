//! The JSON a post answers with, and the media sizes it checks on the way out.

use super::{
    Ctx, EventKind, MediaStore, Out, Post, PostStatus, PostSummary, Principal, Reply, Result,
    media, object, post_body, quote, sizes,
};

pub(super) fn ids_json(ids: impl Iterator<Item = i64>) -> Out {
    Out::Raw(format!(
        "[{}]",
        ids.map(|i| i.to_string()).collect::<Vec<_>>().join(",")
    ))
}

pub(super) fn opt_int(v: Option<i64>) -> Out {
    v.map_or(Out::Null, Out::Int)
}

pub(super) fn summary_fields(p: &PostSummary) -> Vec<(&'static str, Out)> {
    vec![
        ("id", Out::Int(p.id.0)),
        ("kind", Out::Str(p.kind.as_str().to_owned())),
        ("translation_group", Out::Int(p.translation_group.0)),
        ("lang", Out::Str(p.lang.clone())),
        ("slug", Out::Str(p.slug.clone())),
        ("status", Out::Str(p.status.as_str().to_owned())),
        (
            "trashed_from",
            p.trashed_from
                .map_or(Out::Null, |s| Out::Str(s.as_str().to_owned())),
        ),
        ("published_at", opt_int(p.published_at)),
        ("author_id", Out::Int(p.author_id.0)),
        ("title", Out::Str(p.title.clone())),
        ("excerpt", Out::Str(p.excerpt.clone())),
        // Unknown (a row not yet decided) reads as written: the admin then shows the text as
        // the author's, never as a placeholder it may replace.
        ("excerpt_auto", Out::Bool(p.excerpt_auto.unwrap_or(false))),
        ("word_count", Out::Int(p.word_count)),
        ("reading_minutes", Out::Int(p.reading_minutes)),
        ("pinned", Out::Bool(p.pinned)),
        ("comments_enabled", Out::Bool(p.comments_enabled)),
        ("cover_media_id", opt_int(p.cover_media_id.map(|m| m.0))),
        ("series_id", opt_int(p.series_id.map(|s| s.0))),
        ("series_position", opt_int(p.series_position)),
        ("created_at", Out::Int(p.created_at)),
        ("updated_at", Out::Int(p.updated_at)),
        ("version", Out::Int(p.version)),
        ("tags", ids_json(p.tag_ids.iter().map(|t| t.0))),
    ]
}

/// A whole post: the summary plus its tag names (in `tags` order, so the editor draws its chips
/// at once), Markdown, HTML and the media its body uses, with the ids of shown media that lack
/// sizes (the `notices` list).
pub(super) fn post_json_with(
    p: &Post,
    tag_names: &[String],
    warnings: &[&str],
    unsized_media: &[i64],
) -> String {
    object(&post_fields(p, tag_names, warnings, unsized_media))
}

/// The fields of [`post_json_with`], for a reader that adds its own.
pub(super) fn post_fields(
    p: &Post,
    tag_names: &[String],
    warnings: &[&str],
    unsized_media: &[i64],
) -> Vec<(&'static str, Out)> {
    let mut out = summary_fields(&PostSummary::from(p));
    out.push((
        "tag_names",
        Out::Raw(format!(
            "[{}]",
            tag_names
                .iter()
                .map(|n| quote(n))
                .collect::<Vec<_>>()
                .join(",")
        )),
    ));
    out.push(("word_goal", opt_int(p.word_goal)));
    out.push(("markdown", Out::Str(p.markdown.clone())));
    out.push(("html", Out::Str(p.html.clone())));
    out.push((
        "media_ids",
        ids_json(post_body::media_ids(&p.html).into_iter()),
    ));
    out.push((
        "warnings",
        Out::Raw(format!(
            "[{}]",
            warnings
                .iter()
                .map(|w| quote(w))
                .collect::<Vec<_>>()
                .join(",")
        )),
    ));
    let notices = if unsized_media.is_empty() {
        String::new()
    } else {
        format!(
            "{{\"code\":{},\"ids\":[{}]}}",
            quote(sizes::NOTICE_MISSING_SIZES),
            unsized_media
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    out.push(("notices", Out::Raw(format!("[{notices}]"))));
    out
}

/// The answer to a save: the post, its render warnings and its notices; a real write logs
/// the notice too (`log_missing_sizes`).
pub(super) async fn answer(
    ctx: &Ctx,
    p: &Principal,
    status: u16,
    (post, tag_names): (&Post, &[String]),
    warnings: &[&str],
) -> Result<Reply> {
    answer_with(ctx, p, status, (post, tag_names), warnings, None).await
}

/// [`answer`] for an update that changed the post's kind: `translations_changed` says how many
/// other versions of its group changed with it (#911).
pub(super) async fn answer_with(
    ctx: &Ctx,
    p: &Principal,
    status: u16,
    (post, tag_names): (&Post, &[String]),
    warnings: &[&str],
    translations_changed: Option<usize>,
) -> Result<Reply> {
    let unsized_media = missing_sizes(ctx, post).await;
    if !unsized_media.is_empty() {
        log_missing_sizes(ctx, p, post, &unsized_media).await;
    }
    let mut fields = post_fields(post, tag_names, warnings, &unsized_media);
    if let Some(n) = translations_changed {
        fields.push((
            "translations_changed",
            Out::Int(i64::try_from(n).unwrap_or(i64::MAX)),
        ));
    }
    Ok(Reply::json(status, object(&fields)))
}

/// The answer to a read or a replay of a save: the post with its notices computed again, never
/// logged (the real write did that).
pub(super) async fn answer_again(
    ctx: &Ctx,
    status: u16,
    (post, tag_names): (&Post, &[String]),
    warnings: &[&str],
) -> Reply {
    let unsized_media = missing_sizes(ctx, post).await;
    Reply::json(
        status,
        post_json_with(post, tag_names, warnings, &unsized_media),
    )
}

/// The media a reader sees on a saved post: its body images and its cover, ascending.
pub(super) fn shown_media(p: &Post) -> Vec<i64> {
    let mut ids = post_body::media_ids(&p.html);
    ids.extend(p.cover_media_id.map(|m| m.0));
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Ids of media a live (published or scheduled) post shows that lack sizes: readers would get
/// the heavy original. One read, only for a live post with media; none otherwise. Pure: the
/// caller decides whether to log. A failed read is logged and means no notice.
pub(super) async fn missing_sizes(ctx: &Ctx, post: &Post) -> Vec<i64> {
    match unsized_shown(&ctx.store, post).await {
        Ok(ids) => ids,
        Err(e) => {
            worker::console_error!(
                "[{}] post {}: could not check media sizes: {e}",
                ctx.request_id.as_str(),
                post.id.0
            );
            Vec::new()
        }
    }
}

/// [`missing_sizes`] over any store.
pub(super) async fn unsized_shown<S: MediaStore>(store: &S, post: &Post) -> Result<Vec<i64>> {
    if !matches!(post.status, PostStatus::Published | PostStatus::Scheduled) {
        return Ok(Vec::new());
    }
    media::missing_sizes_of(store, &shown_media(post)).await
}

/// One `media.missing_sizes` log line, written by the save that stored the post.
pub(super) async fn log_missing_sizes(ctx: &Ctx, p: &Principal, post: &Post, ids: &[i64]) {
    ctx.syslog(
        p.event(ctx, EventKind::MediaMissingSizes)
            .subject(&post.title)
            .field("post", &post.id.0.to_string())
            .field(
                "ids",
                &ids.iter().map(i64::to_string).collect::<Vec<_>>().join(","),
            ),
    )
    .await;
}
