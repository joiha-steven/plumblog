//! Helpers of the reader reads: the `D1Store` methods that run a prepared statement and shape
//! its rows.

use plumblog_model::zone::Zone;
use plumblog_model::{PostId, Result, UserId};
use plumblog_store::{
    ReaderAuthor, ReaderNeighbours, ReaderPost, ReaderRelated, ReaderSeries, ReaderSitemapRow,
    ReaderTaxonPage, ReaderYearCount, year_bounds_in,
};

use worker::wasm_bindgen::JsValue;

use super::super::posts::read_post;
use super::super::{D1Store, Row, Stmt, bound, int, storage, text};
use super::{read_cover, read_link, read_tags};

impl D1Store {
    /// Reads the `older`/`newer` rows of [`sql::neighbours`] or [`sql::neighbours_reps`].
    pub(super) async fn read_neighbours(&self, s: Stmt) -> Result<ReaderNeighbours> {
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
    pub(super) async fn year_counts(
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
    pub(super) async fn year_counts_in(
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

    pub(super) async fn read_related(&self, s: Stmt) -> Result<Vec<ReaderRelated>> {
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
    pub(super) async fn read_full(
        &self,
        name: &'static str,
        s: Stmt,
    ) -> Result<Option<ReaderPost>> {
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
    pub(super) async fn sitemap_rows(&self, s: Stmt, n: u32) -> Result<Vec<ReaderSitemapRow>> {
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

    pub(super) async fn taxon_pages_reps(
        &self,
        name: &'static str,
        sql: String,
        main: &str,
    ) -> Result<Vec<ReaderTaxonPage>> {
        self.taxon_pages(name, sql, &[main.to_owned(), main.to_owned()])
            .await
    }

    pub(super) async fn taxon_pages(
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

    pub(super) async fn taxon_langs(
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
