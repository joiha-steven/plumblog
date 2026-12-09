//! D1 side of cleaning an existing media item for anonymity mode (docs/ARCHITECTURE.md,
//! Anonymity mode, "Cleaning existing media"): the commit batch that points the row at its
//! cleaned copies and rewrites the old file names wherever the item is named, its undo, and the
//! reads and deletes of the discard and trash routes.
//!
//! The SQL is built as plain text with [`Param`]s, so the host tests run the same statements
//! on SQLite with the real migrations.

use std::collections::HashMap;

use plumblog_model::{Error, ErrorCode, MediaId, Result};
use plumblog_store::Media;
use worker::wasm_bindgen::JsValue;

use super::media::{MEDIA_COLS, read_media};
use super::{D1Store, Stmt, bound, flag, int, storage, text};
use crate::api::body::{Out, object, quote};
use crate::pages::reader_db::{SITE_ICON_KEY, SITE_IMAGE_KEY};

/// Prefix of every cleaned copy, and the bounds of its range on the `r2_key` index
/// (`'0'` is the character after `'/'`).
pub(crate) const CLEAN_PREFIX: &str = plumblog_model::api::MEDIA_CLEAN_PREFIX;
const CLEAN_END: &str = "media-clean0";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Param {
    Text(String),
    Int(i64),
}

/// One item of a commit batch: its row's old and new state, and each old file name with its
/// new one.
pub(crate) struct Item {
    pub id: i64,
    pub old_key: String,
    pub old_variants_json: String,
    pub old_bytes: i64,
    pub old_sha256: Option<String>,
    /// The row's `clean_run` before this commit, put back if the batch reverts.
    pub old_run: Option<String>,
    /// The row's `stripped` before this commit, put back if the batch reverts or is undone.
    pub old_stripped: bool,
    pub new_key: String,
    pub bytes: i64,
    pub variants_json: String,
    /// (old file name, new file name) of the original and every variant.
    pub names: Vec<(String, String)>,
    /// Old R2 keys, recorded in `media_trash` in the same batch.
    pub trash: Vec<String>,
}

/// One commit of one or more items as one D1 batch, and the random `run` its row updates write
/// into `media.clean_run`.
pub(crate) struct Commit<'a> {
    pub run: &'a str,
    pub items: &'a [Item],
    pub now: i64,
}

/// The rows of the batch (`?1`, a JSON list of ids) that hold the run (`?2`). `CROSS JOIN`
/// keeps the ids the outer loop, so it is one primary-key lookup per item whatever the planner
/// thinks of `media` (without it, a small analyzed table got a scan and an automatic index).
macro_rules! holding {
    () => {
        "(SELECT count(*) FROM json_each(?1) j CROSS JOIN media m \
         ON m.id = j.value AND m.clean_run = ?2)"
    };
}
const HOLDING: &str = holding!();

/// Every statement after the row updates runs only while every row of the batch holds the run
/// (`?3` item count): one lost item stops them all. SQLite evaluates it once a statement.
const GUARD: &str = concat!(holding!(), " = ?3");

/// `REPLACE(REPLACE(col, ?a, ?b), ...)` over the name pairs bound from `?first` on, longest old
/// path first: no old path can then be cut out of a longer one it is a prefix of.
fn rewrite(col: &str, pairs: usize, first: usize) -> String {
    let mut out = col.to_owned();
    for i in 0..pairs {
        let (a, b) = (first + 2 * i, first + 2 * i + 1);
        out = format!("REPLACE({out}, ?{a}, ?{b})");
    }
    out
}

/// The `/media/<id>/<name>` pairs of every item (from -> to, or swapped for the undo), longest
/// `from` path first, as params. Each path carries its item's id, so one item's pair never
/// matches another item's path.
fn path_params(items: &[Item], back: bool) -> Vec<Param> {
    let mut pairs: Vec<(String, String)> = items
        .iter()
        .flat_map(|it| {
            it.names.iter().map(move |(o, n)| {
                let (from, to) = if back { (n, o) } else { (o, n) };
                (
                    format!("/media/{}/{from}", it.id),
                    format!("/media/{}/{to}", it.id),
                )
            })
        })
        .collect();
    pairs.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
    pairs
        .into_iter()
        .flat_map(|(o, n)| [Param::Text(o), Param::Text(n)])
        .collect()
}

/// The id of an item whose rewrite would break a link: some old `/media/<id>/<name>` inside a
/// new path, or a new path inside an old one. The REPLACEs are chained, so a later pair would
/// match inside a path an earlier one wrote (old name `1`, new `1f3a...-640-<sha>.webp`), or in
/// the undo the other way round; longest-first only orders old paths among themselves. A path
/// starts with its item's `/media/<id>/` and a name has no `/`, so only paths of one item can
/// hold each other: the item named is the one at fault.
pub(crate) fn path_clash(items: &[Item]) -> Option<i64> {
    let all: Vec<(i64, String, String)> = items
        .iter()
        .flat_map(|it| {
            it.names.iter().map(move |(o, n)| {
                (
                    it.id,
                    format!("/media/{}/{o}", it.id),
                    format!("/media/{}/{n}", it.id),
                )
            })
        })
        .collect();
    all.iter().find_map(|(id, _, new)| {
        all.iter()
            .any(|(_, old, _)| new.contains(old.as_str()) || old.contains(new.as_str()))
            .then_some(*id)
    })
}

/// D1's own count of what a batch read and wrote (`meta.rows_read`, `meta.rows_written`,
/// summed over its statements; a result without meta counts as none).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Rows {
    pub read: u64,
    pub written: u64,
}

fn rows_of(results: &[worker::D1Result]) -> Rows {
    results
        .iter()
        .filter_map(|r| r.meta().ok().flatten())
        .fold(Rows::default(), |acc, m| Rows {
            read: acc
                .read
                .saturating_add(m.rows_read.unwrap_or_default() as u64),
            written: acc
                .written
                .saturating_add(m.rows_written.unwrap_or_default() as u64),
        })
}

type Sql = (&'static str, String, Vec<Param>);

/// `?1`..`?3` of [`GUARD`].
fn guard_params(c: &Commit<'_>) -> Vec<Param> {
    let ids: Vec<String> = c.items.iter().map(|it| it.id.to_string()).collect();
    vec![
        Param::Text(format!("[{}]", ids.join(","))),
        Param::Text(c.run.to_owned()),
        Param::Int(i64::try_from(c.items.len()).unwrap_or(i64::MAX)),
    ]
}

/// The statements that rewrite every item's names (from -> to, or back for the undo) wherever
/// an item is named, each guarded by [`GUARD`]: one statement, so one scan, per table for the
/// whole batch. Rows are picked by their text holding `/media/<id>/` of any item, never by
/// `post_media`: it lists what a post embeds or links by a site-relative `/media/<id>` address,
/// and a post that names the file another way (an absolute URL, a link to a missing item) would
/// keep a name that 404s. A post's version moves
/// only when its text changed, so an open editor's next save gets the usual conflict instead of
/// writing the old name back. Revisions and search text are matched on their own text (a post
/// that dropped the item can still have revisions naming it); webhook payloads only while still
/// to be sent.
fn rewrites(c: &Commit<'_>, back: bool) -> Vec<Sql> {
    let mut p = guard_params(c);
    let paths = path_params(c.items, back);
    let pairs = paths.len() / 2;
    p.extend(paths);
    let own = 4 + 2 * pairs;
    p.extend(
        c.items
            .iter()
            .map(|it| Param::Text(format!("/media/{}/", it.id))),
    );
    let after = own + c.items.len();
    let r = |col: &str| rewrite(col, pairs, 4);
    // With several items, one search for the common part first: a row naming no media at all
    // (most comments, text-only posts) then costs one search, not one per item.
    let has = |col: &str| {
        let any: Vec<String> = (own..after)
            .map(|i| format!("instr({col}, ?{i}) > 0"))
            .collect();
        if any.len() > 1 {
            format!("(instr({col}, '/media/') > 0 AND ({}))", any.join(" OR "))
        } else {
            format!("({})", any.join(" OR "))
        }
    };
    // One column of one table, rewritten where it holds a path.
    let single = |name: &'static str, table: &str, col: &str, extra: &str| {
        (
            name,
            format!(
                "UPDATE {table} SET {col} = {} WHERE {}{extra} AND {GUARD}",
                r(col),
                has(col)
            ),
            p.clone(),
        )
    };
    let (md, html, ex) = (r("markdown"), r("html"), r("excerpt"));
    let mut s = p.clone();
    s.extend([
        Param::Text(SITE_ICON_KEY.to_owned()),
        Param::Text(SITE_IMAGE_KEY.to_owned()),
    ]);
    vec![
        (
            "media_clean_posts",
            format!(
                "UPDATE posts SET markdown = {md}, html = {html}, excerpt = {ex}, \
                 version = version + 1 WHERE ({} OR {} OR {}) \
                 AND ({md} <> markdown OR {html} <> html OR {ex} <> excerpt) AND {GUARD}",
                has("markdown"),
                has("html"),
                has("excerpt")
            ),
            p.clone(),
        ),
        single("media_clean_revisions", "revisions", "markdown", ""),
        single("media_clean_search", "posts_fts", "body", ""),
        (
            "media_clean_comments",
            format!(
                "UPDATE comments SET body = {}, body_html = {} WHERE ({} OR {}) AND {GUARD}",
                r("body"),
                r("body_html"),
                has("body"),
                has("body_html")
            ),
            p.clone(),
        ),
        single("media_clean_bios", "users", "bio", ""),
        single("media_clean_series", "series", "description", ""),
        // Finished deliveries are history; a pending one would send the old, dead URL. The hint
        // keeps the read to pending rows, not the kept history.
        single(
            "media_clean_webhooks",
            "webhook_deliveries INDEXED BY webhook_deliveries_due",
            "payload",
            " AND next_at_ms IS NOT NULL",
        ),
        (
            "media_clean_settings",
            format!(
                "UPDATE settings SET value_json = {} WHERE key IN (?{}, ?{}) AND {} AND {GUARD}",
                r("value_json"),
                after,
                after + 1,
                has("value_json")
            ),
            s,
        ),
        single("media_clean_options", "extension_options", "value_json", ""),
    ]
}

