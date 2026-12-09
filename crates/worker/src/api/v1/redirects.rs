//! `/api/v1/redirects`: the owner's old address -> new address rows (`settings.manage`), listed
//! a page at a time; a `from` ending in `/*` goes to the folder rules (`folder_redirects`, #450).

use plumblog_auth::base64url;
use plumblog_model::{Error, ErrorCode, Permission, Result};
use plumblog_store::{
    MAX_HOPS, RedirectStore, SettingsStore, default_lang, folder_hop, is_folder_rule,
    normalize_from, normalize_to, other_spelling,
};

use super::{Input, Principal, changed, folder_redirects, invalid};
use crate::api::body::{Out, object};
use crate::api::{Ctx, Reply};

/// Longest redirect path; real URLs are far shorter.
const MAX_PATH: usize = 1000;

/// A site path: starts with one `/`, no backslash, whitespace or control characters, so it
/// can never become a link to another host (`//host`, `/\host`).
fn site_path(field: &str, v: &str) -> Result<()> {
    let ok = v.starts_with('/')
        && !v.starts_with("//")
        && v.len() <= MAX_PATH
        && !v
            .chars()
            .any(|c| c == '\\' || c.is_whitespace() || c.is_control());
    if ok {
        Ok(())
    } else {
        Err(invalid(field, "a path on this site"))
    }
}

/// `GET /api/v1/redirects`: keyset pages by `from_path`, `limit` 1-100 (default 20) like
/// every other list, so one request never reads the whole table (a site that moved from
/// another platform can hold thousands of rows). Callers follow `next_cursor`. The first
/// page also carries every folder rule (`folders`, at most 50, #450).
pub async fn redirects(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let (limit, after) = super::taxonomy::page_args(input)?;
    // Only a stored path (it starts with `/`) is a cursor this list handed out.
    if after.as_deref().is_some_and(|a| !a.starts_with('/')) {
        return Err(invalid(
            "cursor",
            "not a cursor of this listing; start again from the first page (no cursor)",
        ));
    }
    let (rows, more) = ctx.store.redirects_page(after.as_deref(), limit).await?;
    let next = rows
        .last()
        .filter(|_| more)
        .map(|r| base64url::encode(r.from_path.as_bytes()));
    let items: Vec<String> = rows
        .iter()
        .map(|r| {
            object(&[
                ("from", Out::Str(r.from_path.clone())),
                ("to", Out::Str(r.to_path.clone())),
                ("created_at", Out::Int(r.created_at)),
            ])
        })
        .collect();
    let mut fields = vec![
        ("redirects", Out::Raw(format!("[{}]", items.join(",")))),
        ("next_cursor", next.map_or(Out::Null, Out::Str)),
    ];
    if after.is_none() {
        fields.push(("folders", Out::Raw(folder_redirects::list_json(ctx).await?)));
    }
    Ok(Reply::json(200, object(&fields)))
}

/// Refuses a new row whose target leads back where `back` says: the rows already stored lead
/// from `to` back to `from` (either spelling), or into a loop or a chain the reader would not
/// follow; or, through folder rules (`rules`, the set as it will be), a missing page's rule
/// leads on and round (#502: `/c` -> `/a/x` beside `/a/*` -> `/c`). An edit walks as if the
/// row it `replaces` were gone, so reversing a row is not a loop.
pub(super) async fn refuse_loop(
    ctx: &Ctx,
    lang: &str,
    to: &str,
    replaces: Option<&str>,
    rules: &[(String, String)],
    back: &dyn Fn(&str) -> bool,
) -> Result<()> {
    // The reader looks up the path only, without a trailing slash.
    let path = |p: &str| normalize_from(p.split(['?', '#']).next().unwrap_or(p));
    let mut at = path(to);
    // Each turn is one exact lookup and at most one folder hop; running out of turns is a ring.
    let mut refused = true;
    for _ in 0..MAX_HOPS {
        let hit = match replaces {
            Some(old) => ctx.store.find_redirect_hit_except(&at, lang, old).await?,
            None => ctx.store.find_redirect_hit(&at, lang).await?,
        };
        let end = match hit {
            Some(h) if h.refused => break,
            Some(h) => path(&h.to),
            None => at,
        };
        if back(&end) || back(&other_spelling(lang, &end)) {
            refused = false;
            break;
        }
        match folder_hop(rules, &end) {
            Some(next) => at = path(&next),
            None => return Ok(()),
        }
    }
    // Refused too when the target's own chain is already broken (a cycle or too many hops,
    // rows an older build left): the new row would end in a 404 as well. The log says which.
    let why = if refused {
        format!("to: the redirects from {to:?} already go in a circle or run too long")
    } else {
        format!("to: following the redirects from {to:?} leads back here")
    };
    Err(Error::new(ErrorCode::RedirectLoop, why).at("to"))
}

