//! Keeps the reader listings of migration 0019 (`listing`, `tag_listing`, `listing_counts`)
//! equal to their derivation: for each site language and translation group with a listed post,
//! the group's post in that language, else (only while multilang is not `"by_lang"`, migration
//! 0028) its smallest id; that post's tags; the entries per key. 0028's marks of languages
//! whose fallbacks are built (`listing_fallbacks`) are kept too: every listed one while off,
//! none while `by_lang`. The migration's triggers keep them right on every write; this heal, run by `blog`
//! right after migrations on every deploy, setup and restore, fixes drift the triggers cannot
//! see (a hand-edited dump, SQL run with the triggers dropped, REPLACE). Languages frozen by
//! migration 0021 (`listing_frozen`, multilang off) are never read or written: their rows are
//! made right when they are listed again. Nor is 0022's set of groups changed while off
//! (`listing_dirty`): the heal writes only the listing tables, which no capture trigger watches.
//!
//! Batched by translation group id: per [`BATCH`] groups one read (the batch's bounds and how
//! many of its rows differ from the derivation), and only when some differ one heal request;
//! then the same for the counters. Every heal statement derives
//! from the rows as they are at that instant and writes only rows that differ, so a second run
//! writes nothing, a run that stops part way leaves the rest for the next one, and a Worker
//! write landing between two statements is kept: D1 runs one statement at a time, the write's
//! triggers keep the tables right, and the next statement derives from it.

use crate::cloudflare::ApiError;
use crate::d1::Database;
use serde_json::Value;

/// The migration that adds the listings; before it is recorded there is nothing to heal.
pub const MIGRATION: &str = "0019_listing.sql";

/// The migration that adds `listing_frozen`; before it is recorded no language is frozen and
/// the table is not there.
pub const FROZEN_MIGRATION: &str = "0021_multilang.sql";

/// How the heal's statements leave frozen languages out; [`unfrozen`] drops it before 0021.
const NOT_FROZEN: &str = "lang NOT IN (SELECT lang FROM listing_frozen)";

/// `sql` for a database without `listing_frozen` (before 0021): nothing is frozen there.
fn unfrozen(sql: &str, frozen: bool) -> String {
    if frozen {
        sql.to_owned()
    } else {
        sql.replace(NOT_FROZEN, "true")
    }
}

/// The migration after which no fallback row is kept while multilang is `"by_lang"`, and that
/// adds `listing_fallbacks`. Before it the triggers still write them, so the heal wants them.
pub const FALLBACKS_MIGRATION: &str = "0028_listing_no_fallback.sql";

/// The stored `multilang` is `"by_lang"`, as 0028's triggers test it (anything else is off);
/// [`with_fallbacks`] makes it false before 0028.
const BY_LANG: &str = "(SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') \
     END FROM settings WHERE key = 'multilang') IS 'by_lang'";

/// `sql` for a database before 0028: every language keeps its fallbacks.
fn with_fallbacks(sql: &str, strict: bool) -> String {
    if strict {
        sql.to_owned()
    } else {
        sql.replace(BY_LANG, "false")
    }
}

/// Translation groups per request.
pub const BATCH: usize = 500;

/// The triggers of migration 0019 (0021 and 0022 recreate the three `listing_langs_*` under
/// the same names, also firing on `multilang`; 0028 those and the three `listing_post_*`). Without any of them the listings drift on the
/// next write, so `blog` stops rather than deploy over a database that lost them.
pub const TRIGGERS: [&str; 16] = [
    "listing_post_insert",
    "listing_post_delete",
    "listing_post_update",
    "listing_row_insert",
    "listing_row_delete",
    "listing_row_update",
    "listing_tag_insert",
    "listing_tag_delete",
    "listing_tag_update",
    "listing_tag_row_insert",
    "listing_tag_row_delete",
    "listing_tag_row_update",
    "listing_tag_gone",
    "listing_langs_insert",
    "listing_langs_update",
    "listing_langs_delete",
];

