//! The reads and the reservation behind the site-language budget check
//! (`api::v1::lang_budget`): small reads (a few settings, the listing counters of the languages
//! involved, the write counters of the day), never the posts or listing rows the change would
//! rebuild. Each read reports D1's `rows_read`, so the caller can log what the check cost.

use plumblog_model::Result;
use serde_json::Value;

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
               lang IN (SELECT lang FROM listing_frozen) AS c9 \
             FROM listing_counts WHERE kind IN ('home', 'author', 'series', 'tag') \
               AND lang IN (SELECT value FROM json_each(?1)) GROUP BY lang";

/// Most clashing pairs one answer lists: enough to act on, small enough to send.
pub const MAX_CLASHES: usize = 50;

/// Pairs that would share `/<slug>` with the site in language ?1 only: posts listed in ?1 (its
/// `listing` rows: one per translation group, the group's post in ?1, else its original) and
/// published pages chosen by the same rule, smaller id first. The language's rows once by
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
                  AND o.kind = 'page' AND (o.lang = ?1 OR o.id < p.id)))) \
             SELECT a.id AS c0, b.id AS c1 FROM r a CROSS JOIN r b \
               ON b.slug = a.slug AND b.id > a.id ORDER BY a.id, b.id LIMIT ?2";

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
                },
            ));
        }
        Ok((out, read))
    }

    /// 1 query: up to [`MAX_CLASHES`] pairs of posts listed in `lang` that share a slug
    /// ([`SLUG_CLASHES`]), with the rows it read.
    pub(crate) async fn slug_clashes(&self, lang: &str) -> Result<(Vec<[i64; 2]>, u64)> {
        let max = i64::try_from(MAX_CLASHES).unwrap_or(i64::MAX);
        let s = self.stmt(
            "lang_budget_slug_clashes",
            SLUG_CLASHES,
            &[text(lang), bound(max)],
        )?;
        let (rows, read) = self.read_counted(s).await?;
        Ok((
            rows.iter().map(|r| [int_at(r, 0), int_at(r, 1)]).collect(),
            read,
        ))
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
    /// as objects; every query here names its columns `c0`..`c9`, so their sorted keys (the
    /// map is ordered by key) are the SELECT order.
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
        Ok((
            rows.into_iter()
                .map(|o| o.into_iter().map(|(_, v)| v).collect())
                .collect(),
            read,
        ))
    }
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
               (13, 'post', 13, 'de', 'e', 'published', 1, 1, 't', 'm', 'h', 1, 1);",
        )
        .unwrap();
        let mut st = c.prepare(super::SLUG_CLASHES).unwrap();
        let got: Vec<(i64, i64)> = st
            .query_map(rusqlite::params!["en", 50], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        // Page 9 (de, alone) is served at `/c` like post 8; page 11 is a translation of page
        // 10 (en), so not served at `/d`; the draft page 12 never.
        assert_eq!(got, [(1, 5), (3, 4), (3, 6), (4, 6), (8, 9)]);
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
