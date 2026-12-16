//! The plugin events' D1 statements: dispatch slots, results, and the reads the API answers
//! with (published posts, approved comments). Every read is bounded by a primary key or a
//! `LIMIT` of at most `MAX_PAGE` (+1 for the probe row).

use std::collections::BTreeMap;

use plumblog_model::Result;
use plumblog_model::plugin_server::{MAX_RESULT_ROWS, Post, PostRef};

use super::plan::Slot;
use crate::d1::{D1Store, bound, int, text};
use crate::pages::PostUrls;

/// Every part's dispatch row. 1 query.
pub async fn slots(store: &D1Store) -> Result<BTreeMap<String, Slot>> {
    let s = store.stmt(
        "plugin_slots",
        "SELECT plugin, hourly_at, daily_at, install_failures, install_next_at \
         FROM plugin_dispatch",
        &[],
    )?;
    let mut out = BTreeMap::new();
    for mut r in store.rows(s).await? {
        let name = r.text()?;
        let slot = Slot {
            hourly_at: r.int()?,
            daily_at: r.int()?,
            install_failures: u32::try_from(r.int()?).unwrap_or(u32::MAX),
            install_next_at: r.int()?,
        };
        out.insert(name, slot);
    }
    Ok(out)
}

/// Writes `rows`, then records `key` (the plugin set, `parts::key`) as planned for; one batch.
/// Rows are never dropped here: a switched-off part keeps its row (and its results), and a
/// removed package's row goes with [`forget`], after its `uninstall`.
pub async fn save_slots(store: &D1Store, rows: &[(String, Slot)], key: &str) -> Result<()> {
    let mut stmts = Vec::with_capacity(rows.len() + 2);
    for (name, s) in rows {
        stmts.push(store.stmt(
            "plugin_slot_put",
            "INSERT INTO plugin_dispatch \
             (plugin, hourly_at, daily_at, install_failures, install_next_at) \
             VALUES (?, ?, ?, ?, ?) ON CONFLICT (plugin) DO UPDATE SET \
             hourly_at = excluded.hourly_at, daily_at = excluded.daily_at, \
             install_failures = excluded.install_failures, \
             install_next_at = excluded.install_next_at",
            &[
                text(name),
                int(s.hourly_at)?,
                int(s.daily_at)?,
                int(i64::from(s.install_failures))?,
                int(s.install_next_at)?,
            ],
        )?);
    }
    if rows.is_empty() {
        // No server part switched on: no one waits for a scheduled post's event.
        stmts.push(store.stmt("plugin_pending_clear", "DELETE FROM plugin_pending", &[])?);
    }
    stmts.push(store.stmt(
        "plugin_seen",
        "INSERT INTO plugin_dispatch_key (id, plugins) VALUES (1, ?) \
         ON CONFLICT (id) DO UPDATE SET plugins = excluded.plugins",
        &[text(key)],
    )?);
    store.batch("plugin_slots_save", stmts).await.map(drop)
}

/// Forgets `plugin` after an uninstall: its results and its install state, in one batch, so
/// switching it on again sends `install`. 2 queries.
pub async fn forget(store: &D1Store, plugin: &str) -> Result<()> {
    let stmts = vec![
        store.stmt(
            "plugin_results_clear",
            "DELETE FROM plugin_results WHERE plugin = ?",
            &[text(plugin)],
        )?,
        store.stmt(
            "plugin_slot_forget",
            "DELETE FROM plugin_dispatch WHERE plugin = ?",
            &[text(plugin)],
        )?,
    ];
    store.batch("plugin_forget", stmts).await.map(drop)
}

/// How long a removal's claim lasts, in minutes: past two deploys (each under the updater's
/// lease), the 10 s wait for the new upload and the 15 s `uninstall`, so a slow removal keeps it.
const REMOVAL_CLAIM_MINUTES: i64 = 5;

/// A removal's own row in `log_claims`: its key names the holder, its minute is when it ends.
pub struct RemovalClaim {
    key: String,
    until: i64,
}