/// Every row's state before the commit as JSON keyed by id, for the statements that put rows
/// back: one parameter however many items (D1 allows 100 a statement).
fn old_rows_json(items: &[Item]) -> String {
    let opt = |v: &Option<String>| v.as_ref().map_or(Out::Null, |s| Out::Str(s.clone()));
    let rows: Vec<String> = items
        .iter()
        .map(|it| {
            format!(
                "{}:{}",
                quote(&it.id.to_string()),
                object(&[
                    ("key", Out::Str(it.old_key.clone())),
                    ("bytes", Out::Int(it.old_bytes)),
                    ("variants_json", Out::Str(it.old_variants_json.clone())),
                    ("sha256", opt(&it.old_sha256)),
                    ("run", opt(&it.old_run)),
                    ("stripped", Out::Int(i64::from(it.old_stripped))),
                ])
            )
        })
        .collect();
    format!("{{{}}}", rows.join(","))
}

/// Puts every row of the batch that holds the run back on its old state, while the count of
/// rows holding the run compares to the item count with `cmp`.
///
/// The commit cleared each row's hash, so an upload of the same bytes by the same uploader may
/// have stored its own row with (uploader, old hash, old mark) since. Putting the hash back would
/// then fail the UNIQUE `media_uploader_sha256` and leave posts naming missing copies, so the
/// row goes back without it (only dedupe is lost for it). The EXISTS is a lookup on that index.
fn rows_back(name: &'static str, c: &Commit<'_>, cmp: &str) -> Sql {
    // `media.id`: inside the EXISTS a bare `id` would be the other row's.
    let old = |f: &str| format!("json_extract(?4, '$.\"' || media.id || '\".{f}')");
    let mut p = guard_params(c);
    p.push(Param::Text(old_rows_json(c.items)));
    let (sha, stripped) = (old("sha256"), old("stripped"));
    (
        name,
        format!(
            "UPDATE media SET r2_key = {}, bytes = {}, variants_json = {}, \
             sha256 = CASE WHEN EXISTS (SELECT 1 FROM media o WHERE o.uploaded_by = media.uploaded_by \
             AND o.sha256 = {sha} AND o.stripped = {stripped} AND o.id <> media.id) THEN NULL ELSE {sha} END, \
             clean_run = {}, stripped = {stripped} WHERE id IN (SELECT value FROM json_each(?1)) \
             AND clean_run = ?2 AND {HOLDING} {cmp} ?3 RETURNING id",
            old("key"),
            old("bytes"),
            old("variants_json"),
            old("run"),
        ),
        p,
    )
}

/// The statements of one commit, in order. First one row update per item: it moves the row and
/// writes the run only while the row still holds the keys and sizes the parts were staged from.
/// Then, if any of them changed nothing (another clean won, even one with the same body; a size
/// was added; the row is gone), the rows that did move go back, so the batch is all or nothing;
/// every later statement is guarded by [`GUARD`] and changes nothing either.
pub(crate) fn commit_sql(c: &Commit<'_>) -> Vec<Sql> {
    let mut out = Vec::new();
    // The cleaned original is never hashed (SHA-256 of 20 MiB would pass the Free plan's CPU
    // limit), so the row's hash is cleared: upload dedupe matches only a known hash, never NULL.
    // Every staged copy was stripped with Mode::All by the stage route, so the row is marked
    // stripped in the same update that points it at them.
    for it in c.items {
        out.push((
            "media_clean_row",
            "UPDATE media SET r2_key = ?1, bytes = ?2, variants_json = ?3, clean_run = ?7, \
             sha256 = NULL, stripped = 1 WHERE id = ?4 AND r2_key = ?5 AND variants_json = ?6"
                .to_owned(),
            vec![
                Param::Text(it.new_key.clone()),
                Param::Int(it.bytes),
                Param::Text(it.variants_json.clone()),
                Param::Int(it.id),
                Param::Text(it.old_key.clone()),
                Param::Text(it.old_variants_json.clone()),
                Param::Text(c.run.to_owned()),
            ],
        ));
    }
    // Rows only leave the run here, so once short of the count it stays short.
    out.push(rows_back("media_clean_revert", c, "<"));
    out.extend(rewrites(c, false));
    let entries: Vec<String> = c
        .items
        .iter()
        .flat_map(|it| {
            it.trash
                .iter()
                .map(move |k| format!("[{},{}]", quote(k), it.id))
        })
        .collect();
    let mut p = guard_params(c);
    p.extend([
        Param::Int(c.now),
        Param::Text(format!("[{}]", entries.join(","))),
    ]);
    out.push((
        "media_clean_trash",
        format!(
            "INSERT INTO media_trash (key, media_id, at) \
             SELECT json_extract(value, '$[0]'), json_extract(value, '$[1]'), ?4 \
             FROM json_each(?5) WHERE {GUARD} ON CONFLICT (key) DO NOTHING"
        ),
        p,
    ));
    out
}

/// The undo of a committed run whose new copies turned out missing (a discard raced it): every
/// name back, its trash rows gone, and last every row back on its old keys, all while every row
/// of the batch still holds this run. The last statement's count is read once, before it moves
/// any row (SQLite evaluates an uncorrelated subquery once; `an_undo_puts_everything_back`
/// checks it with several items). The old objects still exist: only the trash route deletes
/// them, and it refuses while any file a row names is missing.
pub(crate) fn undo_sql(c: &Commit<'_>) -> Vec<Sql> {
    let mut out = rewrites(c, true);
    let keys: Vec<String> = c.items.iter().flat_map(|it| it.trash.clone()).collect();
    let mut p = guard_params(c);
    p.push(Param::Text(json_list(&keys)));
    out.push((
        "media_clean_untrash_run",
        format!(
            "DELETE FROM media_trash WHERE key IN (SELECT value FROM json_each(?4)) AND {GUARD}"
        ),
        p,
    ));
    out.push(rows_back("media_clean_row_back", c, "="));
    out
}

pub(crate) fn json_list(keys: &[String]) -> String {
    let items: Vec<String> = keys.iter().map(|k| quote(k)).collect();
    format!("[{}]", items.join(","))
}

/// Keys among `keys` that a row names: as its `r2_key`, or in its `variants_json`. Only rows
/// already under [`CLEAN_PREFIX`] can name such a key (a commit moves the original and every
/// size together), so the read is one range of the `r2_key` index, not the whole table.
pub(crate) const IN_USE_SQL: &str = "SELECT j.value AS key FROM json_each(?1) j \
     WHERE EXISTS (SELECT 1 FROM media m WHERE m.r2_key >= ?2 AND m.r2_key < ?3 \
     AND (m.r2_key = j.value OR instr(m.variants_json, '\"' || j.value || '\"') > 0))";

/// Stems among `?1` (a JSON list of 16-hex stems) that any row's `r2_key` or `variants_json`
/// contains. Discard keeps every copy of such a stem: a run that committed, however late, has
/// its row on that stem. One pass over `media` (the outer loop), not one per stem.
pub(crate) const STEMS_IN_USE_SQL: &str = "SELECT DISTINCT s.value AS stem \
     FROM media m CROSS JOIN json_each(?1) s \
     WHERE instr(m.r2_key, s.value) > 0 OR instr(m.variants_json, s.value) > 0";

/// The first `?1` keys of `media_trash`, by item, each with its item's current `r2_key` and
/// `variants_json` (NULL when the item is gone), so the route can see those files exist before
/// it deletes anything. A key any row names, as its original or as a size, is never listed (a
/// second fence: a commit records only keys it moved the row off). The live keys are built once
/// (one pass over `media`); an invalid `variants_json` fails the whole read, so nothing goes.
/// `young` marks keys queued after `?2` (ms, as `at`), listed after all the others: the route
/// keeps them for a later call (`plumblog_model::api::CLEAN_TRASH_MIN_AGE_MS` says why).
pub(crate) const TRASH_SQL: &str = "WITH live(key) AS (SELECT r2_key FROM media \
     UNION SELECT json_extract(v.value, '$.key') FROM media m, json_each(m.variants_json) v) \
     SELECT t.key AS key, t.media_id AS media_id, m.r2_key AS r2_key, \
     m.variants_json AS variants_json, t.at > ?2 AS young \
     FROM media_trash t LEFT JOIN media m ON m.id = t.media_id \
     WHERE t.key NOT IN (SELECT key FROM live WHERE key IS NOT NULL) \
     ORDER BY young, t.media_id, t.key LIMIT ?1";

/// One row of [`TRASH_SQL`].
pub(crate) struct TrashRow {
    pub key: String,
    pub media_id: i64,
    /// The item's current `r2_key` and `variants_json`; `None` when the item was deleted.
    pub live: Option<(String, String)>,
    /// Queued too recently to delete yet.
    pub young: bool,
}

/// What is left to clean, in one statement (`GET /api/v1/media/clean/status`): items with
/// `stripped = 0` and their files (one scan of `media`; `stripped` is the server's own mark, set
/// only by an upload stripped under anonymity mode and by a clean commit; a key's shape proves
/// nothing, as a photo uploaded before the mode may have a 16-hex name and keep its GPS), the rows of every
/// table a commit scans in full (each COUNT reads its table, so this costs about one commit's
/// reads; a test holds the sum to the commit's plan), and the queued trash. An unreadable
/// `variants_json` fails the query, as in [`TRASH_SQL`]: nothing is counted on a guess.
pub(crate) const STATUS_SQL: &str = concat!(
    "SELECT COUNT(*), \
     COALESCE(SUM(1 + json_array_length(variants_json)), 0), \
     (SELECT COUNT(*) FROM posts) + (SELECT COUNT(*) FROM revisions) \
     + (SELECT COUNT(*) FROM posts_fts) + (SELECT COUNT(*) FROM comments) \
     + (SELECT COUNT(*) FROM users) + (SELECT COUNT(*) FROM series) \
     + (SELECT COUNT(*) FROM extension_options) \
     + (SELECT COUNT(*) FROM webhook_deliveries WHERE next_at_ms IS NOT NULL), \
     (SELECT COUNT(*) FROM media_trash), \
     COALESCE(SUM((SELECT COUNT(*) FROM post_media p WHERE p.media_id = media.id)), 0), \
     (SELECT COUNT(*) FROM media WHERE kind <> 'picture') \
     FROM media WHERE ",
    "stripped = 0 AND kind = 'picture'"
);