/// Migration 0022's capture of the groups changed while multilang is off, required once its
/// set (`listing_dirty`) exists: without them a frozen language listed again misses edits.
pub const DIRTY_TRIGGERS: [&str; 6] = [
    "listing_dirty_post_insert",
    "listing_dirty_post_delete",
    "listing_dirty_post_update",
    "listing_dirty_tag_insert",
    "listing_dirty_tag_delete",
    "listing_dirty_tag_update",
];

/// The settings triggers 0022 creates again with bodies that keep `listing_dirty`: running
/// 0021 again by hand after 0022 puts back 0021's bodies under the same names, which miss
/// edits made while off, so [`check_triggers`] counts them missing then.
const DIRTY_BODIES: [&str; 3] = [
    "listing_langs_insert",
    "listing_langs_update",
    "listing_langs_delete",
];

/// The triggers 0028 creates again under the new rule, once its `listing_fallbacks` exists, and
/// a word only their bodies hold: running an older migration again by hand puts back a body
/// that writes fallback rows while `by_lang`, so [`check_triggers`] counts it missing then.
const FALLBACK_BODIES: [(&str, &str); 6] = [
    ("listing_post_insert", "'multilang'"),
    ("listing_post_delete", "'multilang'"),
    ("listing_post_update", "'multilang'"),
    ("listing_langs_insert", "listing_fallbacks"),
    ("listing_langs_update", "listing_fallbacks"),
    ("listing_langs_delete", "listing_fallbacks"),
];

/// The tables the triggers are on (the check reads them by table, see [`check_triggers`]).
const TRIGGER_TABLES: &str = "'posts', 'post_tags', 'listing', 'tag_listing', 'tags', 'settings'";

/// What one run (or one batch) did: groups checked, statements' changed rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub checked: u64,
    pub written: u64,
}

/// Why a run stopped.
#[derive(Debug)]
pub enum Error {
    Api(ApiError),
    /// The named triggers are not in the database.
    MissingTriggers(Vec<String>),
}

impl From<ApiError> for Error {
    fn from(e: ApiError) -> Self {
        Self::Api(e)
    }
}

/// A listed post: what the rule picks from.
const LISTED: &str = "o.status = 'published' AND o.kind = 'post'";

/// The listing rows of the groups `gs.g` (a FROM item named `gs`), as `INSERT ... SELECT`
/// columns: per site language the group's post in it, else, unless `by_lang`, its smallest
/// listed id.
fn wanted(groups: &str) -> String {
    format!(
        "SELECT p.translation_group, l.v, p.id, p.pinned, p.published_at, p.author_id, \
         p.series_id, p.series_position, p.lang = l.v \
         FROM listing_langs l CROSS JOIN ({groups}) gs CROSS JOIN posts p \
         WHERE p.id = COALESCE( \
           (SELECT o.id FROM posts o INDEXED BY posts_group_lang \
            WHERE o.translation_group = gs.g AND o.lang = l.v AND {LISTED}), \
           (SELECT MIN(o.id) FROM posts o INDEXED BY posts_group_lang \
            WHERE o.translation_group = gs.g AND {LISTED} AND NOT {BY_LANG}))"
    )
}

/// The groups in `(after, hi]` with a listed post; `hi` is SQL.
fn listed_groups(after: i64, hi: &str) -> String {
    format!(
        "SELECT DISTINCT o.translation_group AS g FROM posts o INDEXED BY posts_group_lang \
         WHERE o.translation_group > {after} AND o.translation_group <= {hi} AND {LISTED}"
    )
}