/// Claims the one-call removal of plugin `id` for request `holder` in `log_claims` (key
/// `plugin.remove:<id>#<holder>`, minute the claim's last minute): `None` while another holder's
/// claim on `id` has not ended, so two at once (two tabs, a double click) send `uninstall` once.
/// One statement, so two isolates cannot both claim. The minute is the end, not the start, so
/// `claim_log_minute`'s sweep (rows older than the minute before) never takes a live claim; one
/// left by a request that died ends by itself. 1 query.
pub async fn claim_removal(
    store: &D1Store,
    id: &str,
    holder: &str,
    now_ms: i64,
) -> Result<Option<RemovalClaim>> {
    let now = now_ms.div_euclid(60_000);
    let claim = RemovalClaim {
        key: format!("plugin.remove:{id}#{holder}"),
        until: now + REMOVAL_CLAIM_MINUTES,
    };
    // Every holder's key sorts between `<id>#` and `<id>$` ('$' follows '#'), so the check reads
    // the primary key's range, not the table.
    let s = store.stmt(
        "plugin_remove_claim",
        "INSERT INTO log_claims (key, minute) SELECT ?1, ?2 WHERE NOT EXISTS \
         (SELECT 1 FROM log_claims WHERE key >= ?3 AND key < ?4 AND minute >= ?5)",
        &[
            text(&claim.key),
            bound(claim.until),
            text(&format!("plugin.remove:{id}#")),
            text(&format!("plugin.remove:{id}$")),
            bound(now),
        ],
    )?;
    let r = store.exec(s).await?;
    Ok((D1Store::changes("plugin_remove_claim", &r)? > 0).then_some(claim))
}

/// Ends this holder's own [`claim_removal`] row, so a retry need not wait. 1 query.
pub async fn release_removal(store: &D1Store, claim: &RemovalClaim) -> Result<()> {
    let s = store.stmt(
        "plugin_remove_release",
        "DELETE FROM log_claims WHERE key = ? AND minute = ?",
        &[text(&claim.key), bound(claim.until)],
    )?;
    store.exec(s).await.map(drop)
}

/// The scheduled posts waiting for their `post.published`, oldest first, at most `limit`, none
/// queued more than `stale_ms` ago (by D1's clock, as [`drop_pending`]). 1 query.
pub async fn pending(store: &D1Store, limit: u32, stale_ms: i64) -> Result<Vec<i64>> {
    let s = store.stmt(
        "plugin_pending",
        "SELECT post_id FROM plugin_pending \
         WHERE at >= CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) - ? \
         ORDER BY at, post_id LIMIT ?",
        &[int(stale_ms)?, bound(i64::from(limit))],
    )?;
    let mut out = Vec::new();
    for mut r in store.rows(s).await? {
        out.push(r.int()?);
    }
    Ok(out)
}

/// Drops the waiting posts `sent` and any queued more than `stale_ms` ago, by D1's own clock (the
/// one the trigger of migration 0052 stamped `at` with). 1 query.
pub async fn drop_pending(store: &D1Store, sent: &[i64], stale_ms: i64) -> Result<()> {
    let ids = serde_json::to_string(sent).unwrap_or_else(|_| "[]".to_owned());
    let s = store.stmt(
        "plugin_pending_drop",
        "DELETE FROM plugin_pending WHERE post_id IN (SELECT value FROM json_each(?)) \
         OR at < CAST((julianday('now') - 2440587.5) * 86400000 AS INTEGER) - ?",
        &[text(&ids), int(stale_ms)?],
    )?;
    store.exec(s).await.map(drop)
}

/// Plugin package `id`'s stored versions, the one to delete last at the end (the active one,
/// else the stopped one, else the newest install), and whether the plugin is switched on
/// (`plugins.enabled`, keyed by the name after the slash). 1 query.
pub async fn plugin_versions(store: &D1Store, id: &str) -> Result<(Vec<String>, bool)> {
    let s = store.stmt(
        "plugin_versions",
        "SELECT version, coalesce((SELECT enabled FROM plugins \
         WHERE id = substr(?1, instr(?1, '/') + 1)), 0) FROM packages \
         WHERE kind = 'plugin' AND id = ?1 \
         ORDER BY status = 'active', stopped, installed_at, version",
        &[text(id)],
    )?;
    let (mut out, mut on) = (Vec::new(), false);
    for mut r in store.rows(s).await? {
        out.push(r.text()?);
        on = r.int()? == 1;
    }
    Ok((out, on))
}

