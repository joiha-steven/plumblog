use plumblog_model::sort_key::tag_sort_key;
use plumblog_model::{Error, ErrorCode, Result, SeriesId, TagId};
use plumblog_store::{
    MAX_PAGE, NewSeries, Series, TAG_COUNT_CAP, TOP_TAGS, Tag, TagCursor, TagUse, TaxonomyStore,
};
use worker::wasm_bindgen::JsValue;

use super::redirects::{SLUG_TRIES, Taxon, taxon_redirect_stmts};
use super::tag_order::MERGE_LINKS_SQL;
use super::{
    D1Store, Failure, Row, Stmt, bound, guard, invalid, not_found, reader_sql, storage, text,
};

pub(super) const TAG_COLS: &str = "id, slug, name, section_order";
const SERIES_COLS: &str = "id, slug, title, description";

/// A rename or merge kept losing races with other writes to the same rows.
fn slug_race(taxon: Taxon) -> Error {
    Error::new(
        ErrorCode::Conflict,
        format!("{} changed concurrently; retry", taxon.section()),
    )
}

/// `into` named by a merge: it must be another existing row.
fn bad_into(why: &str) -> Error {
    invalid(format!("into: {why}")).at("into")
}

impl D1Store {
    /// `update_tag` / `update_series` (the `UPDATE` is `write`'s first statement; later ones
    /// ride in the same batch), returning the attempts it took. The redirects are built from the old slug, read before the batch
    /// (`read_old` stands in for that read on the first attempt, in tests); the batch's guard
    /// aborts if another rename got in between, and then the slug is read again.
    async fn rename_taxon(
        &self,
        taxon: Taxon,
        id: i64,
        new_slug: &str,
        now: i64,
        read_old: Option<&str>,
        write: impl Fn() -> Result<Vec<Stmt>>,
    ) -> Result<u32> {
        let mut stale = read_old.map(str::to_owned);
        for attempts in 1..=u32::try_from(SLUG_TRIES).unwrap_or(3) {
            let old = match stale.take() {
                Some(o) => o,
                None => match taxon.slug(self, id).await? {
                    Some(o) => o,
                    None => return Err(not_found(taxon.section(), id)),
                },
            };
            let mut stmts = vec![guard(
                self,
                "taxon_slug_guard",
                &taxon.guard_sql(),
                &[bound(id), text(&old)],
            )?];
            stmts.extend(taxon_redirect_stmts(self, taxon, id, &old, new_slug, now).await?);
            let at = stmts.len();
            stmts.extend(write()?);
            match self.batch_guarded("rename_taxon", stmts).await {
                Ok(results) => {
                    if Self::changes("rename_taxon", &results[at])? == 0 {
                        return Err(not_found(taxon.section(), id));
                    }
                    return Ok(attempts);
                }
                Err(Failure::Guard) => {}
                Err(Failure::Error(e)) => return Err(e),
            }
        }
        Err(slug_race(taxon))
    }

    /// `merge_tags` / `merge_series`: reads both slugs and `from`'s languages, then one batch
    /// guarded on both slugs: `moves` (the post changes and the delete of `from`), plus the
    /// redirects. Retried on fresh reads when the guard fires.
    async fn merge_taxon(
        &self,
        taxon: Taxon,
        from: i64,
        into: i64,
        now: i64,
        moves: impl Fn() -> Result<Vec<Stmt>>,
    ) -> Result<()> {
        for _ in 0..SLUG_TRIES {
            let src = taxon
                .slug(self, from)
                .await?
                .ok_or_else(|| not_found(taxon.section(), from))?;
            if from == into {
                return Err(bad_into("the row itself"));
            }
            let dst = taxon
                .slug(self, into)
                .await?
                .ok_or_else(|| bad_into("no such row"))?;
            let sql = taxon.guard_sql();
            let mut stmts = vec![guard(
                self,
                "merge_guard",
                &format!("{sql} AND {sql}"),
                &[bound(from), text(&src), bound(into), text(&dst)],
            )?];
            stmts.extend(taxon_redirect_stmts(self, taxon, from, &src, &dst, now).await?);
            stmts.extend(moves()?);
            match self.batch_guarded("merge_taxon", stmts).await {
                Ok(_) => return Ok(()),
                Err(Failure::Guard) => {}
                Err(Failure::Error(e)) => return Err(e),
            }
        }
        Err(slug_race(taxon))
    }

