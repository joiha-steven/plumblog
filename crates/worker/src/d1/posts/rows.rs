//! Row layouts of posts and revisions: column lists and the readers that match them.

use plumblog_model::{
    Error, ErrorCode, MediaId, PostId, Result, RevisionId, SeriesId, TagId, UserId,
};
use plumblog_store::{Post, PostKind, PostStatus, PostSummary, Revision};

use super::super::tag_order::{TAG_NAMES_COL, tag_ids_col};
use super::super::{Row, storage};

/// Every `posts` column, in [`read_post`] order, with tag ids as one text column so a post
/// and its tags are one query.
pub(in crate::d1) const POST_COLS: &str = concat!(
    "p.id, p.kind, p.translation_group, p.lang, p.slug, p.status, \
     p.trashed_from, p.published_at, p.author_id, p.title, p.markdown, p.html, p.toc_json, \
     p.excerpt, p.excerpt_auto, p.word_count, p.reading_minutes, p.pinned, p.comments_enabled, \
     p.cover_media_id, p.series_id, p.series_position, p.word_goal, p.created_at, p.updated_at, \
     p.version, ",
    tag_ids_col!()
);

/// [`POST_COLS`] without the bodies: list pages never load them.
pub(in crate::d1) const SUMMARY_COLS: &str = concat!(
    "p.id, p.kind, p.translation_group, p.lang, p.slug, p.status, \
     p.trashed_from, p.published_at, p.author_id, p.title, \
     p.excerpt, p.excerpt_auto, p.word_count, p.reading_minutes, p.pinned, p.comments_enabled, \
     p.cover_media_id, p.series_id, p.series_position, p.created_at, p.updated_at, p.version, ",
    tag_ids_col!()
);

/// `get_post_with_tag_names`: [`POST_COLS`] plus the post's tags as one JSON array of
/// `{"id", "name"}` objects (`json_group_array`, JSON1 in D1). JSON, not a separator-joined
/// list: any character a stored name holds (control characters from an old dump included)
/// round-trips, so a tag name can never make a post unreadable. Pairs, not a second list, so the
/// order the aggregate picks cannot mismatch ids and names.
pub(in crate::d1) fn post_with_tag_names_sql() -> String {
    format!("SELECT {POST_COLS}, {TAG_NAMES_COL} FROM posts p WHERE p.id = ?")
}

pub(super) const REVISION_COLS: &str = "id, post_id, author_id, title, markdown, created_at";

pub(in crate::d1) fn post_not_found(id: PostId) -> Error {
    Error::new(ErrorCode::PostNotFound, format!("post {} not found", id.0))
}

/// `"3,1,2"` from `group_concat` -> the ids in the post's order (`tag_order`).
fn tag_ids(r: &mut Row) -> Result<Vec<TagId>> {
    let Some(list) = r.opt_text()? else {
        return Ok(Vec::new());
    };
    list.split(',')
        .map(|s| {
            s.parse::<i64>()
                .map(TagId)
                .map_err(|_| storage("post_tags", &format!("bad tag id list {list:?}")))
        })
        .collect()
}

/// The JSON array of [`post_with_tag_names_sql`] -> the names in `ids` order. An array that
/// does not parse, or an id with no entry, is a storage error: never a chip with a wrong name.
pub(in crate::d1) fn parse_tag_names(list: &str, ids: &[TagId]) -> Result<Vec<String>> {
    let bad = || {
        storage(
            "tags",
            &format!("bad tag name list {list:?} for ids {ids:?}"),
        )
    };
    // No tags: the aggregate over no rows is "[]"; an absent column reads as "".
    let entries: Vec<serde_json::Value> = if list.is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(list).map_err(|_| bad())?
    };
    let mut pairs = Vec::with_capacity(entries.len());
    for e in &entries {
        let id = e
            .get("id")
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(bad)?;
        let name = e
            .get("name")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(bad)?;
        pairs.push((TagId(id), name));
    }
    if pairs.len() != ids.len() {
        return Err(bad());
    }
    ids.iter()
        .map(|id| {
            pairs
                .iter()
                .find(|(t, _)| t == id)
                .map(|(_, n)| (*n).to_owned())
                .ok_or_else(bad)
        })
        .collect()
}

pub(in crate::d1) fn read_post(r: &mut Row) -> Result<Post> {
    Ok(Post {
        id: PostId(r.int()?),
        kind: r.code("post kind", PostKind::parse)?,
        translation_group: PostId(r.int()?),
        lang: r.text()?,
        slug: r.text()?,
        status: r.code("post status", PostStatus::parse)?,
        trashed_from: r.opt_code("post status", PostStatus::parse)?,
        published_at: r.opt_int()?,
        author_id: UserId(r.int()?),
        title: r.text()?,
        markdown: r.text()?,
        html: r.text()?,
        toc_json: r.text()?,
        excerpt: r.text()?,
        excerpt_auto: r.opt_flag()?,
        word_count: r.int()?,
        reading_minutes: r.int()?,
        pinned: r.flag()?,
        comments_enabled: r.flag()?,
        cover_media_id: r.opt_int()?.map(MediaId),
        series_id: r.opt_int()?.map(SeriesId),
        series_position: r.opt_int()?,
        word_goal: r.opt_int()?,
        created_at: r.int()?,
        updated_at: r.int()?,
        version: r.int()?,
        tag_ids: tag_ids(r)?,
    })
}

pub(in crate::d1) fn read_summary(r: &mut Row) -> Result<PostSummary> {
    Ok(PostSummary {
        id: PostId(r.int()?),
        kind: r.code("post kind", PostKind::parse)?,
        translation_group: PostId(r.int()?),
        lang: r.text()?,
        slug: r.text()?,
        status: r.code("post status", PostStatus::parse)?,
        trashed_from: r.opt_code("post status", PostStatus::parse)?,
        published_at: r.opt_int()?,
        author_id: UserId(r.int()?),
        title: r.text()?,
        excerpt: r.text()?,
        excerpt_auto: r.opt_flag()?,
        word_count: r.int()?,
        reading_minutes: r.int()?,
        pinned: r.flag()?,
        comments_enabled: r.flag()?,
        cover_media_id: r.opt_int()?.map(MediaId),
        series_id: r.opt_int()?.map(SeriesId),
        series_position: r.opt_int()?,
        created_at: r.int()?,
        updated_at: r.int()?,
        version: r.int()?,
        tag_ids: tag_ids(r)?,
    })
}

pub(super) fn read_revision(r: &mut Row) -> Result<Revision> {
    Ok(Revision {
        id: RevisionId(r.int()?),
        post_id: PostId(r.int()?),
        author_id: r.opt_int()?.map(UserId),
        title: r.text()?,
        markdown: r.text()?,
        created_at: r.int()?,
    })
}