/// The hash of plugin package `id@version` when deleting it removes the plugin: no other version
/// of `id` is stored, and it is not active (`whole`: the one-call removal, where the active one
/// goes too while the plugin is switched off; the packages module's `REMOVE_PLUGIN` rule). 1 query.
pub async fn last_version(
    store: &D1Store,
    id: &str,
    version: &str,
    whole: bool,
) -> Result<Option<String>> {
    let s = store.stmt(
        "plugin_last_version",
        "SELECT hash FROM packages WHERE kind = 'plugin' AND id = ?1 AND version = ?2 \
         AND NOT EXISTS (SELECT 1 FROM packages o WHERE o.kind = 'plugin' AND o.id = ?1 \
         AND o.version <> ?2) AND (status <> 'active' OR NOT EXISTS (SELECT 1 FROM plugins \
         WHERE id = substr(?1, instr(?1, '/') + 1) AND enabled = 1) AND ?3 = 1)",
        &[text(id), text(version), i32::from(whole).into()],
    )?;
    match store.rows(s).await?.into_iter().next() {
        Some(mut r) => Ok(Some(r.text()?)),
        None => Ok(None),
    }
}

/// [`forget`] for a plugin gone from the blog: does nothing once a package by that name is
/// stored again (installed in another tab meanwhile), so its fresh data is kept. 1 batch.
pub async fn forget_gone(store: &D1Store, plugin: &str) -> Result<()> {
    const GONE: &str = "NOT EXISTS (SELECT 1 FROM packages WHERE kind = 'plugin' \
                        AND substr(id, instr(id, '/') + 1) = ?1)";
    let stmts = vec![
        store.stmt(
            "plugin_results_clear_gone",
            &format!("DELETE FROM plugin_results WHERE plugin = ?1 AND {GONE}"),
            &[text(plugin)],
        )?,
        store.stmt(
            "plugin_slot_forget_gone",
            &format!("DELETE FROM plugin_dispatch WHERE plugin = ?1 AND {GONE}"),
            &[text(plugin)],
        )?,
    ];
    store.batch("plugin_forget_gone", stmts).await.map(drop)
}

/// Whether a plugin package named `name` (the part after the slash) is stored, and whether
/// `name` has results or an install row left. 1 query.
pub async fn leftover(store: &D1Store, name: &str) -> Result<(bool, bool)> {
    let s = store.stmt(
        "plugin_leftover",
        "SELECT EXISTS (SELECT 1 FROM packages WHERE kind = 'plugin' \
         AND substr(id, instr(id, '/') + 1) = ?1), \
         EXISTS (SELECT 1 FROM plugin_dispatch WHERE plugin = ?1) \
         OR EXISTS (SELECT 1 FROM plugin_results WHERE plugin = ?1)",
        &[text(name)],
    )?;
    match store.rows(s).await?.into_iter().next() {
        Some(mut r) => Ok((r.int()? == 1, r.int()? == 1)),
        None => Ok((false, false)),
    }
}

/// What `results.put` did.
#[derive(Debug, PartialEq, Eq)]
pub enum Put {
    /// Written (new or changed): its pages re-render (the table's version triggers).
    Written,
    /// The same value was stored already: nothing written.
    Unchanged,
    /// A new key past [`MAX_RESULT_ROWS`].
    Full,
}

/// Stores `value` (JSON text) under `key` for `plugin`. A new key is refused once the plugin
/// has [`MAX_RESULT_ROWS`] rows; an unchanged value writes nothing. 1 query, 2 when nothing
/// was written (to tell unchanged from full).
pub async fn put_result(
    store: &D1Store,
    plugin: &str,
    key: &str,
    value: &str,
    now: i64,
) -> Result<Put> {
    let s = store.stmt(
        "plugin_result_put",
        "INSERT INTO plugin_results (plugin, key, value_json, updated_at) \
         SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM plugin_results \
         WHERE plugin = ?1 AND key = ?2) \
         OR (SELECT count(*) FROM plugin_results WHERE plugin = ?1) < ?5 \
         ON CONFLICT (plugin, key) DO UPDATE SET value_json = excluded.value_json, \
         updated_at = excluded.updated_at WHERE value_json IS NOT excluded.value_json",
        &[
            text(plugin),
            text(key),
            text(value),
            int(now)?,
            int(i64::from(MAX_RESULT_ROWS))?,
        ],
    )?;
    let r = store.exec(s).await?;
    if D1Store::changes("plugin_result_put", &r)? > 0 {
        return Ok(Put::Written);
    }
    let s = store.stmt(
        "plugin_result_has",
        "SELECT EXISTS (SELECT 1 FROM plugin_results WHERE plugin = ? AND key = ?)",
        &[text(plugin), text(key)],
    )?;
    let has = match store.rows(s).await?.pop() {
        Some(mut r) => r.int()? == 1,
        None => false,
    };
    Ok(if has { Put::Unchanged } else { Put::Full })
}

