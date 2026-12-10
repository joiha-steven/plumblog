//! Listing and reading posts: cursors, `list`, `get`.

use super::{
    Ctx, Input, MAX_POST_SEARCH, Out, Post, PostCursor, PostId, PostOrder, PostQuery, PostStatus,
    PostStore, Reply, Result, SeriesId, TagId, UserId, base64url, invalid, kind, lang,
    missing_sizes, object, positive, post_fields, render, stored_is_auto, summary_fields,
};

pub(super) fn order_code(o: PostOrder) -> &'static str {
    match o {
        PostOrder::PublishedDesc => "published",
        PostOrder::UpdatedDesc => "updated",
        PostOrder::SeriesAsc => "series",
    }
}

/// Opaque to clients: base64url of `<order>.<key or ->.<id>`.
pub(super) fn encode_cursor(order: PostOrder, c: PostCursor) -> String {
    let key = c.key.map_or_else(|| "-".to_owned(), |k| k.to_string());
    base64url::encode(format!("{}.{key}.{}", order_code(order), c.id.0).as_bytes())
}

pub(super) fn decode_cursor(order: PostOrder, text: &str) -> Result<PostCursor> {
    let bad = || invalid("cursor", "not a cursor of this listing");
    let raw = base64url::decode(text).ok_or_else(bad)?;
    let raw = String::from_utf8(raw).map_err(|_| bad())?;
    let mut parts = raw.split('.');
    let (Some(o), Some(k), Some(id), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(bad());
    };
    if o != order_code(order) {
        return Err(bad());
    }
    let key = if k == "-" {
        None
    } else {
        Some(k.parse::<i64>().map_err(|_| bad())?)
    };
    let id: i64 = id.parse().map_err(|_| bad())?;
    if id <= 0 || (key.is_none() && order != PostOrder::SeriesAsc) {
        return Err(bad());
    }
    Ok(PostCursor {
        key,
        id: PostId(id),
    })
}

/// `GET /api/v1/posts`: one page, any status (drafts and trash included: every caller here
/// is signed in), keyset-paged. `next_cursor` is `null` on the last page.
///
/// `counts` (posts per status, each stopping at `cap`, for the admin's sidebar and filter
/// pills) is sent on the first page only
/// (no `cursor`), `null` after. It follows `kind` and `lang` like the list, and nothing
/// else: `status`, `tag`, `series`, `author` and `q` do not narrow it, because the pills show
/// every status. It needs no filter of its own: the list already shows every status to any
/// caller this route admits.
pub async fn list(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let order = match input.str("order").unwrap_or("updated") {
        "updated" => PostOrder::UpdatedDesc,
        "published" => PostOrder::PublishedDesc,
        "series" => PostOrder::SeriesAsc,
        _ => return Err(invalid("order", "updated, published or series")),
    };
    let limit = input.limit()?;
    // One more row than asked says whether another page exists without an empty last page.
    let mut q = PostQuery::new(order, limit + 1);
    // One row per translation group (the trash one per version): `langs` names the rest.
    q.groups = true;
    q.kind = kind(input)?;
    q.status = input
        .str("status")
        .map(|s| PostStatus::parse(s).ok_or_else(|| invalid("status", "a post status")))
        .transpose()?;
    if let Some(l) = input.str("lang") {
        lang(l)?;
        q.lang = Some(l.to_owned());
    }
    q.tag = positive("tag", input.int("tag"))?.map(TagId);
    q.series = positive("series", input.int("series"))?.map(SeriesId);
    q.author = positive("author", input.int("author"))?.map(UserId);
    if let Some(t) = input.str("q") {
        let t = t.trim();
        if !(1..=MAX_POST_SEARCH).contains(&t.chars().count()) {
            return Err(invalid("q", "1-100 characters"));
        }
        q.text = Some(t.to_owned());
    }
    q.after = input
        .str("cursor")
        .map(|c| decode_cursor(order, c))
        .transpose()?;
    let counts = if q.after.is_none() {
        let c = ctx
            .store
            .count_posts_by_status(q.kind, q.lang.as_deref(), true)
            .await?;
        Out::Raw(object(&[
            ("draft", Out::Int(c.draft)),
            ("scheduled", Out::Int(c.scheduled)),
            ("published", Out::Int(c.published)),
            ("trashed", Out::Int(c.trashed)),
            ("cap", Out::Int(plumblog_store::COUNT_CAP)),
        ]))
    } else {
        Out::Null
    };
    let mut rows = ctx.store.list_posts(&q).await?;
    let more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let next = match rows.last() {
        Some(last) if more => Out::Str(encode_cursor(order, order.cursor(last))),
        _ => Out::Null,
    };
    let mut groups: Vec<PostId> = rows.iter().map(|p| p.translation_group).collect();
    groups.sort_unstable();
    groups.dedup();
    let versions = ctx.store.list_group_langs(&groups).await?;
    let items: Vec<String> = rows
        .iter()
        .map(|p| {
            let mut fields = summary_fields(p);
            fields.push((
                "langs",
                Out::Raw(format!(
                    "[{}]",
                    versions
                        .iter()
                        .filter(|v| v.group == p.translation_group)
                        .map(|v| {
                            object(&[
                                ("id", Out::Int(v.id.0)),
                                ("lang", Out::Str(v.lang.clone())),
                                ("status", Out::Str(v.status.as_str().to_owned())),
                            ])
                        })
                        .collect::<Vec<_>>()
                        .join(",")
                )),
            ));
            object(&fields)
        })
        .collect();
    Ok(Reply::json(
        200,
        object(&[
            ("posts", Out::Raw(format!("[{}]", items.join(",")))),
            ("next_cursor", next),
            ("counts", counts),
        ]),
    ))
}