    /// The rename; the flag is not written. For a section, the content version moves too: the
    /// triggers only watch tags of published posts, and the sections list shows the name.
    fn tag_write(&self, tag: &Tag) -> Result<Vec<Stmt>> {
        Ok(vec![
            self.stmt(
                "update_tag",
                "UPDATE tags SET slug = ?, name = ?, sort_key = ? WHERE id = ?",
                &[
                    text(&tag.slug),
                    text(&tag.name),
                    text(&tag_sort_key(&tag.name)),
                    bound(tag.id.0),
                ],
            )?,
            self.bump_if_section(tag.id)?,
        ])
    }

    fn series_write(&self, series: &Series) -> Result<Vec<Stmt>> {
        Ok(vec![self.stmt(
            "update_series",
            "UPDATE series SET slug = ?, title = ?, description = ? WHERE id = ?",
            &[
                text(&series.slug),
                text(&series.title),
                text(&series.description),
                bound(series.id.0),
            ],
        )?])
    }
}

pub(super) fn read_tag(r: &mut Row) -> Result<Tag> {
    Ok(Tag {
        id: TagId(r.int()?),
        slug: r.text()?,
        name: r.text()?,
        section_order: r.opt_int()?,
    })
}

fn read_series(r: &mut Row) -> Result<Series> {
    Ok(Series {
        id: SeriesId(r.int()?),
        slug: r.text()?,
        title: r.text()?,
        description: r.text()?,
    })
}

impl D1Store {
    /// Rows of `SERIES_COLS` + count, at most `n` of them; more when one extra came back.
    async fn counted_series(&self, s: Stmt, n: u32) -> Result<(Vec<(Series, i64)>, bool)> {
        let mut rows = Vec::new();
        for r in &mut self.rows(s).await? {
            let series = read_series(r)?;
            rows.push((series, r.int()?));
        }
        let more = rows.len() > n as usize;
        rows.truncate(n as usize);
        Ok((rows, more))
    }
}

impl TaxonomyStore for D1Store {
    async fn ensure_tag(&self, slug: &str, name: &str) -> Result<TagId> {
        // One statement: insert, or on a taken slug touch nothing (the no-op update only
        // exists so RETURNING yields the existing id; the name is kept).
        let s = self.stmt(
            "ensure_tag",
            "INSERT INTO tags (slug, name, sort_key) VALUES (?, ?, ?) \
             ON CONFLICT (slug) DO UPDATE SET slug = excluded.slug RETURNING id",
            &[text(slug), text(name), text(&tag_sort_key(name))],
        )?;
        self.row(s)
            .await?
            .ok_or_else(|| storage("ensure_tag", "upsert returned no row"))?
            .int()
            .map(TagId)
    }

    async fn update_tag(&self, tag: &Tag, now: i64) -> Result<()> {
        self.rename_taxon(Taxon::Tag, tag.id.0, &tag.slug, now, None, || {
            self.tag_write(tag)
        })
        .await
        .map(drop)
    }

    #[cfg(any(test, feature = "contract-tests"))]
    async fn update_tag_stale(&self, tag: &Tag, now: i64, read_old: &str) -> Result<u32> {
        self.rename_taxon(Taxon::Tag, tag.id.0, &tag.slug, now, Some(read_old), || {
            self.tag_write(tag)
        })
        .await
    }

    // 1 query, on `post_tags_tag`; each link reads its post by primary key.
    async fn tag_usage(&self, id: TagId) -> Result<i64> {
        let s = self.stmt(
            "tag_usage",
            "SELECT (SELECT COUNT(*) FROM post_tags pt CROSS JOIN posts p ON p.id = pt.post_id \
             WHERE pt.tag_id = ?1 AND p.kind = 'post' AND p.status <> 'trashed') \
             FROM tags WHERE id = ?1",
            &[bound(id.0)],
        )?;
        match self.row(s).await? {
            Some(mut r) => r.int(),
            None => Err(not_found("tag", id.0)),
        }
    }