/// Deletes one result (`key`), or every result of `plugin` (`None`, on uninstall). 1 query.
pub async fn delete_results(store: &D1Store, plugin: &str, key: Option<&str>) -> Result<()> {
    let s = match key {
        Some(k) => store.stmt(
            "plugin_result_delete",
            "DELETE FROM plugin_results WHERE plugin = ? AND key = ?",
            &[text(plugin), text(k)],
        )?,
        None => store.stmt(
            "plugin_results_clear",
            "DELETE FROM plugin_results WHERE plugin = ?",
            &[text(plugin)],
        )?,
    };
    store.exec(s).await.map(drop)
}

/// A published post's public fields: `kind = 'post'`, status published. Tag names in one
/// `group_concat` (names joined by a unit separator, which no tag name holds).
const POST_COLS: &str = "p.id, p.slug, p.lang, p.title, p.published_at, p.updated_at, \
     (SELECT group_concat(t.name, char(31)) FROM post_tags pt JOIN tags t ON t.id = pt.tag_id \
      WHERE pt.post_id = p.id)";

fn read_post(r: &mut crate::d1::Row, urls: &PostUrls) -> Result<PostRef> {
    let id = r.int()?;
    let slug = r.text()?;
    let lang = r.text()?;
    Ok(PostRef {
        id,
        url: urls.url(&lang, &slug),
        slug,
        title: r.text()?,
        published_at: r.int()?,
        updated_at: r.int()?,
        tags: r
            .opt_text()?
            .map(|t| t.split('\u{1f}').map(str::to_owned).collect())
            .unwrap_or_default(),
    })
}

/// Published posts, newest update first, after the cursor `(updated_at, id)`, updated at or
/// after `since`; `n` + 1 rows read, so the caller knows whether a next page exists. 1 query.
pub async fn list_posts(
    store: &D1Store,
    urls: &PostUrls,
    after: Option<(i64, i64)>,
    since: Option<i64>,
    n: u32,
) -> Result<Vec<PostRef>> {
    let (au, ai) = after.unwrap_or((i64::MAX, i64::MAX));
    let sql = format!(
        "SELECT {POST_COLS} FROM posts p WHERE p.kind = 'post' AND p.status = 'published' \
         AND p.updated_at >= ?1 AND (p.updated_at < ?2 OR (p.updated_at = ?2 AND p.id < ?3)) \
         ORDER BY p.updated_at DESC, p.id DESC LIMIT ?4"
    );
    let s = store.stmt(
        "plugin_posts_list",
        &sql,
        &[
            bound(since.unwrap_or(i64::MIN)),
            bound(au),
            bound(ai),
            probe(n),
        ],
    )?;
    let mut out = Vec::new();
    for mut r in store.rows(s).await? {
        out.push(read_post(&mut r, urls)?);
    }
    Ok(out)
}

/// One published post with its Markdown, or `None`. 1 query.
pub async fn get_post(store: &D1Store, urls: &PostUrls, id: i64) -> Result<Option<Post>> {
    let sql = format!(
        "SELECT {POST_COLS}, p.markdown FROM posts p WHERE p.id = ? AND p.kind = 'post' \
         AND p.status = 'published'"
    );
    let s = store.stmt("plugin_post_get", &sql, &[bound(id)])?;
    let Some(mut r) = store.rows(s).await?.pop() else {
        return Ok(None);
    };
    let post = read_post(&mut r, urls)?;
    Ok(Some(Post {
        post,
        markdown: r.text()?,
    }))
}

/// Whether `id` is a published post (a comment list of anything else is `not_found`). 1 query.
pub async fn is_published(store: &D1Store, id: i64) -> Result<bool> {
    let s = store.stmt(
        "plugin_post_live",
        "SELECT EXISTS (SELECT 1 FROM posts WHERE id = ? AND kind = 'post' \
         AND status = 'published')",
        &[bound(id)],
    )?;
    Ok(match store.rows(s).await?.pop() {
        Some(mut r) => r.int()? == 1,
        None => false,
    })
}

/// `LIMIT` for a page of `n` (at most `MAX_PAGE`), without the probe row.
#[must_use]
pub fn page_len(n: Option<u32>) -> u32 {
    n.unwrap_or(plumblog_model::plugin_server::MAX_PAGE)
        .clamp(1, plumblog_model::plugin_server::MAX_PAGE)
}

/// `LIMIT` for a page of `n` read with its probe row.
pub(crate) fn probe(n: u32) -> worker::wasm_bindgen::JsValue {
    worker::wasm_bindgen::JsValue::from(page_len(Some(n)) + 1)
}
