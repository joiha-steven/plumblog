//! D1 side of cleaning an existing media item for anonymity mode (docs/ARCHITECTURE.md,
//! Anonymity mode, "Cleaning existing media"): the commit batch that points the row at its
//! cleaned copies and rewrites the old file names wherever the item is named, its undo, and the
//! reads and deletes of the discard and trash routes.
//!
//! The SQL is built as plain text with [`Param`]s, so the host tests run the same statements
//! on SQLite with the real migrations.

use plumblog_model::{Error, ErrorCode, MediaId, Result};
use worker::wasm_bindgen::JsValue;

use super::media::ON_PUBLISHED;
use super::{D1Store, Stmt, bound, bump_if, int, storage, text};
use crate::pages::reader_db::{SITE_ICON_KEY, SITE_IMAGE_KEY};

/// Prefix of every cleaned copy, and the bounds of its range on the `r2_key` index
/// (`'0'` is the character after `'/'`).
pub(crate) const CLEAN_PREFIX: &str = "media-clean/";
const CLEAN_END: &str = "media-clean0";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Param {
    Text(String),
    Int(i64),
    Null,
}

/// One commit: the row's old and new state, each old file name with its new one, and the
/// random `run` the first statement writes into `media.clean_run`.
pub(crate) struct Commit<'a> {
    pub id: i64,
    pub run: &'a str,
    pub old_key: &'a str,
    pub old_variants_json: &'a str,
    pub old_bytes: i64,
    pub old_sha256: Option<&'a str>,
    pub new_key: &'a str,
    pub bytes: i64,
    pub variants_json: &'a str,
    /// (old file name, new file name) of the original and every variant.
    pub names: &'a [(String, String)],
    /// Old R2 keys, recorded in `media_trash` in the same batch.
    pub trash: &'a [String],
    pub now: i64,
}

/// Every statement after the row's runs only while the row holds this run (`?1` id, `?2` run).
const GUARD: &str = "EXISTS (SELECT 1 FROM media WHERE id = ?1 AND clean_run = ?2)";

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

/// The `/media/<id>/<name>` pairs, longest `from` path first, as params.
fn path_params(id: i64, names: &[(String, String)]) -> Vec<Param> {
    let mut pairs: Vec<(String, String)> = names
        .iter()
        .map(|(o, n)| (format!("/media/{id}/{o}"), format!("/media/{id}/{n}")))
        .collect();
    pairs.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
    pairs
        .into_iter()
        .flat_map(|(o, n)| [Param::Text(o), Param::Text(n)])
        .collect()
}

type Sql = (&'static str, String, Vec<Param>);

/// The statements that rewrite `names` (from -> to) wherever item `id` is named, each guarded
/// by [`GUARD`]. Rows are picked by their text holding `/media/<id>/`, never by `post_media`:
/// that lists only images, and a post that merely links the file (a Markdown link, an absolute
/// URL, a raw `<a href>`) would keep a name that 404s. A post's version moves with its text, so
/// an open editor's next save gets the usual conflict instead of writing the old name back.
/// Revisions and search text are matched on their own text (a post that dropped the item can
/// still have revisions naming it); webhook payloads only while still to be sent.
fn rewrites(id: i64, run: &str, names: &[(String, String)]) -> Vec<Sql> {
    let pairs = names.len();
    let mut p = vec![Param::Int(id), Param::Text(run.to_owned())];
    p.extend(path_params(id, names));
    let own = 3 + 2 * pairs;
    p.push(Param::Text(format!("/media/{id}/")));
    let r = |col: &str| rewrite(col, pairs, 3);
    let has = |col: &str| format!("instr({col}, ?{own}) > 0");
    // One column of one table, rewritten where it holds the path.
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
                own + 1,
                own + 2,
                has("value_json")
            ),
            s,
        ),
        single("media_clean_options", "extension_options", "value_json", ""),
    ]
}