    async fn merge_tags(&self, from: TagId, into: TagId, now: i64) -> Result<()> {
        self.merge_taxon(Taxon::Tag, from.0, into.0, now, || {
            let (f, i) = (bound(from.0), bound(into.0));
            Ok(vec![
                self.stmt(
                    "merge_tags_versions",
                    "UPDATE posts SET version = version + 1 \
                     WHERE id IN (SELECT post_id FROM post_tags WHERE tag_id = ?)",
                    std::slice::from_ref(&f),
                )?,
                // The reader listings (migration 0019) of the listed languages (a frozen one,
                // 0021, is left as it is) move as a set before the links do: each
                // of `from`'s tag rows becomes `into`'s unless that one exists, then `into`'s
                // counters are recounted once. The links below then find their rows in place,
                // and the tag's delete drops what is left of `from` at once; per link, the
                // triggers would write a row and a counter each way.
                self.stmt(
                    "merge_tags_listing",
                    "UPDATE tag_listing SET tag_id = ?2 WHERE tag_id = ?1 AND lang IN \
                     (SELECT v FROM listing_langs) \
                     AND NOT EXISTS (SELECT 1 FROM tag_listing t WHERE t.grp = tag_listing.grp \
                     AND t.lang = tag_listing.lang AND t.tag_id = ?2)",
                    &[f.clone(), i.clone()],
                )?,
                self.stmt(
                    "merge_tags_listing_count",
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
                    std::slice::from_ref(&i),
                )?,
                // A post that has both keeps its one link to `into` (`MERGE_LINKS_SQL`).
                self.stmt("merge_tags_links", MERGE_LINKS_SQL, &[f.clone(), i])?,
                // The merged tag keeps the section flag if either was a section: `into` takes
                // `from`'s place unless it is one already (no change when `from` is plain).
                self.stmt(
                    "merge_tags_section",
                    "UPDATE tags SET section_order = (SELECT section_order FROM tags WHERE id = ?1) \
                     WHERE id = ?2 AND section_order IS NULL",
                    &[f.clone(), bound(into.0)],
                )?,
                // The FK cascade removes `from`'s links.
                // A section's list entry goes with it (before the delete reads its flag).
                self.bump_if_section(from)?,
                self.stmt("merge_tags_delete", "DELETE FROM tags WHERE id = ?", &[f])?,
            ])
        })
        .await
    }

    // 1 query.
    async fn find_tag(&self, slug: &str) -> Result<Option<Tag>> {
        let s = self.stmt(
            "find_tag",
            &format!("SELECT {TAG_COLS} FROM tags WHERE slug = ?"),
            &[text(slug)],
        )?;
        self.row(s).await?.map(|mut r| read_tag(&mut r)).transpose()
    }

    // 1 query.
    async fn list_tags(&self) -> Result<Vec<Tag>> {
        let s = self.stmt(
            "list_tags",
            &format!("SELECT {TAG_COLS} FROM tags ORDER BY name, id"),
            &[],
        )?;
        self.rows(s).await?.iter_mut().map(read_tag).collect()
    }

    // 1 query.
    async fn get_tag(&self, id: TagId) -> Result<Tag> {
        let s = self.stmt(
            "get_tag",
            &format!("SELECT {TAG_COLS} FROM tags WHERE id = ?"),
            &[bound(id.0)],
        )?;
        match self.row(s).await? {
            Some(mut r) => read_tag(&mut r),
            None => Err(not_found("tag", id.0)),
        }
    }

    async fn tags_by_ids(&self, ids: &[TagId]) -> Result<Vec<Tag>> {
        let ids = &ids[..ids.len().min(plumblog_store::TAGS_BY_IDS_MAX)];
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let marks = vec!["?"; ids.len()].join(",");
        let s = self.stmt(
            "tags_by_ids",
            &format!("SELECT {TAG_COLS} FROM tags WHERE id IN ({marks})"),
            &ids.iter().map(|i| bound(i.0)).collect::<Vec<_>>(),
        )?;
        self.rows(s).await?.iter_mut().map(read_tag).collect()
    }

