//! The reads and the reservation behind the site-language budget check
//! (`api::v1::lang_budget`): small reads (a few settings, the listing counters of the languages
//! involved, the write counters of the day), never the posts or listing rows the change would
//! rebuild, but `frozen_diff`, which reads a frozen language whole once. Each read reports
//! D1's `rows_read`, so the caller can log what the check cost.

use plumblog_model::{ClashPost, Result};
use serde_json::Value;

use super::frozen_diff::{DIFF_SQL, DIRTY_DIFF_SQL, FrozenDiff};
use super::{D1Store, Stmt, bound, map_error, storage, text};

/// The counters of the languages bound as a JSON array (?1), one row per language with any.
const COUNTERS: &str = "SELECT lang AS c0, SUM(kind = 'home') AS c1, \
               SUM(CASE WHEN kind = 'home' THEN entries ELSE 0 END) AS c2, \
               SUM(CASE WHEN kind = 'series' THEN entries ELSE 0 END) AS c3, \
               SUM(CASE WHEN kind = 'tag' THEN entries ELSE 0 END) AS c4, \
               SUM(kind = 'author') AS c5, SUM(kind = 'series') AS c6, SUM(kind = 'tag') AS c7, \
               (SELECT COALESCE(SUM(native), 0) FROM listing_counts \
                 WHERE kind = 'home' AND key_id = 0) \
               + (SELECT COUNT(*) FROM posts INDEXED BY posts_home \
                 WHERE status = 'published' AND kind = 'post' AND lang IN \
                 (SELECT value FROM json_each(?1) WHERE value NOT IN \
                   (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0))) AS c8, \
               lang IN (SELECT lang FROM listing_frozen) AS c9, \
               lang IN (SELECT lang FROM listing_frozen_tracked) AS c10, \
               (SELECT COUNT(*) FROM listing_dirty WHERE grp > 0) AS c11 \
             FROM listing_counts WHERE kind IN ('home', 'author', 'series', 'tag') \
               AND lang IN (SELECT value FROM json_each(?1)) GROUP BY lang";

/// Most clashing pairs one answer lists: enough to act on, small enough to send.
pub const MAX_CLASHES: usize = 50;

/// Pairs that would share `/<slug>` with the site in language ?1 only: posts listed in ?1 (its
/// `listing` rows: one per translation group, the group's post in ?1, else its original) and
/// published pages chosen by the same rule, and scheduled posts and pages that will hold their
/// group's slug once published ([`POST_SLUG_CLASH`]'s holders), smaller id first. The language's rows once by
/// index (covering), each post by id, the published pages once with a seek of their group
/// each, then each slug looked up in an automatic index of that set: linear in the groups and
/// pages, never every post.
const SLUG_CLASHES: &str = "WITH r AS MATERIALIZED (SELECT p.id AS id, p.slug AS slug \
               FROM listing l INDEXED BY listing_home CROSS JOIN posts p ON p.id = l.post_id \
               WHERE l.lang = ?1 \
               UNION ALL SELECT p.id, p.slug FROM posts p INDEXED BY posts_listing \
               WHERE p.status = 'published' AND p.kind = 'page' AND (p.lang = ?1 OR NOT EXISTS \
                 (SELECT 1 FROM posts o INDEXED BY posts_group_lang \
                  WHERE o.translation_group = p.translation_group AND o.status = 'published' \
                  AND o.kind = 'page' AND (o.lang = ?1 OR o.id < p.id))) \
               UNION ALL SELECT p.id, p.slug FROM posts p INDEXED BY posts_listing \
               WHERE p.status = 'scheduled' AND p.kind IN ('post', 'page') AND (p.lang = ?1 OR \
                 NOT EXISTS (SELECT 1 FROM posts o INDEXED BY posts_group_lang \
                  WHERE o.translation_group = p.translation_group \
                  AND o.status IN ('published', 'scheduled') \
                  AND o.kind = p.kind AND (o.lang = ?1 OR o.id < p.id)))) \
             SELECT a.id AS c0, b.id AS c1 FROM r a CROSS JOIN r b \
               ON b.slug = a.slug AND b.id > a.id ORDER BY a.id, b.id LIMIT ?2";

/// [`SLUG_CLASHES`] for a language whose `listing` rows are not what off will serve: the main
/// language changed while off (`site_lang`), so the new one is frozen (rows as they were) or
/// not built. Its posts and pages chosen from `posts` by the triggers' rule (the group's
/// published post of its kind in ?1, else the smallest id): every published post once by
/// index and a seek of its group, linear in the posts (about 2 reads a post); scheduled ones
/// too, as [`POST_SLUG_CLASH`]'s holders.
const SLUG_CLASHES_FROM_POSTS: &str = "WITH r AS MATERIALIZED (SELECT p.id AS id, p.slug AS slug \
               FROM posts p INDEXED BY posts_listing \
               WHERE p.status IN ('published', 'scheduled') AND p.kind IN ('post', 'page') \
               AND (p.lang = ?1 OR NOT EXISTS (SELECT 1 FROM posts o INDEXED BY posts_group_lang \
                  WHERE o.translation_group = p.translation_group \
                  AND (o.status = 'published' OR (o.status = 'scheduled' AND p.status = 'scheduled')) \
                  AND o.kind = p.kind AND (o.lang = ?1 OR o.id < p.id)))) \
             SELECT a.id AS c0, b.id AS c1 FROM r a CROSS JOIN r b \
               ON b.slug = a.slug AND b.id > a.id ORDER BY a.id, b.id LIMIT ?2";

