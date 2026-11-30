use plumblog_model::sort_key::tag_sort_key;
use plumblog_model::{Result, SeriesId, TagId};
use plumblog_store::{
    MAX_PAGE, NewSeries, Series, TAG_COUNT_CAP, TOP_TAGS, Tag, TagCursor, TagUse, TaxonomyStore,
};
use worker::wasm_bindgen::JsValue;

use super::{D1Store, Row, bound, bump_if, not_found, reader_sql, storage, text};

const TAG_COLS: &str = "id, slug, name";
const SERIES_COLS: &str = "id, slug, title, description";

/// True when a published post has the tag `?`.
const TAG_IS_PUBLISHED: &str = "EXISTS (SELECT 1 FROM post_tags pt JOIN posts p ON p.id = pt.post_id \
     WHERE pt.tag_id = ? AND p.status = 'published')";
/// True when a published post is in the series `?`.
const SERIES_IS_PUBLISHED: &str =
    "EXISTS (SELECT 1 FROM posts WHERE series_id = ? AND status = 'published')";

fn read_tag(r: &mut Row) -> Result<Tag> {
    Ok(Tag {
        id: TagId(r.int()?),
        slug: r.text()?,
        name: r.text()?,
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

    async fn update_tag(&self, tag: &Tag) -> Result<()> {
        let up = self.stmt(
            "update_tag",
            "UPDATE tags SET slug = ?, name = ?, sort_key = ? WHERE id = ?",
            &[
                text(&tag.slug),
                text(&tag.name),
                text(&tag_sort_key(&tag.name)),
                bound(tag.id.0),
            ],
        )?;
        // A missing tag has no post links, so this bump is a no-op then.
        let bump = bump_if(self, TAG_IS_PUBLISHED, &[bound(tag.id.0)])?;
        let results = self.batch("update_tag", vec![up, bump]).await?;
        if Self::changes("update_tag", &results[0])? == 0 {
            return Err(not_found("tag", tag.id.0));
        }
        Ok(())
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
        // Bump the site and post versions while the links still exist; the FK cascade then
        // removes them. The post version makes an editor holding the old post reload.
        let bump = bump_if(self, TAG_IS_PUBLISHED, &[bound(id.0)])?;
        let posts = self.stmt(
            "delete_tag_post_versions",
            "UPDATE posts SET version = version + 1 \
             WHERE id IN (SELECT post_id FROM post_tags WHERE tag_id = ?)",
            &[bound(id.0)],
        )?;
        let del = self.stmt(
            "delete_tag",
            "DELETE FROM tags WHERE id = ?",
            &[bound(id.0)],
        )?;
        let results = self.batch("delete_tag", vec![bump, posts, del]).await?;
        if Self::changes("delete_tag", &results[2])? == 0 {
            return Err(not_found("tag", id.0));
        }
        Ok(())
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

    async fn update_series(&self, series: &Series) -> Result<()> {
        let up = self.stmt(
            "update_series",
            "UPDATE series SET slug = ?, title = ?, description = ? WHERE id = ?",
            &[
                text(&series.slug),
                text(&series.title),
                text(&series.description),
                bound(series.id.0),
            ],
        )?;
        let bump = bump_if(self, SERIES_IS_PUBLISHED, &[bound(series.id.0)])?;
        let results = self.batch("update_series", vec![up, bump]).await?;
        if Self::changes("update_series", &results[0])? == 0 {
            return Err(not_found("series", series.id.0));
        }
        Ok(())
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

    async fn delete_series(&self, id: SeriesId) -> Result<()> {
        // Bump, clear positions and bump post versions while posts still point at it; the
        // FK then sets series_id NULL. The position means nothing without the series, and
        // the version bump makes an editor holding the old post reload.
        let bump = bump_if(self, SERIES_IS_PUBLISHED, &[bound(id.0)])?;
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
        let results = self.batch("delete_series", vec![bump, clear, del]).await?;
        if Self::changes("delete_series", &results[2])? == 0 {
            return Err(not_found("series", id.0));
        }
        Ok(())
    }
}