/// `PUT /api/v1/redirects`: upsert; the store rewrites chains. A loop is refused. With
/// `replaces` (an edit: the row's `from` as listed) the old row goes in the same write, so
/// an edit never needs a separate delete that could hit the new row under another spelling.
pub async fn redirect_put(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::ManageSettings)?;
    let from = input.str("from").unwrap_or_default();
    let to = input.str("to").unwrap_or_default();
    let replaces = input.str("replaces");
    site_path("from", from)?;
    site_path("to", to)?;
    if let Some(old) = replaces {
        site_path("replaces", old)?;
    }
    // The reader matches the path only, so a row with a query or fragment could never fire.
    if from.contains(['?', '#']) {
        return Err(Error::new(
            ErrorCode::RedirectFromInvalid,
            "from: a path without ? or #",
        )
        .at("from"));
    }
    if from == to {
        return Err(invalid("to", "same as from"));
    }
    if is_folder_rule(from) {
        return folder_redirects::put(ctx, p, from, to, replaces).await;
    }
    // An exact row may replace a folder rule: written first, then the rule goes.
    let folder_old = replaces.filter(|r| is_folder_rule(r));
    let replaces = replaces.filter(|r| !is_folder_rule(r));
    let lang = default_lang(ctx.store.get_setting("site_lang").await?.as_deref());
    let rules = folder_redirects::rules_except(ctx, folder_old).await?;
    let own = normalize_from(from);
    refuse_loop(ctx, &lang, to, replaces, &rules, &|p| p == own).await?;
    // The same row in another spelling (a trailing slash, an encoding, the language prefix)
    // is a plain upsert: the store keys rows that way.
    // Not when `replaces` is a row as an older build listed it (`/old/`, stored before every
    // trailing slash was dropped): that row is its own key and must go with the edit.
    let same = |old: &str| {
        let listed_is_key = normalize_to(old) == normalize_from(old);
        let (old, new) = (normalize_from(old), normalize_from(from));
        listed_is_key && (old == new || other_spelling(&lang, &old) == new)
    };
    match replaces {
        Some(old) if !same(old) => {
            ctx.store.replace_redirect(old, from, to, ctx.now).await?;
            changed(ctx, p, "redirect.delete", old).await;
        }
        _ => ctx.store.put_redirect(from, to, ctx.now).await?,
    }
    if let Some(old) = folder_old {
        folder_redirects::drop_replaced(ctx, p, old).await?;
    }
    changed(ctx, p, "redirect.put", from).await;
    Ok(Reply::empty())
}

pub async fn redirect_delete(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::ManageSettings)?;
    let from = input.str("from").unwrap_or_default();
    site_path("from", from)?;
    if is_folder_rule(from) {
        return folder_redirects::delete(ctx, p, from).await;
    }
    ctx.store.delete_redirect(from).await?;
    changed(ctx, p, "redirect.delete", from).await;
    Ok(Reply::empty())
}

#[cfg(test)]
mod tests {
    use super::site_path;

    #[test]
    fn a_redirect_path_stays_on_this_site() {
        for ok in ["/", "/old", "/en/a-b?x=1", "/%20"] {
            assert!(site_path("from", ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "old",
            "//evil.test",
            "/\\evil.test",
            "/a b",
            "/a\n",
            "https://x.test",
        ] {
            assert!(site_path("from", bad).is_err(), "{bad}");
        }
    }
}