/// The id, title, slug and language of posts by primary key (one `?` per id, [`clash_posts`]).
const CLASH_POSTS: &str = "SELECT id AS c0, title AS c1, slug AS c2, lang AS c3 FROM posts \
               WHERE id IN ({}) ORDER BY id";

/// The post or page another post would share `/?1` with while multilang is off: a live
/// (published or scheduled) post or page with slug ?1 that holds its group's `/<slug>` (the
/// group's post of its kind in main language ?5, else its smallest id), outside the saved post's
/// own group and kind (?3, ?4), and only when the saved post (id ?2, 0 for a new one; language
/// ?6, status ?7) holds its own group's. Scheduled posts count as live so that the check when
/// one is scheduled is enough (the cron publishes it with no check): a published post holds
/// its group's slug when no published post of its group and kind is before it (the reader
/// serves it now), a scheduled one when no live one is (the reader will serve it once
/// published); a published post and its scheduled sibling can both hold, so neither slug is
/// given away. [`SLUG_CLASHES`] and [`SLUG_CLASHES_FROM_POSTS`] use the same holders. `posts` has no index on `slug` alone, so the languages are
/// walked on `posts_lang_slug` (one seek each, a skip scan) and each seeked at (lang, ?1):
/// about two rows per language in the site plus a group seek per post found, whatever the
/// number of posts.
const POST_SLUG_CLASH: &str = "WITH RECURSIVE langs(l) AS ( \
               SELECT (SELECT MIN(lang) FROM posts INDEXED BY posts_lang_slug) \
               UNION ALL SELECT (SELECT MIN(lang) FROM posts INDEXED BY posts_lang_slug \
                 WHERE lang > langs.l) FROM langs WHERE langs.l IS NOT NULL) \
             SELECT o.id AS c0 FROM langs CROSS JOIN posts o INDEXED BY posts_lang_slug \
               ON o.lang = langs.l AND o.slug = ?1 \
             WHERE o.id <> ?2 AND o.status IN ('published', 'scheduled') \
               AND o.kind IN ('post', 'page') AND NOT (o.translation_group = ?3 AND o.kind = ?4) \
               AND (o.lang = ?5 OR NOT EXISTS (SELECT 1 FROM posts x INDEXED BY posts_group_lang \
                 WHERE x.translation_group = o.translation_group \
                 AND (x.status = 'published' OR (x.status = 'scheduled' AND o.status = 'scheduled')) \
                 AND x.kind = o.kind AND (x.lang = ?5 OR x.id < o.id))) \
               AND (?6 = ?5 OR NOT EXISTS (SELECT 1 FROM posts y INDEXED BY posts_group_lang \
                 WHERE y.translation_group = ?3 AND y.id <> ?2 \
                 AND (y.status = 'published' OR (y.status = 'scheduled' AND ?7 = 'scheduled')) \
                 AND y.kind = ?4 AND (y.lang = ?5 OR ?2 = 0 OR y.id < ?2))) \
             ORDER BY o.id LIMIT 1";

/// A post as it will be saved, for [`D1Store::post_slug_clash`].
#[derive(Clone, Copy, Debug)]
pub struct SlugProbe<'a> {
    /// 0 for a post not created yet (it gets the largest id).
    pub id: i64,
    /// Its translation group; 0 for a new post of its own group.
    pub group: i64,
    pub kind: &'a str,
    pub lang: &'a str,
    pub slug: &'a str,
    /// The site's main language (`site_lang`).
    pub main: &'a str,
    /// `published` or `scheduled`: the status it is saved with.
    pub status: &'a str,
}

/// Listing counters of one language (`listing_counts`, migration 0019).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LangCounters {
    /// Whether the language has its home row: the settings triggers build only languages
    /// without one and drop only languages with one.
    pub built: bool,
    /// `listing` rows: entries of the home row (one per translation group with a listed post).
    pub listed: i64,
    /// `listing` rows with a series (entries of the series rows).
    pub in_series: i64,
    /// `tag_listing` rows (entries of the tag rows).
    pub tag_rows: i64,
    /// Counter rows by kind.
    pub authors: i64,
    pub series: i64,
    pub tags: i64,
    /// Site-wide, the same in every language's row: the published posts a language's build
    /// reads once. Those of a built language from its home row's `native`; those of an asked
    /// language not built yet (one being added, whose posts are already there) counted on
    /// `posts_home`, a seek of that language only. Posts of other unlisted languages are not
    /// in it (rare; counting them would read every post).
    pub site_posts: i64,
    /// Kept as it was while multilang is off (migration 0021 `listing_frozen`): listed again,
    /// it is made right as a diff, not built from nothing.
    pub frozen: bool,
    /// Frozen, and every change since is in `listing_dirty` (migration 0022): listed again, only
    /// the set's groups are rebuilt.
    pub tracked: bool,
    /// Site-wide, the same in every row: the groups in `listing_dirty`.
    pub dirty_groups: i64,
}

/// Today's write counters (`rate_counts`, migration 0018).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DayUsage {
    /// `day_rows` of every caller counted today: the part of the day's D1 writes the Worker
    /// saw (the owner's own session, reader comments, cron and sign-in are not in it).
    pub spent: i64,
    /// The caller's own `day_rows` today; `None` when its row is not on today (its count
    /// failed, or it never wrote).
    pub caller: Option<i64>,
}

impl D1Store {
    /// 1 query: `value_json` of `keys` that exist.
    pub(crate) async fn budget_settings(
        &self,
        keys: &[&str],
    ) -> Result<(Vec<(String, String)>, u64)> {
        let list = Value::from(keys.to_vec()).to_string();
        let s = self.stmt(
            "lang_budget_settings",
            "SELECT key AS c0, value_json AS c1 FROM settings \
             WHERE key IN (SELECT value FROM json_each(?1))",
            &[text(&list)],
        )?;
        let (rows, read) = self.read_counted(s).await?;
        let pairs = rows
            .iter()
            .filter_map(|r| Some((str_at(r, 0)?, str_at(r, 1)?)))
            .collect();
        Ok((pairs, read))
    }