/// `GET /api/v1/posts/<id>`, any status. The read the editor opens a post with, so it never
/// answers an unknown `excerpt_auto`: an undecided row is decided here by the rule an update
/// uses and written back (self-heal, once per post: one render and one write).
pub async fn get(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let (mut post, names) = ctx
        .store
        .get_post_with_tag_names(PostId(input.id()))
        .await?;
    decide_on_read(ctx, &mut post).await;
    // Every version of the post's group, itself included, any status: the editor's language
    // switch and the list of what is missing. 1 query by `posts_group_lang`.
    let versions = ctx.store.list_translations(post.translation_group).await?;
    let unsized_media = missing_sizes(ctx, &post).await;
    let mut fields = post_fields(&post, &names, &[], &unsized_media);
    fields.push((
        "translations",
        Out::Raw(format!(
            "[{}]",
            versions
                .iter()
                .map(|v| {
                    object(&[
                        ("id", Out::Int(v.id.0)),
                        ("lang", Out::Str(v.lang.clone())),
                        ("title", Out::Str(v.title.clone())),
                        ("status", Out::Str(v.status.as_str().to_owned())),
                        ("slug", Out::Str(v.slug.clone())),
                    ])
                })
                .collect::<Vec<_>>()
                .join(",")
        )),
    ));
    Ok(Reply::json(200, object(&fields)))
}

/// Decides an undecided excerpt for the answer and stores it if the row is still the one read.
/// A failed or lost write is not the reader's problem: the answer holds the decision of the
/// version it carries, and the row stays undecided for the next read, update or `blog` run.
pub(super) async fn decide_on_read(ctx: &Ctx, post: &mut Post) {
    if post.excerpt_auto.is_some() {
        return;
    }
    let auto = stored_is_auto(post, || render(&post.markdown).excerpt);
    post.excerpt_auto = Some(auto);
    match ctx
        .store
        .decide_excerpt_auto(post.id, post.version, auto)
        .await
    {
        Ok(true) => worker::console_log!(
            "[{}] post {}: undecided excerpt decided on read: {}",
            ctx.request_id.as_str(),
            post.id.0,
            if auto { "automatic" } else { "written" }
        ),
        Ok(false) => {}
        Err(e) => worker::console_error!(
            "[{}] post {}: could not store the excerpt decision: {e}",
            ctx.request_id.as_str(),
            post.id.0
        ),
    }
}
