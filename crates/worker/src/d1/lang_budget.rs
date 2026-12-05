//! The reads and the reservation behind the site-language budget check
//! (`api::v1::lang_budget`): small reads (a few settings, the listing counters of the languages
//! involved, the write counters of the day), never the posts or listing rows the change would
//! rebuild, but `frozen_diff`, which reads a frozen language whole once. Each read reports
//! D1's `rows_read`, so the caller can log what the check cost.

use plumblog_model::{ClashPost, Error, ErrorCode, Result};
use serde_json::Value;

use crate::pages::reader_db::DEFAULT_LANG;
use crate::pages::routes::RESERVED;

use super::frozen_diff::{DIFF_SQL, DIRTY_DIFF_SQL, FALLBACK_SQL, Fallbacks, FrozenDiff};
use super::{D1Store, Stmt, bound, guard, map_error, storage, text};

/// The counters of the languages bound as a JSON array (?1), one row per language with any.
/// c12 counts the published posts of the asked languages not built yet (a seek of each on
/// `posts_home`); c14..c16 the language's fallback rows (`entries - native`): home, series,
/// tag; c17 those tag rows whose counter has native entries.
const COUNTERS: &str = "SELECT lang AS c0, SUM(kind = 'home') AS c1, \
               SUM(CASE WHEN kind = 'home' THEN entries ELSE 0 END) AS c2, \
               SUM(CASE WHEN kind = 'series' THEN entries ELSE 0 END) AS c3, \
               SUM(CASE WHEN kind = 'tag' THEN entries ELSE 0 END) AS c4, \
               SUM(kind = 'author') AS c5, SUM(kind = 'series') AS c6, SUM(kind = 'tag') AS c7, \
               (SELECT COALESCE(SUM(native), 0) FROM listing_counts \
                 WHERE kind = 'home' AND key_id = 0) AS c8, \
               lang IN (SELECT lang FROM listing_frozen) AS c9, \
               lang IN (SELECT lang FROM listing_frozen_tracked) AS c10, \
               (SELECT COUNT(*) FROM listing_dirty WHERE grp > 0) AS c11, \
               (SELECT COUNT(*) FROM posts INDEXED BY posts_home \
                 WHERE status = 'published' AND kind = 'post' AND lang IN \
                 (SELECT value FROM json_each(?1) WHERE value NOT IN \
                   (SELECT lang FROM listing_counts WHERE kind = 'home' AND key_id = 0))) AS c12, \
               lang IN (SELECT lang FROM listing_fallbacks) AS c13, \
               SUM(CASE WHEN kind = 'home' THEN entries - native ELSE 0 END) AS c14, \
               SUM(CASE WHEN kind = 'series' THEN entries - native ELSE 0 END) AS c15, \
               SUM(CASE WHEN kind = 'tag' THEN entries - native ELSE 0 END) AS c16, \
               SUM(CASE WHEN kind = 'tag' AND native > 0 THEN entries - native ELSE 0 END) AS c17 \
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
    /// Site-wide: the published posts of the asked languages not built yet (part of
    /// `site_posts`): an added language's rows, since `by_lang` keeps no fallback (0028).
    pub unbuilt_posts: i64,
    /// Its fallback rows by its counters (`entries - native`) when they are built (marked in
    /// `listing_fallbacks`, migration 0028), else `None`.
    pub fallbacks: Option<Fallbacks>,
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
                    site_posts: n(8) + n(12),
                    frozen: n(9) > 0,
                    tracked: n(10) > 0,
                    dirty_groups: n(11),
                    unbuilt_posts: n(12),
                    fallbacks: (n(13) > 0).then(|| Fallbacks {
                        rows: n(14),
                        in_series: n(15),
                        tag_rows: n(16),
                        tags_indexed: n(17),
                    }),
                },
            ));
        }
        Ok((out, read))
    }

    /// 1 query: how the frozen language `lang`'s rows differ from what turning it on makes
    /// ([`DIFF_SQL`]): linear in the published posts and the language's rows, so the caller
    /// runs it only once the rebuild's own reads fit (`api::v1::lang_budget::check`).
    /// With `dirty`, of the groups in `listing_dirty` only ([`DIRTY_DIFF_SQL`], linear in
    /// them): for a language whose changes are all there. `by_lang`: multilang is `"by_lang"`
    /// after the save, so the rebuild keeps no fallback row (migration 0028).
    pub(crate) async fn frozen_diff(
        &self,
        lang: &str,
        dirty: bool,
        by_lang: bool,
    ) -> Result<(FrozenDiff, u64)> {
        let (what, sql) = if dirty {
            ("lang_budget_dirty_diff", DIRTY_DIFF_SQL)
        } else {
            ("lang_budget_frozen_diff", DIFF_SQL)
        };
        let s = self.stmt(what, sql, &[text(lang), bound(i64::from(by_lang))])?;
        let (rows, read) = self.read_counted(s).await?;
        let r = rows.first().ok_or_else(|| storage(what, "no row"))?;
        let mut c = [0i64; 10];
        for (i, v) in c.iter_mut().enumerate() {
            *v = int_at(r, i);
        }
        Ok((FrozenDiff::from_columns(c), read))
    }

    /// 1 query: the fallback rows turning multilang off (or a new main language while off)
    /// builds in `lang` ([`FALLBACK_SQL`]), linear in the published posts, and those posts in
    /// every language (no counter has the posts of a language not listed), with the rows read.
    /// `skip_dirty`: leave out the groups of `listing_dirty` (a tracked frozen language).
    pub(crate) async fn fallback_count(
        &self,
        lang: &str,
        skip_dirty: bool,
    ) -> Result<(Fallbacks, i64, u64)> {
        let what = "lang_budget_fallbacks";
        let s = self.stmt(
            what,
            FALLBACK_SQL,
            &[text(lang), bound(i64::from(skip_dirty))],
        )?;
        let (rows, read) = self.read_counted(s).await?;
        let r = rows.first().ok_or_else(|| storage(what, "no row"))?;
        Ok((
            Fallbacks {
                rows: int_at(r, 0),
                in_series: int_at(r, 1),
                tag_rows: int_at(r, 2),
                tags_indexed: int_at(r, 3),
            },
            int_at(r, 4),
            read,
        ))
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

    /// `by_lang`: the diff of turning multilang on, else of `lang` made the main one while off.
    fn diff_of(c: &rusqlite::Connection, lang: &str, by_lang: bool) -> FrozenDiff {
        let mut st = c.prepare(super::super::frozen_diff::DIFF_SQL).unwrap();
        let cols = st
            .query_row(rusqlite::params![lang, i64::from(by_lang)], |r| {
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
    /// trashed groups and translations, new posts), then its diff read, then listed again
    /// (`on`: multilang turned on; else `vi` made the main language while off, which also
    /// builds its fallback rows, migration 0028): the counts are exactly the rows the rebuild
    /// inserted, changed and deleted.
    fn frozen_after(edits: i64, on: bool) -> (FrozenDiff, [i64; 10]) {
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
        // A quarter each: en dates (the fallback rows of vi-less groups move, while off), vi
        // tags swapped, groups trashed whole (their rows go) and new en posts (rows come, while
        // off); and as many vi drafts published (their groups' rows turn native, or come) and
        // vi dates (their rows change in place).
        c.execute_batch(&format!(
            "UPDATE posts SET published_at = published_at + 1 WHERE id IN (SELECT id FROM posts \
               WHERE lang = 'en' AND status = 'published' ORDER BY id LIMIT {q}); \
             UPDATE posts SET published_at = published_at + 1 WHERE id IN (SELECT id FROM posts \
               WHERE lang = 'vi' AND status = 'published' ORDER BY id LIMIT {q}); \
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
        let diff = diff_of(&c, "vi", on);
        let (rows, tags) = rows_of(&c, "vi");
        c.execute_batch(if on {
            "UPDATE settings SET value_json = '\"by_lang\"' WHERE key = 'multilang';"
        } else {
            "INSERT INTO settings (key, value_json, updated_at) VALUES ('site_lang', '\"vi\"', 0) \
             ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json;"
        })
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
            diff_of(&c, "vi", on),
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
        for on in [true, false] {
            frozen_diff_counts(on);
        }
    }

    fn frozen_diff_counts(on: bool) {
        let mut last = 0;
        for edits in [0, 10, 40, 200] {
            let (d, moved) = frozen_after(edits, on);
            assert_eq!(d.columns(), moved, "on={on}, {edits} edits: {d:?}");
            if edits == 200 {
                // Every kind but a row or tag row changing nativeness in place. Since 0028 the
                // frozen vi was built by_lang, so it holds native rows only: a vi draft
                // published adds a row (it no longer turns a fallback native), and no vi post
                // is trashed alone (which would turn a row into a fallback while off).
                let some = [0, 1, 3, 4, 5, 6, 8, 9];
                assert!(
                    some.iter().all(|i| moved[*i] > 0),
                    "on={on}: every kind of change: {moved:?}"
                );
            }
            if edits == 0 && on {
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
                |r| Ok(r.get::<_, i64>(8)? + r.get::<_, i64>(12)?),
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

    /// The fallback read: the published posts once by index, each group by its row's primary
    /// key and seeks of `posts_group_lang`, each missing group's post and links by key.
    #[test]
    fn fallback_count_reads_by_index() {
        let c = db();
        let lines = plan(
            &c,
            &super::FALLBACK_SQL.replace("?1", "'en'").replace("?2", "1"),
        );
        let all = lines.join("\n");
        for want in [
            "SEARCH posts USING INDEX posts_by_date (status=? AND kind=?)",
            "SEARCH o USING INDEX posts_group_lang (translation_group=? AND lang=?)",
            "SEARCH o USING INDEX posts_group_lang (translation_group=?)",
            "SEARCH x USING PRIMARY KEY (grp=? AND lang=?)",
            "SEARCH pt USING PRIMARY KEY (post_id=?)",
        ] {
            assert!(lines.iter().any(|l| l.starts_with(want)), "{want}:\n{all}");
        }
        for l in &lines {
            let table = l.strip_prefix("SCAN ").unwrap_or_default();
            assert!(
                !["posts", "listing", "tag_listing", "p", "o", "x", "pt"]
                    .iter()
                    .any(|t| table == *t || table.starts_with(&format!("{t} "))),
                "{l}:\n{all}"
            );
        }
    }

    /// What turning multilang off builds in the main language (migration 0028's fallback step)
    /// is exactly what [`super::FALLBACK_SQL`] counts beforehand: rows, rows in a series, tag
    /// rows; and the main language's counters then say the same (`entries - native`), which is
    /// what turning on deletes.
    #[test]
    fn fallback_count_is_what_turning_off_builds() {
        let c = db();
        c.execute_batch(
            "INSERT INTO tags (id, slug, name) VALUES (1, 'a', 'A'), (2, 'b', 'B'), (3, 'c', 'C'); \
             INSERT INTO post_tags SELECT id, id % 3 + 1 FROM posts; \
             INSERT OR IGNORE INTO post_tags SELECT id, (id * 7) % 3 + 1 FROM posts WHERE id % 4 = 0; \
             INSERT INTO series (id, slug, title) VALUES (1, 's', 'S'); \
             UPDATE posts SET series_id = 1, series_position = id WHERE id % 3 = 0; \
             INSERT INTO settings (key, value_json, updated_at) VALUES \
               ('site_languages', '[\"en\",\"vi\"]', 0), ('multilang', '\"by_lang\"', 0) \
               ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json; \
             UPDATE posts SET status = 'draft' WHERE lang = 'en' AND id % 7 = 0; \
             INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
               author_id, title, markdown, html, created_at, updated_at) \
               SELECT 90000 + id, 'post', 90000 + id, 'de', 'de' || id, 'published', 1, 1, 't', \
               'm', 'h', 1, 1 FROM posts WHERE id <= 50; \
             INSERT INTO post_tags SELECT id, id % 3 + 1 FROM posts WHERE lang = 'de';",
        )
        .unwrap();
        // de is not listed: no counter knows its 50 posts, yet turning off lists each group.
        assert_eq!(
            q0(
                &c,
                "SELECT COUNT(*) FROM listing WHERE lang = 'de' OR post_id > 90000"
            ),
            0
        );
        let walked: i64 = c
            .query_row(super::FALLBACK_SQL, rusqlite::params!["en", 0], |r| {
                r.get(4)
            })
            .unwrap();
        assert_eq!(
            walked,
            q0(
                &c,
                "SELECT COUNT(*) FROM posts WHERE status = 'published' AND kind = 'post'"
            )
        );
        let count = |skip: i64| -> [i64; 4] {
            c.query_row(super::FALLBACK_SQL, rusqlite::params!["en", skip], |r| {
                Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?])
            })
            .unwrap()
        };
        let q = |sql: &str| -> i64 { c.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(
            q("SELECT COUNT(*) FROM listing WHERE native = 0"),
            0,
            "by_lang holds no fallback"
        );
        // Tag 3 has no native en entry (no en post carries it): its counter is not in the
        // partial index, so its tag rows are counted apart.
        c.execute_batch("DELETE FROM post_tags WHERE tag_id = 3 AND post_id IN (SELECT id FROM posts WHERE lang = 'en')")
            .unwrap();
        let want = count(0);
        assert!(want.iter().all(|n| *n > 0), "{want:?}");
        assert!(want[3] < want[2], "{want:?}");
        c.execute_batch("UPDATE settings SET value_json = '\"off\"' WHERE key = 'multilang';")
            .unwrap();
        let got = [
            q("SELECT COUNT(*) FROM listing WHERE lang = 'en' AND native = 0"),
            q(
                "SELECT COUNT(*) FROM listing WHERE lang = 'en' AND native = 0 \
               AND series_id IS NOT NULL",
            ),
            q("SELECT COUNT(*) FROM tag_listing WHERE lang = 'en' AND native = 0"),
            q(
                "SELECT COUNT(*) FROM tag_listing t WHERE lang = 'en' AND native = 0 AND EXISTS \
               (SELECT 1 FROM listing_counts c WHERE c.kind = 'tag' AND c.lang = 'en' \
                 AND c.key_id = t.tag_id AND c.native > 0)",
            ),
        ];
        assert_eq!(got, want);
        assert_eq!(
            q("SELECT COUNT(*) FROM listing WHERE lang = 'en' AND post_id > 90000"),
            50,
            "the unlisted language's groups are in the count"
        );
        let counters = [
            q("SELECT entries - native FROM listing_counts WHERE kind = 'home' AND lang = 'en'"),
            q(
                "SELECT SUM(entries - native) FROM listing_counts WHERE kind = 'series' AND lang = 'en'",
            ),
            q(
                "SELECT SUM(entries - native) FROM listing_counts WHERE kind = 'tag' AND lang = 'en'",
            ),
            q(
                "SELECT SUM(entries - native) FROM listing_counts WHERE kind = 'tag' AND lang = 'en' \
               AND native > 0",
            ),
        ];
        assert_eq!(counters, want, "the counters know what turning on deletes");
        assert_eq!(count(0), [0; 4], "built: nothing left to build");
    }

    fn q0(c: &rusqlite::Connection, sql: &str) -> i64 {
        c.query_row(sql, [], |r| r.get(0)).unwrap()
    }
}