    /// 1 query: the listing counters of `langs`, by primary key range (kind, lang), so it reads
    /// one row per counter of those languages (tags, authors and series in use), whatever the
    /// number of posts.
    pub(crate) async fn lang_counters(
        &self,
        langs: &[String],
    ) -> Result<(Vec<(String, LangCounters)>, u64)> {
        let list = Value::from(langs.to_vec()).to_string();
        let s = self.stmt("lang_budget_counters", COUNTERS, &[text(&list)])?;
        let (rows, read) = self.read_counted(s).await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let lang = str_at(r, 0).ok_or_else(|| storage("lang_budget_counters", "no lang"))?;
            let n = |i: usize| int_at(r, i);
            out.push((
                lang,
                LangCounters {
                    built: n(1) > 0,
                    listed: n(2),
                    in_series: n(3),
                    tag_rows: n(4),
                    authors: n(5),
                    series: n(6),
                    tags: n(7),
                    site_posts: n(8),
                    frozen: n(9) > 0,
                    tracked: n(10) > 0,
                    dirty_groups: n(11),
                },
            ));
        }
        Ok((out, read))
    }

    /// 1 query: how the frozen language `lang`'s rows differ from what turning it on makes
    /// ([`DIFF_SQL`]): linear in the published posts and the language's rows, so the caller
    /// runs it only once the rebuild's own reads fit (`api::v1::lang_budget::check`).
    /// With `dirty`, of the groups in `listing_dirty` only ([`DIRTY_DIFF_SQL`], linear in
    /// them): for a language whose changes are all there.
    pub(crate) async fn frozen_diff(&self, lang: &str, dirty: bool) -> Result<(FrozenDiff, u64)> {
        let (what, sql) = if dirty {
            ("lang_budget_dirty_diff", DIRTY_DIFF_SQL)
        } else {
            ("lang_budget_frozen_diff", DIFF_SQL)
        };
        let s = self.stmt(what, sql, &[text(lang)])?;
        let (rows, read) = self.read_counted(s).await?;
        let r = rows.first().ok_or_else(|| storage(what, "no row"))?;
        let mut c = [0i64; 10];
        for (i, v) in c.iter_mut().enumerate() {
            *v = int_at(r, i);
        }
        Ok((FrozenDiff::from_columns(c), read))
    }

    /// 1 query: up to [`MAX_CLASHES`] pairs of posts listed in `lang` that share a slug
    /// ([`SLUG_CLASHES`]; [`SLUG_CLASHES_FROM_POSTS`] when `from_posts`, `lang`'s listing not
    /// being what off will serve), with the rows it read.
    pub(crate) async fn slug_clashes(
        &self,
        lang: &str,
        from_posts: bool,
    ) -> Result<(Vec<[i64; 2]>, u64)> {
        let max = i64::try_from(MAX_CLASHES).unwrap_or(i64::MAX);
        let (what, sql) = if from_posts {
            ("lang_budget_slug_clashes_posts", SLUG_CLASHES_FROM_POSTS)
        } else {
            ("lang_budget_slug_clashes", SLUG_CLASHES)
        };
        let s = self.stmt(what, sql, &[text(lang), bound(max)])?;
        let (rows, read) = self.read_counted(s).await?;
        Ok((
            rows.iter().map(|r| [int_at(r, 0), int_at(r, 1)]).collect(),
            read,
        ))
    }

    /// 1 query by primary key ([`CLASH_POSTS`]): the posts in `pairs` (at most [`MAX_CLASHES`]
    /// pairs, so at most twice as many ids), each once, smaller id first, with the rows it read.
    pub(crate) async fn clash_posts(&self, pairs: &[[i64; 2]]) -> Result<(Vec<ClashPost>, u64)> {
        let ids = clash_ids(pairs);
        if ids.is_empty() {
            return Ok((Vec::new(), 0));
        }
        let sql = clash_posts_sql(ids.len());
        let params: Vec<_> = ids.iter().map(|id| bound(*id)).collect();
        let s = self.stmt("lang_budget_clash_posts", &sql, &params)?;
        let (rows, read) = self.read_counted(s).await?;
        let posts = rows
            .iter()
            .map(|r| ClashPost {
                id: int_at(r, 0),
                title: str_at(r, 1).unwrap_or_default(),
                slug: str_at(r, 2).unwrap_or_default(),
                lang: str_at(r, 3).unwrap_or_default(),
            })
            .collect();
        Ok((posts, read))
    }

    /// 1 query ([`POST_SLUG_CLASH`]): the id of a listed post or page `probe` would share
    /// `/<slug>` with while multilang is off, with the rows it read.
    pub(crate) async fn post_slug_clash(&self, p: SlugProbe<'_>) -> Result<(Option<i64>, u64)> {
        let s = self.stmt(
            "post_slug_clash",
            POST_SLUG_CLASH,
            &[
                text(p.slug),
                bound(p.id),
                bound(p.group),
                text(p.kind),
                text(p.main),
                text(p.lang),
                text(p.status),
            ],
        )?;
        let (rows, read) = self.read_counted(s).await?;
        Ok((rows.first().map(|r| int_at(r, 0)), read))
    }

    /// 1 query: what the write counters hold for UTC day `day` (every caller, and `key`'s).
    pub(crate) async fn day_usage(&self, key: &str, day: i64) -> Result<(DayUsage, u64)> {
        let s = self.stmt(
            "lang_budget_usage",
            "SELECT (SELECT COALESCE(SUM(day_rows), 0) FROM rate_counts WHERE day = ?1) AS c0, \
               (SELECT day_rows FROM rate_counts WHERE key = ?2 AND day = ?1) AS c1",
            &[bound(day), text(key)],
        )?;
        let (rows, read) = self.read_counted(s).await?;
        let r = rows
            .first()
            .ok_or_else(|| storage("lang_budget_usage", "no row"))?;
        let usage = DayUsage {
            spent: int_at(r, 0),
            caller: at(r, 1).map(|_| int_at(r, 1)),
        };
        Ok((usage, read))
    }

    /// 1 statement, atomic: adds `rows` to `key`'s day `day` only while that stays within `cap`,
    /// so two language changes at once cannot both pass on the same rows left. False when it
    /// would not fit (or the row is not on that day); writes nothing then.
    pub(crate) async fn reserve_day_rows(
        &self,
        key: &str,
        day: i64,
        rows: i64,
        cap: i64,
    ) -> Result<bool> {
        let s = self.stmt(
            "lang_budget_reserve",
            "UPDATE rate_counts SET day_rows = day_rows + ?3 \
             WHERE key = ?1 AND day = ?2 AND day_rows + ?3 <= ?4",
            &[text(key), bound(day), bound(rows), bound(cap)],
        )?;
        let r = self.exec(s).await?;
        Ok(Self::changes("lang_budget_reserve", &r)? > 0)
    }

    /// A read through `all()`, whose meta carries `rows_read` (`raw()` drops it). Rows come back
    /// as objects; every query here names its columns `c0`, `c1`, ... in SELECT order, put back
    /// in that order by number (the map sorts its keys as text: `c10` before `c2`).
    async fn read_counted(&self, s: Stmt) -> Result<(Vec<Vec<Value>>, u64)> {
        self.faked(s.name, false)?;
        crate::subrequests::count();
        let r = s.inner.all().await.map_err(|e| map_error(s.name, &e))?;
        let read = r
            .meta()
            .ok()
            .flatten()
            .and_then(|m| m.rows_read)
            .unwrap_or_default() as u64;
        let rows = r
            .results::<serde_json::Map<String, Value>>()
            .map_err(|e| storage(s.name, &format!("{e:?}")))?;
        Ok((rows.into_iter().map(in_select_order).collect(), read))
    }
}