    // 1 query, bounded (see `reader_sql::top_tags`).
    async fn top_tags(&self) -> Result<(Vec<TagUse>, bool)> {
        let s = self.stmt("top_tags", &reader_sql::top_tags(), &[])?;
        let mut total = 0;
        let mut used = Vec::new();
        for mut r in self.rows(s).await? {
            total = r.int()?;
            // No candidate: the LEFT JOIN's one row of NULLs.
            let Some(id) = r.opt_int()? else { continue };
            let tag = Tag {
                id: TagId(id),
                slug: r.text()?,
                name: r.text()?,
                section_order: r.opt_int()?,
            };
            let packed = r.int()?;
            let (links, posts) = (packed / reader_sql::PACK, packed % reader_sql::PACK);
            if posts > 0 {
                used.push(TagUse {
                    tag,
                    posts: posts.min(TAG_COUNT_CAP),
                    capped: links > TAG_COUNT_CAP,
                });
            }
        }
        used.sort_by(|a, b| {
            b.posts
                .cmp(&a.posts)
                .then_with(|| a.tag.name.cmp(&b.tag.name))
                .then(a.tag.id.cmp(&b.tag.id))
        });
        used.truncate(TOP_TAGS);
        let more = usize::try_from(total).unwrap_or(usize::MAX) > used.len();
        Ok((used, more))
    }

    // 1 query: one row past the page tells whether more follow. The first page starts after
    // ('', 0): every key is >= '' and every id > 0, so one statement serves both.
    async fn tags_page(
        &self,
        after: Option<&TagCursor>,
        limit_n: u32,
    ) -> Result<(Vec<Tag>, Option<TagCursor>)> {
        let n = limit_n.min(MAX_PAGE);
        let (key, id) = after.map_or(("", 0), |c| (c.sort_key.as_str(), c.id.0));
        let s = self.stmt(
            "tags_page",
            &reader_sql::tags_by_name(TAG_COLS),
            &[text(key), bound(id), text(key), JsValue::from(n + 1)],
        )?;
        let mut rows = Vec::new();
        for r in &mut self.rows(s).await? {
            let tag = read_tag(r)?;
            rows.push((tag, r.text()?));
        }
        let more = rows.len() > n as usize;
        rows.truncate(n as usize);
        let next = rows.last().filter(|_| more).map(|(t, k)| TagCursor {
            sort_key: k.clone(),
            id: t.id,
        });
        Ok((rows.into_iter().map(|(t, _)| t).collect(), next))
    }

    async fn tags_page_counted(
        &self,
        after: Option<&TagCursor>,
        limit_n: u32,
    ) -> Result<(Vec<(Tag, i64)>, Option<TagCursor>)> {
        let n = limit_n.min(MAX_PAGE);
        let (key, id) = after.map_or(("", 0), |c| (c.sort_key.as_str(), c.id.0));
        let s = self.stmt(
            "tags_page_counted",
            &reader_sql::tags_by_name(&reader_sql::tag_cols_counted(TAG_COLS)),
            &[text(key), bound(id), text(key), JsValue::from(n + 1)],
        )?;
        let mut rows = Vec::new();
        for r in &mut self.rows(s).await? {
            let tag = read_tag(r)?;
            let posts = r.int()?;
            rows.push((tag, posts, r.text()?));
        }
        let more = rows.len() > n as usize;
        rows.truncate(n as usize);
        let next = rows.last().filter(|_| more).map(|(t, _, k)| TagCursor {
            sort_key: k.clone(),
            id: t.id,
        });
        Ok((rows.into_iter().map(|(t, p, _)| (t, p)).collect(), next))
    }

    async fn tags_by_posts(&self, offset: u32, limit_n: u32) -> Result<(Vec<(Tag, i64)>, bool)> {
        let n = limit_n.min(MAX_PAGE);
        let s = self.stmt(
            "tags_by_posts",
            &reader_sql::tags_by_posts(TAG_COLS),
            &[JsValue::from(n + 1), JsValue::from(offset)],
        )?;
        let mut rows = Vec::new();
        for r in &mut self.rows(s).await? {
            let tag = read_tag(r)?;
            rows.push((tag, r.int()?));
        }
        let more = rows.len() > n as usize;
        rows.truncate(n as usize);
        Ok((rows, more))
    }