/// The heal of the groups in `(after, hi]`: listing rows that should not be there, then the
/// listing upserted where it differs (its triggers move tag rows and counters), then tag rows
/// that should not be there, then tag rows upserted where they differ. Numbers are inlined:
/// D1's REST params bind as text.
fn heal_sql(after: i64, hi: i64) -> String {
    let range = |c: &str| format!("{c} > {after} AND {c} <= {hi}");
    let groups = listed_groups(after, &hi.to_string());
    format!(
        "DELETE FROM listing WHERE {} AND lang NOT IN (SELECT lang FROM listing_frozen) \
           AND (lang NOT IN (SELECT v FROM listing_langs) \
           OR NOT EXISTS (SELECT 1 FROM posts o INDEXED BY posts_group_lang \
           WHERE o.translation_group = listing.grp AND {LISTED} \
           AND (o.lang = listing.lang OR NOT {BY_LANG}))); \
         INSERT INTO listing (grp, lang, post_id, pinned, published_at, author_id, series_id, \
           series_position, native) {} \
         ON CONFLICT (grp, lang) DO UPDATE SET post_id = excluded.post_id, \
           pinned = excluded.pinned, published_at = excluded.published_at, \
           author_id = excluded.author_id, series_id = excluded.series_id, \
           series_position = excluded.series_position, native = excluded.native \
         WHERE post_id IS NOT excluded.post_id OR pinned IS NOT excluded.pinned \
           OR published_at IS NOT excluded.published_at OR author_id IS NOT excluded.author_id \
           OR series_id IS NOT excluded.series_id \
           OR series_position IS NOT excluded.series_position OR native IS NOT excluded.native; \
         DELETE FROM tag_listing WHERE {} AND lang NOT IN (SELECT lang FROM listing_frozen) \
           AND NOT EXISTS (SELECT 1 FROM listing l \
           CROSS JOIN post_tags pt ON pt.post_id = l.post_id WHERE l.grp = tag_listing.grp \
           AND l.lang = tag_listing.lang AND pt.tag_id = tag_listing.tag_id); \
         INSERT INTO tag_listing (grp, lang, tag_id, published_at, post_id, native) \
           SELECT l.grp, l.lang, pt.tag_id, l.published_at, l.post_id, l.native \
           FROM listing l CROSS JOIN post_tags pt ON pt.post_id = l.post_id WHERE {} \
           AND l.lang IN (SELECT v FROM listing_langs) \
         ON CONFLICT (grp, lang, tag_id) DO UPDATE SET published_at = excluded.published_at, \
           post_id = excluded.post_id, native = excluded.native \
         WHERE published_at IS NOT excluded.published_at OR post_id IS NOT excluded.post_id \
           OR native IS NOT excluded.native",
        range("grp"),
        wanted(&groups),
        range("grp"),
        range("l.grp"),
    )
}

/// The counters as a recount of the listings: `(kind, lang, key_id, entries, native)`.
const RECOUNT: &str = "\
    SELECT 'home', lang, 0, COUNT(*), SUM(native) FROM listing \
      WHERE lang NOT IN (SELECT lang FROM listing_frozen) GROUP BY lang \
    UNION ALL SELECT 'author', lang, author_id, COUNT(*), SUM(native) FROM listing \
      WHERE lang NOT IN (SELECT lang FROM listing_frozen) GROUP BY lang, author_id \
    UNION ALL SELECT 'series', lang, series_id, COUNT(*), SUM(native) FROM listing \
      WHERE series_id IS NOT NULL AND lang NOT IN (SELECT lang FROM listing_frozen) \
      GROUP BY lang, series_id \
    UNION ALL SELECT 'tag', lang, tag_id, COUNT(*), SUM(native) FROM tag_listing \
      WHERE lang NOT IN (SELECT lang FROM listing_frozen) GROUP BY lang, tag_id";

