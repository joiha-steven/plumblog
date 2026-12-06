//! Reader reads (`ReaderStore`): published posts only. The SQL is in `reader_sql`, where a test
//! checks the plan of each query against the index it is meant to use.

use plumblog_model::zone::Zone;
use plumblog_model::{MediaId, PostId, Result, SeriesId, TagId, UserId};
use plumblog_store::{
    Media, READER_MAX_OFFSET, READER_SITEMAP_MAX, RELATED_TAGS, ReaderAuthor, ReaderCover,
    ReaderFilter, ReaderIndexPresence, ReaderLink, ReaderNeighbours, ReaderPage, ReaderPost,
    ReaderRelated, ReaderRow, ReaderSeries, ReaderSitemapRow, ReaderSlugsTaken, ReaderStore,
    ReaderTag, ReaderTaxonCount, ReaderTaxonPage, ReaderYearCount, year_bounds_in,
};
use worker::js_sys::{Array, JSON};
use worker::wasm_bindgen::{JsCast, JsValue};

use super::posts::{read_post, read_summary};
use super::reader_sql as sql;
use super::{D1Store, Row, Stmt, bound, int, limit, storage, text};

fn read_tags(name: &'static str, r: &mut Row) -> Result<Vec<ReaderTag>> {
    let json = r.text()?;
    let bad = || storage(name, &format!("bad tag list {json:?}"));
    let list = JSON::parse(&json)
        .ok()
        .and_then(|v| v.dyn_into::<Array>().ok())
        .ok_or_else(bad)?;
    let mut tags = Vec::new();
    for item in list.iter() {
        let cells = item.dyn_into::<Array>().map_err(|_| bad())?;
        let id = cells.get(0).as_f64().ok_or_else(bad)?;
        let slug = cells.get(1).as_string().ok_or_else(bad)?;
        let name = cells.get(2).as_string().ok_or_else(bad)?;
        tags.push((id, ReaderTag { slug, name }));
    }
    tags.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(tags.into_iter().map(|(_, t)| t).collect())
}

/// The cover columns (`sql::post`, listings); all NULL (so `None`) without a cover.
fn read_cover(r: &mut Row) -> Result<Option<ReaderCover>> {
    let Some(id) = r.opt_int()? else {
        // Still consume the other seven columns of the join.
        for _ in 0..7 {
            r.opt_text()?;
        }
        return Ok(None);
    };
    Ok(Some(ReaderCover {
        id: MediaId(id),
        r2_key: r.text()?,
        width: r.int()?,
        height: r.int()?,
        alt: r.text()?,
        variants_json: r.text()?,
        mime: r.text()?,
        bytes: r.int()?,
    }))
}

fn read_link(r: &mut Row) -> Result<ReaderLink> {
    Ok(ReaderLink {
        lang: r.text()?,
        slug: r.text()?,
        title: r.text()?,
    })
}

/// FROM and WHERE of a listing of rows (`Lang`, `Year`) and its parameters; `None` for a
/// year outside 1..=9999.
fn listing(filter: ReaderFilter<'_>) -> Result<Option<(String, Vec<JsValue>)>> {
    let Some(from) = sql::listing_from(filter) else {
        return Ok(None);
    };
    let params = match filter {
        ReaderFilter::Year(y, zone) => {
            let (from, to) =
                year_bounds_in(y, zone).ok_or_else(|| storage("reader_posts", "year"))?;
            vec![int(from)?, int(to)?]
        }
        ReaderFilter::Lang(l) => vec![text(l)],
        ReaderFilter::Reps(l) => vec![text(l), text(l)],
        ReaderFilter::YearReps(y, l, zone) => {
            let (from, to) =
                year_bounds_in(y, zone).ok_or_else(|| storage("reader_posts", "year"))?;
            vec![int(from)?, int(to)?, text(l), text(l)]
        }
        ReaderFilter::NativeYear(y, l, zone) => {
            let (from, to) =
                year_bounds_in(y, zone).ok_or_else(|| storage("reader_posts", "year"))?;
            vec![text(l), int(from)?, int(to)?]
        }
        ReaderFilter::Home(_)
        | ReaderFilter::Tag(..)
        | ReaderFilter::Series(..)
        | ReaderFilter::Author(..)
        | ReaderFilter::NativeHome(_)
        | ReaderFilter::NativeTag(..)
        | ReaderFilter::NativeSeries(..)
        | ReaderFilter::NativeAuthor(..) => return Err(storage("reader_posts", "grouped filter")),
    };
    Ok(Some((from, params)))
}

