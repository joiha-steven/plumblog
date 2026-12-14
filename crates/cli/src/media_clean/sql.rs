//! The SQL of `blog media clean` (docs/decisions/2026-12-09-media-clean-cli.md; the rules are
//! those of docs/decisions/2026-12-06-clean-existing-media.md): the commit batch that points a
//! row at its cleaned copies and rewrites the old file names wherever the item is named, its
//! undo, the recovery of a batch that failed partway, and the reads and deletes of the discard
//! and trash steps.
//!
//! Every statement is plain text with string params, as D1's REST API binds them (its docs type
//! params as strings). A param compared where no column gives it an affinity (a count, a LIMIT)
//! is `CAST(? AS INTEGER)`: SQLite would compare the text `'2'` with the integer 2 as unequal.
//! The unit tests run these exact statements on SQLite with the real migrations and text params.

use plumblog_model::logo::{LOGO_SETTINGS, LOGO_SIZE_SETTINGS};
use serde_json::{Value, json};

/// Prefix of every cleaned copy, and the bounds of its range on the `r2_key` index
/// (`'0'` is the character after `'/'`).
pub const CLEAN_PREFIX: &str = plumblog_model::api::MEDIA_CLEAN_PREFIX;
pub const CLEAN_END: &str = "media-clean0";
/// The settings rows the reader treats as media (`crates/worker/src/pages/reader_db.rs`).
const SITE_ICON_KEY: &str = "site_icon";
const SITE_IMAGE_KEY: &str = "site_image";

/// One item of a commit batch: its row's old and new state, and each old file name with its
/// new one.
#[derive(Clone, Debug)]
pub struct Item {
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
/// into `media.clean_run`. `log` is the `system_log` row (`at_ms, request_id, kind, actor_id, detail`)
/// the batch writes last: it lands only with the whole batch, so its `request_id` tells a
/// batch that landed from one that did not.
pub struct Commit<'a> {
    pub run: &'a str,
    pub items: &'a [Item],
    pub now: i64,
    pub log: &'a [String; 5],
}

/// `(sql, params)` of one statement.
pub type Sql = (String, Vec<String>);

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
const GUARD: &str = concat!(holding!(), " = CAST(?3 AS INTEGER)");