/// The statements of one commit, in order. The first moves the row and writes this run only
/// while the row still holds the keys and sizes the parts were staged from; every other one is
/// guarded by the run, so when the first changed nothing (another clean won, even one with the
/// same body) the batch changes nothing at all.
pub(crate) fn commit_sql(c: &Commit<'_>) -> Vec<Sql> {
    let mut out = Vec::new();
    // The cleaned original is never hashed (SHA-256 of 20 MiB would pass the Free plan's CPU
    // limit), so the row's hash is cleared: upload dedupe matches only a known hash, never NULL.
    out.push((
        "media_clean_row",
        "UPDATE media SET r2_key = ?1, bytes = ?2, variants_json = ?3, clean_run = ?7, \
         sha256 = NULL WHERE id = ?4 AND r2_key = ?5 AND variants_json = ?6"
            .to_owned(),
        vec![
            Param::Text(c.new_key.to_owned()),
            Param::Int(c.bytes),
            Param::Text(c.variants_json.to_owned()),
            Param::Int(c.id),
            Param::Text(c.old_key.to_owned()),
            Param::Text(c.old_variants_json.to_owned()),
            Param::Text(c.run.to_owned()),
        ],
    ));
    out.extend(rewrites(c.id, c.run, c.names));
    out.push((
        "media_clean_trash",
        format!(
            "INSERT INTO media_trash (key, media_id, at) SELECT value, ?1, ?3 FROM json_each(?4) \
             WHERE {GUARD} ON CONFLICT (key) DO NOTHING"
        ),
        vec![
            Param::Int(c.id),
            Param::Text(c.run.to_owned()),
            Param::Int(c.now),
            Param::Text(json_list(c.trash)),
        ],
    ));
    out
}

/// The undo of a committed run whose new copies turned out missing (a discard raced it): every
/// name back, its trash rows gone, and last the row back on its old keys, all while the row
/// still holds this run. The old objects still exist: only the trash route deletes them, and it
/// refuses while any file the row names is missing.
pub(crate) fn undo_sql(c: &Commit<'_>) -> Vec<Sql> {
    let back: Vec<(String, String)> = c
        .names
        .iter()
        .map(|(o, n)| (n.clone(), o.clone()))
        .collect();
    let mut out = rewrites(c.id, c.run, &back);
    out.push((
        "media_clean_untrash_run",
        format!(
            "DELETE FROM media_trash WHERE key IN (SELECT value FROM json_each(?3)) AND {GUARD}"
        ),
        vec![
            Param::Int(c.id),
            Param::Text(c.run.to_owned()),
            Param::Text(json_list(c.trash)),
        ],
    ));
    out.push((
        "media_clean_row_back",
        "UPDATE media SET r2_key = ?3, bytes = ?4, variants_json = ?5, sha256 = ?6, \
         clean_run = NULL WHERE id = ?1 AND clean_run = ?2"
            .to_owned(),
        vec![
            Param::Int(c.id),
            Param::Text(c.run.to_owned()),
            Param::Text(c.old_key.to_owned()),
            Param::Int(c.old_bytes),
            Param::Text(c.old_variants_json.to_owned()),
            c.old_sha256
                .map_or(Param::Null, |s| Param::Text(s.to_owned())),
        ],
    ));
    out
}