/// The language and key (0 for a home) of a listing that shows each group once.
fn grouped_key(filter: ReaderFilter<'_>) -> Option<(&str, i64)> {
    match filter {
        ReaderFilter::Home(l) | ReaderFilter::NativeHome(l) => Some((l, 0)),
        ReaderFilter::Tag(TagId(k), l)
        | ReaderFilter::Series(SeriesId(k), l)
        | ReaderFilter::Author(UserId(k), l)
        | ReaderFilter::NativeTag(TagId(k), l)
        | ReaderFilter::NativeSeries(SeriesId(k), l)
        | ReaderFilter::NativeAuthor(UserId(k), l) => Some((l, k)),
        ReaderFilter::Lang(_)
        | ReaderFilter::Year(..)
        | ReaderFilter::NativeYear(..)
        | ReaderFilter::Reps(_)
        | ReaderFilter::YearReps(..) => None,
    }
}

/// The `by_lang` filters: counted by the counter row's `native` column.
fn is_native(filter: ReaderFilter<'_>) -> bool {
    matches!(
        filter,
        ReaderFilter::NativeHome(_)
            | ReaderFilter::NativeTag(..)
            | ReaderFilter::NativeSeries(..)
            | ReaderFilter::NativeAuthor(..)
    )
}

impl ReaderStore for D1Store {
    // 2 queries (count, page), or 1 when the page is past the end or the cap; 0 for a year
    // outside 1..=9999. Home, tag, series and author: the count is one counter row and the
    // page one ordered index range (`sql::grouped`).
    async fn reader_posts(
        &self,
        filter: ReaderFilter<'_>,
        offset: u32,
        limit_n: u32,
    ) -> Result<ReaderPage> {
        // (count statement, page statement, page parameters before LIMIT and OFFSET).
        let (count, rows_sql, mut params) = if let ReaderFilter::Reps(lang) = filter {
            // The count is the home listing's (one counter row); the page an ordered walk
            // of `posts_by_date` that keeps each group's representative.
            let count = self.stmt(
                "reader_count",
                sql::GROUPED_COUNT,
                &[text("home"), text(lang), bound(0)],
            )?;
            let from =
                sql::listing_from(filter).ok_or_else(|| storage("reader_posts", "reps listing"))?;
            (count, sql::rows(&from), vec![text(lang), text(lang)])
        } else if let (Some(g), Some((lang, key))) = (sql::grouped(filter), grouped_key(filter)) {
            let count = self.stmt(
                "reader_count",
                if is_native(filter) {
                    sql::NATIVE_COUNT
                } else {
                    sql::GROUPED_COUNT
                },
                &[text(g.kind), text(lang), bound(key)],
            )?;
            // A home's range is the language alone.
            let params = if matches!(filter, ReaderFilter::Home(_) | ReaderFilter::NativeHome(_)) {
                vec![text(lang)]
            } else {
                vec![text(lang), bound(key)]
            };
            (count, g.rows, params)
        } else {
            let Some((from, params)) = listing(filter)? else {
                return Ok(ReaderPage {
                    total: 0,
                    in_lang: 0,
                    rows: Vec::new(),
                });
            };
            let count = self.stmt("reader_count", &sql::count(&from), &params)?;
            (count, sql::rows(&from), params)
        };
        let grouped = grouped_key(filter).is_some();
        let (total, in_lang) = match self.row(count).await? {
            Some(mut r) => {
                let total = r.uint()?;
                let native = if grouped { r.uint()? } else { total };
                // A home shows every entry whatever its language: never a 404.
                let home = matches!(filter, ReaderFilter::Home(_));
                (total, if home { total } else { native })
            }
            // Only a counter row can be missing: nothing was ever listed there (or the
            // language is not the site's, which the reader never asks for).
            None if grouped || matches!(filter, ReaderFilter::Reps(_)) => (0, 0),
            None => return Err(storage("reader_count", "COUNT returned no row")),
        };
        if u64::from(offset) >= total || offset >= READER_MAX_OFFSET {
            return Ok(ReaderPage {
                total,
                in_lang,
                rows: Vec::new(),
            });
        }
        params.extend([limit(limit_n), JsValue::from(offset)]);
        let s = self.stmt("reader_posts", &rows_sql, &params)?;
        let rows = self
            .rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                Ok(ReaderRow {
                    post: read_summary(r)?,
                    tags: read_tags("reader_posts", r)?,
                    cover: read_cover(r)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(ReaderPage {
            total,
            in_lang,
            rows,
        })
    }

    // 1 query (post page): the post, its tags, its series and its cover (series by primary key,
    // media by primary key).
    async fn reader_post(&self, lang: &str, slug: &str) -> Result<Option<ReaderPost>> {
        let s = self.stmt("reader_post", &sql::post(), &[text(lang), text(slug)])?;
        self.read_full("reader_post", s).await
    }

    // 1 query: one `posts_lang_slug` seek per language, then the same joins as the post page.
    async fn reader_post_rep(&self, main: &str, slug: &str) -> Result<Option<ReaderPost>> {
        let s = self.stmt(
            "reader_post_rep",
            &sql::post_rep(),
            &[text(slug), text(main), text(main), text(main)],
        )?;
        self.read_full("reader_post_rep", s).await
    }

    // 1 query: the post by `posts_lang_slug`, its group by `posts_group_lang`.
    async fn reader_rep_link(
        &self,
        main: &str,
        lang: &str,
        slug: &str,
    ) -> Result<Option<ReaderLink>> {
        let s = self.stmt(
            "reader_rep_link",
            sql::REP_LINK,
            &[text(lang), text(slug), text(main)],
        )?;
        match self.row(s).await? {
            Some(mut r) => Ok(Some(read_link(&mut r)?)),
            None => Ok(None),
        }
    }

    // 1 query: the media rows of a post body, by `post_media` primary key.
    async fn reader_post_media(&self, post: PostId) -> Result<Vec<Media>> {
        let s = self.stmt(
            "reader_post_media",
            &format!(
                "SELECT {} FROM post_media pm JOIN media ON media.id = pm.media_id \
                 WHERE pm.post_id = ? ORDER BY media.id",
                super::media::MEDIA_COLS
            ),
            &[bound(post.0)],
        )?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(super::media::read_media)
            .collect()
    }

    // 1 query (translation switcher, hreflang), by posts_group_lang.
    async fn reader_translations(&self, group: PostId) -> Result<Vec<ReaderLink>> {
        let s = self.stmt("reader_translations", sql::TRANSLATIONS, &[bound(group.0)])?;
        self.rows(s).await?.iter_mut().map(read_link).collect()
    }

    // 1 query (none for no posts): each post by key, its group by posts_group_lang.
    async fn reader_versions(&self, posts: &[PostId]) -> Result<Vec<(PostId, ReaderLink)>> {
        if posts.is_empty() {
            return Ok(Vec::new());
        }
        let params: Vec<JsValue> = posts.iter().map(|p| bound(p.0)).collect();
        let s = self.stmt("reader_versions", &sql::versions(posts.len()), &params)?;
        let mut out = self
            .rows(s)
            .await?
            .iter_mut()
            .map(|r| Ok((PostId(r.int()?), read_link(r)?)))
            .collect::<Result<Vec<_>>>()?;
        out.sort_by(|a, b| (a.0, &a.1.lang).cmp(&(b.0, &b.1.lang)));
        Ok(out)
    }

    // 1 query: two LIMIT 1 range reads on posts_listing (lang, then date).
    async fn reader_neighbours(&self, post: PostId) -> Result<ReaderNeighbours> {
        let s = self.stmt(
            "reader_neighbours",
            &sql::neighbours(),
            &[bound(post.0), bound(post.0)],
        )?;
        self.read_neighbours(s).await
    }

    // 1 query: two LIMIT 1 walks of posts_by_date that probe each row's group.
    async fn reader_neighbours_reps(&self, post: PostId, main: &str) -> Result<ReaderNeighbours> {
        let side = [text(main), text(main), bound(post.0)];
        let params: Vec<JsValue> = side.iter().chain(side.iter()).cloned().collect();
        let s = self.stmt("reader_neighbours_reps", &sql::neighbours_reps(), &params)?;
        self.read_neighbours(s).await
    }

    // 1 query: the unique (lang, slug) lookup.
    async fn reader_post_exists(&self, lang: &str, slug: &str) -> Result<bool> {
        let s = self.stmt(
            "reader_post_exists",
            &sql::post_exists(),
            &[text(lang), text(slug)],
        )?;
        Ok(!self.rows(s).await?.is_empty())
    }

    // 1 query (none for an empty list): an EXISTS on posts_home per language.
    async fn reader_langs_with_posts(&self, langs: &[String]) -> Result<Vec<String>> {
        if langs.is_empty() {
            return Ok(Vec::new());
        }
        let params: Vec<JsValue> = langs.iter().map(|l| text(l)).collect();
        let s = self.stmt(
            "reader_langs_with_posts",
            &sql::langs_with_posts(langs.len()),
            &params,
        )?;
        let found: Vec<String> = self
            .rows(s)
            .await?
            .iter_mut()
            .map(Row::text)
            .collect::<Result<_>>()?;
        // Back in the caller's order, whatever order the engine answered in.
        Ok(langs
            .iter()
            .filter(|l| found.contains(l))
            .cloned()
            .collect())
    }

    // 1 query: a covering scan of posts_by_date. '%Y' of ms / 1000.0 plus the zone's offset at
    // New Year is the local year; with UTC it agrees with plumblog_store::year_of at the Jan 1
    // edges (contract case). The range is the zone's own years 1..=9999, so a post outside them is
    // left out (strftime answers NULL there), as ReaderFilter::Year does.
    async fn reader_years(&self, zone: Zone) -> Result<Vec<i32>> {
        let (from, _) = year_bounds_in(1, zone).ok_or_else(|| storage("reader_years", "year 1"))?;
        let (_, to) =
            year_bounds_in(9999, zone).ok_or_else(|| storage("reader_years", "year 9999"))?;
        let s = self.stmt(
            "reader_years",
            &sql::years(zone.year_offset()),
            &[int(from)?, int(to)?],
        )?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                let y = r.int()?;
                i32::try_from(y).map_err(|_| storage("reader_years", &format!("year {y}")))
            })
            .collect()
    }

