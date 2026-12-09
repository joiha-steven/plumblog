//! `PATCH /api/v1/tags/{id}`: rename and/or flag as a section, all or nothing.

use plumblog_model::{Error, ErrorCode, Permission, Result};
use plumblog_store::{MAX_SECTIONS, TaxonomyStore, section_limit};

use super::taxonomy::{MAX_NAME, log, slug, slug_conflict, tag, tag_json, text};
use super::{Input, Principal};
use crate::api::{Ctx, Reply};

/// Every refusal that can be known up front is raised before the first write: bad values, a
/// slug in use, the 12-section cap. `section` needs `settings.manage` (sections are site-wide
/// navigation like the menu), so a Writer's body carrying it is refused whole.
///
/// What is left after the checks is a concurrent change (another call taking the slug or the
/// last section slot between check and write). Flagging goes first because its store write
/// carries the cap guard itself; if the rename then fails, the flag is taken back. Unflagging
/// and plain renames write the rename first and cannot fail on the flag.
pub async fn tag_update(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::WritePost)?;
    let section = input.bool("section");
    if section.is_some() {
        p.require(Permission::ManageSettings)?;
    }
    let mut t = tag(ctx, input.id()).await?;
    let was_section = t.section_order.is_some();
    let new_slug = input.str("slug");
    let new_name = input.str("name");
    if let Some(s) = new_slug {
        // An unchanged slug is not re-checked: one stored under the old rule stays.
        if s != t.slug {
            slug(s)?;
            if ctx.store.find_tag(s).await?.is_some_and(|o| o.id != t.id) {
                return Err(Error::new(ErrorCode::Conflict, format!("tag {s:?} exists")).at("slug"));
            }
        }
        t.slug = s.to_owned();
    }
    if let Some(n) = new_name {
        text("name", n, MAX_NAME, false)?;
        t.name = n.to_owned();
    }
    let flag_on = section == Some(true) && !was_section;
    if flag_on && ctx.store.list_sections().await?.len() >= MAX_SECTIONS {
        return Err(section_limit());
    }
    // A body with only `section` writes no rename (which would move the version again).
    let rename = new_slug.is_some() || new_name.is_some();
    if flag_on {
        ctx.store.set_tag_section(t.id, true).await?;
    }
    if rename && let Err(e) = ctx.store.update_tag(&t, ctx.now).await {
        if flag_on && let Err(undo) = ctx.store.set_tag_section(t.id, false).await {
            worker::console_warn!("tag.update.undo_failed tag={} detail={undo}", t.id.0);
        }
        return Err(slug_conflict(e));
    }
    if section == Some(false) && was_section {
        ctx.store.set_tag_section(t.id, false).await?;
    }
    log(ctx, p, "tag.update", &t.name, t.id.0).await;
    Ok(Reply::json(200, tag_json(&tag(ctx, t.id.0).await?)))
}
