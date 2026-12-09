//! The reads and the reservation behind the site-language guard (`api::v1::lang_guard`): a few
//! settings, the listing counters of the languages involved, the write counters of the day,
//! and the slug checks; never the posts or listing rows the change would rebuild. Each read
//! reports D1's `rows_read`, so the caller can log what the check cost.

use plumblog_model::{ClashPost, Error, ErrorCode, Result};
use serde_json::Value;

use crate::pages::reader_db::DEFAULT_LANG;
use crate::pages::routes::RESERVED;

use super::{D1Store, Stmt, bound, guard, map_error, storage, text};

/// The counters of the languages bound as a JSON array (?1), one row per language with any.
/// c2/c3: listing and tag rows; c4..c6 the counter rows by kind; c7 the published posts built
/// languages list (site-wide); c8 those of the asked languages not built yet (a seek of each on
/// `posts_home`); c9 whether the language is frozen with every change since in `listing_dirty`
/// (migration 0022), c10 the groups in that set (site-wide).
const COUNTERS: &str = "SELECT lang AS c0, SUM(kind = 'home') AS c1, \
               SUM(CASE WHEN kind = 'home' THEN entries ELSE 0 END) AS c2, \
               SUM(CASE WHEN kind = 'tag' THEN entries ELSE 0 END) AS c3, \
               SUM(kind = 'author') AS c4, SUM(kind = 'series') AS c5, SUM(kind = 'tag') AS c6, \
               (SELECT COALESCE(SUM(native), 0) FROM listing_counts \
                 WHERE kind = 'home' AND key_id = 0) AS c7, \
               (SELECT COUNT(*) FROM posts INDEXED BY posts_home \
                 WHERE status = 'published' AND kind = 'post' AND lang IN \
                 (SELECT value FROM json_each(?1) WHERE value NOT IN \
                   (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0))) AS c8, \
               lang IN (SELECT lang FROM listing_frozen_tracked) AS c9, \
               (SELECT COUNT(*) FROM listing_dirty WHERE grp > 0) AS c10 \
             FROM listing_counts WHERE kind IN ('home', 'author', 'series', 'tag') \
               AND lang IN (SELECT value FROM json_each(?1)) GROUP BY lang";

/// Most clashing pairs one answer lists: enough to act on, small enough to send.
pub const MAX_CLASHES: usize = 50;

/// Pairs of live (published or scheduled) posts or pages that share a slug while off, smaller id
/// first, whatever their languages and whichever of a group's versions is served: a version is
/// served at `/<slug>` as soon as the group's others are taken down, and nothing checks then
/// ([`POST_SLUG_CLASH`] is the same rule for one save). A group's own post and page may share
/// one. Every live post once by index, then each slug looked up in an automatic index of that
/// set: linear in the live posts (about one read each).
const SLUG_CLASHES: &str = "WITH r AS MATERIALIZED (SELECT p.id AS id, p.slug AS slug, \
                 p.translation_group AS g, p.kind AS k FROM posts p INDEXED BY posts_listing \
               WHERE p.status IN ('published', 'scheduled') AND p.kind IN ('post', 'page')) \
             SELECT a.id AS c0, b.id AS c1 FROM r a CROSS JOIN r b \
               ON b.slug = a.slug AND b.id > a.id AND NOT (a.g = b.g AND a.k = b.k) \
             ORDER BY a.id, b.id LIMIT ?1";