/// D1 rows a commit reads beyond the table scans [`STATUS_SQL`] counts, measured with D1's own
/// `rows_read` (worker test `media-clean.test.mjs`, "the status estimate"), rounded up so the
/// estimate is not below a real commit: a fixed part (the guard, settings, the trash insert, the
/// log), a part per item (its row and the guard's lookups) and a part per post that shows an
/// item (the post's rewrite, its search row and revisions), and a part per
/// file (a 9-file item cost about one more read a file in the trash insert). A post that only links an item is
/// not counted: the status cannot find it without a scan.
const ROWS_FIXED: i64 = 25;
const ROWS_PER_ITEM: i64 = 3;
const ROWS_PER_POST: i64 = 22;
const ROWS_PER_FILE: i64 = 1;

/// Items of one batch as the client packs them: the item cap, or the file cap over the files an
/// item has on average (one division, so items of 4 and 5 files pack 4), and no more than are left.
fn batch_items(left: i64, objects_left: i64) -> i64 {
    let by_files = i64::try_from(plumblog_model::api::MAX_CLEAN_COMMIT_OBJECTS)
        .unwrap_or(i64::MAX)
        .saturating_mul(left)
        / objects_left.max(1);
    by_files
        .clamp(
            1,
            i64::try_from(plumblog_model::api::MAX_CLEAN_COMMIT_ITEMS).unwrap_or(i64::MAX),
        )
        .min(left)
}

/// `rows_per_batch` of a run: the scans plus one typical batch. `refs` is the posts showing the
/// items left (`post_media` rows), spread evenly over them.
fn rows_per_batch(scans: i64, left: i64, objects_left: i64, refs: i64) -> i64 {
    let items = batch_items(left, objects_left);
    let share = |n: i64| {
        if left > 0 {
            n.saturating_mul(items).saturating_add(left - 1) / left
        } else {
            0
        }
    };
    let (posts, files) = (share(refs), share(objects_left));
    scans
        .saturating_add(ROWS_FIXED)
        .saturating_add(ROWS_PER_ITEM.saturating_mul(items))
        .saturating_add(ROWS_PER_POST.saturating_mul(posts))
        .saturating_add(ROWS_PER_FILE.saturating_mul(files))
}

/// [`STATUS_SQL`] without the table COUNTs: the default of the status route, which a settings
/// screen calls, so it reads only `media` and `media_trash`.
pub(crate) const STATUS_CHEAP_SQL: &str = concat!(
    "SELECT COUNT(*), \
     COALESCE(SUM(1 + json_array_length(variants_json)), 0), \
     (SELECT COUNT(*) FROM media_trash), \
     (SELECT COUNT(*) FROM media WHERE kind <> 'picture') \
     FROM media WHERE ",
    "stripped = 0 AND kind = 'picture'"
);

/// One row of [`STATUS_SQL`] (`rows_per_batch` is `None` for [`STATUS_CHEAP_SQL`]).
pub(crate) struct CleanStatus {
    pub left: i64,
    pub objects_left: i64,
    pub rows_per_batch: Option<i64>,
    pub trash_queued: i64,
    /// Files and videos: never cleaned (their metadata cannot be removed), so not in `left`.
    pub files_kept: i64,
}

pub(crate) const UNTRASH_SQL: &str =
    "DELETE FROM media_trash WHERE key IN (SELECT value FROM json_each(?1))";

fn js(p: &Param) -> Result<JsValue> {
    match p {
        Param::Text(t) => Ok(text(t)),
        Param::Int(n) => int(*n),
    }
}

impl D1Store {
    fn param_stmt(&self, name: &'static str, sql: &str, params: &[Param]) -> Result<Stmt> {
        let values = params.iter().map(js).collect::<Result<Vec<_>>>()?;
        self.stmt(name, sql, &values)
    }

    /// The rows of the items a commit names, each with its `clean_run`, in one read by primary
    /// key (a batch reads them all in one subrequest).
    pub(crate) async fn media_for_clean(
        &self,
        ids: &[i64],
    ) -> Result<Vec<(Media, Option<String>)>> {
        let list: Vec<String> = ids.iter().map(i64::to_string).collect();
        let s = self.stmt(
            "media_for_clean",
            &format!(
                "SELECT {MEDIA_COLS}, clean_run FROM media \
                 WHERE id IN (SELECT value FROM json_each(?1))"
            ),
            &[text(&format!("[{}]", list.join(",")))],
        )?;
        let mut out = Vec::new();
        for mut r in self.rows(s).await? {
            let m = read_media(&mut r)?;
            out.push((m, r.opt_text()?));
        }
        Ok(out)
    }

    /// Runs one commit as one batch. Answers the ids whose row no longer held the old keys or
    /// sizes (another clean committed, a size was added, the row is gone); when there is any,
    /// the batch changed nothing.
    pub(crate) async fn commit_media_clean(&self, c: &Commit<'_>) -> Result<(Vec<i64>, Rows)> {
        let mut stmts = Vec::new();
        for (name, sql, params) in commit_sql(c) {
            stmts.push(self.param_stmt(name, &sql, &params)?);
        }
        let results = self.batch("media_clean_commit", stmts).await?;
        if results.len() < c.items.len() {
            return Err(storage("media_clean_commit", "no result for a row update"));
        }
        let mut lost = Vec::new();
        for (it, r) in c.items.iter().zip(&results) {
            // One row by id; D1's change count adds rows triggers wrote (migration 0039).
            if Self::changes("media_clean_row", r)? == 0 {
                lost.push(it.id);
            }
        }
        Ok((lost, rows_of(&results)))
    }

    /// Undoes a committed run ([`undo_sql`]); `false` when its rows no longer held it.
    pub(crate) async fn undo_media_clean(&self, c: &Commit<'_>) -> Result<bool> {
        let mut stmts = Vec::new();
        for (name, sql, params) in undo_sql(c) {
            stmts.push(self.param_stmt(name, &sql, &params)?);
        }
        let results = self.batch("media_clean_undo", stmts).await?;
        let last = results
            .last()
            .ok_or_else(|| storage("media_clean_undo", "no result for the row update"))?;
        // Rows it moved, by RETURNING: D1's change count adds rows triggers wrote (0039).
        let moved: Vec<HashMap<String, serde_json::Value>> = last
            .results()
            .map_err(|e| storage("media_clean_row_back", &e.to_string()))?;
        Ok(moved.len() == c.items.len())
    }