    #[cfg(any(test, feature = "contract-tests"))]
    async fn put_tag_sort_key_raw(&self, id: TagId, sort_key: &str) -> Result<()> {
        let s = self.stmt(
            "put_tag_sort_key_raw",
            "UPDATE tags SET sort_key = ? WHERE id = ?",
            &[text(sort_key), bound(id.0)],
        )?;
        let r = self.exec(s).await?;
        if Self::changes("put_tag_sort_key_raw", &r)? == 0 {
            return Err(not_found("tag", id.0));
        }
        Ok(())
    }

    async fn delete_tag(&self, id: TagId) -> Result<()> {
        // Bump the post versions while the links still exist; the FK cascade then removes
        // them. The post version makes an editor holding the old post reload.
        let posts = self.stmt(
            "delete_tag_post_versions",
            "UPDATE posts SET version = version + 1 \
             WHERE id IN (SELECT post_id FROM post_tags WHERE tag_id = ?)",
            &[bound(id.0)],
        )?;
        let bump = self.bump_if_section(id)?;
        let del = self.stmt(
            "delete_tag",
            "DELETE FROM tags WHERE id = ?",
            &[bound(id.0)],
        )?;
        let results = self.batch("delete_tag", vec![posts, bump, del]).await?;
        if Self::changes("delete_tag", &results[2])? == 0 {
            return Err(not_found("tag", id.0));
        }
        Ok(())
    }

    async fn list_sections(&self) -> Result<Vec<Tag>> {
        self.sections_list().await
    }

    async fn set_tag_section(&self, id: TagId, on: bool) -> Result<()> {
        self.section_flag(id, on).await
    }

    async fn set_sections(&self, ids: &[TagId]) -> Result<()> {
        self.sections_replace(ids).await
    }

    async fn create_series(&self, series: NewSeries) -> Result<SeriesId> {
        let s = self.stmt(
            "create_series",
            "INSERT INTO series (slug, title, description) VALUES (?, ?, ?)",
            &[
                text(&series.slug),
                text(&series.title),
                text(&series.description),
            ],
        )?;
        let r = self.exec(s).await?;
        Self::last_row_id("create_series", &r).map(SeriesId)
    }

    async fn update_series(&self, series: &Series, now: i64) -> Result<()> {
        self.rename_taxon(Taxon::Series, series.id.0, &series.slug, now, None, || {
            self.series_write(series)
        })
        .await
        .map(drop)
    }

    #[cfg(any(test, feature = "contract-tests"))]
    async fn update_series_stale(&self, series: &Series, now: i64, read_old: &str) -> Result<u32> {
        self.rename_taxon(
            Taxon::Series,
            series.id.0,
            &series.slug,
            now,
            Some(read_old),
            || self.series_write(series),
        )
        .await
    }

    // 1 query, on `posts_series`.
    async fn series_usage(&self, id: SeriesId) -> Result<i64> {
        let s = self.stmt(
            "series_usage",
            "SELECT (SELECT COUNT(*) FROM posts INDEXED BY posts_series \
             WHERE series_id = ?1 AND kind = 'post' AND status <> 'trashed') \
             FROM series WHERE id = ?1",
            &[bound(id.0)],
        )?;
        match self.row(s).await? {
            Some(mut r) => r.int(),
            None => Err(not_found("series", id.0)),
        }
    }

    async fn merge_series(&self, from: SeriesId, into: SeriesId, now: i64) -> Result<()> {
        self.merge_taxon(Taxon::Series, from.0, into.0, now, || {
            let (f, i) = (bound(from.0), bound(into.0));
            Ok(vec![
                // Reading order of `from` (as the reader sorts it, empty values first), after
                // `into`'s last position. Both derived tables are computed before any row moves.
                self.stmt(
                    "merge_series_posts",
                    "UPDATE posts SET series_id = ?2, series_position = t.m + r.n, \
                     version = version + 1 \
                     FROM (SELECT id, ROW_NUMBER() OVER \
                             (ORDER BY series_position, published_at, id) AS n \
                           FROM posts WHERE series_id = ?1) r, \
                          (SELECT COALESCE(MAX(series_position), 0) AS m \
                           FROM posts WHERE series_id = ?2) t \
                     WHERE posts.id = r.id",
                    &[f.clone(), i],
                )?,
                self.stmt(
                    "merge_series_delete",
                    "DELETE FROM series WHERE id = ?",
                    &[f],
                )?,
            ])
        })
        .await
    }