/// [`D1Store::reserved_slug_post`]'s statement for `n` words (`?1`..`?n`): the languages are
/// walked on `posts_lang_slug` as in [`POST_SLUG_CLASH`], each seeked at (lang, word).
fn reserved_sql(n: usize) -> String {
    let values = (1..=n)
        .map(|i| format!("(?{i})"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "WITH RECURSIVE langs(l) AS ( \
           SELECT (SELECT MIN(lang) FROM posts INDEXED BY posts_lang_slug) \
           UNION ALL SELECT (SELECT MIN(lang) FROM posts INDEXED BY posts_lang_slug \
             WHERE lang > langs.l) FROM langs WHERE langs.l IS NOT NULL), \
         w(s) AS (VALUES {values}) \
         SELECT o.id AS c0 FROM langs CROSS JOIN w CROSS JOIN posts o INDEXED BY posts_lang_slug \
           ON o.lang = langs.l AND o.slug = w.s \
         WHERE o.status IN ('published', 'scheduled') \
           AND o.kind IN ('post', 'page') ORDER BY o.id LIMIT 1"
    )
}

/// The id, title, slug and language of posts by primary key (one `?` per id, [`clash_posts`]).
const CLASH_POSTS: &str = "SELECT id AS c0, title AS c1, slug AS c2, lang AS c3 FROM posts \
               WHERE id IN ({}) ORDER BY id";

/// The post or page another post would share `/?1` with while multilang is off: any live
/// (published or scheduled) post or page with slug ?1 outside the saved post's own group and
/// kind (?3, ?4; the saved post has id ?2, 0 for a new one), a translation too. A translation is
/// not served at `/<slug>` now, but trashing or unpublishing its group's main makes it the
/// group's post there, and nothing checks at that moment: so no live post of another group may
/// share its slug, whichever of the two is saved first. Scheduled posts count as live so that the
/// check when one is scheduled is enough (the cron publishes it with no check).
/// [`SLUG_CLASHES`] and [`SLUG_CLASHES_FROM_POSTS`] list the pairs that do share one now.
/// `posts` has no index on `slug` alone, so the languages are walked on `posts_lang_slug` (one
/// seek each, a skip scan) and each seeked at (lang, ?1): about two rows per language in the
/// site, whatever the number of posts.
const POST_SLUG_CLASH: &str = "WITH RECURSIVE langs(l) AS ( \
               SELECT (SELECT MIN(lang) FROM posts INDEXED BY posts_lang_slug) \
               UNION ALL SELECT (SELECT MIN(lang) FROM posts INDEXED BY posts_lang_slug \
                 WHERE lang > langs.l) FROM langs WHERE langs.l IS NOT NULL) \
             SELECT o.id AS c0 FROM langs CROSS JOIN posts o INDEXED BY posts_lang_slug \
               ON o.lang = langs.l AND o.slug = ?1 \
             WHERE o.id <> ?2 AND o.status IN ('published', 'scheduled') \
               AND o.kind IN ('post', 'page') AND NOT (o.translation_group = ?3 AND o.kind = ?4) \
             ORDER BY o.id LIMIT 1";

/// The stored `multilang` is `by_lang` (as the listing triggers read it; anything else is off).
const MULTILANG_ON: &str = "(SELECT CASE WHEN json_valid(value_json) THEN json_extract(value_json, '$') \
               END FROM settings WHERE key = 'multilang') IS 'by_lang'";

/// The 409 for a live save of `slug` that another group's post `other` already holds while off.
/// Shared by the API's early check and the store's answer when [`D1Store::slug_free_guard`] fires.
pub(crate) fn slug_clash_error(slug: &str, other: i64) -> Error {
    Error::new(
        ErrorCode::Conflict,
        format!(
            "slug {slug:?}: multilingual is off, so post {other} is already served at this address"
        ),
    )
    .at("slug")
    .with_number("post_id", other)
}

/// A live post or page at a slug the router owns (`RESERVED`, the JSON array `?2`).
const RESERVED_LIVE: &str = "WITH RECURSIVE langs(l) AS ( \
               SELECT (SELECT MIN(lang) FROM posts INDEXED BY posts_lang_slug) \
               UNION ALL SELECT (SELECT MIN(lang) FROM posts INDEXED BY posts_lang_slug \
                 WHERE lang > langs.l) FROM langs WHERE langs.l IS NOT NULL) \
             SELECT 1 FROM langs CROSS JOIN json_each(?2) w CROSS JOIN posts o \
               INDEXED BY posts_lang_slug ON o.lang = langs.l AND o.slug = w.value \
             WHERE o.status IN ('published', 'scheduled') AND o.kind IN ('post', 'page')";

/// `RESERVED` as the JSON array the guards bind.
fn reserved_json() -> worker::wasm_bindgen::JsValue {
    text(&serde_json::to_string(RESERVED).unwrap_or_else(|_| "[]".to_owned()))
}

/// A post as it will be saved, for [`D1Store::post_slug_clash`].
#[derive(Clone, Copy, Debug)]
pub struct SlugProbe<'a> {
    /// 0 for a post not created yet (it gets the largest id).
    pub id: i64,
    /// Its translation group; 0 for a new post of its own group.
    pub group: i64,
    pub kind: &'a str,
    pub slug: &'a str,
}