/// Counter rows that differ from [`RECOUNT`] (stored rows at 0 count as absent), plus rows of
/// a language no longer listed and listed languages without their home row, plus (`marks`:
/// from 0028 on) marks that should not be there (any while `by_lang`) or are missing (a listed
/// language while off). A read.
fn counters_read(marks: bool) -> String {
    let marks = if marks {
        format!(
            " + (SELECT COUNT(*) FROM listing_fallbacks WHERE {BY_LANG}) \
             + (SELECT COUNT(*) FROM listing_langs WHERE NOT {BY_LANG} \
               AND v NOT IN (SELECT lang FROM listing_fallbacks))"
        )
    } else {
        String::new()
    };
    format!(
        "SELECT (SELECT COUNT(*) FROM ({RECOUNT} EXCEPT SELECT kind, lang, key_id, entries, \
           native FROM listing_counts WHERE lang NOT IN (SELECT lang FROM listing_frozen))) \
         + (SELECT COUNT(*) FROM (SELECT kind, lang, key_id, entries, native FROM listing_counts \
           WHERE (entries <> 0 OR native <> 0) AND lang NOT IN (SELECT lang FROM listing_frozen) \
           EXCEPT SELECT * FROM ({RECOUNT}))) \
         + (SELECT COUNT(*) FROM listing_counts WHERE lang NOT IN (SELECT v FROM listing_langs) \
           AND lang NOT IN (SELECT lang FROM listing_frozen)) \
         + (SELECT COUNT(*) FROM listing_langs WHERE v NOT IN (SELECT lang FROM listing_counts \
           WHERE kind = 'home' AND key_id = 0)){marks} \
         AS stale"
    )
}

/// The counters set to [`RECOUNT`], each statement reading and writing at the same instant:
/// rows of a language no longer listed go, entries and native per key are upserted where they
/// differ, every listed language gets its home row (the triggers count a language only once it
/// has one, and the settings triggers read it as "this language is built"), then rows with
/// nothing left are set to 0. `marks` (from 0028 on): then the marks are set like the settings
/// triggers leave them, after the batches made the rows right (every listed language's
/// fallbacks are built while off; none is kept while `by_lang`).
fn counters_heal(marks: bool) -> String {
    let marks = if marks {
        format!(
            "; DELETE FROM listing_fallbacks WHERE {BY_LANG}; \
             INSERT INTO listing_fallbacks (lang) SELECT v FROM listing_langs \
               WHERE NOT {BY_LANG} ON CONFLICT (lang) DO NOTHING"
        )
    } else {
        String::new()
    };
    format!(
        "DELETE FROM listing_counts WHERE kind IN ('home', 'author', 'series', 'tag') \
           AND lang NOT IN (SELECT v FROM listing_langs) \
           AND lang NOT IN (SELECT lang FROM listing_frozen); \
         INSERT INTO listing_counts (kind, lang, key_id, entries, native) {RECOUNT} \
         ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = excluded.entries, \
           native = excluded.native \
         WHERE entries IS NOT excluded.entries OR native IS NOT excluded.native; \
         INSERT INTO listing_counts (kind, lang, key_id, entries, native) \
           SELECT 'home', v, 0, 0, 0 FROM listing_langs WHERE true ON CONFLICT DO NOTHING; \
         UPDATE listing_counts SET entries = 0, native = 0 WHERE (entries <> 0 OR native <> 0) \
           AND lang NOT IN (SELECT lang FROM listing_frozen) AND NOT CASE kind \
             WHEN 'home' THEN EXISTS (SELECT 1 FROM listing l INDEXED BY listing_home \
               WHERE l.lang = listing_counts.lang) \
             WHEN 'author' THEN EXISTS (SELECT 1 FROM listing l INDEXED BY listing_author \
               WHERE l.lang = listing_counts.lang AND l.author_id = listing_counts.key_id) \
             WHEN 'series' THEN EXISTS (SELECT 1 FROM listing l INDEXED BY listing_series \
               WHERE l.lang = listing_counts.lang AND l.series_id = listing_counts.key_id) \
             ELSE EXISTS (SELECT 1 FROM tag_listing t INDEXED BY tag_listing_page \
               WHERE t.lang = listing_counts.lang AND t.tag_id = listing_counts.key_id) END\
         {marks}"
    )
}