    // 1 query.
    async fn find_series(&self, slug: &str) -> Result<Option<Series>> {
        let s = self.stmt(
            "find_series",
            &format!("SELECT {SERIES_COLS} FROM series WHERE slug = ?"),
            &[text(slug)],
        )?;
        self.row(s)
            .await?
            .map(|mut r| read_series(&mut r))
            .transpose()
    }

    // 1 query.
    async fn list_series(&self) -> Result<Vec<Series>> {
        let s = self.stmt(
            "list_series",
            &format!("SELECT {SERIES_COLS} FROM series ORDER BY title, id"),
            &[],
        )?;
        self.rows(s).await?.iter_mut().map(read_series).collect()
    }

    // 1 query.
    async fn get_series(&self, id: SeriesId) -> Result<Series> {
        let s = self.stmt(
            "get_series",
            &format!("SELECT {SERIES_COLS} FROM series WHERE id = ?"),
            &[bound(id.0)],
        )?;
        match self.row(s).await? {
            Some(mut r) => read_series(&mut r),
            None => Err(not_found("series", id.0)),
        }
    }

    // 1 query: one row past the page tells whether more follow.
    async fn series_page(&self, after: Option<&str>, limit_n: u32) -> Result<(Vec<Series>, bool)> {
        let n = limit_n.min(MAX_PAGE);
        let s = self.stmt(
            "series_page",
            &reader_sql::taxonomy_page("series", SERIES_COLS),
            &[text(after.unwrap_or_default()), JsValue::from(n + 1)],
        )?;
        let mut rows: Vec<Series> = self
            .rows(s)
            .await?
            .iter_mut()
            .map(read_series)
            .collect::<Result<_>>()?;
        let more = rows.len() > n as usize;
        rows.truncate(n as usize);
        Ok((rows, more))
    }

    async fn series_page_counted(
        &self,
        after: Option<&str>,
        limit_n: u32,
    ) -> Result<(Vec<(Series, i64)>, bool)> {
        let n = limit_n.min(MAX_PAGE);
        let s = self.stmt(
            "series_page_counted",
            &reader_sql::taxonomy_page("series", &reader_sql::series_cols_counted(SERIES_COLS)),
            &[text(after.unwrap_or_default()), JsValue::from(n + 1)],
        )?;
        self.counted_series(s, n).await
    }

    async fn series_by_posts(
        &self,
        offset: u32,
        limit_n: u32,
    ) -> Result<(Vec<(Series, i64)>, bool)> {
        let n = limit_n.min(MAX_PAGE);
        let s = self.stmt(
            "series_by_posts",
            &reader_sql::series_by_posts(SERIES_COLS),
            &[JsValue::from(n + 1), JsValue::from(offset)],
        )?;
        self.counted_series(s, n).await
    }

    async fn delete_series(&self, id: SeriesId) -> Result<()> {
        // Clear positions and bump post versions while posts still point at it; the FK then
        // sets series_id NULL. The position means nothing without the series, and the version
        // bump makes an editor holding the old post reload.
        let clear = self.stmt(
            "delete_series_positions",
            "UPDATE posts SET series_position = NULL, version = version + 1 WHERE series_id = ?",
            &[bound(id.0)],
        )?;
        let del = self.stmt(
            "delete_series",
            "DELETE FROM series WHERE id = ?",
            &[bound(id.0)],
        )?;
        let results = self.batch("delete_series", vec![clear, del]).await?;
        if Self::changes("delete_series", &results[1])? == 0 {
            return Err(not_found("series", id.0));
        }
        Ok(())
    }
}