/// A row's values by column number (`c0`, `c1`, ..., `c10`), whatever order the map keeps.
fn in_select_order(row: serde_json::Map<String, Value>) -> Vec<Value> {
    let mut cols: Vec<(String, Value)> = row.into_iter().collect();
    cols.sort_by_key(|(k, _)| {
        k.get(1..)
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(usize::MAX)
    });
    cols.into_iter().map(|(_, v)| v).collect()
}

/// The distinct post ids in `pairs`, smallest first.
fn clash_ids(pairs: &[[i64; 2]]) -> Vec<i64> {
    let mut ids: Vec<i64> = pairs.iter().flatten().copied().collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// [`CLASH_POSTS`] with `n` placeholders.
fn clash_posts_sql(n: usize) -> String {
    let marks = vec!["?"; n].join(",");
    CLASH_POSTS.replace("{}", &marks)
}

fn at(r: &[Value], i: usize) -> Option<&Value> {
    r.get(i).filter(|v| !v.is_null())
}

fn str_at(r: &[Value], i: usize) -> Option<String> {
    at(r, i).and_then(Value::as_str).map(str::to_owned)
}

/// An integer column; D1 hands numbers over as JS numbers, which may arrive as floats.
#[expect(
    clippy::cast_possible_truncation,
    reason = "counts and day rows stay far below 2^53"
)]
fn int_at(r: &[Value], i: usize) -> i64 {
    at(r, i)
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::super::frozen_diff::FrozenDiff;

    /// The counters read has twelve columns: `c10` and `c11` must come after `c9`, not after
    /// `c1` as the map's text order has them.
    #[test]
    fn columns_come_back_in_select_order() {
        let row: serde_json::Map<String, serde_json::Value> = (0..12)
            .map(|i| (format!("c{i}"), serde_json::Value::from(i)))
            .collect();
        let got: Vec<i64> = super::in_select_order(row)
            .iter()
            .map(|v| v.as_i64().unwrap())
            .collect();
        assert_eq!(got, (0..12).collect::<Vec<i64>>());
    }
    use super::super::reader_sql::plans::{db, plan};

    /// Small reads only: the counter rows of the asked languages, the home rows, and the posts
    /// of an asked language not built yet by one seek of `posts_home`; never every post.
    #[test]
    fn counters_read_no_post_beyond_the_asked_languages() {
        let c = db();
        // `plan` binds one value per `?`; this statement reuses ?1.
        let lines = plan(&c, &super::COUNTERS.replace("?1", r#"'["en","de"]'"#));
        let all = lines.join("\n");
        assert!(
            all.contains(
                "SEARCH posts USING COVERING INDEX posts_home (status=? AND kind=? AND lang=?)"
            ),
            "{all}"
        );
        assert!(!lines.iter().any(|l| l.starts_with("SCAN posts")), "{all}");
    }

    /// The clash check reads the language's listing rows once and each post by id; a slug is
    /// found through an automatic index, not by reading the set again per row.
    #[test]
    fn slug_clashes_read_the_language_once() {
        let c = db();
        // `plan` binds one value per `?`; this statement reuses ?1.
        let lines = plan(
            &c,
            &super::SLUG_CLASHES
                .replace("?1", "'en'")
                .replace("?2", "50"),
        );
        let all = lines.join("\n");
        for want in [
            "SEARCH l USING COVERING INDEX listing_home (lang=?)",
            "SEARCH p USING INTEGER PRIMARY KEY (rowid=?)",
        ] {
            assert!(lines.iter().any(|l| l == want), "{want}:\n{all}");
        }
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("SEARCH b USING AUTOMATIC")),
            "{all}"
        );
        assert!(!all.contains("SCAN b"), "{all}");
        assert!(!lines.iter().any(|l| l.starts_with("SCAN p")), "{all}");
    }

    /// The pairs: posts listed in `en` (groups without an `en` post) sharing a slug, three with
    /// one (three pairs), a translation sharing its own `en` version's slug (not listed in
    /// `en`: no clash), a page served at a listed post's slug, and drafts never counted.
    #[test]
    fn slug_clashes_pair_the_listed_posts() {
        let c = db();
        c.execute_batch(
            "DELETE FROM posts; \
             INSERT INTO settings (key, value_json, updated_at) VALUES \
               ('site_languages', '[\"en\",\"vi\"]', 0), ('multilang', '\"by_lang\"', 0) \
               ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json; \
             INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
               author_id, title, markdown, html, created_at, updated_at) VALUES \
               (1, 'post', 1, 'en', 'a', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (2, 'post', 1, 'vi', 'a', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (3, 'post', 3, 'vi', 'b', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (4, 'post', 4, 'fr', 'b', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (5, 'post', 5, 'fr', 'a', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (6, 'post', 6, 'de', 'b', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (7, 'post', 7, 'vi', 'c', 'draft', NULL, 1, 't', 'm', 'h', 1, 1), \
               (8, 'post', 8, 'en', 'c', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (9, 'page', 9, 'de', 'c', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (10, 'page', 10, 'en', 'd', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (11, 'page', 10, 'fr', 'd', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (12, 'page', 12, 'vi', 'e', 'draft', NULL, 1, 't', 'm', 'h', 1, 1), \
               (13, 'post', 13, 'de', 'e', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (15, 'post', 15, 'fr', 'c', 'scheduled', 9, 1, 't', 'm', 'h', 1, 1);",
        )
        .unwrap();
        let got = clashes(&c, super::SLUG_CLASHES, "en");
        // Page 9 (de, alone) is served at `/c` like post 8; page 11 is a translation of page
        // 10 (en), so not served at `/d`; the draft page 12 never. The scheduled post 15 will
        // be served at `/c` once published.
        assert_eq!(
            got,
            [(1, 5), (3, 4), (3, 6), (4, 6), (8, 9), (8, 15), (9, 15)]
        );
        // Chosen from `posts`, the same pairs as from the listing rows.
        assert_eq!(clashes(&c, super::SLUG_CLASHES_FROM_POSTS, "en"), got);
    }

    /// The posts of the pairs are read once each by primary key, never by scanning.
    #[test]
    fn clash_posts_are_read_by_primary_key() {
        let c = db();
        c.execute_batch(
            "DELETE FROM posts; \
             INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
               author_id, title, markdown, html, created_at, updated_at) VALUES \
               (1, 'post', 1, 'en', 'a', 'published', 1, 1, 'One', 'm', 'h', 1, 1), \
               (2, 'post', 2, 'vi', 'a', 'published', 1, 1, 'Hai', 'm', 'h', 1, 1), \
               (3, 'post', 3, 'fr', 'z', 'published', 1, 1, 'Trois', 'm', 'h', 1, 1);",
        )
        .unwrap();
        let ids = super::clash_ids(&[[2, 3], [1, 2], [1, 3]]);
        assert_eq!(ids, [1, 2, 3], "each id once, smallest first");
        let sql = super::clash_posts_sql(ids.len());
        let mut st = c.prepare(&sql).unwrap();
        let got: Vec<(i64, String, String, String)> = st
            .query_map(rusqlite::params_from_iter(&ids), |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let row = |i: i64, t: &str, s: &str, l: &str| (i, t.to_owned(), s.to_owned(), l.to_owned());
        assert_eq!(
            got,
            [
                row(1, "One", "a", "en"),
                row(2, "Hai", "a", "vi"),
                row(3, "Trois", "z", "fr")
            ]
        );
        let lines = plan(&c, &sql.replace('?', "1"));
        let all = lines.join("\n");
        assert!(all.contains("USING INTEGER PRIMARY KEY"), "{all}");
        assert!(!lines.iter().any(|l| l.starts_with("SCAN posts")), "{all}");
    }

    fn clashes(c: &rusqlite::Connection, sql: &str, lang: &str) -> Vec<(i64, i64)> {
        let mut st = c.prepare(sql).unwrap();
        st.query_map(rusqlite::params![lang, 50], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// A new main language while off changes which post of each group is served: group 1 has
    /// en `a` and fr `x`, group 3 only en `x`. With en no clash; with fr, group 1 serves fr `x`
    /// and group 3 falls back to en `x`. fr was never built, so only `posts` shows it.
    #[test]
    fn slug_clashes_from_posts_follow_a_new_main_language() {
        let c = db();
        c.execute_batch(
            "DELETE FROM posts; \
             INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
               author_id, title, markdown, html, created_at, updated_at) VALUES \
               (1, 'post', 1, 'en', 'a', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (2, 'post', 1, 'fr', 'x', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (3, 'post', 3, 'en', 'x', 'published', 1, 1, 't', 'm', 'h', 1, 1);",
        )
        .unwrap();
        assert_eq!(clashes(&c, super::SLUG_CLASHES_FROM_POSTS, "en"), []);
        assert_eq!(clashes(&c, super::SLUG_CLASHES_FROM_POSTS, "fr"), [(2, 3)]);
        assert_eq!(
            clashes(&c, super::SLUG_CLASHES, "fr"),
            [],
            "no fr listing rows"
        );
        let lines = plan(
            &c,
            &super::SLUG_CLASHES_FROM_POSTS
                .replace("?1", "'fr'")
                .replace("?2", "50"),
        );
        let all = lines.join("\n");
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("SEARCH p USING INDEX posts_listing (status=? AND kind=?)")),
            "{all}"
        );
        assert!(!lines.iter().any(|l| l.starts_with("SCAN p")), "{all}");
        assert!(!all.contains("SCAN b"), "{all}");
    }

    /// `(slug, id, group, kind, lang)` saved as published, probed with main language `en`.
    fn post_clash(c: &rusqlite::Connection, p: (&str, i64, i64, &str, &str)) -> Option<i64> {
        post_clash_as(c, p, "published")
    }

    fn post_clash_as(
        c: &rusqlite::Connection,
        p: (&str, i64, i64, &str, &str),
        status: &str,
    ) -> Option<i64> {
        let mut st = c.prepare(super::POST_SLUG_CLASH).unwrap();
        st.query_map(
            rusqlite::params![p.0, p.1, p.2, p.3, "en", p.4, status],
            |r| r.get(0),
        )
        .unwrap()
        .map(Result::unwrap)
        .next()
    }

    /// Scheduled posts hold a slug as if live, so the check when one is scheduled is enough
    /// (the cron publishes with none): 10 is a scheduled en `s`, 11, 12 a group with a
    /// published vi `v` (served now) and a scheduled en `w` (served once published): both hold.
    #[test]
    fn post_slug_clash_counts_scheduled_posts() {
        let c = db();
        c.execute_batch(
            "DELETE FROM posts; \
             INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
               author_id, title, markdown, html, created_at, updated_at) VALUES \
               (10, 'post', 10, 'en', 's', 'scheduled', 9, 1, 't', 'm', 'h', 1, 1), \
               (11, 'post', 11, 'vi', 'v', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (12, 'post', 11, 'en', 'w', 'scheduled', 9, 1, 't', 'm', 'h', 1, 1);",
        )
        .unwrap();
        // Published today, or scheduled too, at a scheduled post's slug.
        assert_eq!(post_clash(&c, ("s", 0, 0, "post", "vi")), Some(10));
        assert_eq!(
            post_clash_as(&c, ("s", 0, 0, "post", "vi"), "scheduled"),
            Some(10)
        );
        // A published vi post keeps its slug while its en version waits; the en one holds its.
        assert_eq!(post_clash(&c, ("v", 0, 0, "page", "fr")), Some(11));
        assert_eq!(post_clash(&c, ("w", 0, 0, "page", "fr")), Some(12));
        // A scheduled fr translation of group 11 holds nothing: its en version will.
        assert_eq!(
            post_clash_as(&c, ("s", 0, 11, "post", "fr"), "scheduled"),
            None
        );
        // While vi 11 is published, a published fr translation of it holds nothing either.
        assert_eq!(post_clash(&c, ("s", 0, 11, "post", "fr")), None);
        // Off lists the same pairs when turned off or when the main language changes.
        c.execute_batch(
            "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
               author_id, title, markdown, html, created_at, updated_at) VALUES \
               (13, 'page', 13, 'de', 's', 'scheduled', 9, 1, 't', 'm', 'h', 1, 1), \
               (14, 'post', 14, 'fr', 'v', 'published', 1, 1, 't', 'm', 'h', 1, 1);",
        )
        .unwrap();
        assert_eq!(
            clashes(&c, super::SLUG_CLASHES_FROM_POSTS, "en"),
            [(10, 13), (11, 14)]
        );
    }

    /// Who off serves at `/<slug>`: group 1 has en `a` (listed) and vi `x` (not listed), group
    /// 3 only vi `b` (listed, its original), group 5 a page `p`, 7 a draft `d`.
    #[test]
    fn post_slug_clash_finds_the_listed_post_only() {
        let c = db();
        c.execute_batch(
            "DELETE FROM posts; \
             INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
               author_id, title, markdown, html, created_at, updated_at) VALUES \
               (1, 'post', 1, 'en', 'a', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (2, 'post', 1, 'vi', 'x', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (3, 'post', 3, 'vi', 'b', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (5, 'page', 5, 'fr', 'p', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (7, 'post', 7, 'en', 'd', 'draft', NULL, 1, 't', 'm', 'h', 1, 1);",
        )
        .unwrap();
        // A new en post at a listed slug of any language, post or page.
        assert_eq!(post_clash(&c, ("a", 0, 0, "post", "en")), Some(1));
        assert_eq!(post_clash(&c, ("b", 0, 0, "post", "en")), Some(3));
        assert_eq!(post_clash(&c, ("p", 0, 0, "post", "en")), Some(5));
        // `x` is a translation off does not list, `d` a draft.
        assert_eq!(post_clash(&c, ("x", 0, 0, "post", "en")), None);
        assert_eq!(post_clash(&c, ("d", 0, 0, "post", "en")), None);
        // A post never clashes with itself, nor with its own group's post of its kind.
        assert_eq!(post_clash(&c, ("a", 1, 1, "post", "en")), None);
        // A new vi translation in group 1 is not listed (group 1 has en): no clash at `b`.
        assert_eq!(post_clash(&c, ("b", 0, 1, "post", "vi")), None);
        // Post 2 moved to en replaces post 1 as group 1's listed one: then `b` clashes.
        assert_eq!(post_clash(&c, ("b", 2, 1, "post", "en")), Some(3));
        // A new page `a` (its own group) clashes with post 1.
        assert_eq!(post_clash(&c, ("a", 0, 0, "page", "en")), Some(1));
        // An original in another language is listed when its group has no en post.
        assert_eq!(post_clash(&c, ("a", 3, 3, "post", "vi")), Some(1));
    }

    /// One seek of `posts_lang_slug` per language of the site (a skip scan, `posts` has no
    /// index on slug alone) and a group seek per post found: never a scan of `posts`.
    #[test]
    fn post_slug_clash_reads_by_index() {
        let c = db();
        let lines = plan(
            &c,
            &super::POST_SLUG_CLASH
                .replace("?1", "'a'")
                .replace("?2", "0")
                .replace("?3", "0")
                .replace("?4", "'post'")
                .replace("?5", "'en'")
                .replace("?6", "'en'")
                .replace("?7", "'published'"),
        );
        let all = lines.join("\n");
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("SEARCH o USING INDEX posts_lang_slug (lang=? AND slug=?)")),
            "{all}"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("SEARCH x USING INDEX posts_group_lang")),
            "{all}"
        );
        assert!(
            !lines.iter().any(|l| l.contains("SCAN posts")
                || l.starts_with("SCAN o")
                || l.starts_with("SCAN x")
                || l.starts_with("SCAN y")),
            "{all}"
        );
    }

    /// The frozen-diff read: the published posts once by index, each group by seeks of
    /// `posts_group_lang`, each wanted row by a primary key seek of the stored one, and each
    /// stored row by one seek (a group's posts, an automatic index of the wanted tag rows):
    /// never a scan of `posts`, `listing` or `tag_listing`, nor a range per row.
    #[test]
    fn frozen_diff_reads_by_index() {
        let c = db();
        let lines = plan(
            &c,
            &super::super::frozen_diff::DIFF_SQL.replace("?1", "'vi'"),
        );
        let all = lines.join("\n");
        for want in [
            "SEARCH posts USING INDEX posts_by_date (status=? AND kind=?)",
            "SEARCH o USING INDEX posts_group_lang (translation_group=? AND lang=?)",
            "SEARCH o USING INDEX posts_group_lang (translation_group=?)",
            "SEARCH s USING PRIMARY KEY (grp=? AND lang=?)",
            "SEARCH s USING PRIMARY KEY (grp=? AND lang=? AND tag_id=?)",
            "SEARCH s USING COVERING INDEX listing_home (lang=?)",
            "SEARCH s USING INDEX tag_listing_page (lang=?)",
            "SEARCH pt USING PRIMARY KEY (post_id=?)",
        ] {
            // The stored rows' seeks end in ` LEFT-JOIN`.
            assert!(lines.iter().any(|l| l.starts_with(want)), "{want}:\n{all}");
        }
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("SEARCH wt USING AUTOMATIC")),
            "{all}"
        );
        for l in &lines {
            let table = l.strip_prefix("SCAN ").unwrap_or_default();
            assert!(
                !["posts", "listing", "tag_listing", "s", "p", "o"]
                    .iter()
                    .any(|t| table == *t || table.starts_with(&format!("{t} "))),
                "{l}:\n{all}"
            );
        }
    }

    /// The language's listing and tag rows by key, with their values.
    fn rows_of(c: &rusqlite::Connection, lang: &str) -> (Map, Map) {
        let read = |sql: &str| -> Map {
            let mut st = c.prepare(sql).unwrap();
            st.query_map([lang], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        (
            read(
                "SELECT CAST(grp AS TEXT), post_id || ',' || pinned || ',' || published_at || ',' || author_id \
                 || ',' || ifnull(series_id, '') || ',' || ifnull(series_position, '') || ',' \
                 || native FROM listing WHERE lang = ?1",
            ),
            read(
                "SELECT grp || ',' || tag_id, published_at || ',' || post_id || ',' || native \
                 FROM tag_listing WHERE lang = ?1",
            ),
        )
    }

    type Map = std::collections::BTreeMap<String, String>;

    /// From `before` to `after`: new, changed, changed in nativeness (the value's last field),
    /// gone, new native, gone native.
    fn moved(before: &Map, after: &Map) -> [i64; 6] {
        let n = |it: usize| i64::try_from(it).unwrap();
        let native = |v: &str| v.ends_with(",1");
        let changed = || {
            after
                .iter()
                .filter_map(|(k, v)| before.get(k).filter(|b| *b != v).map(|b| (b, v)))
        };
        let new = || after.iter().filter(|(k, _)| !before.contains_key(*k));
        let gone = || before.iter().filter(|(k, _)| !after.contains_key(*k));
        [
            n(new().count()),
            n(changed().count()),
            n(changed().filter(|(b, v)| native(b) != native(v)).count()),
            n(gone().count()),
            n(new().filter(|(_, v)| native(v)).count()),
            n(gone().filter(|(_, v)| native(v)).count()),
        ]
    }

    fn diff_of(c: &rusqlite::Connection, lang: &str) -> FrozenDiff {
        let mut st = c.prepare(super::super::frozen_diff::DIFF_SQL).unwrap();
        let cols = st
            .query_row([lang], |r| {
                let mut a = [0i64; 10];
                for (i, v) in a.iter_mut().enumerate() {
                    *v = r.get(i)?;
                }
                Ok(a)
            })
            .unwrap();
        FrozenDiff::from_columns(cols)
    }

    /// The `vi` listing frozen (multilang off), `edits` edits made while off (dates, tags,
    /// trashed groups and translations, new posts), then its diff read, then turned on: the
    /// counts are exactly the rows the rebuild inserted, changed and deleted.
    fn frozen_after(edits: i64) -> (FrozenDiff, [i64; 10]) {
        let c = db();
        c.execute_batch(
            "UPDATE posts SET series_id = NULL; \
             INSERT INTO tags (id, slug, name) VALUES (1, 'a', 'A'), (2, 'b', 'B'), (3, 'c', 'C'); \
             INSERT INTO post_tags SELECT id, id % 3 + 1 FROM posts; \
             INSERT OR IGNORE INTO post_tags SELECT id, (id * 7) % 3 + 1 FROM posts WHERE id % 2 = 0; \
             INSERT INTO settings (key, value_json, updated_at) VALUES \
               ('site_languages', '[\"en\",\"vi\"]', 0), ('multilang', '\"by_lang\"', 0) \
               ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json; \
             UPDATE settings SET value_json = '\"off\"' WHERE key = 'multilang';",
        )
        .unwrap();
        // A quarter each: en dates (the fallback rows of vi-less groups move), vi tags
        // swapped, groups trashed whole (their rows go) and new en posts (rows come); and as
        // many vi drafts published (their groups' rows turn native).
        c.execute_batch(&format!(
            "UPDATE posts SET published_at = published_at + 1 WHERE id IN (SELECT id FROM posts \
               WHERE lang = 'en' AND status = 'published' ORDER BY id LIMIT {q}); \
             DELETE FROM post_tags WHERE post_id IN (SELECT id FROM posts WHERE lang = 'vi' \
               AND status = 'published' ORDER BY id DESC LIMIT {q}); \
             UPDATE posts SET status = 'trashed', trashed_from = 'published' \
               WHERE translation_group IN (SELECT translation_group FROM posts \
               WHERE status = 'published' ORDER BY translation_group LIMIT {q} OFFSET 300); \
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {r}) \
               INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
               author_id, title, markdown, html, created_at, updated_at) \
               SELECT 90000 + i, 'post', 90000 + i, 'en', 'n' || i, 'published', i, 1, 't', \
               'm', 'h', i, i FROM n WHERE {r} > 0; \
             INSERT INTO post_tags SELECT id, 1 FROM posts WHERE id > 90000; \
             UPDATE posts SET status = 'published' WHERE id IN (SELECT id FROM posts \
               WHERE lang = 'vi' AND status = 'draft' ORDER BY id LIMIT {q});",
            q = edits / 4,
            r = edits - 3 * (edits / 4),
        ))
        .unwrap();
        let diff = diff_of(&c, "vi");
        let (rows, tags) = rows_of(&c, "vi");
        c.execute_batch("UPDATE settings SET value_json = '\"by_lang\"' WHERE key = 'multilang';")
            .unwrap();
        let (rows2, tags2) = rows_of(&c, "vi");
        let n = |m: &Map| i64::try_from(m.len()).unwrap();
        let bound = FrozenDiff::bound_rows((n(&rows), n(&tags)), (n(&rows2), n(&tags2)));
        assert!(
            diff.rows() <= bound,
            "{} over its bound {bound}",
            diff.rows()
        );
        let lm = moved(&rows, &rows2);
        let tm = moved(&tags, &tags2);
        assert_eq!(
            diff_of(&c, "vi"),
            FrozenDiff::default(),
            "right after: nothing left to change"
        );
        (
            diff,
            [
                lm[0], lm[1], lm[2], lm[3], tm[0], tm[4], tm[1], tm[2], tm[3], tm[5],
            ],
        )
    }

    #[test]
    fn frozen_diff_counts_the_rows_the_rebuild_rewrites() {
        let mut last = 0;
        for edits in [0, 10, 40, 200] {
            let (d, moved) = frozen_after(edits);
            assert_eq!(d.columns(), moved, "{edits} edits: {d:?}");
            if edits == 200 {
                // Every kind but a tag row changing nativeness in place (a group's post
                // changes, so its tags move to other keys).
                let some = [0, 1, 2, 3, 4, 5, 6, 8, 9];
                assert!(
                    some.iter().all(|i| moved[*i] > 0),
                    "every kind of change: {moved:?}"
                );
            }
            if edits == 0 {
                assert_eq!(moved, [0; 10]);
                assert_eq!(d.rows(), 1, "nothing to write but the mark");
            }
            assert!(
                d.rows() > last || edits == 0,
                "{edits} edits: {} after {last}",
                d.rows()
            );
            last = d.rows();
        }
    }

    /// Posts already written in a language being added count, though no counter has them yet.
    #[test]
    fn site_posts_counts_a_language_not_built_yet() {
        let c = db();
        let n = |langs: &str| -> i64 {
            c.query_row(
                &super::COUNTERS.replace("?1", &format!("'{langs}'")),
                [],
                |r| r.get(8),
            )
            .unwrap()
        };
        // The fixture lists en only: its vi posts are in no counter.
        c.execute_batch("DELETE FROM settings WHERE key = 'site_languages'; DELETE FROM listing_counts WHERE lang <> 'en'").unwrap();
        let en: i64 = c
            .query_row("SELECT COUNT(*) FROM posts WHERE status = 'published' AND kind = 'post' AND lang = 'en'", [], |r| r.get(0))
            .unwrap();
        let vi: i64 = c
            .query_row("SELECT COUNT(*) FROM posts WHERE status = 'published' AND kind = 'post' AND lang = 'vi'", [], |r| r.get(0))
            .unwrap();
        assert!(vi > 0);
        assert_eq!(n(r#"["en"]"#), en);
        assert_eq!(n(r#"["en","vi"]"#), en + vi, "vi is being added");
    }
}