    // 1 query: an ordered walk of posts_by_date that probes the group of every row in another
    // language (see reader_years).
    async fn reader_years_reps(&self, main: &str, zone: Zone) -> Result<Vec<i32>> {
        let (from, _) =
            year_bounds_in(1, zone).ok_or_else(|| storage("reader_years_reps", "year 1"))?;
        let (_, to) =
            year_bounds_in(9999, zone).ok_or_else(|| storage("reader_years_reps", "year 9999"))?;
        let s = self.stmt(
            "reader_years_reps",
            &sql::years_reps(zone.year_offset()),
            &[int(from)?, int(to)?, text(main), text(main)],
        )?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                let y = r.int()?;
                i32::try_from(y).map_err(|_| storage("reader_years_reps", &format!("year {y}")))
            })
            .collect()
    }

    // 1 query: the newest posts of one language on posts_listing, bodies and tags included.
    async fn reader_feed(&self, lang: &str, limit_n: u32) -> Result<Vec<ReaderPost>> {
        let s = self.stmt("reader_feed", &sql::feed(), &[text(lang), limit(limit_n)])?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                Ok(ReaderPost {
                    post: read_post(r)?,
                    tags: read_tags("reader_feed", r)?,
                    series: None,
                    author: None,
                    cover: None,
                })
            })
            .collect()
    }

    // 1 query: the newest representatives by `posts_by_date`, the group of each row in another
    // language probed on `posts_group_lang`.
    async fn reader_feed_reps(&self, main: &str, limit_n: u32) -> Result<Vec<ReaderPost>> {
        let s = self.stmt(
            "reader_feed_reps",
            &sql::feed_reps(),
            &[text(main), text(main), limit(limit_n)],
        )?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                Ok(ReaderPost {
                    post: read_post(r)?,
                    tags: read_tags("reader_feed_reps", r)?,
                    series: None,
                    author: None,
                    cover: None,
                })
            })
            .collect()
    }

    // 1 query: the newest posts and the newest pages, each by posts_by_date (no sort), merged
    // here; at most 2 x limit rows, and pages are few.
    async fn reader_sitemap(&self, limit_n: u32) -> Result<Vec<ReaderSitemapRow>> {
        let n = limit_n.min(READER_SITEMAP_MAX);
        let s = self.stmt(
            "reader_sitemap",
            &sql::sitemap(),
            &[JsValue::from(n), JsValue::from(n)],
        )?;
        self.sitemap_rows(s, n).await
    }

    // 1 query (none for an empty list): an EXISTS on post_tags_tag per tag and language.
    async fn reader_tag_pages(&self, langs: &[String]) -> Result<Vec<ReaderTaxonPage>> {
        self.taxon_pages("reader_tag_pages", sql::tag_pages(langs.len()), langs)
            .await
    }

    // 1 query (none for an empty list): an EXISTS on posts_author_listing per user and language.
    async fn reader_author_pages(&self, langs: &[String]) -> Result<Vec<ReaderTaxonPage>> {
        self.taxon_pages("reader_author_pages", sql::author_pages(langs.len()), langs)
            .await
    }

    // 1 query (none for an empty list): an EXISTS on posts_series per series and language.
    async fn reader_series_pages(&self, langs: &[String]) -> Result<Vec<ReaderTaxonPage>> {
        self.taxon_pages("reader_series_pages", sql::series_pages(langs.len()), langs)
            .await
    }

    // 1 query each: an EXISTS on the main language's listing per tag, series or user.
    async fn reader_tag_pages_reps(&self, main: &str) -> Result<Vec<ReaderTaxonPage>> {
        self.taxon_pages_reps("reader_tag_pages_reps", sql::tag_pages_reps(), main)
            .await
    }

    async fn reader_series_pages_reps(&self, main: &str) -> Result<Vec<ReaderTaxonPage>> {
        self.taxon_pages_reps("reader_series_pages_reps", sql::series_pages_reps(), main)
            .await
    }

    async fn reader_author_pages_reps(&self, main: &str) -> Result<Vec<ReaderTaxonPage>> {
        self.taxon_pages_reps("reader_author_pages_reps", sql::author_pages_reps(), main)
            .await
    }

    // 1 query: the language's counter rows by primary key, at most n, sorted.
    async fn reader_tag_counts_reps(&self, main: &str, n: u32) -> Result<Vec<ReaderTaxonCount>> {
        let s = self.stmt(
            "reader_tag_counts_reps",
            &sql::tag_counts_reps(),
            &[text(main), limit(n)],
        )?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| count_row(r, false))
            .collect()
    }

    async fn reader_series_counts_reps(&self, main: &str, n: u32) -> Result<Vec<ReaderTaxonCount>> {
        let s = self.stmt(
            "reader_series_counts_reps",
            &sql::series_counts_reps(),
            &[text(main), limit(n)],
        )?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| count_row(r, true))
            .collect()
    }

    // 1 query: the unique slug index; only id, slug and display name are read.
    async fn reader_author(&self, slug: &str) -> Result<Option<ReaderAuthor>> {
        let s = self.stmt("reader_author", sql::AUTHOR, &[text(slug)])?;
        match self.row(s).await? {
            Some(mut r) => Ok(Some(ReaderAuthor {
                id: UserId(r.int()?),
                slug: r.text()?,
                display_name: r.text()?,
            })),
            None => Ok(None),
        }
    }

    // 1 query (none for an empty list).
    async fn reader_author_langs(&self, author: UserId, langs: &[String]) -> Result<Vec<String>> {
        self.taxon_langs(
            "reader_author_langs",
            sql::author_langs(langs.len()),
            author.0,
            langs,
        )
        .await
    }

    // 1 query (none for an empty list).
    async fn reader_tag_langs(&self, tag: TagId, langs: &[String]) -> Result<Vec<String>> {
        self.taxon_langs(
            "reader_tag_langs",
            sql::tag_langs(langs.len()),
            tag.0,
            langs,
        )
        .await
    }

    // 1 query (none for an empty list).
    async fn reader_series_langs(&self, series: SeriesId, langs: &[String]) -> Result<Vec<String>> {
        self.taxon_langs(
            "reader_series_langs",
            sql::series_langs(langs.len()),
            series.0,
            langs,
        )
        .await
    }
    // 1 query (none for no ids): one counter row per id by primary key.
    async fn reader_menu_tags(
        &self,
        lang: &str,
        ids: &[TagId],
        reps: bool,
    ) -> Result<Vec<(TagId, ReaderTag)>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut params = vec![text(lang)];
        params.extend(ids.iter().map(|id| bound(id.0)));
        let s = self.stmt(
            "reader_menu_tags",
            &sql::menu_tags(ids.len(), reps),
            &params,
        )?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                Ok((
                    TagId(r.int()?),
                    ReaderTag {
                        slug: r.text()?,
                        name: r.text()?,
                    },
                ))
            })
            .collect()
    }

    // 1 query: the language's counter rows on listing_counts_tag, at most n, tags by primary key.
    async fn reader_tag_counts(&self, lang: &str, n: u32) -> Result<Vec<ReaderTaxonCount>> {
        let s = self.stmt(
            "reader_tag_counts",
            &sql::tag_counts(),
            &[text(lang), limit(n)],
        )?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| count_row(r, false))
            .collect()
    }

    // 1 query: as reader_tag_counts, on listing_counts_series and the series primary key.
    async fn reader_series_counts(&self, lang: &str, n: u32) -> Result<Vec<ReaderTaxonCount>> {
        let s = self.stmt(
            "reader_series_counts",
            &sql::series_counts(),
            &[text(lang), limit(n)],
        )?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| count_row(r, true))
            .collect()
    }

    // 1 query: a covering scan of posts_by_date, grouped by year (see reader_years).
    async fn reader_year_counts(&self, zone: Zone) -> Result<Vec<ReaderYearCount>> {
        self.year_counts(
            "reader_year_counts",
            &sql::year_counts(zone.year_offset()),
            None,
            zone,
        )
        .await
    }

    // 1 query: the posts written in `lang`, grouped by year (a range of posts_listing).
    async fn reader_year_counts_native(
        &self,
        lang: &str,
        zone: Zone,
    ) -> Result<Vec<ReaderYearCount>> {
        self.year_counts_in(
            "reader_year_counts_native",
            &sql::year_counts_native(zone.year_offset()),
            vec![text(lang)],
            Vec::new(),
            zone,
        )
        .await
    }

    // 1 query: as reader_years_reps, grouped by year.
    async fn reader_year_counts_reps(
        &self,
        main: &str,
        zone: Zone,
    ) -> Result<Vec<ReaderYearCount>> {
        self.year_counts(
            "reader_year_counts_reps",
            &sql::year_counts_reps(zone.year_offset()),
            Some(main),
            zone,
        )
        .await
    }

    // 1 query (none for an empty list): two counter-index probes and three EXISTS per language.
    async fn reader_index_presence(&self, langs: &[String]) -> Result<Vec<ReaderIndexPresence>> {
        if langs.is_empty() {
            return Ok(Vec::new());
        }
        let params: Vec<JsValue> = langs.iter().map(|l| text(l)).collect();
        let s = self.stmt(
            "reader_index_presence",
            &sql::index_presence(langs.len()),
            &params,
        )?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                Ok(ReaderIndexPresence {
                    lang: r.text()?,
                    tags: r.int()? == 1,
                    series: r.int()? == 1,
                    archive: r.int()? == 1,
                    taken: ReaderSlugsTaken {
                        tag: r.int()? == 1,
                        series: r.int()? == 1,
                        archive: r.int()? == 1,
                    },
                })
            })
            .collect()
    }

    // 1 query: every settings row and the footer flags of one language (see
    // `sql::settings_presence`); replaces the settings read of the page.
    async fn reader_settings(
        &self,
        lang: Option<&str>,
    ) -> Result<(Vec<(String, String)>, ReaderIndexPresence)> {
        let s = self.stmt(
            "reader_settings",
            &sql::settings_presence(),
            &[lang.map_or(JsValue::NULL, text)],
        )?;
        let mut settings = Vec::new();
        let mut presence = None;
        for r in &mut self.rows(s).await? {
            let (kind, a, b) = (r.text()?, r.text()?, r.text()?);
            if kind == "p" {
                let flags: Vec<bool> = b.chars().map(|c| c == '1').collect();
                let [
                    tags,
                    series,
                    archive,
                    tag_slug_taken,
                    series_slug_taken,
                    archive_slug_taken,
                ] = flags[..]
                else {
                    return Err(storage("reader_settings", &format!("bad flags {b:?}")));
                };
                presence = Some(ReaderIndexPresence {
                    lang: a,
                    tags,
                    series,
                    archive,
                    taken: ReaderSlugsTaken {
                        tag: tag_slug_taken,
                        series: series_slug_taken,
                        archive: archive_slug_taken,
                    },
                });
            } else {
                settings.push((a, b));
            }
        }
        let presence = presence.ok_or_else(|| storage("reader_settings", "no presence row"))?;
        Ok((settings, presence))
    }

    // 1 query: the post's tags, the posts sharing them, grouped and ranked.
    async fn reader_related(&self, post: PostId, limit_n: u32) -> Result<Vec<ReaderRelated>> {
        // The id binds once per tag arm and once for the post itself (see `sql::related`).
        let mut params = vec![bound(post.0); RELATED_TAGS + 1];
        params.push(limit(limit_n));
        let s = self.stmt("reader_related", &sql::related(), &params)?;
        self.read_related(s).await
    }

    // 1 query: as reader_related, the candidates kept when they represent their group.
    async fn reader_related_reps(
        &self,
        post: PostId,
        main: &str,
        limit_n: u32,
    ) -> Result<Vec<ReaderRelated>> {
        let mut params = vec![bound(post.0); RELATED_TAGS + 1];
        params.extend([text(main), text(main), limit(limit_n)]);
        let s = self.stmt("reader_related_reps", &sql::related_reps(), &params)?;
        self.read_related(s).await
    }
}

