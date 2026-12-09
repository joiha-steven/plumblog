//! Migration 0019's triggers against the rule, on real SQLite with every migration applied:
//! a random sequence of the writes the app (and hand-run SQL) makes, and after each one the
//! three tables compared with a from-scratch derivation written only here ([`want_listing`],
//! which states the rule the way the reader's per-row probe does).
//!
//! Fixed seed: `listing::rule::ops_keep_the_listing_equal_to_the_rule_fixed_seed`. Random seed:
//! `..._random_seed` prints `listing seed=N`; rerun it with `LISTING_SEED=N`.

use plumblog_cli::migrations;
use rusqlite::{Connection, params};
use std::fmt::Write as _;

/// Applies the bundled migrations up to (and without) `stop`, or all of them.
pub fn db_until(stop: Option<&str>) -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    for m in migrations::bundled() {
        if Some(m.name.as_str()) == stop {
            break;
        }
        conn.execute_batch(&m.sql)
            .unwrap_or_else(|e| panic!("{}: {e}", m.name));
    }
    conn
}

pub fn migration_sql(name: &str) -> String {
    migrations::bundled()
        .into_iter()
        .find(|m| m.name == name)
        .unwrap()
        .sql
}

/// The reader's language list from the settings, as `reader_db.rs` parses it: `site_languages`
/// counts only while `multilang` is the JSON string `"by_lang"` (`gated`: from 0021 on).
fn languages(
    site_lang: Option<&str>,
    site_languages: Option<&str>,
    multilang: Option<&str>,
    gated: bool,
) -> Vec<String> {
    let lang = site_lang
        .and_then(|v| serde_json::from_str::<serde_json::Value>(v).ok())
        .and_then(|v| v.as_str().map(str::to_owned))
        .filter(|l| plumblog_model::is_lang(l))
        .unwrap_or_else(|| "en".into());
    let mut out = vec![lang];
    let by_lang = multilang
        .and_then(|v| serde_json::from_str::<serde_json::Value>(v).ok())
        .is_some_and(|v| v == "by_lang");
    if gated && !by_lang {
        return out;
    }
    if let Some(serde_json::Value::Array(items)) =
        site_languages.and_then(|v| serde_json::from_str(v).ok())
    {
        for i in items {
            if let Some(l) = i.as_str().filter(|l| plumblog_model::is_lang(l))
                && !out.iter().any(|o| o == l)
            {
                out.push(l.to_owned());
            }
        }
    }
    out
}

/// The listing as the rule wants it, for the languages in the JSON array `?1`: a listed post
/// represents its group in X when it is in X, or (not `strict`) when its group has no listed
/// post in X and none with a smaller id. `strict`: multilang is `by_lang` from migration 0028 on,
/// when no post stands in for a missing translation.
fn want_listing(strict: bool) -> String {
    let fallback = if strict { "0" } else { "1" };
    format!(
        "SELECT p.translation_group AS grp, l.value AS lang, p.id AS post_id, p.pinned, \
           p.published_at, p.author_id, p.series_id, p.series_position, \
           p.lang = l.value AS native \
         FROM json_each(?1) l JOIN posts p ON p.status = 'published' AND p.kind = 'post' \
         WHERE p.lang = l.value OR ({fallback} AND NOT EXISTS (SELECT 1 FROM posts o \
           WHERE o.translation_group = p.translation_group AND o.status = 'published' \
           AND o.kind = 'post' AND (o.lang = l.value OR o.id < p.id)))"
    )
}

fn want_tags(strict: bool) -> String {
    format!(
        "SELECT w.grp, w.lang, pt.tag_id, w.published_at, w.post_id, w.native \
         FROM ({}) w JOIN post_tags pt ON pt.post_id = w.post_id",
        want_listing(strict)
    )
}

fn want_counts(strict: bool) -> String {
    let w = want_listing(strict);
    format!(
        "SELECT 'home', lang, 0, COUNT(*), SUM(native) FROM ({w}) GROUP BY lang \
         UNION ALL SELECT 'author', lang, author_id, COUNT(*), SUM(native) FROM ({w}) \
           GROUP BY lang, author_id \
         UNION ALL SELECT 'series', lang, series_id, COUNT(*), SUM(native) FROM ({w}) \
           WHERE series_id IS NOT NULL GROUP BY lang, series_id \
         UNION ALL SELECT 'tag', lang, tag_id, COUNT(*), SUM(native) FROM ({}) \
           GROUP BY lang, tag_id",
        want_tags(strict)
    )
}

const STORED_LISTING: &str = "SELECT grp, lang, post_id, pinned, published_at, author_id, \
     series_id, series_position, native FROM listing";
const STORED_TAGS: &str =
    "SELECT grp, lang, tag_id, published_at, post_id, native FROM tag_listing";
const STORED_COUNTS: &str = "SELECT kind, lang, key_id, entries, native FROM listing_counts \
     WHERE (entries <> 0 OR native <> 0)";

pub fn rows(conn: &Connection, sql: &str, langs: &str) -> Vec<String> {
    let mut st = conn.prepare(sql).unwrap();
    let n = st.column_count();
    let bind = sql.contains("?1");
    let mut q = if bind {
        st.query(params![langs]).unwrap()
    } else {
        st.query([]).unwrap()
    };
    let mut out = Vec::new();
    while let Some(r) = q.next().unwrap() {
        let mut s = String::new();
        for i in 0..n {
            let v: rusqlite::types::Value = r.get(i).unwrap();
            write!(s, "{v:?}|").unwrap();
        }
        out.push(s);
    }
    out.sort();
    out
}