/// The batch after `after`: how many groups it holds, the last one (`hi`), and how many of
/// its listing and tag rows differ from the derivation either way (`stale`). Groups are those
/// of any post and of any listing row (a group whose posts are all gone has only the latter).
/// A read.
fn read_sql(after: i64) -> String {
    let hi = "(SELECT hi FROM b)";
    let cols = "grp, lang, post_id, pinned, published_at, author_id, series_id, \
                series_position, native";
    let tcols = "grp, lang, tag_id, published_at, post_id, native";
    format!(
        "WITH k(g) AS (SELECT g FROM ( \
           SELECT translation_group AS g FROM posts WHERE translation_group > {after} \
           UNION SELECT grp FROM listing WHERE grp > {after}) ORDER BY g LIMIT {BATCH}), \
         b(hi) AS (SELECT MAX(g) FROM k), \
         w({cols}) AS MATERIALIZED ({}), \
         s AS MATERIALIZED (SELECT {cols} FROM listing \
           WHERE grp > {after} AND grp <= {hi} AND lang NOT IN (SELECT lang FROM listing_frozen)), \
         wt AS MATERIALIZED (SELECT w.grp, w.lang, pt.tag_id, w.published_at, w.post_id, \
           w.native FROM w CROSS JOIN post_tags pt ON pt.post_id = w.post_id), \
         st AS MATERIALIZED (SELECT {tcols} FROM tag_listing \
           WHERE grp > {after} AND grp <= {hi} AND lang NOT IN (SELECT lang FROM listing_frozen)) \
         SELECT (SELECT COUNT(*) FROM k) AS n, {hi} AS hi, \
           (SELECT COUNT(*) FROM (SELECT * FROM w EXCEPT SELECT * FROM s)) \
           + (SELECT COUNT(*) FROM (SELECT * FROM s EXCEPT SELECT * FROM w)) \
           + (SELECT COUNT(*) FROM (SELECT * FROM wt EXCEPT SELECT * FROM st)) \
           + (SELECT COUNT(*) FROM (SELECT * FROM st EXCEPT SELECT * FROM wt)) AS stale",
        wanted(&listed_groups(after, hi))
    )
}

/// Every statement text the heal sends, named (one batch from group 0, the counters), so the
/// plan check of the migration's statements (`tests/listing/plan.rs`) runs over them too.
#[doc(hidden)]
#[must_use]
pub fn plan_statements() -> Vec<(&'static str, String)> {
    vec![
        ("heal read", read_sql(0)),
        (
            "heal batch",
            heal_sql(0, i64::try_from(BATCH).unwrap_or(i64::MAX)),
        ),
        ("heal counters read", counters_read(true)),
        ("heal counters", counters_heal(true)),
    ]
}

/// Fails with [`Error::MissingTriggers`] unless every trigger of [`TRIGGERS`] exists, and of
/// [`DIRTY_TRIGGERS`] when `listing_dirty` does (0022 applied), with [`DIRTY_BODIES`] then
/// naming `listing_dirty` in their SQL (not 0021's bodies), and with [`FALLBACK_BODIES`] holding
/// their word when `listing_fallbacks` does (0028 applied). 1 read.
///
/// # Errors
/// An API error, or the missing trigger names.
pub fn check_triggers(db: &Database) -> Result<(), Error> {
    // By table, not by name: the names contain insert/update/delete, and a request holding
    // them looks like a write to anything that sorts requests by those words (the setup tests).
    let rows = db.rows(
        &format!(
            "SELECT name, sql FROM sqlite_master WHERE (type = 'trigger' \
             AND tbl_name IN ({TRIGGER_TABLES})) \
             OR (type = 'table' AND name IN ('listing_dirty', 'listing_fallbacks'))"
        ),
        &[],
    )?;
    let found: Vec<&str> = rows
        .iter()
        .filter_map(|r| r.get("name").and_then(Value::as_str))
        .collect();
    let dirty: &[&str] = if found.contains(&"listing_dirty") {
        &DIRTY_TRIGGERS
    } else {
        &[]
    };
    let holds = |t: &str, word: &str| {
        rows.iter().any(|r| {
            r.get("name").and_then(Value::as_str) == Some(t)
                && r.get("sql")
                    .and_then(Value::as_str)
                    .is_some_and(|q| q.contains(word))
        })
    };
    let strict = found.contains(&"listing_fallbacks");
    let stale = |t: &str| {
        (!dirty.is_empty() && DIRTY_BODIES.contains(&t) && !holds(t, "listing_dirty"))
            || (strict
                && FALLBACK_BODIES
                    .iter()
                    .any(|(name, word)| *name == t && !holds(t, word)))
    };
    let missing: Vec<String> = TRIGGERS
        .iter()
        .chain(dirty)
        .filter(|t| !found.contains(t) || stale(t))
        .map(|t| (*t).to_owned())
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(Error::MissingTriggers(missing))
    }
}