/// A tag or series count row; series rows carry a description between name and count.
fn count_row(r: &mut Row, with_description: bool) -> Result<ReaderTaxonCount> {
    Ok(ReaderTaxonCount {
        slug: r.text()?,
        name: r.text()?,
        description: if with_description {
            r.text()?
        } else {
            String::new()
        },
        count: u64::try_from(r.int()?).map_err(|_| storage("reader_counts", "negative count"))?,
    })
}

impl D1Store {
    /// Reads the `older`/`newer` rows of [`sql::neighbours`] or [`sql::neighbours_reps`].
    async fn read_neighbours(&self, s: Stmt) -> Result<ReaderNeighbours> {
        let mut out = ReaderNeighbours {
            older: None,
            newer: None,
        };
        for r in &mut self.rows(s).await? {
            let which = r.text()?;
            let link = Some(read_link(r)?);
            match which.as_str() {
                "older" => out.older = link,
                "newer" => out.newer = link,
                other => {
                    return Err(storage(
                        "reader_neighbours",
                        &format!("unknown side {other:?}"),
                    ));
                }
            }
        }
        Ok(out)
    }

    /// Runs [`sql::year_counts`] or [`sql::year_counts_reps`] (`main` binds the latter's
    /// language) over every year.
    async fn year_counts(
        &self,
        name: &'static str,
        query: &str,
        main: Option<&str>,
        zone: Zone,
    ) -> Result<Vec<ReaderYearCount>> {
        let mut tail = Vec::new();
        if let Some(m) = main {
            tail.extend([text(m), text(m)]);
        }
        self.year_counts_in(name, query, Vec::new(), tail, zone)
            .await
    }