/// Rows of frozen languages (0021 `listing_frozen`; none before it) are left out of the
/// comparison: nothing keeps them while frozen (checked by [`frozen_rows`]).
fn not_frozen(conn: &Connection) -> &'static str {
    let has: bool = conn
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'listing_frozen')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    if has {
        "lang NOT IN (SELECT lang FROM listing_frozen)"
    } else {
        "true"
    }
}

/// The frozen languages and every row they hold in the three tables.
pub fn frozen_rows(conn: &Connection) -> (Vec<String>, Vec<String>) {
    let langs = rows(conn, "SELECT lang FROM listing_frozen", "");
    let f = "WHERE lang IN (SELECT lang FROM listing_frozen)";
    let mut all = rows(conn, &format!("{STORED_LISTING} {f}"), "");
    all.extend(rows(conn, &format!("{STORED_TAGS} {f}"), ""));
    all.extend(rows(conn, &format!("SELECT * FROM listing_counts {f}"), ""));
    (langs, all)
}

/// Every difference between the stored tables and the derivation, empty when they agree.
pub fn drift(conn: &Connection, langs: &[String]) -> Vec<String> {
    let fallbacks = has_table(conn, "listing_fallbacks");
    let strict = fallbacks && by_lang(conn);
    let listed = langs;
    let langs = serde_json::to_string(langs).unwrap();
    let nf = not_frozen(conn);
    let mut out = Vec::new();
    for (name, stored, want) in [
        (
            "listing",
            format!("{STORED_LISTING} WHERE {nf}"),
            want_listing(strict),
        ),
        (
            "tag_listing",
            format!("{STORED_TAGS} WHERE {nf}"),
            want_tags(strict),
        ),
        (
            "listing_counts",
            format!("{STORED_COUNTS} AND {nf}"),
            want_counts(strict),
        ),
    ] {
        let (s, w) = (rows(conn, &stored, &langs), rows(conn, &want, &langs));
        out.extend(
            s.iter()
                .filter(|r| !w.contains(r))
                .map(|r| format!("{name} extra {r}")),
        );
        out.extend(
            w.iter()
                .filter(|r| !s.contains(r))
                .map(|r| format!("{name} missing {r}")),
        );
    }
    // Every listed language has its home row (0 entries included), and no other has any row.
    let homes = rows(
        conn,
        &format!("SELECT lang FROM listing_counts WHERE kind = 'home' AND {nf}"),
        "",
    );
    let mut want: Vec<String> = serde_json::from_str::<Vec<String>>(&langs)
        .unwrap()
        .iter()
        .map(|l| format!("{:?}|", rusqlite::types::Value::Text(l.clone())))
        .collect();
    want.sort();
    if homes != want {
        out.push(format!("home rows {homes:?}, want {want:?}"));
    }
    let strays = rows(
        conn,
        &format!(
            "SELECT DISTINCT lang FROM listing_counts \
             WHERE lang NOT IN (SELECT value FROM json_each(?1)) AND {nf}"
        ),
        &langs,
    );
    if !strays.is_empty() {
        out.push(format!("counter rows of unlisted languages {strays:?}"));
    }
    if nf != "true" {
        let both = rows(
            conn,
            "SELECT lang FROM listing_frozen WHERE lang IN (SELECT value FROM json_each(?1))",
            &langs,
        );
        if !both.is_empty() {
            out.push(format!("listed and frozen {both:?}"));
        }
    }
    if fallbacks {
        out.extend(marks_drift(conn, strict, listed));
    }
    out
}

/// 0028's marks: none while `by_lang` (no fallback row anywhere), every listed language while
/// off (its fallbacks are built), and no fallback row of a language not marked.
fn marks_drift(conn: &Connection, strict: bool, listed: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let marked = rows(conn, "SELECT lang FROM listing_fallbacks", "");
    let stray = rows(
        conn,
        "SELECT lang, native FROM listing WHERE native = 0 \
         UNION SELECT lang, native FROM tag_listing WHERE native = 0",
        "",
    );
    if strict && !(marked.is_empty() && stray.is_empty()) {
        out.push(format!(
            "by_lang: marks {marked:?}, fallback rows {stray:?}"
        ));
    }
    if !strict {
        let unmarked = rows(
            conn,
            "SELECT DISTINCT lang FROM listing WHERE native = 0 \
             AND lang NOT IN (SELECT lang FROM listing_fallbacks)",
            "",
        );
        if !unmarked.is_empty() {
            out.push(format!("off: fallback rows of unmarked {unmarked:?}"));
        }
        for l in listed {
            let l = format!("{:?}|", rusqlite::types::Value::Text(l.clone()));
            if !marked.contains(&l) {
                out.push(format!("off: listed {l} not marked built"));
            }
        }
    }
    out
}

fn has_table(conn: &Connection, name: &str) -> bool {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = ?1)",
        [name],
        |r| r.get(0),
    )
    .unwrap()
}

/// The stored `multilang` parsed as the reader does (`languages` above): the JSON string
/// `"by_lang"`, anything else (or no row) is off.
fn by_lang(conn: &Connection) -> bool {
    let v: Option<String> = conn
        .query_row(
            "SELECT value_json FROM settings WHERE key = 'multilang'",
            [],
            |r| r.get(0),
        )
        .ok();
    v.and_then(|v| serde_json::from_str::<serde_json::Value>(&v).ok())
        .is_some_and(|v| v == "by_lang")
}

/// Rows of the three tables, to compare before and after a write that must change none.
pub fn snapshot(conn: &Connection) -> Vec<String> {
    let mut all = rows(conn, STORED_LISTING, "");
    all.extend(rows(conn, STORED_TAGS, ""));
    all.extend(rows(conn, "SELECT * FROM listing_counts", ""));
    all
}