    /// See [`IN_USE_SQL`].
    pub(crate) async fn media_keys_in_use(&self, keys: &[String]) -> Result<Vec<String>> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let s = self.stmt(
            "media_keys_in_use",
            IN_USE_SQL,
            &[text(&json_list(keys)), text(CLEAN_PREFIX), text(CLEAN_END)],
        )?;
        let mut out = Vec::new();
        for mut r in self.rows(s).await? {
            out.push(r.text()?);
        }
        Ok(out)
    }

    /// See [`STEMS_IN_USE_SQL`].
    pub(crate) async fn media_stems_in_use(&self, stems: &[String]) -> Result<Vec<String>> {
        if stems.is_empty() {
            return Ok(Vec::new());
        }
        let s = self.stmt(
            "media_stems_in_use",
            STEMS_IN_USE_SQL,
            &[text(&json_list(stems))],
        )?;
        let mut out = Vec::new();
        for mut r in self.rows(s).await? {
            out.push(r.text()?);
        }
        Ok(out)
    }

    /// See [`TRASH_SQL`].
    pub(crate) async fn media_trash(&self, limit: i64, young_after: i64) -> Result<Vec<TrashRow>> {
        let s = self.stmt("media_trash", TRASH_SQL, &[int(limit)?, int(young_after)?])?;
        let mut out = Vec::new();
        for mut r in self.rows(s).await? {
            let key = r.text()?;
            let media_id = r.int()?;
            let r2_key = r.opt_text()?;
            let variants_json = r.opt_text()?;
            let young = r.int()? != 0;
            out.push(TrashRow {
                key,
                media_id,
                live: r2_key.zip(variants_json),
                young,
            });
        }
        Ok(out)
    }

    /// See [`STATUS_SQL`]; `cost` also counts the rows a commit scans.
    pub(crate) async fn media_clean_status(&self, cost: bool) -> Result<CleanStatus> {
        let s = self.stmt(
            "media_clean_status",
            if cost { STATUS_SQL } else { STATUS_CHEAP_SQL },
            &[],
        )?;
        let mut r = self
            .rows(s)
            .await?
            .pop()
            .ok_or_else(|| storage("media_clean_status", "no row"))?;
        let (left, objects_left) = (r.int()?, r.int()?);
        let scans = if cost { Some(r.int()?) } else { None };
        let trash_queued = r.int()?;
        let refs = if cost { r.int()? } else { 0 };
        let files_kept = r.int()?;
        Ok(CleanStatus {
            left,
            objects_left,
            rows_per_batch: scans.map(|n| rows_per_batch(n, left, objects_left, refs)),
            trash_queued,
            files_kept,
        })
    }

    /// Forgets trash keys whose objects are deleted.
    pub(crate) async fn media_untrash(&self, keys: &[String]) -> Result<()> {
        if keys.is_empty() {
            return Ok(());
        }
        let s = self.stmt("media_untrash", UNTRASH_SQL, &[text(&json_list(keys))])?;
        self.exec(s).await.map(drop)
    }

    /// `MediaStore::replace_media_variants`, but only while the row still holds `r2_key`, the
    /// original the new size was made from and named after: a clean committed in between moved
    /// the item, and appending this size would put the old name back in a cleaned row.
    /// `MediaCleanConflict` then; `Conflict` when only the sizes changed (re-read and retry).
    /// `stripped`: the new size was stripped with `Mode::All`; when it was not, the row's
    /// `stripped` mark goes to 0 (one file it names may now carry metadata), else it stays.
    pub(crate) async fn replace_media_variants_at(
        &self,
        id: MediaId,
        r2_key: &str,
        expected: &str,
        new: &str,
        stripped: bool,
    ) -> Result<()> {
        let s = self.stmt(
            "replace_media_variants",
            // A row losing its mark drops its hash, as in `replace_media_variants` (d1/media.rs).
            "UPDATE media SET variants_json = ?4, stripped = stripped AND ?5, \
             sha256 = CASE WHEN stripped = 1 AND ?5 = 0 THEN NULL ELSE sha256 END \
             WHERE id = ?1 AND variants_json = ?2 AND r2_key = ?3",
            &[
                bound(id.0),
                text(expected),
                text(r2_key),
                text(new),
                flag(stripped),
            ],
        )?;
        let results = self.batch("replace_media_variants", vec![s]).await?;
        // One row by id; D1's change count adds rows triggers wrote (migration 0039).
        if Self::changes("replace_media_variants", &results[0])? > 0 {
            return Ok(());
        }
        let now = plumblog_store::MediaStore::get_media(self, id).await?;
        Err(if now.r2_key == r2_key {
            Error::new(
                ErrorCode::Conflict,
                format!("media {} variants changed since read", id.0),
            )
        } else {
            Error::new(
                ErrorCode::MediaCleanConflict,
                format!(
                    "media {} was cleaned while the size was added: add it again",
                    id.0
                ),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::{Connection, params_from_iter, types::Value};

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../migrations");
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "sql"))
            .collect();
        files.sort();
        for f in files {
            c.execute_batch(&std::fs::read_to_string(&f).unwrap())
                .unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        }
        c.execute_batch(
            "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) \
             VALUES (1, 'u', 'u', 'U', 'owner', 0, 0); \
             INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, uploaded_by, created_at, sha256) VALUES \
               (7, 'media/r/heron.jpg', 'image/jpeg', 10, 64, 48, '[{\"key\":\"media/r/heron-480-aa.avif\"}]', 1, 0, 'old'), \
               (8, 'media/q/other.jpg', 'image/jpeg', 10, 64, 48, '[]', 1, 0, 'same'); \
             INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) VALUES \
               (1, 'post', 1, 'en', 'a', 'published', 1, 1, 't', '![x](/media/7/heron.jpg) /media/7/heron-480-aa.avif /media/70/heron.jpg', '<img src=\"/media/7/heron.jpg\" srcset=\"/media/7/heron-480-aa.avif 480w\">', 0, 0), \
               (2, 'post', 2, 'en', 'b', 'draft', NULL, 1, 't', '/media/7/heron.jpg', 'h', 0, 0); \
             INSERT INTO post_media (post_id, media_id) VALUES (1, 7); \
             INSERT INTO revisions (post_id, title, markdown, created_at) VALUES (1, 't', 'old ![x](/media/7/heron.jpg)', 0); \
             INSERT INTO posts_fts (rowid, title, body) VALUES (1, 't', 'see /media/7/heron.jpg'); \
             INSERT INTO settings (key, value_json, updated_at) VALUES ('site_icon', '\"/media/7/heron.jpg\"', 0), ('site_title', '\"/media/7/heron.jpg\"', 0); \
             INSERT INTO extension_options (owner_kind, owner_id, key, value_json, updated_at) VALUES ('theme', 'spring', 'logo', '\"/media/7/heron-480-aa.avif\"', 0);",
        )
        .unwrap();
        c
    }

    /// Runs `stmts`; the rows changed by each.
    fn run(c: &Connection, stmts: Vec<Sql>) -> Vec<usize> {
        stmts
            .into_iter()
            .map(|(_, sql, params)| {
                let values: Vec<Value> = params
                    .iter()
                    .map(|p| match p {
                        Param::Text(t) => Value::Text(t.clone()),
                        Param::Int(n) => Value::Integer(*n),
                    })
                    .collect();
                if sql.contains(" RETURNING ") {
                    // Its rows are the rows it changed, as the Worker counts them.
                    let mut st = c.prepare(&sql).unwrap();
                    let rows = st.query_map(params_from_iter(values), |_| Ok(())).unwrap();
                    rows.count()
                } else {
                    c.execute(&sql, params_from_iter(values)).unwrap()
                }
            })
            .collect()
    }

    fn names() -> Vec<(String, String)> {
        vec![
            ("heron.jpg".into(), "0123456789abcdef.jpg".into()),
            (
                "heron-480-aa.avif".into(),
                "0123456789abcdef-480-bb.avif".into(),
            ),
        ]
    }

    fn trash() -> Vec<String> {
        vec![
            "media/r/heron.jpg".to_owned(),
            "media/r/heron-480-aa.avif".to_owned(),
        ]
    }

    /// Item 7 (heron.jpg and one size) as the tests commit it.
    fn heron() -> Item {
        Item {
            id: 7,
            old_key: "media/r/heron.jpg".into(),
            old_variants_json: "[{\"key\":\"media/r/heron-480-aa.avif\"}]".into(),
            old_bytes: 10,
            old_sha256: Some("old".into()),
            old_run: None,
            old_stripped: false,
            new_key: "media-clean/n/0123456789abcdef.jpg".into(),
            bytes: 9,
            variants_json: "[{\"key\":\"media-clean/n/0123456789abcdef-480-bb.avif\"}]".into(),
            names: names(),
            trash: trash(),
        }
    }

    /// Item 8 (other.jpg, no size).
    fn other() -> Item {
        Item {
            id: 8,
            old_key: "media/q/other.jpg".into(),
            old_variants_json: "[]".into(),
            old_bytes: 10,
            old_sha256: Some("same".into()),
            old_run: None,
            old_stripped: false,
            new_key: "media-clean/m/fedcba9876543210.jpg".into(),
            bytes: 8,
            variants_json: "[]".into(),
            names: vec![("other.jpg".into(), "fedcba9876543210.jpg".into())],
            trash: vec!["media/q/other.jpg".into()],
        }
    }

    fn commit<'a>(run: &'a str, items: &'a [Item]) -> Commit<'a> {
        Commit { run, items, now: 5 }
    }

    fn one(c: &Connection, sql: &str) -> String {
        c.query_row(sql, [], |r| r.get::<_, String>(0)).unwrap()
    }

    /// Everything a commit may touch, as one string.
    fn snapshot(c: &Connection) -> String {
        format!(
            "{} {}",
            texts(c),
            one(c, "SELECT group_concat(version) FROM posts")
        )
    }

    /// [`snapshot`] without post versions.
    fn texts(c: &Connection) -> String {
        one(
            c,
            "SELECT (SELECT group_concat(markdown || html || excerpt) FROM posts) || \
             (SELECT group_concat(markdown) FROM revisions) || \
             coalesce((SELECT group_concat(body || coalesce(body_html, '-')) FROM comments), '-') || \
             (SELECT group_concat(bio) FROM users) || \
             coalesce((SELECT group_concat(description) FROM series), '-') || \
             coalesce((SELECT group_concat(payload) FROM webhook_deliveries), '-') || \
             (SELECT group_concat(value_json) FROM settings) || \
             (SELECT group_concat(value_json) FROM extension_options) || \
             coalesce((SELECT group_concat(key) FROM media_trash), '-') || \
             (SELECT group_concat(body) FROM posts_fts) || \
             (SELECT group_concat(r2_key || bytes || variants_json || coalesce(sha256, '-')) FROM media)",
        )
    }

    /// Places that name item 7 without a `post_media` row: a post that only links it (relative
    /// and absolute), an excerpt, a revision of a post that no longer uses it, comments, a bio,
    /// a series, webhook payloads; and a post naming only an unrelated file under `/media/7/`.
    fn stores(c: &Connection) {
        c.execute_batch(
            "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, excerpt, created_at, updated_at) VALUES \
               (3, 'post', 3, 'en', 'c', 'published', 1, 1, 't', '[o](/media/7/heron.jpg) https://blog.example/media/7/heron-480-aa.avif', '<a href=\"https://blog.example/media/7/heron.jpg\">o</a>', '', 0, 0), \
               (4, 'post', 4, 'en', 'd', 'published', 1, 1, 't', 'none', 'none', 'see /media/7/heron.jpg', 0, 0), \
               (5, 'post', 5, 'en', 'e', 'published', 1, 1, 't', '/media/7/unrelated.png', 'x', '', 0, 0); \
             INSERT INTO revisions (post_id, title, markdown, created_at) VALUES (5, 't', 'was ![x](/media/7/heron-480-aa.avif)', 0); \
             INSERT INTO posts_fts (rowid, title, body) VALUES (3, 't', 'o https://blog.example/media/7/heron.jpg'); \
             INSERT INTO comments (id, post_id, author_name, body, body_html, status, created_at) VALUES \
               (1, 3, 'a', 'see /media/7/heron.jpg', NULL, 'approved', 0), \
               (2, 3, 'b', 'x', '<a href=\"/media/7/heron-480-aa.avif\">x</a>', 'approved', 0), \
               (3, 3, 'c', '/media/70/heron.jpg', NULL, 'approved', 0); \
             UPDATE users SET bio = 'me /media/7/heron.jpg' WHERE id = 1; \
             INSERT INTO series (id, slug, title, description) VALUES (1, 's', 'S', '![b](/media/7/heron.jpg)'); \
             INSERT INTO webhooks (id, url, events, secret, created_at) VALUES (1, 'https://h.example', 'post.published', 'k', 0); \
             INSERT INTO webhook_deliveries (id, webhook_id, msg_id, event, payload, next_at_ms, created_at_ms) VALUES \
               (1, 1, 'm1', 'post.published', '{\"md\":\"/media/7/heron.jpg\"}', 9, 0), \
               (2, 1, 'm2', 'post.published', '{\"md\":\"/media/7/heron.jpg\"}', NULL, 0);",
        )
        .unwrap();
    }

    #[test]
    fn rows_are_picked_by_their_text_not_by_post_media() {
        let c = db();
        stores(&c);
        let items = [heron()];
        run(&c, commit_sql(&commit("r1", &items)));
        let q = |sql: &str| one(&c, sql);
        assert_eq!(
            q("SELECT markdown || ' | ' || html || ' | ' || version FROM posts WHERE id = 3"),
            "[o](/media/7/0123456789abcdef.jpg) https://blog.example/media/7/0123456789abcdef-480-bb.avif \
             | <a href=\"https://blog.example/media/7/0123456789abcdef.jpg\">o</a> | 2",
            "a link-only post, relative and absolute"
        );
        assert_eq!(
            q("SELECT excerpt || ' | ' || version FROM posts WHERE id = 4"),
            "see /media/7/0123456789abcdef.jpg | 2",
            "an excerpt alone selects the post and moves its version"
        );
        assert_eq!(
            q("SELECT markdown || ' | ' || version FROM posts WHERE id = 5"),
            "/media/7/unrelated.png | 1",
            "no old name: the version stays"
        );
        assert_eq!(
            q("SELECT markdown FROM revisions WHERE post_id = 5"),
            "was ![x](/media/7/0123456789abcdef-480-bb.avif)",
            "a revision of a post that no longer uses the item"
        );
        assert_eq!(
            q("SELECT body FROM posts_fts WHERE rowid = 3"),
            "o https://blog.example/media/7/0123456789abcdef.jpg"
        );
        assert_eq!(
            q("SELECT group_concat(body || ':' || coalesce(body_html, '-'), ' | ') FROM comments"),
            "see /media/7/0123456789abcdef.jpg:- \
             | x:<a href=\"/media/7/0123456789abcdef-480-bb.avif\">x</a> | /media/70/heron.jpg:-"
        );
        assert_eq!(
            q("SELECT bio FROM users WHERE id = 1"),
            "me /media/7/0123456789abcdef.jpg"
        );
        assert_eq!(
            q("SELECT description FROM series"),
            "![b](/media/7/0123456789abcdef.jpg)"
        );
        assert_eq!(
            q("SELECT group_concat(payload, ' | ') FROM webhook_deliveries"),
            "{\"md\":\"/media/7/0123456789abcdef.jpg\"} | {\"md\":\"/media/7/heron.jpg\"}",
            "only the delivery still to be sent"
        );
    }

    #[test]
    fn rewrite_nests_replace_from_the_given_param() {
        assert_eq!(rewrite("x", 0, 3), "x");
        assert_eq!(rewrite("md", 2, 3), "REPLACE(REPLACE(md, ?3, ?4), ?5, ?6)");
    }

    #[test]
    fn a_commit_moves_the_row_and_rewrites_every_name_once() {
        let c = db();
        let items = [heron()];
        assert_eq!(run(&c, commit_sql(&commit("r1", &items)))[0], 1);
        // The cleaned original is not hashed: its row holds no hash (NULL never dedupes).
        assert_eq!(
            c.query_row(
                "SELECT r2_key, bytes, sha256 IS NULL, clean_run FROM media WHERE id = 7",
                [],
                |r| Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, String>(3)?
                ))
            )
            .unwrap(),
            (
                "media-clean/n/0123456789abcdef.jpg".into(),
                9,
                true,
                "r1".into()
            )
        );
        assert_eq!(
            one(&c, "SELECT markdown FROM posts WHERE id = 1"),
            "![x](/media/7/0123456789abcdef.jpg) /media/7/0123456789abcdef-480-bb.avif /media/70/heron.jpg",
            "another item's path is left alone"
        );
        assert_eq!(
            one(&c, "SELECT html FROM posts WHERE id = 1"),
            "<img src=\"/media/7/0123456789abcdef.jpg\" srcset=\"/media/7/0123456789abcdef-480-bb.avif 480w\">"
        );
        assert_eq!(
            one(&c, "SELECT CAST(version AS TEXT) FROM posts WHERE id = 1"),
            "2"
        );
        // Not in post_media (it only names the file as text): still rewritten.
        assert_eq!(
            one(&c, "SELECT markdown FROM posts WHERE id = 2"),
            "/media/7/0123456789abcdef.jpg"
        );
        assert_eq!(
            one(&c, "SELECT markdown FROM revisions"),
            "old ![x](/media/7/0123456789abcdef.jpg)"
        );
        assert_eq!(
            one(&c, "SELECT body FROM posts_fts WHERE rowid = 1"),
            "see /media/7/0123456789abcdef.jpg"
        );
        assert_eq!(
            one(
                &c,
                "SELECT value_json FROM settings WHERE key = 'site_icon'"
            ),
            "\"/media/7/0123456789abcdef.jpg\""
        );
        assert_eq!(
            one(
                &c,
                "SELECT value_json FROM settings WHERE key = 'site_title'"
            ),
            "\"/media/7/heron.jpg\"",
            "only site_icon and site_image hold media paths"
        );
        assert_eq!(
            one(&c, "SELECT value_json FROM extension_options"),
            "\"/media/7/0123456789abcdef-480-bb.avif\""
        );
        assert_eq!(
            one(
                &c,
                "SELECT group_concat(key || ':' || media_id, ' ') FROM media_trash"
            ),
            "media/r/heron-480-aa.avif:7 media/r/heron.jpg:7"
        );
    }

    /// An old name that is the start of the new stem (`1`, possible through the API): the
    /// chained REPLACE rewrites `/media/7/1` again inside the size's new path, so the commit
    /// must refuse such a batch before it runs.
    #[test]
    fn an_old_path_inside_a_new_path_breaks_links_so_it_is_refused() {
        let c = db();
        let size_new = "1f3a5c7e9b0d2f4a-480-bb.avif";
        c.execute_batch(
            "UPDATE media SET r2_key = 'media/r/1' WHERE id = 7; \
             UPDATE posts SET markdown = '![x](/media/7/1) /media/7/heron-480-aa.avif' WHERE id = 1;",
        )
        .unwrap();
        let mut it = heron();
        it.old_key = "media/r/1".into();
        it.new_key = "media-clean/n/1f3a5c7e9b0d2f4a.jpg".into();
        it.variants_json = format!("[{{\"key\":\"media-clean/n/{size_new}\"}}]");
        it.names = vec![
            ("1".into(), "1f3a5c7e9b0d2f4a.jpg".into()),
            ("heron-480-aa.avif".into(), size_new.into()),
        ];
        let items = [it];
        assert_eq!(path_clash(&items), Some(7), "the commit refuses this batch");
        assert_eq!(path_clash(&[heron(), other()]), None, "no false alarm");
        // Why: run anyway, the size's link is rewritten twice and points nowhere.
        run(&c, commit_sql(&commit("r1", &items)));
        assert_eq!(
            one(&c, "SELECT markdown FROM posts WHERE id = 1"),
            "![x](/media/7/1f3a5c7e9b0d2f4a.jpg) \
             /media/7/1f3a5c7e9b0d2f4a.jpgf3a5c7e9b0d2f4a-480-bb.avif"
        );
        // The undo direction: a new path inside an old one.
        let mut back = heron();
        back.names = vec![(
            "0123456789abcdef.jpg.old".into(),
            "0123456789abcdef.jpg".into(),
        )];
        assert_eq!(path_clash(&[back]), Some(7));
    }

    /// The loser of two commits changes nothing, even when both sent the same body (the row's
    /// new state is then the same, but its run is the winner's).
    #[test]
    fn a_losing_commit_changes_nothing_even_with_the_same_body() {
        let c = db();
        let items = [heron()];
        assert_eq!(run(&c, commit_sql(&commit("winner", &items)))[0], 1);
        // The winner deletes its old objects and forgets them.
        c.execute_batch("DELETE FROM media_trash").unwrap();
        let won = snapshot(&c);
        let changed = run(&c, commit_sql(&commit("loser", &items)));
        assert!(changed.iter().all(|n| *n == 0), "{changed:?}");
        assert_eq!(snapshot(&c), won);
        let loser = vec![("heron.jpg".to_owned(), "fedcba9876543210.jpg".to_owned())];
        let mut o = heron();
        o.names = loser;
        o.new_key = "media-clean/l/fedcba9876543210.jpg".into();
        let others = [o];
        assert!(
            run(&c, commit_sql(&commit("other", &others)))
                .iter()
                .all(|n| *n == 0)
        );
        assert_eq!(snapshot(&c), won);
    }

    /// Two items: the undo's last statement reads its count once, so both rows go back.
    #[test]
    fn an_undo_puts_everything_back() {
        let c = db();
        stores(&c);
        c.execute_batch(
            "UPDATE posts SET markdown = markdown || ' /media/8/other.jpg' WHERE id = 2; \
             UPDATE comments SET body = body || ' /media/8/other.jpg' WHERE id = 1;",
        )
        .unwrap();
        let before = texts(&c);
        let items = [heron(), other()];
        let cm = commit("r1", &items);
        run(&c, commit_sql(&cm));
        assert_ne!(texts(&c), before);
        // Another run's undo does nothing.
        assert!(
            run(&c, undo_sql(&commit("r2", &items)))
                .iter()
                .all(|n| *n == 0)
        );
        assert_eq!(*run(&c, undo_sql(&cm)).last().unwrap(), 2);
        // Same text everywhere; post versions moved twice (each a change an editor must see).
        assert_eq!(texts(&c), before);
        assert_eq!(
            one(
                &c,
                "SELECT group_concat(version) FROM posts WHERE id IN (1, 2)"
            ),
            "3,3"
        );
        assert_eq!(
            one(
                &c,
                "SELECT group_concat(coalesce(clean_run, '-') || sha256) FROM media WHERE id IN (7, 8)"
            ),
            "-old,-same"
        );
    }

    /// The `stripped` mark: a commit sets it on every row in the row update; its undo and a
    /// reverted batch put back each row's own old value (0 on one, 1 on the other here).
    #[test]
    fn a_commit_marks_rows_stripped_and_its_undo_or_revert_puts_the_old_mark_back() {
        let marks = |c: &Connection| {
            one(
                c,
                "SELECT group_concat(stripped) FROM (SELECT stripped FROM media WHERE id IN (7, 8) ORDER BY id)",
            )
        };
        let c = db();
        c.execute_batch("UPDATE media SET stripped = 1 WHERE id = 8")
            .unwrap();
        let mut o = other();
        o.old_stripped = true;
        let items = [heron(), o];
        let cm = commit("r1", &items);
        run(&c, commit_sql(&cm));
        assert_eq!(marks(&c), "1,1", "the commit marks both rows");
        assert_eq!(*run(&c, undo_sql(&cm)).last().unwrap(), 2);
        assert_eq!(marks(&c), "0,1", "the undo puts each row's old mark back");

        // Item 8 lost its race (a size was added): item 7's row update ran, then the revert.
        let c = db();
        c.execute_batch(
            "UPDATE media SET stripped = 1, variants_json = '[{\"key\":\"x\"}]' WHERE id = 8",
        )
        .unwrap();
        let changed = run(&c, commit_sql(&commit("r2", &items)));
        assert_eq!(
            changed[..3],
            [1, 0, 1],
            "row 7 moved, row 8 lost, row 7 reverted"
        );
        assert_eq!(
            marks(&c),
            "0,1",
            "a reverted batch leaves every mark as it was"
        );
    }

    /// A row of the same uploader with item 7's old hash and mark, as an upload of the same
    /// bytes stores it while a commit holds item 7's hash cleared.
    const SAME_BYTES: &str = "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, uploaded_by, created_at, sha256, stripped) VALUES \
         (20, 'media/s/heron.jpg', 'image/jpeg', 10, 64, 48, '[]', 1, 1, 'old', 0)";

    /// Row 7 back on its old keys without its hash (row 20 holds it), row 8 with its own, row
    /// 20 untouched: id, key, hash, mark, run.
    const BACK_WITHOUT_HASH: &str =
        "7:media/r/heron.jpg:-:0:- 8:media/q/other.jpg:same:0:- 20:media/s/heron.jpg:old:0:-";

    fn hash_rows(c: &Connection) -> String {
        one(
            c,
            "SELECT group_concat(id || ':' || r2_key || ':' || coalesce(sha256, '-') || ':' || stripped || ':' || coalesce(clean_run, '-'), ' ') \
             FROM (SELECT * FROM media WHERE id IN (7, 8, 20) ORDER BY id)",
        )
    }

    /// An upload of the same bytes lands between a commit and its undo: putting the old hash
    /// back would fail the UNIQUE index and leave posts naming missing copies.
    #[test]
    fn an_undo_after_a_same_bytes_upload_goes_back_without_the_hash() {
        let c = db();
        let items = [heron(), other()];
        let cm = commit("r1", &items);
        run(&c, commit_sql(&cm));
        c.execute_batch(SAME_BYTES).unwrap();
        assert_eq!(*run(&c, undo_sql(&cm)).last().unwrap(), 2);
        assert_eq!(hash_rows(&c), BACK_WITHOUT_HASH);
    }

    /// The revert of a batch with a lost item (8: a size was added) while another row holds
    /// item 7's old hash. A D1 batch is one transaction, so this stands in for a body whose old
    /// hash another row holds by the time the batch runs.
    #[test]
    fn a_revert_after_a_same_bytes_upload_goes_back_without_the_hash() {
        let c = db();
        c.execute_batch("UPDATE media SET variants_json = '[{\"key\":\"x\"}]' WHERE id = 8")
            .unwrap();
        let items = [heron(), other()];
        let mut stmts = commit_sql(&commit("r2", &items));
        let rest = stmts.split_off(2);
        assert_eq!(run(&c, stmts), [1, 0], "row 7 moved, row 8 lost");
        c.execute_batch(SAME_BYTES).unwrap();
        assert_eq!(run(&c, rest)[0], 1, "row 7 reverted");
        assert_eq!(hash_rows(&c), BACK_WITHOUT_HASH);
    }

    /// The hash check in the statements that put rows back is an index lookup, not a scan.
    #[test]
    fn the_hash_check_of_rows_back_searches_the_index() {
        let c = db();
        let items = [heron()];
        let (_, sql, params) = rows_back("t", &commit("r", &items), "=");
        let values: Vec<Value> = params
            .iter()
            .map(|p| match p {
                Param::Text(t) => Value::Text(t.clone()),
                Param::Int(n) => Value::Integer(*n),
            })
            .collect();
        let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let plan: Vec<String> = st
            .query_map(params_from_iter(values), |r| r.get::<_, String>(3))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        let plan = plan.join("\n");
        println!("{plan}");
        assert!(
            plan.contains("SEARCH o USING COVERING INDEX media_uploader_sha256")
                || plan.contains("SEARCH o USING INDEX media_uploader_sha256"),
            "{plan}"
        );
        assert!(!plan.contains("SCAN o"), "{plan}");
    }

    #[test]
    fn a_size_added_after_staging_makes_the_commit_lose() {
        let c = db();
        let mut h = heron();
        h.trash = Vec::new();
        let items = [h];
        c.execute_batch(
            "UPDATE media SET variants_json = '[{\"key\":\"x\"},{\"key\":\"y\"}]' WHERE id = 7",
        )
        .unwrap();
        assert!(
            run(&c, commit_sql(&commit("r", &items)))
                .iter()
                .all(|n| *n == 0)
        );
        assert_eq!(
            one(&c, "SELECT r2_key FROM media WHERE id = 7"),
            "media/r/heron.jpg"
        );
    }

    /// Two items in one batch: one statement (one scan) per table renames both, a post naming
    /// both moves its version once, and the trash gets every old key with its item.
    #[test]
    fn a_batch_renames_every_item_in_one_statement_per_table() {
        let c = db();
        c.execute_batch(
            "UPDATE posts SET markdown = markdown || ' /media/8/other.jpg' WHERE id = 1; \
             INSERT INTO comments (id, post_id, author_name, body, status, created_at) VALUES \
               (1, 1, 'a', '/media/8/other.jpg and /media/7/heron.jpg', 'approved', 0);",
        )
        .unwrap();
        let items = [heron(), other()];
        let stmts = commit_sql(&commit("b", &items));
        assert_eq!(
            stmts.iter().filter(|s| s.0 == "media_clean_posts").count(),
            1
        );
        let changed = run(&c, stmts);
        assert_eq!(&changed[..3], &[1, 1, 0], "both rows move, none goes back");
        assert_eq!(
            one(
                &c,
                "SELECT markdown || ' | ' || version FROM posts WHERE id = 1"
            ),
            "![x](/media/7/0123456789abcdef.jpg) /media/7/0123456789abcdef-480-bb.avif \
             /media/70/heron.jpg /media/8/fedcba9876543210.jpg | 2"
        );
        assert_eq!(
            one(&c, "SELECT body FROM comments WHERE id = 1"),
            "/media/8/fedcba9876543210.jpg and /media/7/0123456789abcdef.jpg"
        );
        assert_eq!(
            one(
                &c,
                "SELECT group_concat(key || ':' || media_id, ' ') FROM media_trash"
            ),
            "media/q/other.jpg:8 media/r/heron-480-aa.avif:7 media/r/heron.jpg:7"
        );
    }

    /// A batch of three whose middle item lost (a size was added since it was staged): the rows
    /// of the other two go back in the same batch, to their old run too, and nothing else
    /// changes for any of the three.
    #[test]
    fn a_batch_with_one_lost_item_changes_nothing_for_any() {
        let c = db();
        stores(&c);
        c.execute_batch(
            "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, uploaded_by, created_at, sha256, clean_run) VALUES \
               (9, 'media/z/third.png', 'image/png', 10, 64, 48, '[]', 1, 0, 'third', 'earlier'); \
             UPDATE posts SET markdown = markdown || ' /media/8/other.jpg /media/9/third.png' WHERE id = 2; \
             INSERT INTO revisions (post_id, title, markdown, created_at) VALUES (2, 't', '/media/9/third.png', 0); \
             UPDATE comments SET body = body || ' /media/8/other.jpg' WHERE id = 1; \
             UPDATE media SET variants_json = '[{\"key\":\"media/q/other-480-cc.avif\"}]' WHERE id = 8;",
        )
        .unwrap();
        let state = |c: &Connection| {
            format!(
                "{} {}",
                snapshot(c),
                one(
                    c,
                    "SELECT group_concat(coalesce(clean_run, '-')) FROM (SELECT clean_run FROM media ORDER BY id)"
                )
            )
        };
        let before = state(&c);
        let third = Item {
            id: 9,
            old_key: "media/z/third.png".into(),
            old_variants_json: "[]".into(),
            old_bytes: 10,
            old_sha256: Some("third".into()),
            old_run: Some("earlier".into()),
            old_stripped: false,
            new_key: "media-clean/t/1111111111111111.png".into(),
            bytes: 7,
            variants_json: "[]".into(),
            names: vec![("third.png".into(), "1111111111111111.png".into())],
            trash: vec!["media/z/third.png".into()],
        };
        let items = [heron(), other(), third];
        let changed = run(&c, commit_sql(&commit("batch", &items)));
        assert_eq!(&changed[..3], &[1, 0, 1], "7 and 9 moved, 8 lost");
        assert!(changed[4..].iter().all(|n| *n == 0), "{changed:?}");
        assert_eq!(state(&c), before);
    }

    #[test]
    fn in_use_finds_cleaned_originals_and_sizes_only() {
        let c = db();
        c.execute_batch(
            "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, created_at) VALUES \
             (9, 'media-clean/a/0123456789abcdef.jpg', 'image/jpeg', 1, 1, 1, \
              '[{\"key\":\"media-clean/a/0123456789abcdef-480-cc.avif\"}]', 0)",
        )
        .unwrap();
        let keys = [
            "media-clean/a/0123456789abcdef.jpg",
            "media-clean/a/0123456789abcdef-480-cc.avif",
            "media-clean/a/0123456789abcdef-480-c.avif",
            "media-clean/b/free.jpg",
        ]
        .map(String::from);
        let args = rusqlite::params![json_list(&keys), CLEAN_PREFIX, CLEAN_END];
        let found: Vec<String> = c
            .prepare(IN_USE_SQL)
            .unwrap()
            .query_map(args, |r| r.get(0))
            .unwrap()
            .map(std::result::Result::unwrap)
            .collect();
        assert_eq!(
            found,
            keys[..2].to_vec(),
            "a key that is a prefix of a used one is free"
        );
        let plan: Vec<String> = c
            .prepare(&format!("EXPLAIN QUERY PLAN {IN_USE_SQL}"))
            .unwrap()
            .query_map(args, |r| r.get(3))
            .unwrap()
            .map(std::result::Result::unwrap)
            .collect();
        assert!(
            plan.iter().any(|l| l.contains("r2_key>? AND r2_key<?")),
            "{plan:?}"
        );
    }

    #[test]
    fn trash_never_lists_a_live_original_or_size_and_carries_the_live_keys() {
        type Got = (String, i64, Option<String>, Option<String>);
        let c = db();
        // A live size of another item (9), named in the trash under item 8.
        c.execute_batch(
            "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, created_at) VALUES \
             (9, 'media-clean/a/0123456789abcdef.jpg', 'image/jpeg', 1, 1, 1, \
              '[{\"key\":\"media-clean/a/0123456789abcdef-480-cc.avif\"}]', 0); \
             INSERT INTO media_trash (key, media_id, at) VALUES \
             ('media/r/heron.jpg', 7, 1), ('media/r/heron-480-aa.avif', 7, 1), \
             ('media/r/gone.jpg', 7, 1), ('media/q/else.jpg', 8, 1), \
             ('media-clean/a/0123456789abcdef-480-cc.avif', 8, 1), ('media/x/orphan.jpg', 99, 1)",
        )
        .unwrap();
        let list = |c: &Connection| -> rusqlite::Result<Vec<Got>> {
            c.prepare(TRASH_SQL)?
                .query_map([10, 5], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?
                .collect()
        };
        let heron = Some("media/r/heron.jpg".to_owned());
        let sizes = Some("[{\"key\":\"media/r/heron-480-aa.avif\"}]".to_owned());
        assert_eq!(
            list(&c).unwrap(),
            vec![
                ("media/r/gone.jpg".into(), 7, heron, sizes),
                (
                    "media/q/else.jpg".into(),
                    8,
                    Some("media/q/other.jpg".into()),
                    Some("[]".into())
                ),
                ("media/x/orphan.jpg".into(), 99, None, None),
            ],
            "a live original or size (any item's) is never listed"
        );
        c.execute(UNTRASH_SQL, [json_list(&["media/r/gone.jpg".to_owned()])])
            .unwrap();
        assert_eq!(list(&c).unwrap().len(), 2);
        // A row whose sizes cannot be read fails the read: nothing is deleted on a guess.
        c.execute(
            "UPDATE media SET variants_json = 'not json' WHERE id = 8",
            [],
        )
        .unwrap();
        assert!(list(&c).is_err());
    }

    #[test]
    fn trash_lists_young_keys_last_and_marks_them() {
        let c = db();
        c.execute_batch(
            "INSERT INTO media_trash (key, media_id, at) VALUES \
             ('media/a/new.jpg', 1, 900), ('media/b/old.jpg', 9, 100), ('media/c/edge.jpg', 5, 500)",
        )
        .unwrap();
        let got: Vec<(String, bool)> = c
            .prepare(TRASH_SQL)
            .unwrap()
            .query_map([10, 500], |r| Ok((r.get(0)?, r.get(4)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(
            got,
            vec![
                ("media/c/edge.jpg".into(), false),
                ("media/b/old.jpg".into(), false),
                ("media/a/new.jpg".into(), true),
            ],
            "queued after the cutoff: young, after every key old enough"
        );
    }

    #[test]
    fn stems_in_use_finds_a_stem_in_any_original_or_size() {
        let c = db();
        c.execute_batch(
            "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, created_at) VALUES \
             (9, 'media-clean/a/0123456789abcdef.jpg', 'image/jpeg', 1, 1, 1, \
              '[{\"key\":\"media-clean/b/fedcba9876543210-480-cc.avif\"}]', 0)",
        )
        .unwrap();
        let stems = ["0123456789abcdef", "fedcba9876543210", "1111111111111111"].map(String::from);
        let found: Vec<String> = c
            .prepare(STEMS_IN_USE_SQL)
            .unwrap()
            .query_map([json_list(&stems)], |r| r.get(0))
            .unwrap()
            .map(std::result::Result::unwrap)
            .collect();
        let mut found = found;
        found.sort();
        assert_eq!(found, stems[..2].to_vec());
    }

    #[test]
    fn a_batch_of_the_estimate_follows_the_client_caps() {
        let batch = |items: i64, posts: i64, files: i64| {
            ROWS_FIXED + ROWS_PER_ITEM * items + ROWS_PER_POST * posts + ROWS_PER_FILE * files
        };
        // Originals alone: the item cap (6). Two files each: still 6 (12 files).
        assert_eq!(rows_per_batch(100, 50, 50, 50), 100 + batch(6, 6, 6));
        assert_eq!(rows_per_batch(100, 50, 100, 50), 100 + batch(6, 6, 12));
        // Nine files each: two items fill 18 files.
        assert_eq!(rows_per_batch(100, 10, 90, 10), 100 + batch(2, 2, 18));
        // Items of 4 and 5 files alternate: the client packs 4 (18 files), not 3.
        assert_eq!(batch_items(10, 45), 4);
        // Three posts an item: a batch of 6 touches 18 posts.
        assert_eq!(rows_per_batch(0, 12, 24, 36), batch(6, 18, 12));
        // Fewer left than a batch: only those. Nothing left: no per-item part.
        assert_eq!(rows_per_batch(100, 3, 6, 3), 100 + batch(3, 3, 6));
        assert_eq!(rows_per_batch(100, 0, 0, 0), 100 + ROWS_FIXED);
    }

    #[test]
    fn status_counts_items_left_and_matches_the_rows_a_commit_scans() {
        // Below a few hundred rows SQLite's planner scans the small `media` table in the revert
        // statement instead of reading it by key, which the measured table never does.
        let n = 400;
        let c = scale_db(n, 1, 2);
        // Item 7 already clean (marked by its commit); one key queued.
        c.execute_batch(
            "UPDATE media SET r2_key = 'media-clean/x/0123456789abcdef.jpg', variants_json = '[]', stripped = 1 WHERE id = 7; \
             INSERT INTO media_trash (key, media_id, at) VALUES ('media/r/heron.jpg', 7, 0);",
        )
        .unwrap();
        let status = |c: &Connection| {
            c.query_row(STATUS_SQL, [], |r| {
                Ok([r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?, r.get(3)?])
            })
        };
        let got = status(&c).unwrap();
        // Item 8, the posts' own images (no sizes), 2 items of 8 sizes.
        assert_eq!(got[0], 1 + n + 2);
        assert_eq!(got[1], 1 + n + 2 * 9);
        assert_eq!(got[3], 1);
        // The plan of a real commit reads those tables in full plus a few rows per item by key.
        for k in [1_usize, 2] {
            let est = rows_read(
                &c,
                &commit_sql(&commit("run", &scale_items(k, 8))),
                k,
                false,
            );
            let extra = est - got[2];
            let k = i64::try_from(k).unwrap();
            assert!(
                (0..=30 * k).contains(&extra),
                "plan {est}, status {}",
                got[2]
            );
        }
        // A bad `variants_json` on an item left fails the count instead of guessing.
        c.execute("UPDATE media SET variants_json = 'x' WHERE id = 8", [])
            .unwrap();
        assert!(status(&c).is_err());
    }

    /// Only the `stripped` mark decides what is left, never the key: a pre-mode photo with a
    /// 16-hex name, or even a `media-clean/` key, still counts while its mark is 0.
    #[test]
    fn both_status_queries_count_only_rows_not_marked_stripped() {
        let c = db();
        // The fixture's own items are marked, so only the rows below are in question.
        c.execute_batch(
            "UPDATE media SET stripped = 1; \
             INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, uploaded_by, created_at, stripped) VALUES \
             (901, 'media/a/0123456789abcdef.jpg', 'image/jpeg', 1, 1, 1, '[{\"key\":\"s\"}]', 1, 0, 0), \
             (902, 'media-clean/x/0123456789abcdef.jpg', 'image/jpeg', 1, 1, 1, '[]', 1, 0, 0), \
             (903, 'media/b/heron.jpg', 'image/jpeg', 1, 1, 1, '[{\"key\":\"s1\"},{\"key\":\"s2\"}]', 1, 0, 0), \
             (904, 'media/c/fedcba9876543210.jpg', 'image/jpeg', 1, 1, 1, '[{\"key\":\"t\"}]', 1, 0, 1), \
             (905, 'media/d/holiday.jpg', 'image/jpeg', 1, 1, 1, '[]', 1, 0, 1);",
        )
        .unwrap();
        let full: [i64; 2] = c
            .query_row(STATUS_SQL, [], |r| Ok([r.get(0)?, r.get(1)?]))
            .unwrap();
        let cheap: [i64; 2] = c
            .query_row(STATUS_CHEAP_SQL, [], |r| Ok([r.get(0)?, r.get(1)?]))
            .unwrap();
        // Rows 901, 902, 903: 3 originals and 1 + 0 + 2 sizes.
        assert_eq!(full, [3, 6]);
        assert_eq!(cheap, [3, 6]);
        c.execute_batch("UPDATE media SET stripped = 1").unwrap();
        let none: [i64; 2] = c
            .query_row(STATUS_CHEAP_SQL, [], |r| Ok([r.get(0)?, r.get(1)?]))
            .unwrap();
        assert_eq!(none, [0, 0]);
    }

    #[test]
    fn cheap_status_matches_the_full_one_without_the_row_counts() {
        let c = scale_db(400, 1, 2);
        let cheap: [i64; 3] = c
            .query_row(STATUS_CHEAP_SQL, [], |r| {
                Ok([r.get(0)?, r.get(1)?, r.get(2)?])
            })
            .unwrap();
        let full: [i64; 4] = c
            .query_row(STATUS_SQL, [], |r| {
                Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?])
            })
            .unwrap();
        assert_eq!(cheap, [full[0], full[1], full[3]]);
    }

    /// `count` items from id 1000 on, each an original and `sizes` sizes.
    fn scale_items(count: usize, sizes: usize) -> Vec<Item> {
        (0..count)
            .map(|j| {
                let id = 1000 + i64::try_from(j).unwrap();
                let stem = format!("{j:016x}");
                let widths: Vec<usize> = (1..=sizes).map(|s| 100 * s).collect();
                let old_sizes: Vec<String> = widths
                    .iter()
                    .map(|w| format!("{{\"key\":\"media/r{j}/item{j}-{w}-aa.avif\"}}"))
                    .collect();
                let mut names = vec![(format!("item{j}.jpg"), format!("{stem}.jpg"))];
                names.extend(widths.iter().map(|w| {
                    (
                        format!("item{j}-{w}-aa.avif"),
                        format!("{stem}-{w}-bb.avif"),
                    )
                }));
                let mut trash = vec![format!("media/r{j}/item{j}.jpg")];
                trash.extend(
                    widths
                        .iter()
                        .map(|w| format!("media/r{j}/item{j}-{w}-aa.avif")),
                );
                Item {
                    id,
                    old_key: format!("media/r{j}/item{j}.jpg"),
                    old_variants_json: format!("[{}]", old_sizes.join(",")),
                    old_bytes: 10,
                    old_sha256: None,
                    old_run: None,
                    old_stripped: false,
                    new_key: format!("media-clean/n/{stem}.jpg"),
                    bytes: 9,
                    variants_json: "[]".into(),
                    names,
                    trash,
                }
            })
            .collect()
    }

    fn values(params: &[Param]) -> Vec<Value> {
        params
            .iter()
            .map(|p| match p {
                Param::Text(t) => Value::Text(t.clone()),
                Param::Int(v) => Value::Integer(*v),
            })
            .collect()
    }

    /// The database of `commit_at_scale`: `n` posts and `most` items of 8 sizes.
    fn scale_db(n: i64, repeat: usize, most: usize) -> Connection {
        let c = db();
        c.execute_batch("BEGIN").unwrap();
        for i in 100..100 + n {
            // Every post shows an image of its own, so a text never skips the per-item
            // searches by naming no media at all (the worst case for a batch).
            let own = 50_000 + i;
            let md = format!(
                "Post {i} body text {} ![p](/media/{own}/photo-{i}.jpg)",
                "lorem ipsum ".repeat(repeat)
            );
            c.execute(
            "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) \
             VALUES (?1, 'post', ?1, 'en', 's' || ?1, 'published', 1, 1, 't', ?2, ?2, 0, 0)",
            rusqlite::params![i, md],
        )
        .unwrap();
            c.execute(
            "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, uploaded_by, created_at) \
             VALUES (?1, 'media/p/photo-' || ?2 || '.jpg', 'image/jpeg', 10, 64, 48, '[]', 1, 0)",
            rusqlite::params![own, i],
        )
        .unwrap();
            for _ in 0..2 {
                c.execute("INSERT INTO revisions (post_id, title, markdown, created_at) VALUES (?1, 't', ?2, 0)", rusqlite::params![i, md]).unwrap();
            }
            c.execute(
                "INSERT INTO posts_fts (rowid, title, body) VALUES (?1, 't', ?2)",
                rusqlite::params![i, md],
            )
            .unwrap();
            c.execute("INSERT INTO comments (post_id, author_name, body, body_html, status, created_at) VALUES (?1, 'a', 'nice post', '<p>nice post</p>', 'approved', 0)", [i]).unwrap();
        }
        for it in scale_items(most, 8) {
            c.execute(
            "INSERT INTO media (id, r2_key, mime, bytes, width, height, variants_json, uploaded_by, created_at) \
             VALUES (?1, ?2, 'image/jpeg', 10, 64, 48, ?3, 1, 0)",
            rusqlite::params![it.id, it.old_key, it.old_variants_json],
        )
        .unwrap();
            let j = it.id - 1000;
            let name = &it.names[0].0;
            for k in 0..3 {
                let post = 100 + j * 6 + k;
                c.execute("UPDATE posts SET markdown = markdown || ' ![x](/media/' || ?2 || '/' || ?3 || ')', html = html || '<img src=\"/media/' || ?2 || '/' || ?3 || '\">' WHERE id = ?1", rusqlite::params![post, it.id, name]).unwrap();
                c.execute(
                    "INSERT INTO post_media (post_id, media_id) VALUES (?1, ?2)",
                    rusqlite::params![post, it.id],
                )
                .unwrap();
                // Only linked: no post_media row, still rewritten.
                c.execute("UPDATE posts SET markdown = markdown || ' [o](https://blog.example/media/' || ?2 || '/' || ?3 || ')' WHERE id = ?1", rusqlite::params![post + 3, it.id, name]).unwrap();
            }
        }
        c.execute_batch("COMMIT; ANALYZE").unwrap();
        c
    }

    /// Rows D1 would read for `stmts`, from their plans: a SCAN reads its whole table, a
    /// SEARCH one row per item. Prints the plans when `show`.
    fn rows_read(c: &Connection, stmts: &[Sql], k: usize, show: bool) -> i64 {
        let mut est = 0_i64;
        for (_, sql, params) in stmts {
            let mut q = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let plan: Vec<String> = q
                .query_map(params_from_iter(values(params)), |r| r.get::<_, String>(3))
                .unwrap()
                .map(|r| r.unwrap())
                .collect();
            for line in &plan {
                let mut words = line.split_whitespace();
                match (words.next(), words.next()) {
                    (Some("SCAN"), Some(t)) if t != "j" && !t.starts_with("json_each") => {
                        est += c
                            .query_row(&format!("SELECT count(*) FROM {t}"), [], |r| {
                                r.get::<_, i64>(0)
                            })
                            .unwrap();
                    }
                    (Some("SEARCH"), _) => est += i64::try_from(k).unwrap(),
                    _ => {}
                }
            }
            if show {
                println!("plan: {}", plan.join(" | "));
            }
        }
        est
    }
    /// migration-drill step 4: one commit batch at 1.7k, 8.5k and 15k posts, each post with two
    /// revisions, its search row and one comment; batches of 1 item (an original and 8 sizes),
    /// 2 items with 8 sizes each (the most `MAX_CLEAN_COMMIT_OBJECTS` allows) and 6 originals (the
    /// most `MAX_CLEAN_COMMIT_ITEMS` allows).
    /// Each item is shown by three posts (listed in `post_media`) and only linked by three more;
    /// every post also shows an image of its own (one `media` row per post).
    /// `PLUMBLOG_BODY_REPEAT` sets the body length (12 bytes a repeat, default 40). Prints the
    /// plans once, then per batch its time, the rows D1 would read (each SCAN in the plan reads
    /// its whole table; each SEARCH a row per item), SQLite's own full-scan step count (native
    /// tables only: FTS5 reads its shadow tables outside it) and the Free plan cost of 1,000
    /// images at that batch size.
    #[test]
    #[ignore = "measurement"]
    fn commit_at_scale() {
        use plumblog_model::api::MAX_CLEAN_COMMIT_ITEMS;
        let repeat: usize = std::env::var("PLUMBLOG_BODY_REPEAT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(40);
        let shapes = [(1_usize, 8_usize), (2, 8), (MAX_CLEAN_COMMIT_ITEMS, 0)];
        let most = shapes.iter().map(|s| s.0).max().unwrap();
        println!(
            "| posts | items x sizes (objects) | batch ms | rows read per batch | full-scan steps | rows per 1,000 images | days of Free quota (5M/day) |"
        );
        println!("|---|---|---|---|---|---|---|");
        for n in [1_700_i64, 8_500, 15_000] {
            let c = scale_db(n, repeat, most);
            for (k, sizes) in shapes {
                let mut items = scale_items(k, sizes);
                for it in &mut items {
                    // The rows hold 8 sizes; a batch of originals commits rows without any.
                    if sizes == 0 {
                        c.execute(
                            "UPDATE media SET variants_json = '[]' WHERE id = ?1",
                            [it.id],
                        )
                        .unwrap();
                        it.old_variants_json = "[]".into();
                    }
                }
                let stmts = commit_sql(&commit("run", &items));
                let est = rows_read(&c, &stmts, k, n == 1_700 && k == 1);
                c.execute_batch("SAVEPOINT m").unwrap();
                let t = std::time::Instant::now();
                let mut scanned = 0;
                let mut changed = Vec::new();
                for (_, sql, params) in &stmts {
                    let mut st = c.prepare(sql).unwrap();
                    changed.push(st.execute(params_from_iter(values(params))).unwrap());
                    scanned += st.get_status(rusqlite::StatementStatus::FullscanStep);
                }
                let ms = t.elapsed().as_secs_f64() * 1e3;
                assert!(changed[..k].iter().all(|n| *n == 1), "{changed:?}");
                c.execute_batch("ROLLBACK TO m; RELEASE m").unwrap();
                let batches = i64::try_from(1000_usize.div_ceil(k)).unwrap();
                let per_1000 = est * batches;
                println!(
                    "| {n} | {k} x {sizes} ({}) | {ms:.0} | {est} | {scanned} | {per_1000} | {:.1} |",
                    k * (1 + sizes),
                    f64::from(u32::try_from(per_1000).unwrap()) / 5e6
                );
            }
        }
    }
}
