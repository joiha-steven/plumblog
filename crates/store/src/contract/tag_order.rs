//! A post's tags keep the writer's order (migration 0042): the first is its primary section.
//! Every read gives that order; a reorder is a change; merging and deleting a tag keep the rest
//! in place.

use plumblog_model::{PostId, TagId};

use super::kit::{
    Check, Got, eq, ok, post, save, site_languages, that, update, user, version, version_is,
};
use crate::{PostOrder, PostQuery, PostStatus, ReaderFilter, Store};

async fn tag<S: Store>(db: &S, slug: &str) -> Got<TagId> {
    ok("ensure_tag", db.ensure_tag(slug, slug).await)
}

async fn tags_of<S: Store>(db: &S, id: PostId) -> Got<Vec<TagId>> {
    Ok(ok("get_post", db.get_post(id).await)?.tag_ids)
}

/// The slugs every reader read gives for `id` (post page, listing row), and the editor's names.
async fn every_read<S: Store>(db: &S, id: PostId, slug: &str) -> Got<Vec<Vec<String>>> {
    let reader = ok("reader_post", db.reader_post("vi", slug).await)?
        .ok_or_else(|| format!("reader_post {slug}: none"))?;
    let page = ok(
        "reader_posts",
        db.reader_posts(ReaderFilter::Home("vi"), 0, 10).await,
    )?;
    let row = page
        .rows
        .into_iter()
        .find(|r| r.post.id == id)
        .ok_or_else(|| format!("{slug}: not on the home page"))?;
    let (_, names) = ok(
        "get_post_with_tag_names",
        db.get_post_with_tag_names(id).await,
    )?;
    let slugs = |t: Vec<crate::ReaderTag>| t.into_iter().map(|t| t.slug).collect();
    Ok(vec![slugs(reader.tags), slugs(row.tags), names])
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

/// Create and update keep the given order (not the id order), a repeat keeps its first place,
/// and the summary list agrees with the post.
pub async fn tag_order_kept_on_save<S: Store>(db: &S) -> Check {
    site_languages(db).await?;
    let author = user(db, "alice").await?;
    let (ta, tb, tc) = (
        tag(db, "a").await?,
        tag(db, "b").await?,
        tag(db, "c").await?,
    );
    let mut p = post(author, "vi", "p", PostStatus::Published);
    p.tag_ids = vec![tc, ta, tc, tb];
    let id = save(db, p.clone()).await?;
    eq!(
        "created in order, repeat dropped",
        tags_of(db, id).await?,
        vec![tc, ta, tb]
    )?;
    eq!(
        "every read in order",
        every_read(db, id, "p").await?,
        vec![strs(&["c", "a", "b"]); 3]
    )?;
    let mut edit = update(db, id, p.clone()).await?;
    edit.tag_ids = vec![tb, tc];
    ok("update", db.save_post(edit).await)?;
    eq!("updated in order", tags_of(db, id).await?, vec![tb, tc])?;
    let list = ok(
        "list_posts",
        db.list_posts(&PostQuery::new(PostOrder::UpdatedDesc, 10))
            .await,
    )?;
    eq!(
        "summary in order",
        list.iter().find(|s| s.id == id).map(|s| s.tag_ids.clone()),
        Some(vec![tb, tc])
    )
}

/// The same tags in another order: a new version and, for a published post, a new content
/// version; the counts per tag stay. A draft's reorder moves no content version.
pub async fn tag_reorder_is_a_change<S: Store>(db: &S) -> Check {
    let author = user(db, "alice").await?;
    let (ta, tb) = (tag(db, "a").await?, tag(db, "b").await?);
    let mut p = post(author, "vi", "p", PostStatus::Published);
    p.tag_ids = vec![ta, tb];
    let id = save(db, p.clone()).await?;
    let before = ok("get_post", db.get_post(id).await)?.version;
    let usage = (
        ok("tag_usage", db.tag_usage(ta).await)?,
        ok("tag_usage", db.tag_usage(tb).await)?,
    );
    let v = version(db).await?;
    let mut edit = update(db, id, p.clone()).await?;
    edit.tag_ids = vec![tb, ta];
    ok("reorder", db.save_post(edit).await)?;
    eq!("reordered", tags_of(db, id).await?, vec![tb, ta])?;
    eq!(
        "post version + 1",
        ok("get_post", db.get_post(id).await)?.version,
        before + 1
    )?;
    that("content version bumped", version(db).await? > v)?;
    eq!(
        "counts unchanged",
        (
            ok("tag_usage", db.tag_usage(ta).await)?,
            ok("tag_usage", db.tag_usage(tb).await)?
        ),
        usage
    )?;
    let mut dp = post(author, "vi", "d", PostStatus::Draft);
    dp.tag_ids = vec![ta, tb];
    let did = save(db, dp.clone()).await?;
    let v = version(db).await?;
    let mut edit = update(db, did, dp).await?;
    edit.tag_ids = vec![tb, ta];
    ok("draft reorder", db.save_post(edit).await)?;
    eq!("draft reordered", tags_of(db, did).await?, vec![tb, ta])?;
    version_is(db, "draft reorder", v).await
}

/// Merging: `into` takes the merged tag's place unless the post has it (then it keeps its
/// one link where it was). Deleting: the others keep their order.
pub async fn tag_merge_and_delete_keep_order<S: Store>(db: &S) -> Check {
    site_languages(db).await?;
    let author = user(db, "alice").await?;
    let (ta, from, tb) = (
        tag(db, "a").await?,
        tag(db, "from").await?,
        tag(db, "b").await?,
    );
    let into = tag(db, "into").await?;
    let mut p1 = post(author, "vi", "p1", PostStatus::Published);
    p1.tag_ids = vec![tb, from, ta];
    let p1 = save(db, p1).await?;
    let mut p2 = post(author, "vi", "p2", PostStatus::Published);
    p2.tag_ids = vec![from, tb, into];
    let p2 = save(db, p2).await?;
    ok("merge_tags", db.merge_tags(from, into, 5).await)?;
    eq!(
        "merge: into in from's place, or where it was",
        (tags_of(db, p1).await?, tags_of(db, p2).await?),
        (vec![tb, into, ta], vec![tb, into])
    )?;
    ok("delete_tag", db.delete_tag(into).await)?;
    eq!(
        "delete: the rest in order",
        (tags_of(db, p1).await?, tags_of(db, p2).await?),
        (vec![tb, ta], vec![tb])
    )?;
    eq!(
        "reader in order after both",
        every_read(db, p1, "p1").await?,
        vec![strs(&["b", "a"]); 3]
    )
}
