//! Sections: tags flagged as sections, in an order (migration 0042). Flag, order, the cap, the
//! content version (also for a tag no post carries), delete, merge and rename.

use plumblog_model::{ErrorCode, TagId};

use super::kit::{Check, Got, eq, fails, ok, site_languages, that, version, version_is};
use crate::{MAX_SECTIONS, Store, Tag};

const T0: i64 = 1_000;

async fn tag<S: Store>(db: &S, slug: &str) -> Got<TagId> {
    ok("ensure_tag", db.ensure_tag(slug, slug).await)
}

async fn many<S: Store>(db: &S, n: usize) -> Got<Vec<TagId>> {
    let mut ids = Vec::new();
    for i in 0..n {
        ids.push(tag(db, &format!("s{i:02}")).await?);
    }
    Ok(ids)
}

async fn sections<S: Store>(db: &S) -> Got<Vec<TagId>> {
    let all = ok("list_sections", db.list_sections().await)?;
    Ok(all.into_iter().map(|t| t.id).collect())
}

async fn flag<S: Store>(db: &S, id: TagId) -> Got<Option<i64>> {
    Ok(ok("get_tag", db.get_tag(id).await)?.section_order)
}

/// On appends after the last section, off clears only that tag, the same state again writes
/// nothing, an unknown tag is `NotFound`, and every tag read carries the flag.
pub async fn sections_flag_and_order<S: Store>(db: &S) -> Check {
    let (a, b, c) = (
        tag(db, "a").await?,
        tag(db, "b").await?,
        tag(db, "c").await?,
    );
    eq!("none at first", sections(db).await?, Vec::<TagId>::new())?;
    ok("c on", db.set_tag_section(c, true).await)?;
    ok("a on", db.set_tag_section(a, true).await)?;
    eq!("flag order", sections(db).await?, vec![c, a])?;
    that("c is first", flag(db, c).await? < flag(db, a).await?)?;
    that("b is not a section", flag(db, b).await?.is_none())?;
    ok("b on", db.set_tag_section(b, true).await)?;
    ok("c off", db.set_tag_section(c, false).await)?;
    eq!("c off, others stay", sections(db).await?, vec![a, b])?;
    ok("c on again", db.set_tag_section(c, true).await)?;
    eq!("appended last", sections(db).await?, vec![a, b, c])?;
    let listed = ok("list_tags", db.list_tags().await)?;
    let flagged: Vec<TagId> = listed
        .iter()
        .filter(|t| t.section_order.is_some())
        .map(|t| t.id)
        .collect();
    eq!("list_tags carries the flag", flagged.len(), 3)?;
    let by_ids = ok("tags_by_ids", db.tags_by_ids(&[a, b]).await)?;
    that(
        "tags_by_ids carries it",
        by_ids.iter().all(|t| t.section_order.is_some()),
    )?;
    let found = ok("find_tag", db.find_tag("a").await)?;
    that(
        "find_tag carries it",
        found.is_some_and(|t| t.section_order.is_some()),
    )?;
    fails(
        "unknown on",
        db.set_tag_section(TagId(c.0 + 100), true).await,
        ErrorCode::NotFound,
    )?;
    fails(
        "unknown off",
        db.set_tag_section(TagId(c.0 + 100), false).await,
        ErrorCode::NotFound,
    )
}

/// `set_sections` makes exactly the given tags the sections, in order, and clears the rest;
/// refusals (unknown, repeated, too many) write nothing.
pub async fn sections_set_replaces<S: Store>(db: &S) -> Check {
    let ids = many(db, 5).await?;
    ok("first", db.set_sections(&[ids[3], ids[0], ids[1]]).await)?;
    eq!(
        "in the given order",
        sections(db).await?,
        vec![ids[3], ids[0], ids[1]]
    )?;
    ok("replace", db.set_sections(&[ids[1], ids[4]]).await)?;
    eq!("others cleared", sections(db).await?, vec![ids[1], ids[4]])?;
    that(
        "a cleared tag is not a section",
        flag(db, ids[3]).await?.is_none(),
    )?;
    fails(
        "unknown id",
        db.set_sections(&[ids[0], TagId(ids[4].0 + 50)]).await,
        ErrorCode::NotFound,
    )?;
    fails(
        "repeated id",
        db.set_sections(&[ids[0], ids[0]]).await,
        ErrorCode::InvalidInput,
    )?;
    eq!(
        "refusals wrote nothing",
        sections(db).await?,
        vec![ids[1], ids[4]]
    )?;
    ok("clear", db.set_sections(&[]).await)?;
    eq!("none left", sections(db).await?, Vec::<TagId>::new())?;
    ok(
        "order after clear",
        db.set_sections(&[ids[2], ids[0]]).await,
    )?;
    ok("flag appends", db.set_tag_section(ids[1], true).await)?;
    eq!(
        "appended after the last",
        sections(db).await?,
        vec![ids[2], ids[0], ids[1]]
    )
}