pub(crate) fn json_list(keys: &[String]) -> String {
    let items: Vec<String> = keys.iter().map(|k| crate::api::body::quote(k)).collect();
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
pub(crate) const TRASH_SQL: &str = "WITH live(key) AS (SELECT r2_key FROM media \
     UNION SELECT json_extract(v.value, '$.key') FROM media m, json_each(m.variants_json) v) \
     SELECT t.key AS key, t.media_id AS media_id, m.r2_key AS r2_key, \
     m.variants_json AS variants_json \
     FROM media_trash t LEFT JOIN media m ON m.id = t.media_id \
     WHERE t.key NOT IN (SELECT key FROM live WHERE key IS NOT NULL) \
     ORDER BY t.media_id, t.key LIMIT ?1";

/// One row of [`TRASH_SQL`].
pub(crate) struct TrashRow {
    pub key: String,
    pub media_id: i64,
    /// The item's current `r2_key` and `variants_json`; `None` when the item was deleted.
    pub live: Option<(String, String)>,
}

pub(crate) const UNTRASH_SQL: &str =
    "DELETE FROM media_trash WHERE key IN (SELECT value FROM json_each(?1))";

fn js(p: &Param) -> Result<JsValue> {
    match p {
        Param::Text(t) => Ok(text(t)),
        Param::Int(n) => int(*n),
        Param::Null => Ok(JsValue::NULL),
    }
}

impl D1Store {
    fn param_stmt(&self, name: &'static str, sql: &str, params: &[Param]) -> Result<Stmt> {
        let values = params.iter().map(js).collect::<Result<Vec<_>>>()?;
        self.stmt(name, sql, &values)
    }

    /// The reader's pages are cached by content version: one bump, while the row holds the run,
    /// as a save of a published post bumps (the item may be named by a published post, the
    /// site icon or an option).
    fn run_bump(&self, c: &Commit<'_>) -> Result<Stmt> {
        bump_if(
            self,
            "EXISTS (SELECT 1 FROM media WHERE id = ? AND clean_run = ?)",
            &[int(c.id)?, text(c.run)],
        )
    }

    /// Runs one commit as one batch. `false`: the row no longer held the old keys or sizes
    /// (another clean committed, or a size was added), so nothing changed.
    pub(crate) async fn commit_media_clean(&self, c: &Commit<'_>) -> Result<bool> {
        let mut stmts = Vec::new();
        for (name, sql, params) in commit_sql(c) {
            stmts.push(self.param_stmt(name, &sql, &params)?);
        }
        stmts.push(self.run_bump(c)?);
        let results = self.batch("media_clean_commit", stmts).await?;
        let first = results
            .first()
            .ok_or_else(|| storage("media_clean_commit", "no result for the row update"))?;
        Ok(Self::changes("media_clean_row", first)? == 1)
    }

    /// Undoes a committed run ([`undo_sql`]); `false` when the row no longer held it.
    pub(crate) async fn undo_media_clean(&self, c: &Commit<'_>) -> Result<bool> {
        let mut stmts = vec![self.run_bump(c)?];
        for (name, sql, params) in undo_sql(c) {
            stmts.push(self.param_stmt(name, &sql, &params)?);
        }
        let results = self.batch("media_clean_undo", stmts).await?;
        let last = results
            .last()
            .ok_or_else(|| storage("media_clean_undo", "no result for the row update"))?;
        Ok(Self::changes("media_clean_row_back", last)? == 1)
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
    pub(crate) async fn media_trash(&self, limit: i64) -> Result<Vec<TrashRow>> {
        let s = self.stmt("media_trash", TRASH_SQL, &[int(limit)?])?;
        let mut out = Vec::new();
        for mut r in self.rows(s).await? {
            let key = r.text()?;
            let media_id = r.int()?;
            let r2_key = r.opt_text()?;
            let variants_json = r.opt_text()?;
            out.push(TrashRow {
                key,
                media_id,
                live: r2_key.zip(variants_json),
            });
        }
        Ok(out)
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
    pub(crate) async fn replace_media_variants_at(
        &self,
        id: MediaId,
        r2_key: &str,
        expected: &str,
        new: &str,
    ) -> Result<()> {
        let bump = bump_if(
            self,
            &format!(
                "EXISTS (SELECT 1 FROM media WHERE id = ?1 AND variants_json = ?2 AND r2_key = ?3) \
                 AND ({ON_PUBLISHED})"
            ),
            &[bound(id.0), text(expected), text(r2_key)],
        )?;
        let s = self.stmt(
            "replace_media_variants",
            "UPDATE media SET variants_json = ?4 WHERE id = ?1 AND variants_json = ?2 \
             AND r2_key = ?3",
            &[bound(id.0), text(expected), text(r2_key), text(new)],
        )?;
        let results = self.batch("replace_media_variants", vec![bump, s]).await?;
        if Self::changes("replace_media_variants", &results[1])? == 1 {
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
                        Param::Null => Value::Null,
                    })
                    .collect();
                c.execute(&sql, params_from_iter(values)).unwrap()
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

    fn commit<'a>(run: &'a str, names: &'a [(String, String)], trash: &'a [String]) -> Commit<'a> {
        Commit {
            id: 7,
            run,
            old_key: "media/r/heron.jpg",
            old_variants_json: "[{\"key\":\"media/r/heron-480-aa.avif\"}]",
            old_bytes: 10,
            old_sha256: Some("old"),
            new_key: "media-clean/n/0123456789abcdef.jpg",
            bytes: 9,
            variants_json: "[{\"key\":\"media-clean/n/0123456789abcdef-480-bb.avif\"}]",
            names,
            trash,
            now: 5,
        }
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
        let (names, trash) = (names(), trash());
        run(&c, commit_sql(&commit("r1", &names, &trash)));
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
        let (names, trash) = (names(), trash());
        assert_eq!(run(&c, commit_sql(&commit("r1", &names, &trash)))[0], 1);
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

    /// The loser of two commits changes nothing, even when both sent the same body (the row's
    /// new state is then the same, but its run is the winner's).
    #[test]
    fn a_losing_commit_changes_nothing_even_with_the_same_body() {
        let c = db();
        let (names, trash) = (names(), trash());
        assert_eq!(run(&c, commit_sql(&commit("winner", &names, &trash)))[0], 1);
        // The winner deletes its old objects and forgets them.
        c.execute_batch("DELETE FROM media_trash").unwrap();
        let won = snapshot(&c);
        let changed = run(&c, commit_sql(&commit("loser", &names, &trash)));
        assert!(changed.iter().all(|n| *n == 0), "{changed:?}");
        assert_eq!(snapshot(&c), won);
        let loser = vec![("heron.jpg".to_owned(), "fedcba9876543210.jpg".to_owned())];
        let mut other = commit("other", &loser, &trash);
        other.new_key = "media-clean/l/fedcba9876543210.jpg";
        assert!(run(&c, commit_sql(&other)).iter().all(|n| *n == 0));
        assert_eq!(snapshot(&c), won);
    }

    #[test]
    fn an_undo_puts_everything_back() {
        let c = db();
        stores(&c);
        let before = texts(&c);
        let (names, trash) = (names(), trash());
        let cm = commit("r1", &names, &trash);
        run(&c, commit_sql(&cm));
        assert_ne!(texts(&c), before);
        // Another run's undo does nothing.
        assert!(
            run(&c, undo_sql(&commit("r2", &names, &trash)))
                .iter()
                .all(|n| *n == 0)
        );
        assert_eq!(*run(&c, undo_sql(&cm)).last().unwrap(), 1);
        // Same text everywhere; post versions moved twice (each a change an editor must see).
        assert_eq!(texts(&c), before);
        assert_eq!(
            one(&c, "SELECT CAST(version AS TEXT) FROM posts WHERE id = 1"),
            "3"
        );
        assert_eq!(
            one(
                &c,
                "SELECT coalesce(clean_run, '-') FROM media WHERE id = 7"
            ),
            "-"
        );
        assert_eq!(one(&c, "SELECT sha256 FROM media WHERE id = 7"), "old");
    }

    #[test]
    fn a_size_added_after_staging_makes_the_commit_lose() {
        let c = db();
        let names = names();
        c.execute_batch(
            "UPDATE media SET variants_json = '[{\"key\":\"x\"},{\"key\":\"y\"}]' WHERE id = 7",
        )
        .unwrap();
        assert!(
            run(&c, commit_sql(&commit("r", &names, &[])))
                .iter()
                .all(|n| *n == 0)
        );
        assert_eq!(
            one(&c, "SELECT r2_key FROM media WHERE id = 7"),
            "media/r/heron.jpg"
        );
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
                .query_map([10], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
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

    /// migration-drill step 4: the commit batch at 1.7k, 8.5k and 15k posts, each with two
    /// revisions, its search row and one comment; the item shown by three posts (listed in
    /// `post_media`) and only linked by three more (not listed). `PLUMBLOG_BODY_REPEAT` sets the
    /// body length (12 bytes a repeat, default 40). Prints the time and every statement's plan.
    #[test]
    #[ignore = "measurement"]
    fn commit_at_scale() {
        let repeat: usize = std::env::var("PLUMBLOG_BODY_REPEAT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(40);
        for n in [1_700_i64, 8_500, 15_000] {
            let c = db();
            c.execute_batch("BEGIN").unwrap();
            for i in 100..100 + n {
                let md = format!("Post {i} body text {}", "lorem ipsum ".repeat(repeat));
                c.execute(
                    "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, author_id, title, markdown, html, created_at, updated_at) \
                     VALUES (?1, 'post', ?1, 'en', 's' || ?1, 'published', 1, 1, 't', ?2, ?2, 0, 0)",
                    rusqlite::params![i, md],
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
            for i in [100, 200, 300] {
                c.execute("UPDATE posts SET markdown = markdown || ' ![x](/media/7/heron.jpg)', html = html || '<img src=\"/media/7/heron.jpg\">' WHERE id = ?1", [i]).unwrap();
                c.execute(
                    "INSERT INTO post_media (post_id, media_id) VALUES (?1, 7)",
                    [i],
                )
                .unwrap();
            }
            // Only linked: no post_media row, still rewritten.
            for i in [400, 500, 600] {
                c.execute("UPDATE posts SET markdown = markdown || ' [o](https://blog.example/media/7/heron.jpg)', html = html || '<a href=\"https://blog.example/media/7/heron.jpg\">o</a>' WHERE id = ?1", [i]).unwrap();
            }
            c.execute_batch("COMMIT; ANALYZE").unwrap();
            let (names, trash) = (names(), trash());
            let stmts = commit_sql(&commit("run", &names, &trash));
            for (_, sql, params) in &stmts {
                let values: Vec<Value> = params
                    .iter()
                    .map(|p| match p {
                        Param::Text(t) => Value::Text(t.clone()),
                        Param::Int(v) => Value::Integer(*v),
                        Param::Null => Value::Null,
                    })
                    .collect();
                let mut q = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
                let plan: Vec<String> = q
                    .query_map(params_from_iter(values), |r| r.get::<_, String>(3))
                    .unwrap()
                    .map(|r| r.unwrap())
                    .collect();
                println!("plan {n}: {}", plan.join(" | "));
            }
            let t = std::time::Instant::now();
            let changed = run(&c, stmts);
            println!(
                "posts {n}: commit batch {:.2} ms, rows changed {changed:?}",
                t.elapsed().as_secs_f64() * 1e3
            );
        }
    }
}