fn written(results: &[crate::d1::StatementResult]) -> u64 {
    results
        .iter()
        .map(crate::d1::StatementResult::changes)
        .sum()
}

/// Checks the triggers, heals every group, [`BATCH`] at a time, then the counters. `on_batch`
/// gets each group batch's counts. Returns the totals (`checked`: groups).
///
/// # Errors
/// Missing triggers (nothing written), or the first API error; batches before it stay
/// written, and the next run carries on.
/// `frozen`: migration 0021 is recorded ([`FROZEN_MIGRATION`]), so `listing_frozen` exists and
/// its languages are left alone. `strict`: migration 0028 is recorded ([`FALLBACKS_MIGRATION`]),
/// so no fallback row is wanted while `by_lang` and `listing_fallbacks` is kept.
pub fn sync(
    db: &Database,
    frozen: bool,
    strict: bool,
    mut on_batch: impl FnMut(Counts),
) -> Result<Counts, Error> {
    check_triggers(db)?;
    let sql = |q: &str| with_fallbacks(&unfrozen(q, frozen), strict);
    let mut total = Counts::default();
    // Ids only grow within a run, so no batch is healed twice and the loop always ends.
    let mut after = 0i64;
    loop {
        let rows = db.rows(&sql(&read_sql(after)), &[])?;
        let row = rows.first();
        let field = |k: &str| row.and_then(|r| r.get(k)).and_then(Value::as_i64);
        let (Some(n), Some(stale)) = (field("n"), field("stale")) else {
            return Err(crate::d1::malformed(format!("listing batch read: {row:?}")).into());
        };
        if n == 0 {
            break;
        }
        let hi = field("hi").ok_or_else(|| {
            crate::d1::malformed(format!("listing batch read without hi: {row:?}"))
        })?;
        let batch = Counts {
            checked: n.unsigned_abs(),
            written: if stale == 0 {
                0
            } else {
                written(&db.query(&sql(&heal_sql(after, hi)), &[])?)
            },
        };
        on_batch(batch);
        total.checked += batch.checked;
        total.written += batch.written;
        after = hi;
        if n.unsigned_abs() < BATCH as u64 {
            break;
        }
    }
    let rows = db.rows(&sql(&counters_read(strict)), &[])?;
    let Some(stale) = rows
        .first()
        .and_then(|r| r.get("stale"))
        .and_then(Value::as_i64)
    else {
        return Err(crate::d1::malformed(format!("listing counters read: {rows:?}")).into());
    };
    if stale != 0 {
        total.written += written(&db.query(&sql(&counters_heal(strict)), &[])?);
    }
    Ok(total)
}