/// The 13th section is refused (`SectionLimit`), by flag and by `set_sections`, with no
/// partial write; flagging a tag that already is one still works at the cap.
pub async fn sections_cap<S: Store>(db: &S) -> Check {
    let ids = many(db, MAX_SECTIONS + 1).await?;
    let (first, last) = (&ids[..MAX_SECTIONS], ids[MAX_SECTIONS]);
    ok("fill", db.set_sections(first).await)?;
    fails(
        "13th by flag",
        db.set_tag_section(last, true).await,
        ErrorCode::SectionLimit,
    )?;
    ok(
        "a section stays on at the cap",
        db.set_tag_section(first[0], true).await,
    )?;
    eq!("nothing changed", sections(db).await?, first.to_vec())?;
    let v = version(db).await?;
    fails(
        "13 by set",
        db.set_sections(&ids).await,
        ErrorCode::SectionLimit,
    )?;
    eq!("no partial write", sections(db).await?, first.to_vec())?;
    version_is(db, "refused writes", v).await?;
    ok(
        "off frees a place",
        db.set_tag_section(first[0], false).await,
    )?;
    ok("13th now fits", db.set_tag_section(last, true).await)?;
    eq!("count at the cap", sections(db).await?.len(), MAX_SECTIONS)
}

/// A flag or order change moves the content version, also for a tag no post carries; the same
/// state again does not; a post's tag order is its own matter.
pub async fn sections_bump_the_version<S: Store>(db: &S) -> Check {
    let ids = many(db, 3).await?;
    let mut v = version(db).await?;
    ok("on", db.set_tag_section(ids[0], true).await)?;
    v += 1;
    version_is(db, "flag on", v).await?;
    ok("on again", db.set_tag_section(ids[0], true).await)?;
    version_is(db, "flag on again", v).await?;
    ok("off a non-section", db.set_tag_section(ids[1], false).await)?;
    version_is(db, "flag off again", v).await?;
    ok("set", db.set_sections(&[ids[1], ids[0]]).await)?;
    v += 1;
    version_is(db, "set_sections", v).await?;
    ok("same set", db.set_sections(&[ids[1], ids[0]]).await)?;
    version_is(db, "same set_sections", v).await?;
    ok("reorder", db.set_sections(&[ids[0], ids[1]]).await)?;
    v += 1;
    version_is(db, "reorder", v).await?;
    ok("off", db.set_tag_section(ids[0], false).await)?;
    v += 1;
    version_is(db, "flag off", v).await
}

/// A section tag keeps its flag through a rename (a new slug included); deleting it removes it
/// from the sections; a merge keeps the flag if either tag had it (`into` takes `from`'s place).
pub async fn sections_survive_rename_delete_merge<S: Store>(db: &S) -> Check {
    site_languages(db).await?;
    let ids = many(db, 5).await?;
    ok("set", db.set_sections(&[ids[0], ids[1], ids[2]]).await)?;
    let order = flag(db, ids[1]).await?;
    let v = version(db).await?;
    let renamed = Tag {
        id: ids[1],
        slug: "renamed".into(),
        name: "Renamed".into(),
        section_order: None,
    };
    ok("rename", db.update_tag(&renamed, T0).await)?;
    eq!(
        "still a section, same place",
        flag(db, ids[1]).await?,
        order
    )?;
    eq!(
        "still listed",
        sections(db).await?,
        vec![ids[0], ids[1], ids[2]]
    )?;
    version_is(db, "rename of a section", v + 1).await?;
    let v = v + 1;
    ok("delete", db.delete_tag(ids[0]).await)?;
    eq!("deleted is out", sections(db).await?, vec![ids[1], ids[2]])?;
    version_is(db, "delete of a section", v + 1).await?;
    let v = v + 1;
    // A merged tag keeps the section flag if either was a section: unflagged `into` takes the
    // flagged `from`'s place.
    ok(
        "merge section into plain",
        db.merge_tags(ids[1], ids[3], T0).await,
    )?;
    eq!(
        "from gone, into takes its place",
        sections(db).await?,
        vec![ids[3], ids[2]]
    )?;
    version_is(db, "merge of a section", v + 1).await?;
    // Both sections: `into` keeps its own place.
    ok(
        "merge section into section",
        db.merge_tags(ids[3], ids[2], T0).await,
    )?;
    eq!("into keeps its flag", sections(db).await?, vec![ids[2]])?;
    // A plain `from` changes nothing about a section `into`.
    ok(
        "merge plain into section",
        db.merge_tags(ids[4], ids[2], T0).await,
    )?;
    eq!("still the one section", sections(db).await?, vec![ids[2]])
}