    /// Runs a year count over every year of `zone`; `lead` binds before the range, `tail` after it.
    async fn year_counts_in(
        &self,
        name: &'static str,
        query: &str,
        lead: Vec<JsValue>,
        tail: Vec<JsValue>,
        zone: Zone,
    ) -> Result<Vec<ReaderYearCount>> {
        let (from, _) = year_bounds_in(1, zone).ok_or_else(|| storage(name, "year 1"))?;
        let (_, to) = year_bounds_in(9999, zone).ok_or_else(|| storage(name, "year 9999"))?;
        let mut params = lead;
        params.extend([int(from)?, int(to)?]);
        params.extend(tail);
        let s = self.stmt(name, query, &params)?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                let y = r.int()?;
                Ok(ReaderYearCount {
                    year: i32::try_from(y).map_err(|_| storage(name, &format!("year {y}")))?,
                    count: u64::try_from(r.int()?).map_err(|_| storage(name, "negative count"))?,
                })
            })
            .collect()
    }

    async fn read_related(&self, s: Stmt) -> Result<Vec<ReaderRelated>> {
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                Ok(ReaderRelated {
                    lang: r.text()?,
                    slug: r.text()?,
                    title: r.text()?,
                    published_at: r.int()?,
                })
            })
            .collect()
    }

    /// The post page's row, as [`sql::post`] and [`sql::post_rep`] select it.
    async fn read_full(&self, name: &'static str, s: Stmt) -> Result<Option<ReaderPost>> {
        match self.row(s).await? {
            Some(mut r) => Ok(Some(ReaderPost {
                post: read_post(&mut r)?,
                tags: read_tags(name, &mut r)?,
                series: match (r.opt_text()?, r.opt_text()?) {
                    (Some(slug), Some(title)) => Some(ReaderSeries { slug, title }),
                    _ => None,
                },
                author: Some(ReaderAuthor {
                    id: UserId(r.int()?),
                    slug: r.text()?,
                    display_name: r.text()?,
                }),
                cover: read_cover(&mut r)?,
            })),
            None => Ok(None),
        }
    }

    /// The rows of a sitemap statement (a posts arm and a pages arm), newest first, cut to `n`.
    async fn sitemap_rows(&self, s: Stmt, n: u32) -> Result<Vec<ReaderSitemapRow>> {
        let mut rows = Vec::new();
        for r in &mut self.rows(s).await? {
            let mut row = ReaderSitemapRow {
                id: PostId(0),
                lang: r.text()?,
                slug: r.text()?,
                updated_at: r.int()?,
                translation_group: PostId(r.int()?),
                is_page: false,
            };
            let (at, id) = (r.int()?, r.int()?);
            row.id = PostId(id);
            row.is_page = r.int()? == 1;
            rows.push((at, id, row));
        }
        // Newest first, like every reader list: published_at DESC, id DESC.
        rows.sort_by_key(|(at, id, _)| std::cmp::Reverse((*at, *id)));
        rows.truncate(usize::try_from(n).unwrap_or(usize::MAX));
        Ok(rows.into_iter().map(|(_, _, row)| row).collect())
    }

    async fn taxon_pages_reps(
        &self,
        name: &'static str,
        sql: String,
        main: &str,
    ) -> Result<Vec<ReaderTaxonPage>> {
        self.taxon_pages(name, sql, &[main.to_owned(), main.to_owned()])
            .await
    }

    async fn taxon_pages(
        &self,
        name: &'static str,
        sql: String,
        langs: &[String],
    ) -> Result<Vec<ReaderTaxonPage>> {
        if langs.is_empty() {
            return Ok(Vec::new());
        }
        let params: Vec<JsValue> = langs.iter().map(|l| text(l)).collect();
        let s = self.stmt(name, &sql, &params)?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                Ok(ReaderTaxonPage {
                    slug: r.text()?,
                    name: r.text()?,
                    lang: r.text()?,
                })
            })
            .collect()
    }

    async fn taxon_langs(
        &self,
        name: &'static str,
        sql: String,
        id: i64,
        langs: &[String],
    ) -> Result<Vec<String>> {
        if langs.is_empty() {
            return Ok(Vec::new());
        }
        let mut params: Vec<JsValue> = langs.iter().map(|l| text(l)).collect();
        params.push(bound(id));
        let s = self.stmt(name, &sql, &params)?;
        self.rows(s).await?.iter_mut().map(Row::text).collect()
    }
}
