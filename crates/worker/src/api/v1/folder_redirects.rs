//! Folder redirects on `/api/v1/redirects` (#450): a `from` ending in `/*` is a folder rule
//! (`/category/*` -> `/tag/*`), stored apart from exact rows (`redirect_prefixes`). The
//! routes, MCP tools and admin screen stay those of exact redirects.

use plumblog_model::{Error, ErrorCode, Result};
use plumblog_store::{
    FolderRedirectStore, RedirectStore, SettingsStore, default_lang, folder_conflict, folder_rule,
    folders_of, is_folder_rule,
};
use plumblog_syslog::EventKind;

use super::{Principal, changed, invalid};
use crate::api::body::{Out, object};
use crate::api::{Ctx, Reply};

/// The stored folder of an owner's `from` (`/category/*` -> `/category/`), if it is one.
fn folder_of(from: &str) -> Option<String> {
    is_folder_rule(from)
        .then(|| folder_rule(from, "/").map(|(f, _)| f))
        .flatten()
}

/// `PUT` with a folder `from`, or an edit (`replaces`) of one. A target that would send every
/// visitor of a rule into another rule's folder is refused like a loop. Exact rows and folder
/// rules may replace each other: the new rule is written first, so a failure keeps the old.
pub async fn put(
    ctx: &Ctx,
    p: &Principal,
    from: &str,
    to: &str,
    replaces: Option<&str>,
) -> Result<Reply> {
    let folder = folder_of(from).ok_or_else(|| {
        invalid(
            "from",
            "a folder below the root ending in /*, like /category/*, with no other *",
        )
    })?;
    let (_, target) = folder_rule(from, to).ok_or_else(|| {
        invalid(
            "to",
            "a path without *, or a folder ending in /* (no ? or # before it)",
        )
    })?;
    let old = replaces.and_then(folder_of);
    let mut rules: Vec<(String, String)> = ctx
        .store
        .list_folder_redirects()
        .await?
        .into_iter()
        .filter(|r| r.from_path != folder && Some(&r.from_path) != old.as_ref())
        .map(|r| (r.from_path, r.to_path))
        .collect();
    rules.push((folder.clone(), target.clone()));
    if folder_conflict(&rules).is_some() {
        let why = "to: every visitor of a folder rule would be sent into another folder rule";
        return Err(Error::new(ErrorCode::RedirectLoop, why).at("to"));
    }
    // A whole-folder target can come back through exact rows (#502); a kept rest goes into
    // no rule's folder (above), and an exact row from one of its paths is checked when written.
    if !target.ends_with('*') {
        let lang = default_lang(ctx.store.get_setting("site_lang").await?.as_deref());
        let exact = replaces.filter(|r| !is_folder_rule(r));
        let under = |p: &str| folders_of(p).contains(&folder.as_str());
        super::redirects::refuse_loop(ctx, &lang, &target, exact, &rules, &under).await?;
    }
    ctx.store
        .put_folder_redirect(old.as_deref(), &folder, &target, ctx.now)
        .await?;
    if let Some(rule) = replaces.filter(|r| is_folder_rule(r)) {
        drop_literal(ctx, p, rule).await?;
    }
    match replaces {
        Some(exact) if !is_folder_rule(exact) => {
            ctx.store.delete_redirect(exact).await?;
            changed(ctx, p, "redirect.delete", exact).await;
        }
        Some(rule) if old.as_ref() != Some(&folder) => {
            changed(ctx, p, "redirect.delete", rule).await;
        }
        _ => {}
    }
    changed(ctx, p, "redirect.put", from).await;
    Ok(Reply::empty())
}

/// Every folder rule as stored, but the one an edit replaces (`replaces`, a folder `from`).
pub async fn rules_except(ctx: &Ctx, replaces: Option<&str>) -> Result<Vec<(String, String)>> {
    let old = replaces.and_then(folder_of);
    Ok(ctx
        .store
        .list_folder_redirects()
        .await?
        .into_iter()
        .filter(|r| Some(&r.from_path) != old.as_ref())
        .map(|r| (r.from_path, r.to_path))
        .collect())
}

/// A folder-shaped `from` may also be one plain `redirects` row: saved before folder redirects
/// existed (v0.1.1, or the previous Worker during an update window), it matched only its own
/// literal path. Whatever removes or edits the rule removes that row too, or nothing could
/// (#690). Absent is Ok and logs nothing; a removed row logs its own `redirect.delete`, marked
/// `row = plain`, so the system log tells it apart from the rule's.
async fn drop_literal(ctx: &Ctx, p: &Principal, from: &str) -> Result<()> {
    if ctx.store.find_redirect(from).await?.is_none() {
        return Ok(());
    }
    ctx.store.delete_redirect(from).await?;
    ctx.syslog(
        p.event(ctx, EventKind::ContentChanged)
            .subject(from)
            .field("action", "redirect.delete")
            .field("row", "plain"),
    )
    .await;
    Ok(())
}

/// After an exact row replaced a folder rule (`replaces` ends in `/*`): the rule goes.
pub async fn drop_replaced(ctx: &Ctx, p: &Principal, replaces: &str) -> Result<()> {
    if let Some(folder) = folder_of(replaces) {
        drop_literal(ctx, p, replaces).await?;
        ctx.store.delete_folder_redirect(&folder).await?;
        changed(ctx, p, "redirect.delete", replaces).await;
    }
    Ok(())
}

/// `DELETE` of a folder rule; absent is Ok, like an exact row.
pub async fn delete(ctx: &Ctx, p: &Principal, from: &str) -> Result<Reply> {
    let folder = folder_of(from).ok_or_else(|| invalid("from", "a folder like /category/*"))?;
    drop_literal(ctx, p, from).await?;
    ctx.store.delete_folder_redirect(&folder).await?;
    changed(ctx, p, "redirect.delete", from).await;
    Ok(Reply::empty())
}

/// The `folders` of the list's first page: every rule (at most `MAX_FOLDER_RULES`), each
/// as the owner wrote it (`/category/*`).
pub async fn list_json(ctx: &Ctx) -> Result<String> {
    let items: Vec<String> = ctx
        .store
        .list_folder_redirects()
        .await?
        .iter()
        .map(|r| {
            object(&[
                ("from", Out::Str(r.from_path.clone() + "*")),
                ("to", Out::Str(r.to_path.clone())),
                ("created_at", Out::Int(r.created_at)),
            ])
        })
        .collect();
    Ok(format!("[{}]", items.join(",")))
}
