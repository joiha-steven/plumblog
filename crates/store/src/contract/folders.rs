//! Folder redirects (`redirect_prefixes`, #450).

use plumblog_model::ErrorCode;

use super::kit::{Check, T0, eq, fails, ok, version, version_is};
use crate::{MAX_FOLDER_RULES, Store};

/// Round trip, the deepest folder winning, an edit that moves a rule, the cap counted in the
/// write (an edit at the cap still fits), and a version bump per change but none for a delete
/// of nothing.
pub async fn folder_redirects_round_trip<S: Store>(db: &S) -> Check {
    eq!(
        "nothing for no folder",
        ok("find", db.find_folder_redirect(&[]).await)?,
        None,
    )?;
    let v = version(db).await?;
    ok(
        "put /a/",
        db.put_folder_redirect(None, "/a/", "/x/*", T0).await,
    )?;
    ok(
        "put /a/b/",
        db.put_folder_redirect(None, "/a/b/", "/", T0).await,
    )?;
    version_is(db, "two puts bump twice", v + 2).await?;
    let hit = ok("find", db.find_folder_redirect(&["/a/b/", "/a/"]).await)?;
    eq!(
        "the deepest folder wins",
        hit.map(|r| (r.from_path, r.to_path)),
        Some(("/a/b/".to_owned(), "/".to_owned())),
    )?;
    let hit = ok("find", db.find_folder_redirect(&["/a/c/", "/a/"]).await)?;
    eq!(
        "the parent answers a sibling",
        hit.map(|r| r.from_path),
        Some("/a/".to_owned()),
    )?;
    ok(
        "edit /a/b/ into /q/",
        db.put_folder_redirect(Some("/a/b/"), "/q/", "/y/*", T0 + 1)
            .await,
    )?;
    let all = ok("list", db.list_folder_redirects().await)?;
    eq!(
        "the edit moved the rule",
        all.iter()
            .map(|r| (r.from_path.as_str(), r.to_path.as_str(), r.created_at))
            .collect::<Vec<_>>(),
        vec![("/a/", "/x/*", T0), ("/q/", "/y/*", T0 + 1)],
    )?;
    for i in 2..MAX_FOLDER_RULES {
        ok(
            "put up to the cap",
            db.put_folder_redirect(None, &format!("/f{i}/"), "/", T0)
                .await,
        )?;
    }
    let v = version(db).await?;
    fails(
        "one more is over the cap",
        db.put_folder_redirect(None, "/over/", "/", T0).await,
        ErrorCode::RedirectLimit,
    )?;
    version_is(db, "a refused put does not bump", v).await?;
    ok(
        "an edit at the cap fits",
        db.put_folder_redirect(Some("/q/"), "/r/", "/", T0).await,
    )?;
    ok(
        "upsert at the cap fits",
        db.put_folder_redirect(None, "/a/", "/z", T0).await,
    )?;
    ok("delete /a/", db.delete_folder_redirect("/a/").await)?;
    let v = version(db).await?;
    ok("delete again", db.delete_folder_redirect("/a/").await)?;
    version_is(db, "deleting nothing does not bump", v).await?;
    eq!(
        "one left room for one",
        ok("list", db.list_folder_redirects().await)?.len(),
        MAX_FOLDER_RULES - 1,
    )
}

/// A plain row whose path ends in `/*` (saved before folder redirects, #690) lives apart from
/// the rules: deleting the rule leaves it, `delete_redirect` of that path removes it and bumps.
pub async fn literal_star_row_is_a_plain_redirect<S: Store>(db: &S) -> Check {
    ok("put /old/*", db.put_redirect("/old/*", "/tag/*", T0).await)?;
    ok(
        "put rule /old/",
        db.put_folder_redirect(None, "/old/", "/tag/*", T0).await,
    )?;
    ok(
        "delete rule /old/",
        db.delete_folder_redirect("/old/").await,
    )?;
    eq!(
        "the plain row survives the rule's delete",
        ok("find", db.find_redirect("/old/*").await)?,
        Some("/tag/*".to_owned()),
    )?;
    let v = version(db).await?;
    ok("delete /old/*", db.delete_redirect("/old/*").await)?;
    version_is(db, "deleting the plain row bumps", v + 1).await?;
    eq!(
        "the plain row is gone",
        ok("find", db.find_redirect("/old/*").await)?,
        None,
    )
}