/// Listing counters of one language (`listing_counts`, migration 0019).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LangCounters {
    /// Whether the language has its home row.
    pub built: bool,
    /// `listing` rows: entries of the home row (one per translation group with a listed post).
    pub listed: i64,
    /// `tag_listing` rows (entries of the tag rows).
    pub tag_rows: i64,
    /// Counter rows by kind.
    pub authors: i64,
    pub series: i64,
    pub tags: i64,
    /// Site-wide, the same in every language's row: the published posts built languages list
    /// plus those of the asked languages not built yet (an added language's posts are already
    /// there). Posts of other unlisted languages are not in it (rare; counting them would read
    /// every post).
    pub site_posts: i64,
    /// Site-wide: the published posts of the asked languages not built yet (part of
    /// `site_posts`): an added language's rows, since `by_lang` keeps no fallback (0028).
    pub unbuilt_posts: i64,
    /// Kept as it was while multilang is off, and every change since is in `listing_dirty`
    /// (migration 0022): listed again, only the set's groups are rebuilt.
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
                    tag_rows: n(3),
                    authors: n(4),
                    series: n(5),
                    tags: n(6),
                    site_posts: n(7) + n(8),
                    unbuilt_posts: n(8),
                    tracked: n(9) > 0,
                    dirty_groups: n(10),
                },
            ));
        }
        Ok((out, read))
    }

    /// 1 query: up to [`MAX_CLASHES`] pairs of live posts that share a slug ([`SLUG_CLASHES`]),
    /// with the rows it read.
    pub(crate) async fn slug_clashes(&self) -> Result<(Vec<[i64; 2]>, u64)> {
        let max = i64::try_from(MAX_CLASHES).unwrap_or(i64::MAX);
        let s = self.stmt("lang_budget_slug_clashes", SLUG_CLASHES, &[bound(max)])?;
        let (rows, read) = self.read_counted(s).await?;
        Ok((
            rows.iter().map(|r| [int_at(r, 0), int_at(r, 1)]).collect(),
            read,
        ))
    }

    /// 1 query: the smallest id of a live (published or scheduled) post or page, in any language,
    /// whose slug is one of `words` (the router's reserved ones), with the rows it read. Off serves such a post at `/<slug>` when it stands alone in its group, where the
    /// router answers first, so turning off while one exists would lose it. The languages are
    /// walked as in [`POST_SLUG_CLASH`], each seeked at (lang, word).
    pub(crate) async fn reserved_slug_post(&self, words: &[&str]) -> Result<(Option<i64>, u64)> {
        let sql = reserved_sql(words.len());
        let params: Vec<_> = words.iter().map(|w| text(w)).collect();
        let s = self.stmt("lang_budget_reserved_slug", &sql, &params)?;
        let (rows, read) = self.read_counted(s).await?;
        Ok((rows.first().map(|r| int_at(r, 0)), read))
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

    /// A batch statement that aborts the batch unless multilang is on or `probe`'s live save
    /// is not at a router-owned slug and shares none with another group
    /// ([`POST_SLUG_CLASH`]). The API checks before the write for a good answer; this is the
    /// check that cannot be raced: the batch is one transaction, so of two saves of one slug
    /// exactly one sees the other.
    pub(crate) fn slug_free_guard(&self, p: SlugProbe<'_>) -> Result<Stmt> {
        let cond = format!(
            "{MULTILANG_ON} OR (?1 NOT IN (SELECT value FROM json_each(?5)) \
             AND NOT EXISTS ({POST_SLUG_CLASH}))"
        );
        guard(
            self,
            "slug_free",
            &cond,
            &[
                text(p.slug),
                bound(p.id),
                bound(p.group),
                text(p.kind),
                reserved_json(),
            ],
        )
    }

    /// First statement of the batch that writes (`value`) or deletes (`None`) `key`, for the
    /// settings that decide which posts off serves at `/<slug>`; `None` for other keys. Aborts
    /// the batch when the write would leave the site off with two live posts at a slug
    /// ([`SLUG_CLASHES`], one pair is enough) or one at a router-owned slug. Whether the write
    /// changes anything is decided here, inside the batch, against the stored value: `multilang`
    /// is checked only when it leaves `by_lang`, `site_lang` only when it changes while off, so
    /// saving the same value again never fails on an old clash, and a write that another
    /// request made stale is judged on what is stored when it commits. Closes the race with a
    /// save that goes live between the API's check and the write; [`Self::slug_free_guard`] is
    /// the other side of it.
    pub(crate) fn slugs_free_guard(&self, key: &str, value: Option<&str>) -> Result<Option<Stmt>> {
        let free = format!("NOT EXISTS ({SLUG_CLASHES}) AND NOT EXISTS ({RESERVED_LIVE})");
        let cond = match key {
            "multilang" => format!(
                "NOT ({MULTILANG_ON}) OR (SELECT CASE WHEN json_valid(?3) THEN \
                 json_extract(?3, '$') END) IS 'by_lang' OR ({free})"
            ),
            // The main language as the reader parses it: unset is the default, so saving the
            // default over an unset `site_lang` changes nothing (as `slug_check` decides).
            "site_lang" => format!(
                "{MULTILANG_ON} OR COALESCE((SELECT CASE WHEN json_valid(value_json) THEN \
                 json_extract(value_json, '$') END FROM settings WHERE key = 'site_lang'), \
                 '{DEFAULT_LANG}') IS COALESCE(CASE WHEN json_valid(?3) THEN json_extract(?3, '$') \
                 END, '{DEFAULT_LANG}') OR ({free})"
            ),
            _ => return Ok(None),
        };
        let value = value.map_or(worker::wasm_bindgen::JsValue::NULL, text);
        guard(
            self,
            "slugs_free",
            &cond,
            &[bound(1), reserved_json(), value],
        )
        .map(Some)
    }

    /// After a guard fired: why `probe`'s save is refused while multilang is off (a router-owned
    /// slug: 400; another group's post at the slug: 409 naming it), or `None` when the guard
    /// that fired was another one (a version, a group). Logged, since the API's own check did
    /// not see it: another request got there between its check and the write. 1 to 2 queries.
    pub(crate) async fn slug_refusal(&self, p: SlugProbe<'_>) -> Result<Option<Error>> {
        if RESERVED.contains(&p.slug) {
            let off = self.stmt(
                "slug_off",
                &format!("SELECT 1 AS c0 WHERE NOT ({MULTILANG_ON})"),
                &[],
            )?;
            if self.row(off).await?.is_some() {
                worker::console_log!(
                    "post write refused by its guard: post {} ({}) at router-owned /{}",
                    p.id,
                    p.kind,
                    p.slug
                );
                return Ok(Some(
                    Error::new(
                        ErrorCode::InvalidInput,
                        "slug: reserved: the site uses this address for something else",
                    )
                    .at("slug"),
                ));
            }
        }
        let Some(other) = self.slug_clash_if_off(p).await? else {
            return Ok(None);
        };
        worker::console_log!(
            "post write refused by its guard: post {} ({}) would share /{} with post {other}",
            p.id,
            p.kind,
            p.slug
        );
        Ok(Some(slug_clash_error(p.slug, other)))
    }

    /// After [`Self::slug_free_guard`] fired: the post that holds `probe`'s slug now while
    /// multilang is off, else `None` (the guard that fired was another one). 1 query.
    pub(crate) async fn slug_clash_if_off(&self, p: SlugProbe<'_>) -> Result<Option<i64>> {
        let sql = format!("SELECT c0 FROM ({POST_SLUG_CLASH}) WHERE NOT ({MULTILANG_ON})");
        let s = self.stmt(
            "slug_clash_if_off",
            &sql,
            &[text(p.slug), bound(p.id), bound(p.group), text(p.kind)],
        )?;
        let (rows, _) = self.read_counted(s).await?;
        Ok(rows.first().map(|r| int_at(r, 0)))
    }

    /// 1 query ([`POST_SLUG_CLASH`]): the id of a listed post or page `probe` would share
    /// `/<slug>` with while multilang is off, with the rows it read.
    pub(crate) async fn post_slug_clash(&self, p: SlugProbe<'_>) -> Result<(Option<i64>, u64)> {
        let s = self.stmt(
            "post_slug_clash",
            POST_SLUG_CLASH,
            &[text(p.slug), bound(p.id), bound(p.group), text(p.kind)],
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
    /// The counters read has more than ten columns: `c10` must come after `c9`, not after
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

    /// The clash check reads the live posts once by index and finds a slug through an automatic
    /// index, not by reading the set again per row.
    #[test]
    fn slug_clashes_read_the_live_posts_once() {
        let c = db();
        let lines = plan(&c, &super::SLUG_CLASHES.replace("?1", "50"));
        let all = lines.join("\n");
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("SEARCH p USING INDEX posts_listing (status=? AND kind=?)")),
            "{all}"
        );
        assert!(!lines.iter().any(|l| l.starts_with("SCAN p")), "{all}");
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("SEARCH b USING AUTOMATIC")),
            "{all}"
        );
        assert!(!all.contains("SCAN b"), "{all}");
    }

    /// The pairs: any two live posts or pages of different groups (or kinds) with one slug, in
    /// any languages, a translation too; drafts never counted; a group's own post and page may
    /// share one, a group's versions never clash.
    #[test]
    fn slug_clashes_pair_every_live_version_of_other_groups() {
        let c = db();
        c.execute_batch(
            "DELETE FROM posts; \
             INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
               author_id, title, markdown, html, created_at, updated_at) VALUES \
               (1, 'post', 1, 'en', 'a', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (2, 'post', 1, 'vi', 'a', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (3, 'post', 3, 'vi', 'x', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (4, 'post', 1, 'fr', 'x', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (5, 'post', 5, 'de', 'x', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (7, 'post', 7, 'vi', 'c', 'draft', NULL, 1, 't', 'm', 'h', 1, 1), \
               (8, 'post', 8, 'en', 'c', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (9, 'page', 9, 'de', 'c', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (10, 'page', 8, 'it', 'c', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (15, 'post', 15, 'fr', 'c', 'scheduled', 9, 1, 't', 'm', 'h', 1, 1);",
        )
        .unwrap();
        // 2 and 1 are one group (`a`); post 4 (group 1) clashes with 3 and 5 at `x`; 3 and 5
        // are different groups; page 10 shares group 8 with post 8 (kinds differ: a clash, the
        // page and the post would both be at `/c`); the draft 7 is never one.
        assert_eq!(
            clashes(&c),
            [
                (3, 4),
                (3, 5),
                (4, 5),
                (8, 9),
                (8, 10),
                (8, 15),
                (9, 10),
                (9, 15),
                (10, 15)
            ]
        );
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

    fn clashes(c: &rusqlite::Connection) -> Vec<(i64, i64)> {
        let mut st = c.prepare(super::SLUG_CLASHES).unwrap();
        st.query_map(rusqlite::params![50], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// The reserved-slug check: one seek of `posts_lang_slug` per language and word, never a
    /// scan of `posts`; and it finds a live post in any language.
    #[test]
    fn reserved_slugs_are_found_by_index() {
        let c = db();
        c.execute_batch(
            "DELETE FROM posts; \
             INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
               author_id, title, markdown, html, created_at, updated_at) VALUES \
               (1, 'post', 1, 'en', 'fine', 'published', 1, 1, 't', 'm', 'h', 1, 1), \
               (2, 'post', 2, 'vi', 'tag', 'draft', NULL, 1, 't', 'm', 'h', 1, 1), \
               (3, 'page', 3, 'fr', 'tag', 'scheduled', 9, 1, 't', 'm', 'h', 1, 1);",
        )
        .unwrap();
        let sql = super::reserved_sql(2);
        let mut st = c.prepare(&sql).unwrap();
        let found: Vec<i64> = st
            .query_map(rusqlite::params!["tag", "series"], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(found, [3], "the draft is no loss, the scheduled page is");
        let lines = plan(&c, &sql.replace("?1", "'tag'").replace("?2", "'series'"));
        let all = lines.join("\n");
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("SEARCH o USING INDEX posts_lang_slug (lang=? AND slug=?)")),
            "{all}"
        );
        assert!(
            !lines
                .iter()
                .any(|l| l.contains("SCAN posts") || l.starts_with("SCAN o")),
            "{all}"
        );
    }

    /// `(slug, id, group, kind, lang)` of a post saved live; the language is for the reader of
    /// the test: the probe does not use it.
    fn post_clash(c: &rusqlite::Connection, p: (&str, i64, i64, &str, &str)) -> Option<i64> {
        let mut st = c.prepare(super::POST_SLUG_CLASH).unwrap();
        st.query_map(rusqlite::params![p.0, p.1, p.2, p.3], |r| r.get(0))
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
        // A published vi post keeps its slug while its en version waits; the en one holds its.
        assert_eq!(post_clash(&c, ("v", 0, 0, "page", "fr")), Some(11));
        assert_eq!(post_clash(&c, ("w", 0, 0, "page", "fr")), Some(12));
        // A translation holds nothing yet, but trashing its group's main would make it the
        // holder: it is refused at a holder's slug of another group all the same.
        assert_eq!(post_clash(&c, ("s", 0, 11, "post", "fr")), Some(10));
        // Its own group's slugs are no clash.
        assert_eq!(post_clash(&c, ("v", 0, 11, "post", "fr")), None);
        // Off lists the same pairs when turned off or when the main language changes.
        c.execute_batch(
            "INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
               author_id, title, markdown, html, created_at, updated_at) VALUES \
               (13, 'page', 13, 'de', 's', 'scheduled', 9, 1, 't', 'm', 'h', 1, 1), \
               (14, 'post', 14, 'fr', 'v', 'published', 1, 1, 't', 'm', 'h', 1, 1);",
        )
        .unwrap();
        assert_eq!(clashes(&c), [(10, 13), (11, 14)]);
    }

    /// Any live post of another group, a translation too, in either order of saving: group 1 has
    /// en `a` and vi `x` (a translation), group 3 only vi `b`, group 5 a page `p`, 7 a draft `d`.
    #[test]
    fn post_slug_clash_finds_any_live_post_of_another_group() {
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
        // `x` is a translation: the reverse order (a new main after it) clashes too, and so
        // does a translation of another group (fr `x` of group 3 against vi `x` of group 1).
        assert_eq!(post_clash(&c, ("x", 0, 0, "post", "en")), Some(2));
        assert_eq!(post_clash(&c, ("x", 0, 3, "post", "fr")), Some(2));
        // A draft is not live.
        assert_eq!(post_clash(&c, ("d", 0, 0, "post", "en")), None);
        // A post never clashes with itself, nor with its own group's post of its kind.
        assert_eq!(post_clash(&c, ("a", 1, 1, "post", "en")), None);
        // A new vi translation in group 1 at `b`, group 3's: refused (it would be listed if
        // group 1's en post went).
        assert_eq!(post_clash(&c, ("b", 0, 1, "post", "vi")), Some(3));
        // Its own group's slug is no clash.
        assert_eq!(post_clash(&c, ("x", 0, 1, "post", "fr")), None);
        // A new page `a` (its own group) clashes with post 1.
        assert_eq!(post_clash(&c, ("a", 0, 0, "page", "en")), Some(1));
        // An original in another language is listed when its group has no en post.
        assert_eq!(post_clash(&c, ("a", 3, 3, "post", "vi")), Some(1));
    }

    /// One seek of `posts_lang_slug` per language of the site (a skip scan, `posts` has no
    /// index on slug alone): never a scan of `posts`.
    #[test]
    fn post_slug_clash_reads_by_index() {
        let c = db();
        let lines = plan(
            &c,
            &super::POST_SLUG_CLASH
                .replace("?1", "'a'")
                .replace("?2", "0")
                .replace("?3", "0")
                .replace("?4", "'post'"),
        );
        let all = lines.join("\n");
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("SEARCH o USING INDEX posts_lang_slug (lang=? AND slug=?)")),
            "{all}"
        );
        assert!(
            !lines
                .iter()
                .any(|l| l.contains("SCAN posts") || l.starts_with("SCAN o")),
            "{all}"
        );
    }

    /// Posts already written in a language being added count, though no counter has them yet.
    #[test]
    fn site_posts_counts_a_language_not_built_yet() {
        let c = db();
        let n = |langs: &str| -> i64 {
            c.query_row(
                &super::COUNTERS.replace("?1", &format!("'{langs}'")),
                [],
                |r| Ok(r.get::<_, i64>(7)? + r.get::<_, i64>(8)?),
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