/// splitmix64: small, fixed, no dependency.
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    pub fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[usize::try_from(self.below(xs.len() as u64)).unwrap()]
    }
    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

const LANGS: [&str; 4] = ["en", "vi", "fr", "de"];

/// Users 1-3, tags and series 1-6.
pub fn base(conn: &Connection) {
    conn.execute_batch(
        "INSERT INTO users (id, login, slug, display_name, role, created_at, updated_at) VALUES \
           (1, 'a', 'a', 'A', 'owner', 0, 0), (2, 'b', 'b', 'B', 'writer', 0, 0), \
           (3, 'c', 'c', 'C', 'writer', 0, 0); \
         WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < 6) \
           INSERT INTO tags (slug, name) SELECT 't' || i, 'T' || i FROM k; \
         WITH RECURSIVE k(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM k WHERE i < 6) \
           INSERT INTO series (slug, title) SELECT 's' || i, 'S' || i FROM k;",
    )
    .unwrap();
}

fn ids(conn: &Connection, sql: &str) -> Vec<i64> {
    let mut st = conn.prepare(sql).unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// Statement errors (a unique or check constraint the random op broke) leave the database as
/// it was, like a refused API call.
fn run(conn: &Connection, sql: &str) -> bool {
    conn.execute_batch(sql).is_ok()
}

/// The app's tag write on save: drop the links not kept, add the new ones.
fn save_tags(post: i64, tags: &[i64]) -> String {
    let list = serde_json::to_string(tags).unwrap();
    format!(
        "DELETE FROM post_tags WHERE post_id = {post} \
           AND tag_id NOT IN (SELECT value FROM json_each('{list}')); \
         INSERT INTO post_tags (post_id, tag_id) SELECT DISTINCT {post}, value \
           FROM json_each('{list}') WHERE true ON CONFLICT (post_id, tag_id) DO NOTHING;"
    )
}

/// The site's settings as the test set them.
#[derive(Default)]
pub struct Site {
    pub lang: Option<String>,
    pub languages: Option<String>,
    group: i64,
    slug: i64,
    pub multilang: Option<String>,
    /// The schema has no listing tables yet: edits are not snapshotted.
    pub before_0019: bool,
    /// The view does not read `multilang` yet (before 0021): no flips, every language counts.
    pub before_0021: bool,
}

impl Site {
    pub fn langs(&self) -> Vec<String> {
        languages(
            self.lang.as_deref(),
            self.languages.as_deref(),
            self.multilang.as_deref(),
            !self.before_0021,
        )
    }

    /// Sets (`Some`) or deletes (`None`) a setting through the app's upsert.
    pub fn set(&mut self, conn: &Connection, key: &str, value: Option<String>) {
        match &value {
            Some(v) => conn
                .execute(
                    "INSERT INTO settings (key, value_json, updated_at) VALUES (?1, ?2, 0) \
                     ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json, \
                     updated_at = excluded.updated_at",
                    params![key, v],
                )
                .unwrap(),
            None => conn
                .execute("DELETE FROM settings WHERE key = ?1", params![key])
                .unwrap(),
        };
        match key {
            "site_lang" => self.lang = value,
            "site_languages" => self.languages = value,
            "multilang" => self.multilang = value,
            _ => panic!("not a language setting: {key}"),
        }
    }
}

fn random_tags(rng: &mut Rng, conn: &Connection) -> Vec<i64> {
    let all = ids(conn, "SELECT id FROM tags ORDER BY id");
    (0..rng.below(4))
        .filter_map(|_| {
            all.get(usize::try_from(rng.below(all.len().max(1) as u64)).unwrap())
                .copied()
        })
        .collect()
}

fn series_sql(rng: &mut Rng, conn: &Connection) -> String {
    let all = ids(conn, "SELECT id FROM series ORDER BY id");
    if all.is_empty() || rng.chance(40) {
        "NULL".into()
    } else {
        rng.pick(&all).to_string()
    }
}

/// The statements of `merge_tags` in crates/worker/src/d1/taxonomy.rs, verbatim and in order
/// (the worker crate is wasm-only, so they are copied: change both together). Binds follow the
/// worker's: listing and links take (from, into), the counter takes `into` as ?1.
const MERGE_TAGS: [(&str, u8); 5] = [
    (
        "UPDATE posts SET version = version + 1 \
         WHERE id IN (SELECT post_id FROM post_tags WHERE tag_id = ?)",
        1,
    ),
    (
        "UPDATE tag_listing SET tag_id = ?2 WHERE tag_id = ?1 AND lang IN \
         (SELECT v FROM listing_langs) \
         AND NOT EXISTS (SELECT 1 FROM tag_listing t WHERE t.grp = tag_listing.grp \
         AND t.lang = tag_listing.lang AND t.tag_id = ?2)",
        2,
    ),
    (
        "INSERT INTO listing_counts (kind, lang, key_id, entries, native) \
         SELECT 'tag', c.lang, ?1, \
         (SELECT COUNT(*) FROM tag_listing t WHERE t.lang = c.lang AND t.tag_id = ?1), \
         (SELECT COALESCE(SUM(t.native), 0) FROM tag_listing t \
          WHERE t.lang = c.lang AND t.tag_id = ?1) \
         FROM listing_counts c WHERE c.kind = 'home' AND c.key_id = 0 \
         AND c.lang IN (SELECT v FROM listing_langs) \
         AND EXISTS (SELECT 1 FROM tag_listing t WHERE t.lang = c.lang \
         AND t.tag_id = ?1) \
         ON CONFLICT (kind, lang, key_id) DO UPDATE SET entries = excluded.entries, \
         native = excluded.native \
         WHERE entries IS NOT excluded.entries OR native IS NOT excluded.native",
        1,
    ),
    (
        "INSERT OR IGNORE INTO post_tags (post_id, tag_id) \
         SELECT post_id, ?2 FROM post_tags WHERE tag_id = ?1",
        2,
    ),
    ("DELETE FROM tags WHERE id = ?", 1),
];

/// Runs the worker's tag merge as one transaction (the worker batches it atomically).
pub fn merge_tags(conn: &Connection, from: i64, into: i64) {
    conn.execute_batch("BEGIN").unwrap();
    for (i, (sql, n)) in MERGE_TAGS.iter().enumerate() {
        // Statement 3 binds `into` alone; the others bind `from` first.
        let r = match (i, n) {
            (2, _) => conn.execute(sql, params![into]),
            (_, 1) => conn.execute(sql, params![from]),
            _ => conn.execute(sql, params![from, into]),
        };
        r.unwrap();
    }
    conn.execute_batch("COMMIT").unwrap();
}

/// One random write; returns its name. `checked` asserts writes that must change no listing
/// row change none.
#[allow(clippy::too_many_lines)]
pub fn op(rng: &mut Rng, conn: &Connection, site: &mut Site) -> &'static str {
    let posts = ids(conn, "SELECT id FROM posts ORDER BY id");
    let groups = ids(
        conn,
        "SELECT DISTINCT translation_group FROM posts ORDER BY 1",
    );
    let post = if posts.is_empty() {
        0
    } else {
        *rng.pick(&posts)
    };
    let pick = rng.below(100);
    match pick {
        0..=19 => {
            // Create: a new group or a translation in an existing one; draft, scheduled or
            // published; a page now and then.
            site.slug += 1;
            let group = if groups.is_empty() || rng.chance(50) {
                site.group += 1;
                1_000_000 + site.group
            } else {
                *rng.pick(&groups)
            };
            let status = *rng.pick(&["draft", "draft", "published", "published", "scheduled"]);
            let kind = if rng.chance(10) { "page" } else { "post" };
            let series = series_sql(rng, conn);
            let ok = run(
                conn,
                &format!(
                    "INSERT INTO posts (kind, translation_group, lang, slug, status, \
                     published_at, author_id, title, markdown, html, created_at, updated_at, \
                     pinned, series_id, series_position) VALUES ('{kind}', {group}, '{}', \
                     's{}', '{status}', {}, {}, 't', 'm', 'h', 0, 0, {}, {series}, {});",
                    rng.pick(&LANGS),
                    site.slug,
                    rng.below(20),
                    1 + rng.below(3),
                    u8::from(rng.chance(15)),
                    rng.below(4),
                ),
            );
            if ok {
                let id = conn.last_insert_rowid();
                let tags = random_tags(rng, conn);
                assert!(run(conn, &save_tags(id, &tags)));
            }
            "create"
        }
        20..=41 if post > 0 => {
            // The app's save: every column set, some changed, then the tag diff.
            let (status, lang, pinned, at, author, pos): (
                String,
                String,
                i64,
                Option<i64>,
                i64,
                Option<i64>,
            ) = conn
                .query_row(
                    "SELECT status, lang, pinned, published_at, author_id, series_position \
                     FROM posts WHERE id = ?1",
                    [post],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                        ))
                    },
                )
                .unwrap();
            let series: String = conn
                .query_row(
                    "SELECT COALESCE(series_id, 'NULL') FROM posts WHERE id = ?1",
                    [post],
                    |r| {
                        r.get::<_, rusqlite::types::Value>(0).map(|v| match v {
                            rusqlite::types::Value::Integer(i) => i.to_string(),
                            _ => "NULL".into(),
                        })
                    },
                )
                .unwrap();
            if status == "trashed" {
                return "save skipped (trashed)";
            }
            let status = if rng.chance(20) {
                (*rng.pick(&["draft", "published", "scheduled"])).to_owned()
            } else {
                status
            };
            let lang = if rng.chance(10) {
                (*rng.pick(&LANGS)).to_owned()
            } else {
                lang
            };
            let pinned = if rng.chance(10) { 1 - pinned } else { pinned };
            let at = match at {
                Some(a) if !rng.chance(15) => a,
                _ => i64::try_from(rng.below(20)).unwrap(),
            };
            let author = if rng.chance(10) {
                1 + i64::try_from(rng.below(3)).unwrap()
            } else {
                author
            };
            let series = if rng.chance(10) {
                series_sql(rng, conn)
            } else {
                series
            };
            let pos = if rng.chance(10) {
                Some(i64::try_from(rng.below(4)).unwrap())
            } else {
                pos
            };
            let pos = pos.map_or("NULL".into(), |p| p.to_string());
            let tags = if rng.chance(30) {
                random_tags(rng, conn)
            } else {
                ids(
                    conn,
                    &format!("SELECT tag_id FROM post_tags WHERE post_id = {post}"),
                )
            };
            let ok = run(
                conn,
                &format!(
                    "UPDATE posts SET kind = kind, lang = '{lang}', slug = slug, \
                     status = '{status}', trashed_from = NULL, published_at = {at}, \
                     author_id = {author}, title = 'edited', markdown = 'm2', html = 'h2', \
                     pinned = {pinned}, series_id = {series}, series_position = {pos}, \
                     updated_at = 1, version = version + 1 WHERE id = {post};"
                ),
            );
            if ok {
                assert!(run(conn, &save_tags(post, &tags)));
            }
            "save"
        }
        42..=45 if post > 0 => {
            run(
                conn,
                &format!(
                    "UPDATE posts SET trashed_from = status, status = 'trashed' \
                     WHERE id = {post} AND status <> 'trashed';"
                ),
            );
            "trash"
        }
        46..=52 if post > 0 => {
            run(
                conn,
                &format!(
                    "UPDATE posts SET status = trashed_from, trashed_from = NULL \
                     WHERE id = {post} AND status = 'trashed';"
                ),
            );
            "restore"
        }
        53..=55 if post > 0 => {
            run(conn, &format!("DELETE FROM posts WHERE id = {post};"));
            "delete"
        }
        56..=62 if post > 0 && !groups.is_empty() => {
            let g = *rng.pick(&groups);
            run(
                conn,
                &format!("UPDATE posts SET translation_group = {g} WHERE id = {post};"),
            );
            "move group"
        }
        63..=68 if post > 0 => {
            // Hand-run tag links, one at a time.
            let tags = ids(conn, "SELECT id FROM tags ORDER BY id");
            if let Some(t) = tags.get(usize::try_from(rng.below(tags.len().max(1) as u64)).unwrap())
            {
                if rng.chance(50) {
                    run(
                        conn,
                        &format!("INSERT INTO post_tags (post_id, tag_id) VALUES ({post}, {t});"),
                    );
                } else {
                    run(
                        conn,
                        &format!("DELETE FROM post_tags WHERE post_id = {post} AND tag_id = {t};"),
                    );
                }
            }
            "tag link"
        }
        69..=72 if post > 0 => {
            let tags = ids(conn, "SELECT id FROM tags ORDER BY id");
            if let (Some(a), Some(b)) = (tags.first(), tags.last()) {
                run(
                    conn,
                    &format!(
                        "UPDATE post_tags SET tag_id = {b} WHERE post_id = {post} AND tag_id = {a};"
                    ),
                );
            }
            "tag link moved"
        }
        73..=80 if post > 0 => {
            // A draft's autosave, or a published post's title and body edit through the full
            // save: no listing row may change.
            if site.before_0019 {
                return "edit";
            }
            let before = snapshot(conn);
            let changes = conn.total_changes();
            let status: String = conn
                .query_row("SELECT status FROM posts WHERE id = ?1", [post], |r| {
                    r.get(0)
                })
                .unwrap();
            let tags = ids(
                conn,
                &format!("SELECT tag_id FROM post_tags WHERE post_id = {post}"),
            );
            assert!(run(
                conn,
                &format!(
                    "UPDATE posts SET kind = kind, lang = lang, slug = slug, status = status, \
                     published_at = published_at, author_id = author_id, title = 'autosave', \
                     markdown = 'body {}', html = 'h', pinned = pinned, series_id = series_id, \
                     series_position = series_position, updated_at = 2, \
                     version = version + 1 WHERE id = {post};",
                    rng.next()
                ),
            ));
            if status != "trashed" {
                assert!(run(conn, &save_tags(post, &tags)));
            }
            // Plus, for a live post, the site row: migration 0039's content-version bump.
            assert_eq!(
                conn.total_changes() - changes,
                if status == "published" { 2 } else { 1 },
                "only the post row, status {status}"
            );
            assert_eq!(snapshot(conn), before);
            "edit without listing change"
        }
        81..=83 => {
            // The publish cron.
            run(
                conn,
                "UPDATE posts SET status = 'published' WHERE status = 'scheduled' AND published_at <= 10;",
            );
            "publish due"
        }
        84..=85 => {
            let tags = ids(conn, "SELECT id FROM tags ORDER BY id");
            if rng.chance(50) && !tags.is_empty() {
                run(
                    conn,
                    &format!("DELETE FROM tags WHERE id = {};", rng.pick(&tags)),
                );
            } else {
                site.slug += 1;
                run(
                    conn,
                    &format!(
                        "INSERT INTO tags (slug, name) VALUES ('n{}', 'N');",
                        site.slug
                    ),
                );
            }
            "tag delete/create"
        }
        86..=87 => {
            let series = ids(conn, "SELECT id FROM series ORDER BY id");
            if rng.chance(50) && !series.is_empty() {
                run(
                    conn,
                    &format!("DELETE FROM series WHERE id = {};", rng.pick(&series)),
                );
            } else {
                site.slug += 1;
                run(
                    conn,
                    &format!(
                        "INSERT INTO series (slug, title) VALUES ('n{}', 'N');",
                        site.slug
                    ),
                );
            }
            "series delete/create"
        }
        88..=93 => {
            // Languages: a random subset, a bad item, the default changed or bad, or deleted.
            match rng.below(6) {
                0 => site.set(conn, "site_languages", None),
                1 => site.set(
                    conn,
                    "site_lang",
                    Some(
                        (*rng.pick(&["\"vi\"", "\"en\"", "\"fr\"", "\"EN!\"", "nope"])).to_owned(),
                    ),
                ),
                2 => site.set(conn, "site_lang", None),
                3 => site.set(conn, "site_languages", Some("not json".into())),
                _ => {
                    let mut l: Vec<serde_json::Value> = LANGS
                        .iter()
                        .filter(|_| rng.chance(50))
                        .map(|s| serde_json::Value::from(*s))
                        .collect();
                    if rng.chance(20) {
                        l.push(serde_json::Value::from("Bad!"));
                        l.push(serde_json::Value::from(7));
                    }
                    site.set(
                        conn,
                        "site_languages",
                        Some(serde_json::to_string(&l).unwrap()),
                    );
                }
            }
            "languages"
        }
        94..=95 if !site.before_0019 => {
            // The owner's tag merge: `from` may be on posts that also have `into`.
            let tags = ids(conn, "SELECT id FROM tags ORDER BY id");
            if tags.len() >= 2 {
                let (from, into) = (*rng.pick(&tags), *rng.pick(&tags));
                if from != into {
                    merge_tags(conn, from, into);
                    // The merge retires a tag; a new one keeps the pool from draining.
                    site.slug += 1;
                    run(
                        conn,
                        &format!(
                            "INSERT INTO tags (slug, name) VALUES ('n{}', 'N');",
                            site.slug
                        ),
                    );
                }
            }
            "tag merge"
        }
        96..=97 if !site.before_0021 => {
            // multilang flipped (by_lang most of the time, so the site grows), made bad or
            // deleted: both mean off.
            let v = if rng.chance(75) {
                Some("\"by_lang\"")
            } else {
                *rng.pick(&[Some("\"off\""), Some("\"BY_LANG\""), Some("by_lang"), None])
            };
            site.set(conn, "multilang", v.map(str::to_owned));
            "multilang"
        }
        _ => "nothing",
    }
}