#[cfg(test)]
mod plans {
    use super::{counters_heal, counters_read, heal_sql, read_sql};
    use rusqlite::Connection;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        for m in crate::migrations::bundled() {
            c.execute_batch(&m.sql).unwrap();
        }
        c
    }

    /// `(detail, under a correlated subquery)` per line of `EXPLAIN QUERY PLAN sql`.
    fn plan(c: &Connection, sql: &str) -> Vec<(String, bool)> {
        let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let rows: Vec<(i64, i64, String)> = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(3)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let mut correlated = Vec::new();
        rows.into_iter()
            .map(|(id, parent, d)| {
                let under = correlated.contains(&parent);
                if under || d.starts_with("CORRELATED") {
                    correlated.push(id);
                }
                (d, under)
            })
            .collect()
    }

    /// No scan under a correlated subquery (it runs per outer row); a `posts` lookup (alias
    /// `o`) seeks `posts_group_lang`; a bare table scan only of the language list, the named
    /// subqueries and `listing_counts`. `whole`: a full index scan is the point (a recount).
    fn check(c: &Connection, sql: &str, whole: bool, want: &[&str]) {
        let lines = plan(c, sql);
        let all = lines
            .iter()
            .map(|l| l.0.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let head: String = sql.split_whitespace().take(6).collect::<Vec<_>>().join(" ");
        for w in want {
            assert!(lines.iter().any(|l| l.0 == *w), "{head}: no {w:?}:\n{all}");
        }
        for (d, under) in &lines {
            if d.starts_with("SEARCH o ") {
                assert!(d.contains("posts_group_lang"), "{head}: {d:?}:\n{all}");
            }
            let Some(what) = d.strip_prefix("SCAN ") else {
                continue;
            };
            if what == "CONSTANT ROW" || what.starts_with("(subquery-") || what.contains("VIRTUAL")
            {
                continue;
            }
            assert!(!under, "{head}: scan per outer row {d:?}:\n{all}");
            if what.contains(" USING ") {
                assert!(whole, "{head}: full index scan {d:?}:\n{all}");
            } else {
                let view =
                    what == "listing_langs" || (what == "l" && sql.contains("listing_langs l"));
                // `listing_fallbacks`: a row per language at most (0028's marks).
                let named = [
                    "k",
                    "b",
                    "w",
                    "s",
                    "wt",
                    "st",
                    "gs",
                    "listing_counts",
                    "listing_fallbacks",
                ]
                .contains(&what);
                assert!(view || named, "{head}: full table scan {d:?}:\n{all}");
            }
        }
    }

    const GROUPS: &str =
        "SEARCH o USING INDEX posts_group_lang (translation_group>? AND translation_group<?)";
    const FALLBACK: &str = "SEARCH o USING INDEX posts_group_lang (translation_group=?)";
    const IN_LANG: &str = "SEARCH o USING INDEX posts_group_lang (translation_group=? AND lang=?)";

    /// The heal of a batch (`wanted`, its groups and the deletes) reads the batch's range of
    /// each table and seeks per group: no read of every published post per batch or per group.
    #[test]
    fn heal_reads_its_batch_by_index() {
        let c = db();
        let heal = heal_sql(0, 500);
        let parts: Vec<&str> = heal.split(';').collect();
        assert_eq!(parts.len(), 4);
        check(&c, parts[0], false, &[FALLBACK]);
        check(&c, parts[1], false, &[GROUPS, FALLBACK, IN_LANG]);
        check(&c, parts[2], false, &[]);
        check(&c, parts[3], false, &[]);
        check(&c, &read_sql(0), false, &[GROUPS, FALLBACK, IN_LANG]);
    }

    /// The counters: a recount reads `listing` and `tag_listing` once in index order; a counter
    /// with nothing left probes the one index of its kind.
    #[test]
    fn counters_heal_probes_by_kind() {
        let c = db();
        let heal = counters_heal(true);
        let parts: Vec<&str> = heal.split(';').collect();
        assert_eq!(parts.len(), 6);
        for p in &parts[..3] {
            check(&c, p, true, &[]);
        }
        check(
            &c,
            parts[3],
            false,
            &[
                "SEARCH l USING COVERING INDEX listing_home (lang=?)",
                "SEARCH l USING COVERING INDEX listing_author (lang=? AND author_id=?)",
                "SEARCH l USING COVERING INDEX listing_series (lang=? AND series_id=?)",
                "SEARCH t USING COVERING INDEX tag_listing_page (lang=? AND tag_id=?)",
            ],
        );
        // 0028's marks: a seek of the setting and a read of the (few) marks and languages.
        for p in &parts[4..] {
            check(&c, p, false, &[]);
        }
        check(&c, &counters_read(true), true, &[]);
    }
}