/// `REPLACE(REPLACE(col, ?a, ?b), ...)` over the name pairs bound from `?first` on, longest old
/// path first: no old path can then be cut out of a longer one it is a prefix of.
#[must_use]
pub fn rewrite(col: &str, pairs: usize, first: usize) -> String {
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
fn path_params(items: &[Item], back: bool) -> Vec<String> {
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
    pairs.into_iter().flat_map(|(o, n)| [o, n]).collect()
}

/// The id of an item whose rewrite would break a link: some old `/media/<id>/<name>` inside a
/// new path, or a new path inside an old one. The REPLACEs are chained, so a later pair would
/// match inside a path an earlier one wrote (old name `1`, new `1f3a...-640-<sha>.webp`), or in
/// the undo the other way round; longest-first only orders old paths among themselves. A path
/// starts with its item's `/media/<id>/` and a name has no `/`, so only paths of one item can
/// hold each other: the item named is the one at fault.
#[must_use]
pub fn path_clash(items: &[Item]) -> Option<i64> {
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

/// A JSON list of strings, as one param.
#[must_use]
pub fn json_list(keys: &[String]) -> String {
    json!(keys).to_string()
}

/// A JSON list of ids, as one param.
#[must_use]
pub fn id_list(ids: &[i64]) -> String {
    json!(ids).to_string()
}

/// `?1`..`?3` of [`GUARD`].
fn guard_params(c: &Commit<'_>) -> Vec<String> {
    let ids: Vec<i64> = c.items.iter().map(|it| it.id).collect();
    vec![id_list(&ids), c.run.to_owned(), c.items.len().to_string()]
}

/// The statements that rewrite every item's names (from -> to, or back for the undo) wherever
/// an item is named, each guarded by [`GUARD`]: one statement, so one scan, per table for the
/// whole batch. Rows are picked by their text holding `/media/<id>/` of any item, never by
/// `post_media`: it lists what a post embeds or links by a site-relative `/media/<id>` address,
/// and a post that names the file another way (an absolute URL, a link to a missing item) would
/// keep a name that 404s. A post's version moves only when its text changed, so an open
/// editor's next save gets the usual conflict instead of writing the old name back. Revisions
/// and search text are matched on their own text (a post that dropped the item can still have
/// revisions naming it); webhook payloads only while still to be sent.
fn rewrites(c: &Commit<'_>, back: bool) -> Vec<Sql> {
    let mut p = guard_params(c);
    let paths = path_params(c.items, back);
    let pairs = paths.len() / 2;
    p.extend(paths);
    let own = 4 + 2 * pairs;
    p.extend(c.items.iter().map(|it| format!("/media/{}/", it.id)));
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
    let single = |table: &str, col: &str, extra: &str| {
        (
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
    let keys = [SITE_ICON_KEY, SITE_IMAGE_KEY]
        .into_iter()
        .chain(LOGO_SETTINGS)
        // The size records name the path they were read from: renamed with it.
        .chain(LOGO_SIZE_SETTINGS);
    s.extend(keys.map(str::to_owned));
    vec![
        (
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
        single("revisions", "markdown", ""),
        single("posts_fts", "body", ""),
        (
            plumblog_comments::sql::media_rewrite(
                &r("body"),
                &r("body_html"),
                &format!("({} OR {}) AND {GUARD}", has("body"), has("body_html")),
            ),
            p.clone(),
        ),
        single("users", "bio", ""),
        single("series", "description", ""),
        // Finished deliveries are history; a pending one would send the old, dead URL. The hint
        // keeps the read to pending rows, not the kept history.
        single(
            "webhook_deliveries INDEXED BY webhook_deliveries_due",
            "payload",
            " AND next_at_ms IS NOT NULL",
        ),
        (
            format!(
                "UPDATE settings SET value_json = {} WHERE key IN ({}) AND {} AND {GUARD}",
                r("value_json"),
                (after..=s.len())
                    .map(|i| format!("?{i}"))
                    .collect::<Vec<_>>()
                    .join(", "),
                has("value_json")
            ),
            s,
        ),
        single("extension_options", "value_json", ""),
    ]
}

/// Every row's state before the commit as JSON keyed by id, for the statements that put rows
/// back: one parameter however many items (D1 allows 100 a statement).
fn old_rows_json(items: &[Item]) -> String {
    let rows: serde_json::Map<String, Value> = items
        .iter()
        .map(|it| {
            (
                it.id.to_string(),
                json!({
                    "key": it.old_key,
                    "bytes": it.old_bytes,
                    "variants_json": it.old_variants_json,
                    "sha256": it.old_sha256,
                    "run": it.old_run,
                    "stripped": i64::from(it.old_stripped),
                }),
            )
        })
        .collect();
    Value::Object(rows).to_string()
}

/// Puts every row of the batch that holds the run back on its old state, while the count of
/// rows holding the run compares to the item count with `cmp`.
///
/// The commit cleared each row's hash, so an upload of the same bytes by the same uploader may
/// have stored its own row with (uploader, old hash, old mark) since. Putting the hash back would
/// then fail the UNIQUE `media_uploader_sha256` and leave posts naming missing copies, so the
/// row goes back without it (only dedupe is lost for it). The EXISTS is a lookup on that index.
fn rows_back(c: &Commit<'_>, cmp: &str) -> Sql {
    // `media.id`: inside the EXISTS a bare `id` would be the other row's.
    let old = |f: &str| format!("json_extract(?4, '$.\"' || media.id || '\".{f}')");
    let mut p = guard_params(c);
    p.push(old_rows_json(c.items));
    let (sha, stripped) = (old("sha256"), old("stripped"));
    (
        format!(
            "UPDATE media SET r2_key = {}, bytes = {}, variants_json = {}, \
             sha256 = CASE WHEN EXISTS (SELECT 1 FROM media o WHERE o.uploaded_by = media.uploaded_by \
             AND o.sha256 = {sha} AND o.stripped = {stripped} AND o.id <> media.id) THEN NULL ELSE {sha} END, \
             clean_run = {}, stripped = {stripped} WHERE id IN (SELECT value FROM json_each(?1)) \
             AND clean_run = ?2 AND {HOLDING} {cmp} CAST(?3 AS INTEGER) RETURNING id",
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
/// every later statement is guarded by [`GUARD`] and changes nothing either. The log row is
/// last: present means the whole batch ran.
#[must_use]
pub fn commit_sql(c: &Commit<'_>) -> Vec<Sql> {
    let mut out = Vec::new();
    // The cleaned original is not hashed (as the Worker's routes did, so upload dedupe, which
    // matches only a known hash, never NULL, behaves as before). Every staged copy was stripped
    // with Mode::All, so the row is marked stripped in the same update that points it at them.
    for it in c.items {
        out.push((
            "UPDATE media SET r2_key = ?1, bytes = ?2, variants_json = ?3, clean_run = ?7, \
             sha256 = NULL, stripped = 1 WHERE id = ?4 AND r2_key = ?5 AND variants_json = ?6"
                .to_owned(),
            vec![
                it.new_key.clone(),
                it.bytes.to_string(),
                it.variants_json.clone(),
                it.id.to_string(),
                it.old_key.clone(),
                it.old_variants_json.clone(),
                c.run.to_owned(),
            ],
        ));
    }
    // Rows only leave the run here, so once short of the count it stays short.
    out.push(rows_back(c, "<"));
    out.extend(rewrites(c, false));
    let entries: Vec<Value> = c
        .items
        .iter()
        .flat_map(|it| it.trash.iter().map(move |k| json!([k, it.id])))
        .collect();
    let mut p = guard_params(c);
    p.extend([c.now.to_string(), Value::Array(entries).to_string()]);
    out.push((
        format!(
            "INSERT INTO media_trash (key, media_id, at) \
             SELECT json_extract(value, '$[0]'), json_extract(value, '$[1]'), CAST(?4 AS INTEGER) \
             FROM json_each(?5) WHERE {GUARD} ON CONFLICT (key) DO NOTHING"
        ),
        p,
    ));
    let mut p = guard_params(c);
    p.extend(c.log.iter().cloned());
    out.push((
        format!(
            "INSERT INTO system_log (at_ms, request_id, kind, actor_id, error_code, detail) \
             SELECT CAST(?4 AS INTEGER), ?5, ?6, CAST(?7 AS INTEGER), NULL, ?8 WHERE {GUARD}"
        ),
        p,
    ));
    out
}

/// The undo of a committed run whose new copies turned out missing (a discard raced it): every
/// name back, its trash rows gone, and last every row back on its old keys, all while every row
/// of the batch still holds this run. The last statement's count is read once, before it moves
/// any row (SQLite evaluates an uncorrelated subquery once; `an_undo_puts_everything_back`
/// checks it with several items). The old objects still exist: only the trash step deletes
/// them, and it refuses while any file a row names is missing. The commit's log row stays: it
/// records that the batch ran.
#[must_use]
pub fn undo_sql(c: &Commit<'_>) -> Vec<Sql> {
    let mut out = rewrites(c, true);
    let keys: Vec<String> = c.items.iter().flat_map(|it| it.trash.clone()).collect();
    let mut p = guard_params(c);
    p.push(json_list(&keys));
    out.push((
        format!(
            "DELETE FROM media_trash WHERE key IN (SELECT value FROM json_each(?4)) AND {GUARD}"
        ),
        p,
    ));
    out.push(rows_back(c, "="));
    out
}

/// What puts a commit batch that stopped partway back where it started: D1's REST docs do not
/// say a batch is atomic, so any prefix of [`commit_sql`] may have run. Every row holding the
/// run: the undo (names back, trash rows gone, rows back), each statement a no-op where the
/// commit's did not run (no new name to replace, no trash row). Some but not all: the rewrites
/// and the trash insert are guarded by all rows holding it, so none of them ran, and the last
/// statement moves the rows that did back. None: nothing changed and nothing here does. Safe
/// to send again, and any prefix of it leaves a state it finishes.
#[must_use]
pub fn recover_sql(c: &Commit<'_>) -> Vec<Sql> {
    let mut out = undo_sql(c);
    out.push(rows_back(c, "<"));
    out
}

/// A page of the items left to clean after id `?1`, at most `?2`: pictures the server has not
/// marked stripped. Only that mark decides (an upload stripped under the mode and a commit set
/// it); a key's shape proves nothing, as a photo uploaded before the mode may have a 16-hex name
/// and keep its GPS. Files and videos are never cleaned (their metadata cannot be removed).
pub const LEFT_SQL: &str = "SELECT id, r2_key, bytes, variants_json FROM media \
     WHERE stripped = 0 AND kind = 'picture' AND id > CAST(?1 AS INTEGER) \
     ORDER BY id LIMIT CAST(?2 AS INTEGER)";

/// After a commit request failed: whether the batch ran to its end (`landed`: its log row,
/// by `request_id` `?1`) and how many of its rows (`?2`, ids) hold its run `?3` (`held`). None
/// held: no row update ran, and every later statement needs them all, so nothing changed.
pub const AFTER_SQL: &str = "SELECT \
     (SELECT count(*) FROM system_log WHERE request_id = ?1) AS landed, \
     (SELECT count(*) FROM media WHERE id IN (SELECT value FROM json_each(?2)) \
     AND clean_run = ?3) AS held";

/// The rows of the items a commit names, with what the commit reads of them, in one read by
/// primary key.
pub const ROWS_SQL: &str = "SELECT id, r2_key, mime, bytes, variants_json, sha256, stripped, \
     clean_run, kind FROM media WHERE id IN (SELECT value FROM json_each(?1))";

/// Keys among `?1` that a row names: as its `r2_key`, or in its `variants_json`. Only rows
/// already under [`CLEAN_PREFIX`] can name such a key (a commit moves the original and every
/// size together), so the read is one range of the `r2_key` index, not the whole table.
pub const IN_USE_SQL: &str = "SELECT j.value AS key FROM json_each(?1) j \
     WHERE EXISTS (SELECT 1 FROM media m WHERE m.r2_key >= ?2 AND m.r2_key < ?3 \
     AND (m.r2_key = j.value OR instr(m.variants_json, '\"' || j.value || '\"') > 0))";

/// Stems among `?1` (a JSON list of 16-hex stems) that any row's `r2_key` or `variants_json`
/// contains. Discard keeps every copy of such a stem: a run that committed, however late, has
/// its row on that stem. One pass over `media` (the outer loop), not one per stem.
pub const STEMS_IN_USE_SQL: &str = "SELECT DISTINCT s.value AS stem \
     FROM media m CROSS JOIN json_each(?1) s \
     WHERE instr(m.r2_key, s.value) > 0 OR instr(m.variants_json, s.value) > 0";

/// The first `?1` keys of `media_trash`, by item, each with its item's current `r2_key` and
/// `variants_json` (NULL when the item is gone), so the trash step can see those files exist
/// before it deletes anything. A key any row names, as its original or as a size, is never
/// listed (a second fence: a commit records only keys it moved the row off). The live keys are
/// built once (one pass over `media`); an invalid `variants_json` fails the whole read, so
/// nothing goes. `young` marks keys queued after `?2` (ms, as `at`), listed after all the
/// others: the step keeps them for a later pass (`CLEAN_TRASH_MIN_AGE_MS` says why).
pub const TRASH_SQL: &str = "WITH live(key) AS (SELECT r2_key FROM media \
     UNION SELECT json_extract(v.value, '$.key') FROM media m, json_each(m.variants_json) v) \
     SELECT t.key AS key, t.media_id AS media_id, m.r2_key AS r2_key, \
     m.variants_json AS variants_json, t.at > CAST(?2 AS INTEGER) AS young \
     FROM media_trash t LEFT JOIN media m ON m.id = t.media_id \
     WHERE t.key NOT IN (SELECT key FROM live WHERE key IS NOT NULL) \
     ORDER BY young, t.media_id, t.key LIMIT CAST(?1 AS INTEGER)";

/// Forgets trash keys whose objects are deleted.
pub const UNTRASH_SQL: &str =
    "DELETE FROM media_trash WHERE key IN (SELECT value FROM json_each(?1))";

/// What one batch reads, in one statement: the rows of every table a commit scans in full (each
/// COUNT reads its table; a test holds the sum to the commit's plan) and the posts that show
/// the items left (`post_media`). Items left are counted by `stripped = 0 AND kind = 'picture'`,
/// the rule the run picks them by.
#[must_use]
pub fn cost_sql() -> String {
    format!(
        "SELECT \
         (SELECT COUNT(*) FROM posts) + (SELECT COUNT(*) FROM revisions) \
         + (SELECT COUNT(*) FROM posts_fts) + ({}) \
         + (SELECT COUNT(*) FROM users) + (SELECT COUNT(*) FROM series) \
         + (SELECT COUNT(*) FROM extension_options) \
         + (SELECT COUNT(*) FROM webhook_deliveries WHERE next_at_ms IS NOT NULL) AS scans, \
         (SELECT COUNT(*) FROM post_media p JOIN media m ON m.id = p.media_id \
         WHERE m.stripped = 0 AND m.kind = 'picture') AS refs",
        plumblog_comments::sql::COUNT
    )
}

/// D1 rows a commit reads beyond the table scans [`cost_sql`] counts, measured with D1's own
/// `rows_read` (the Worker test that measured it, "the status estimate", is gone with the
/// routes; the statements are the same), rounded up so the estimate is not below a real
/// commit: a fixed part (the guard, settings, the trash insert, the log), a part per item (its
/// row and the guard's lookups), a part per post that shows an item (the post's rewrite, its
/// search row and revisions), and a part per file. A post that only links an item is not
/// counted: finding it needs a scan.
const ROWS_FIXED: i64 = 25;
const ROWS_PER_ITEM: i64 = 3;
const ROWS_PER_POST: i64 = 22;
const ROWS_PER_FILE: i64 = 1;

/// Items of one batch as the run packs them: the item cap, or the file cap over the files an
/// item has on average (one division, so items of 4 and 5 files pack 4), and no more than are
/// left.
#[must_use]
pub fn batch_items(left: i64, objects_left: i64) -> i64 {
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

/// D1 rows one batch reads: the scans plus one typical batch. `refs` is the posts showing the
/// items left (`post_media` rows), spread evenly over them.
#[must_use]
pub fn rows_per_batch(scans: i64, left: i64, objects_left: i64, refs: i64) -> i64 {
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

/// Reserves `?2` bytes of day `?1` against the daily upload cap `?3`, as the Worker's upload
/// path does (crates/worker/src/d1/media.rs): a staged copy is stored bytes like an upload.
/// Changes one row when it fits, none when it would pass the cap.
pub const RESERVE_SQL: &str = "INSERT INTO upload_usage (day, bytes) \
     SELECT CAST(?1 AS INTEGER), CAST(?2 AS INTEGER) WHERE CAST(?2 AS INTEGER) <= CAST(?3 AS INTEGER) \
     ON CONFLICT(day) DO UPDATE SET bytes = bytes + excluded.bytes \
     WHERE upload_usage.bytes + excluded.bytes <= CAST(?3 AS INTEGER)";

/// Gives back what [`RESERVE_SQL`] took when the put failed.
pub const RELEASE_SQL: &str = "UPDATE upload_usage SET bytes = MAX(0, bytes - CAST(?2 AS INTEGER)) \
     WHERE day = CAST(?1 AS INTEGER)";

/// Today's use of the cap (tests read it).
#[cfg(test)]
pub const USED_SQL: &str = "SELECT bytes FROM upload_usage WHERE day = CAST(?1 AS INTEGER)";

#[cfg(test)]
mod tests;