/// Frozen languages whose changes are all in `listing_dirty` (0022), so turning them on reads
/// only those groups; none before 0022.
fn tracked(conn: &Connection) -> Vec<String> {
    let has: bool = conn
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'listing_frozen_tracked')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    if has {
        rows(conn, "SELECT lang FROM listing_frozen_tracked", "")
    } else {
        Vec::new()
    }
}

/// How a run ended: the most listing and tag rows seen, ops with multilang not `"by_lang"`,
/// frozen languages listed again after writes, and of them those rebuilt from `listing_dirty`.
struct Ran {
    listed: i64,
    most: i64,
    off: usize,
    thawed: usize,
    thawed_dirty: usize,
}

/// Runs `n` random ops. `untrust`: after some writes while frozen, the dirty set is emptied
/// or a freeze's run forgotten (as by hand), so turning on must take 0021's full rebuild.
#[allow(clippy::too_many_lines)]
fn run_ops(seed: u64, n: usize, untrust: bool) -> Ran {
    let conn = db_until(None);
    base(&conn);
    let mut rng = Rng::new(seed);
    let mut site = Site::default();
    site.set(&conn, "site_languages", Some("[\"en\",\"vi\"]".into()));
    site.set(&conn, "multilang", Some("\"by_lang\"".into()));
    let mut by_op = std::collections::BTreeMap::<&str, usize>::new();
    let (mut most, mut listed, mut off) = (0i64, 0i64, 0usize);
    // Frozen rows must not move while their languages stay frozen; `thawed`: languages listed
    // again after writes landed while they were frozen (then equal to a fresh build: drift).
    let (mut frozen, mut writes_while_frozen, mut thawed) = (frozen_rows(&conn), 0usize, 0usize);
    let mut thawed_dirty = 0usize;
    for i in 0..n {
        if untrust && !frozen.0.is_empty() && rng.chance(10) {
            run(
                &conn,
                if rng.chance(50) {
                    "DELETE FROM listing_dirty"
                } else {
                    "DELETE FROM listing_frozen_since"
                },
            );
        }
        let was_tracked = tracked(&conn);
        let name = op(&mut rng, &conn, &mut site);
        let now = frozen_rows(&conn);
        if now.0 == frozen.0 {
            assert!(
                now.1 == frozen.1,
                "seed={seed} op {i} ({name}) moved rows of frozen {:?}",
                now.0
            );
            writes_while_frozen += usize::from(!now.0.is_empty() && name != "nothing");
        } else {
            if frozen.0.iter().any(|l| !now.0.contains(l)) && writes_while_frozen > 0 {
                thawed += 1;
                thawed_dirty += usize::from(
                    frozen
                        .0
                        .iter()
                        .any(|l| !now.0.contains(l) && was_tracked.contains(l)),
                );
            }
            writes_while_frozen = 0;
            frozen = now;
        }
        most = most.max(
            conn.query_row("SELECT COUNT(*) FROM tag_listing", [], |r| r.get(0))
                .unwrap(),
        );
        listed = listed.max(
            conn.query_row("SELECT COUNT(*) FROM listing", [], |r| r.get(0))
                .unwrap(),
        );
        if frozen.0.is_empty() && !site.before_0021 {
            let left: i64 = conn
                .query_row(
                    "SELECT (SELECT COUNT(*) FROM listing_dirty) \
                     + (SELECT COUNT(*) FROM listing_frozen_since)",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(
                left, 0,
                "seed={seed} op {i} ({name}): nothing frozen, set kept"
            );
        }
        off += usize::from(site.multilang.as_deref() != Some("\"by_lang\""));
        *by_op.entry(name).or_default() += 1;
        let d = drift(&conn, &site.langs());
        assert!(
            d.is_empty(),
            "seed={seed} op {i} ({name}), languages {:?}: {d:#?}",
            site.langs()
        );
    }
    println!(
        "listing seed={seed}: {n} ops {by_op:?}, at most {listed} listing rows and {most} tag \
         rows, {off} ops with multilang not by_lang, {thawed} frozen languages listed again \
         after writes ({thawed_dirty} from the dirty set)"
    );
    Ran {
        listed,
        most,
        off,
        thawed,
        thawed_dirty,
    }
}

#[test]
fn ops_keep_the_listing_equal_to_the_rule_fixed_seed() {
    let r = run_ops(0x5eed_0069, 1500, false);
    // Tag rows were > 200 before 0028; by_lang now writes no fallback rows (149 at this seed).
    assert!(
        r.listed > 100 && r.most > 120,
        "the sequence must build a real site"
    );
    assert!(
        r.off > 100 && r.off < 1400,
        "both multilang states must be exercised"
    );
    assert!(
        r.thawed >= 3 && r.thawed_dirty == r.thawed,
        "frozen languages listed again after writes, all from the dirty set: {} of {}",
        r.thawed_dirty,
        r.thawed
    );
}

/// The same with the dirty set made untrustworthy now and then: those languages take the full
/// rebuild, which must give the same rows.
#[test]
fn ops_keep_the_listing_equal_to_the_rule_when_the_set_is_lost() {
    let r = run_ops(0x5eed_0069, 1500, true);
    assert!(
        r.thawed >= 3 && r.thawed_dirty < r.thawed,
        "frozen languages listed again after writes: {} of {} from the dirty set",
        r.thawed_dirty,
        r.thawed
    );
}

/// A new seed on every run (CI included); the seed is printed first, so a failure names it.
#[test]
fn ops_keep_the_listing_equal_to_the_rule_random_seed() {
    let seed = std::env::var("LISTING_SEED").ok().map_or_else(
        || {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
                .try_into()
                .unwrap_or(u64::MAX)
        },
        |s| s.parse().unwrap(),
    );
    eprintln!("listing seed={seed} (rerun: LISTING_SEED={seed})");
    run_ops(seed, 1000, false);
}

/// The view's language list is the reader's, on the inputs that differ.
#[test]
fn listing_langs_parses_settings_like_the_reader() {
    let conn = db_until(None);
    let mut site = Site::default();
    let cases: [(Option<&str>, Option<&str>); 10] = [
        (None, None),
        (Some("\"vi\""), None),
        (Some("\"EN!\""), Some("[\"vi\",\"en\"]")),
        (Some("nope"), Some("[\"fr\"]")),
        (
            Some("\"vi\""),
            Some("[\"en\",\"vi\",\"EN!\",\"en\",7,\"zh-hant\"]"),
        ),
        (None, Some("not json")),
        (None, Some("{\"a\":\"vi\"}")),
        (
            Some("\"pt-br\""),
            Some("[\"x\",\"abcd\",\"de-\",\"de--x\",\"de-a\",\"de-abcdefghi\"]"),
        ),
        (Some("3"), Some("[\"sr-latn\"]")),
        (Some("\"de\""), Some("[]")),
    ];
    let modes = [
        None,
        Some("\"by_lang\""),
        Some("\"off\""),
        Some("\"BY_LANG\""),
        Some("by_lang"),
        Some("[\"by_lang\"]"),
    ];
    let mut wide = 0;
    for mode in modes {
        site.set(&conn, "multilang", mode.map(str::to_owned));
        for (lang, langs) in cases {
            site.set(&conn, "site_lang", lang.map(str::to_owned));
            site.set(&conn, "site_languages", langs.map(str::to_owned));
            let mut got = ids_text(&conn, "SELECT v FROM listing_langs");
            let mut want = site.langs();
            got.sort();
            want.sort();
            assert_eq!(got, want, "{mode:?} {lang:?} {langs:?}");
            wide += usize::from(got.len() > 1);
            assert!(got.len() == 1 || mode == Some("\"by_lang\""), "{mode:?}");
        }
    }
    assert!(wide >= 4, "by_lang lists more than one language");
}

fn ids_text(conn: &Connection, sql: &str) -> Vec<String> {
    let mut st = conn.prepare(sql).unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// The backfill on a site that existed before 0019: equal to the rule, and a second run of the
/// whole file writes nothing.
#[test]
fn backfill_derives_an_existing_site_and_a_rerun_writes_nothing() {
    let conn = db_until(Some("0019_listing.sql"));
    base(&conn);
    let mut rng = Rng::new(20);
    let mut site = Site {
        before_0019: true,
        before_0021: true,
        ..Site::default()
    };
    site.set(
        &conn,
        "site_languages",
        Some("[\"vi\",\"fr\",\"en\"]".into()),
    );
    site.set(&conn, "site_lang", Some("\"vi\"".into()));
    for _ in 0..600 {
        op(&mut rng, &conn, &mut site);
    }
    let sql = migration_sql("0019_listing.sql");
    conn.execute_batch(&sql).unwrap();
    assert_eq!(drift(&conn, &site.langs()), Vec::<String>::new());
    let rows: i64 = conn
        .query_row(
            "SELECT (SELECT COUNT(*) FROM listing) + (SELECT COUNT(*) FROM tag_listing) \
             + (SELECT COUNT(*) FROM listing_counts)",
            [],
            |r| r.get(0),
        )
        .unwrap();
    println!("backfill: {rows} rows in the three tables");
    assert!(rows > 50);
    let before = conn.total_changes();
    conn.execute_batch(&sql).unwrap();
    assert_eq!(conn.total_changes() - before, 0, "a re-run writes nothing");
    assert_eq!(drift(&conn, &site.langs()), Vec::<String>::new());
}

/// The read shapes phase 2 of the grouped listings will use: each one ordered index range (or
/// primary-key lookup), no TEMP B-TREE, on a site with data and with ANALYZE run.
#[test]
fn reader_shapes_read_one_ordered_index_range() {
    let conn = db_until(None);
    base(&conn);
    let mut rng = Rng::new(7);
    let mut site = Site::default();
    for _ in 0..300 {
        op(&mut rng, &conn, &mut site);
    }
    for analyzed in [false, true] {
        if analyzed {
            conn.execute_batch("ANALYZE").unwrap();
        }
        for (sql, index) in [
            (
                "SELECT post_id, pinned, published_at FROM listing WHERE lang = 'en' \
                 ORDER BY pinned DESC, published_at DESC, post_id DESC LIMIT 10 OFFSET 20",
                "COVERING INDEX listing_home (lang=?)",
            ),
            (
                "SELECT post_id, published_at FROM tag_listing WHERE lang = 'en' AND tag_id = 3 \
                 ORDER BY published_at DESC, post_id DESC LIMIT 10 OFFSET 20",
                "COVERING INDEX tag_listing_page (lang=? AND tag_id=?)",
            ),
            (
                "SELECT post_id, published_at FROM listing WHERE lang = 'en' AND author_id = 2 \
                 ORDER BY published_at DESC, post_id DESC LIMIT 10",
                "COVERING INDEX listing_author (lang=? AND author_id=?)",
            ),
            (
                "SELECT post_id FROM listing WHERE lang = 'en' AND series_id = 2 \
                 ORDER BY series_position, published_at, post_id LIMIT 10",
                "COVERING INDEX listing_series (lang=? AND series_id=?)",
            ),
            (
                "SELECT 1 FROM listing WHERE grp = 5 AND lang = 'en' AND post_id = 9",
                "PRIMARY KEY (grp=? AND lang=?)",
            ),
            (
                "SELECT entries, native FROM listing_counts \
                 WHERE kind = 'tag' AND lang = 'en' AND key_id = 3",
                "PRIMARY KEY (kind=? AND lang=? AND key_id=?)",
            ),
            (
                "SELECT key_id, entries FROM listing_counts WHERE kind = 'tag' AND native > 0 \
                 AND lang = 'en' ORDER BY entries DESC, key_id LIMIT 500",
                "COVERING INDEX listing_counts_tag (lang=?)",
            ),
            (
                "SELECT key_id, entries FROM listing_counts WHERE kind = 'series' AND native > 0 \
                 AND lang = 'en' ORDER BY entries DESC, key_id LIMIT 500",
                "COVERING INDEX listing_counts_series (lang=?)",
            ),
        ] {
            let mut st = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let plan = st
                .query_map([], |r| r.get::<_, String>(3))
                .unwrap()
                .map(Result::unwrap)
                .collect::<Vec<_>>()
                .join(" | ");
            assert!(plan.contains(index), "analyzed={analyzed} {sql}: {plan}");
            assert!(
                !plan.contains("TEMP B-TREE"),
                "analyzed={analyzed} {sql}: {plan}"
            );
        }
    }
}

/// 0021 on a site that existed before it: the default it stores (`by_lang` only when more than
/// one language is in use), listings equal to the rule after, and a second run writes nothing.
#[test]
fn multilang_default_for_an_existing_site() {
    let post = |id: i64, lang: &str, status: &str, kind: &str| {
        format!(
            "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
             author_id, title, markdown, html, created_at, updated_at) VALUES ({id}, '{kind}', \
             {id}, '{lang}', 'p{id}', '{status}', 1, 1, 't', 'm', 'h', 1, 1);"
        )
    };
    let cases: [(&str, &str, Option<&str>, &str); 7] = [
        ("empty site: no row, which is off", "", None, ""),
        (
            "one language",
            &post(1, "en", "published", "post"),
            Some("[\"en\"]"),
            "off",
        ),
        (
            "site_languages lists two",
            &post(1, "en", "published", "post"),
            Some("[\"en\",\"vi\"]"),
            "by_lang",
        ),
        ("bad items only", "", Some("[\"EN!\",7,\"en\"]"), "off"),
        (
            "posts in two languages",
            &[
                post(1, "en", "published", "post"),
                post(2, "vi", "published", "post"),
            ]
            .concat(),
            None,
            "by_lang",
        ),
        (
            "a page in another language",
            &[
                post(1, "en", "published", "post"),
                post(2, "fr", "published", "page"),
            ]
            .concat(),
            None,
            "by_lang",
        ),
        (
            "the other language only in a draft",
            &[
                post(1, "en", "published", "post"),
                post(2, "vi", "draft", "post"),
            ]
            .concat(),
            None,
            "off",
        ),
    ];
    let m21 = migration_sql("0021_multilang.sql");
    for (what, posts, langs, want) in cases {
        let conn = db_until(Some("0021_multilang.sql"));
        base(&conn);
        conn.execute_batch(posts).unwrap();
        let mut site = Site {
            before_0021: true,
            ..Site::default()
        };
        site.set(&conn, "site_languages", langs.map(str::to_owned));
        let before = conn.total_changes();
        conn.execute_batch(&m21).unwrap();
        let got: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'multilang'",
                [],
                |r| r.get(0),
            )
            .ok();
        let rows = u64::from(!want.is_empty());
        assert_eq!(conn.total_changes() - before, rows, "{what}: settings rows");
        let want = (!want.is_empty()).then(|| format!("\"{want}\""));
        assert_eq!(got, want, "{what}");
        site.before_0021 = false;
        site.multilang = got;
        assert_eq!(drift(&conn, &site.langs()), Vec::<String>::new(), "{what}");
        let before = conn.total_changes();
        conn.execute_batch(&m21).unwrap();
        assert_eq!(
            conn.total_changes() - before,
            0,
            "{what}: a re-run writes nothing"
        );
    }
}

/// 0021 never overwrites a `multilang` row already there.
#[test]
fn multilang_row_already_there_is_kept() {
    let m21 = migration_sql("0021_multilang.sql");
    let conn = db_until(Some("0021_multilang.sql"));
    conn.execute_batch(
        "INSERT INTO settings VALUES ('site_languages', '[\"en\",\"vi\"]', 0), \
         ('multilang', '\"off\"', 7);",
    )
    .unwrap();
    conn.execute_batch(&m21).unwrap();
    let kept: (String, i64) = conn
        .query_row(
            "SELECT value_json, updated_at FROM settings WHERE key = 'multilang'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(kept, ("\"off\"".to_owned(), 7));
}
