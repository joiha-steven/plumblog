use plumblog_model::sort_key::tag_sort_key;
use plumblog_model::{Result, SeriesId, TagId};

use super::{MemoryStore, State, conflict, invalid, next_seq, not_found};
use crate::{
    NewSeries, PostKind, PostStatus, Series, TAG_COUNT_CAP, TOP_TAG_CANDIDATES, TOP_TAG_WINDOW,
    TOP_TAGS, Tag, TagCursor, TagUse, TaxonomyStore,
};

/// Counted by the sidebar's `top_tags` and by the usage counts: kind `post`, not trashed.
fn listed(p: &crate::Post) -> bool {
    p.kind == PostKind::Post && p.status != PostStatus::Trashed
}

/// Has a page in its language: published, kind `post` (the reader's `LISTED`).
fn on_page(p: &crate::Post) -> bool {
    p.kind == PostKind::Post && p.status == PostStatus::Published
}

/// What the counter tables hold: published posts of kind `post`, summed over languages.
fn tag_posts(s: &State, id: TagId) -> i64 {
    let n = s
        .posts
        .values()
        .filter(|p| on_page(p) && p.tag_ids.contains(&id))
        .count();
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn series_posts(s: &State, id: SeriesId) -> i64 {
    let n = s
        .posts
        .values()
        .filter(|p| on_page(p) && p.series_id == Some(id))
        .count();
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// `into` named by a merge: it must be another existing row.
fn bad_into(why: &str) -> plumblog_model::Error {
    invalid(format!("into: {why}")).at("into")
}

impl State {
    fn tag_langs(&self, id: TagId) -> Vec<String> {
        self.posts
            .values()
            .filter(|p| on_page(p) && p.tag_ids.contains(&id))
            .map(|p| p.lang.clone())
            .collect()
    }

    fn series_langs(&self, id: SeriesId) -> Vec<String> {
        self.posts
            .values()
            .filter(|p| on_page(p) && p.series_id == Some(id))
            .map(|p| p.lang.clone())
            .collect()
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "in-memory stand-in for async D1 storage"
)]
impl TaxonomyStore for MemoryStore {
    async fn ensure_tag(&self, slug: &str, name: &str) -> Result<TagId> {
        self.write(|s| {
            if let Some(t) = s.tags.values().find(|t| t.slug == slug) {
                return Ok(t.id);
            }
            let id = TagId(next_seq(&mut s.seq.tags));
            s.tag_keys.insert(id, tag_sort_key(name));
            s.tags.insert(
                id,
                Tag {
                    id,
                    slug: slug.to_owned(),
                    name: name.to_owned(),
                    section_order: None,
                },
            );
            Ok(id)
        })
    }

    async fn update_tag(&self, tag: &Tag, now: i64) -> Result<()> {
        self.write(|s| {
            let Some(old) = s.tags.get(&tag.id).map(|t| t.slug.clone()) else {
                return Err(not_found("tag", tag.id.0));
            };
            if s.tags
                .values()
                .any(|t| t.id != tag.id && t.slug == tag.slug)
            {
                return Err(conflict(format!("tag slug {:?} is taken", tag.slug)));
            }
            let langs = s.tag_langs(tag.id);
            s.redirect_taxon("tag", langs, &old, &tag.slug, now);
            // A rename never changes the section flag or order.
            let section_order = s.tags.get(&tag.id).and_then(|t| t.section_order);
            s.tags.insert(
                tag.id,
                Tag {
                    section_order,
                    ..tag.clone()
                },
            );
            s.tag_keys.insert(tag.id, tag_sort_key(&tag.name));
            if section_order.is_some()
                || s.posts
                    .values()
                    .any(|p| p.status == PostStatus::Published && p.tag_ids.contains(&tag.id))
            {
                s.bump();
            }
            Ok(())
        })
    }

    // The memory store writes in one step, so a stale read cannot happen; this counts the
    // attempt D1's guard would have cost, so both stores answer alike.
    #[cfg(any(test, feature = "test-seed"))]
    async fn update_tag_stale(&self, tag: &Tag, now: i64, read_old: &str) -> Result<u32> {
        let current = self.read(|s| s.tags.get(&tag.id).map(|t| t.slug.clone()));
        let attempts = if current.as_deref().is_some_and(|c| c != read_old) {
            2
        } else {
            1
        };
        self.update_tag(tag, now).await?;
        Ok(attempts)
    }

    async fn tag_usage(&self, id: TagId) -> Result<i64> {
        self.read(|s| {
            s.tags.get(&id)?;
            let n = s
                .posts
                .values()
                .filter(|p| listed(p) && p.tag_ids.contains(&id))
                .count();
            Some(i64::try_from(n).unwrap_or(i64::MAX))
        })
        .ok_or_else(|| not_found("tag", id.0))
    }

    async fn merge_tags(&self, from: TagId, into: TagId, now: i64) -> Result<()> {
        self.write(|s| {
            let src = s
                .tags
                .get(&from)
                .ok_or_else(|| not_found("tag", from.0))?
                .slug
                .clone();
            if from == into {
                return Err(bad_into("the tag itself"));
            }
            let dst = s
                .tags
                .get(&into)
                .ok_or_else(|| bad_into("no such tag"))?
                .slug
                .clone();
            let langs = s.tag_langs(from);
            s.redirect_taxon("tag", langs, &src, &dst, now);
            let mut published = false;
            for p in s.posts.values_mut().filter(|p| p.tag_ids.contains(&from)) {
                // `into` takes `from`'s place, unless the post already has it.
                let had = p.tag_ids.contains(&into);
                p.tag_ids.retain(|t| *t != from || !had);
                p.tag_ids
                    .iter_mut()
                    .filter(|t| **t == from)
                    .for_each(|t| *t = into);
                p.version += 1;
                published |= p.status == PostStatus::Published;
            }
            // The merged tag keeps the section flag if either was a section: `into` takes
            // `from`'s place unless it is one already.
            let from_order = s.tags.remove(&from).and_then(|t| t.section_order);
            let was_section = from_order.is_some();
            if let Some(t) = s.tags.get_mut(&into).filter(|t| t.section_order.is_none()) {
                t.section_order = from_order;
            }
            s.tag_keys.remove(&from);
            if published || was_section {
                s.bump();
            }
            Ok(())
        })
    }

    async fn find_tag(&self, slug: &str) -> Result<Option<Tag>> {
        Ok(self.read(|s| s.tags.values().find(|t| t.slug == slug).cloned()))
    }

    async fn list_tags(&self) -> Result<Vec<Tag>> {
        Ok(self.read(|s| {
            let mut all: Vec<Tag> = s.tags.values().cloned().collect();
            all.sort_by(|a, b| (&a.name, a.id).cmp(&(&b.name, b.id)));
            all
        }))
    }

    async fn get_tag(&self, id: TagId) -> Result<Tag> {
        self.read(|s| s.tags.get(&id).cloned())
            .ok_or_else(|| not_found("tag", id.0))
    }

    async fn tags_by_ids(&self, ids: &[TagId]) -> Result<Vec<Tag>> {
        Ok(self.read(|s| {
            // As SQL's `IN`: each tag once, however often it is asked for.
            let mut ids: Vec<TagId> = ids.iter().take(crate::TAGS_BY_IDS_MAX).copied().collect();
            ids.sort_by_key(|i| i.0);
            ids.dedup();
            ids.iter()
                .filter_map(|id| s.tags.get(id).cloned())
                .collect()
        }))
    }

    // Mirrors the D1 statement step by step, so both stores pick the same tags.
    async fn top_tags(&self) -> Result<(Vec<TagUse>, bool)> {
        Ok(self.read(|s| {
            // The newest links: posts by id descending, each post's tags by id descending (the
            // primary key, not the post's order); only posts of kind post outside the trash count.
            let window: Vec<TagId> = s
                .posts
                .values()
                .rev()
                .flat_map(|p| {
                    let mut ids = p.tag_ids.clone();
                    ids.sort_unstable_by(|a, b| b.cmp(a));
                    ids.into_iter().map(move |t| (p, t))
                })
                .take(TOP_TAG_WINDOW)
                .filter(|(p, _)| listed(p))
                .map(|(_, t)| t)
                .collect();
            let mut hits: Vec<(TagId, usize)> = Vec::new();
            for t in window {
                match hits.iter_mut().find(|(id, _)| *id == t) {
                    Some((_, n)) => *n += 1,
                    None => hits.push((t, 1)),
                }
            }
            hits.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            hits.truncate(TOP_TAG_CANDIDATES);
            let cap = usize::try_from(TAG_COUNT_CAP).unwrap_or(0) + 1;
            let mut used: Vec<TagUse> = hits
                .iter()
                .filter_map(|(id, _)| {
                    let tag = s.tags.get(id)?.clone();
                    // The tag's newest links, as `post_tags_tag` read backwards.
                    let links: Vec<_> = s
                        .posts
                        .values()
                        .rev()
                        .filter(|p| p.tag_ids.contains(id))
                        .take(cap)
                        .collect();
                    let posts = links.iter().filter(|p| listed(p)).count();
                    let posts = i64::try_from(posts).unwrap_or(i64::MAX).min(TAG_COUNT_CAP);
                    Some(TagUse {
                        tag,
                        posts,
                        capped: links.len() == cap,
                    })
                })
                .filter(|u| u.posts > 0)
                .collect();
            used.sort_by(|a, b| {
                b.posts
                    .cmp(&a.posts)
                    .then_with(|| a.tag.name.cmp(&b.tag.name))
                    .then(a.tag.id.cmp(&b.tag.id))
            });
            used.truncate(TOP_TAGS);
            let more = s.tags.len() > used.len();
            (used, more)
        }))
    }

    async fn tags_page(
        &self,
        after: Option<&TagCursor>,
        limit: u32,
    ) -> Result<(Vec<Tag>, Option<TagCursor>)> {
        Ok(self.read(|s| {
            let key = |t: &Tag| s.tag_keys.get(&t.id).cloned().unwrap_or_default();
            let mut all: Vec<(String, Tag)> = s
                .tags
                .values()
                .map(|t| (key(t), t.clone()))
                .filter(|(k, t)| {
                    after.is_none_or(|a| (k.as_str(), t.id) > (a.sort_key.as_str(), a.id))
                })
                .collect();
            all.sort_by(|a, b| (&a.0, a.1.id).cmp(&(&b.0, b.1.id)));
            let n = crate::page_len(limit);
            let more = all.len() > n;
            all.truncate(n);
            let next = all.last().filter(|_| more).map(|(k, t)| TagCursor {
                sort_key: k.clone(),
                id: t.id,
            });
            (all.into_iter().map(|(_, t)| t).collect(), next)
        }))
    }

    async fn tags_page_counted(
        &self,
        after: Option<&TagCursor>,
        limit: u32,
    ) -> Result<(Vec<(Tag, i64)>, Option<TagCursor>)> {
        let (tags, next) = self.tags_page(after, limit).await?;
        let counted = self.read(|s| {
            tags.into_iter()
                .map(|t| {
                    let n = tag_posts(s, t.id);
                    (t, n)
                })
                .collect()
        });
        Ok((counted, next))
    }

    async fn tags_by_posts(&self, offset: u32, limit: u32) -> Result<(Vec<(Tag, i64)>, bool)> {
        Ok(self.read(|s| {
            let mut all: Vec<(i64, String, Tag)> = s
                .tags
                .values()
                .map(|t| {
                    let key = s.tag_keys.get(&t.id).cloned().unwrap_or_default();
                    (tag_posts(s, t.id), key, t.clone())
                })
                .collect();
            all.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| a.1.cmp(&b.1))
                    .then(a.2.id.cmp(&b.2.id))
            });
            let n = crate::page_len(limit);
            let rest = all.into_iter().skip(offset as usize);
            let mut rows: Vec<(Tag, i64)> = rest.take(n + 1).map(|(c, _, t)| (t, c)).collect();
            let more = rows.len() > n;
            rows.truncate(n);
            (rows, more)
        }))
    }

    #[cfg(any(test, feature = "test-seed"))]
    async fn put_tag_sort_key_raw(&self, id: TagId, sort_key: &str) -> Result<()> {
        self.write(|s| {
            if !s.tags.contains_key(&id) {
                return Err(not_found("tag", id.0));
            }
            s.tag_keys.insert(id, sort_key.to_owned());
            Ok(())
        })
    }

    async fn delete_tag(&self, id: TagId) -> Result<()> {
        self.write(|s| {
            let gone = s.tags.remove(&id).ok_or_else(|| not_found("tag", id.0))?;
            s.tag_keys.remove(&id);
            let mut published = gone.section_order.is_some();
            // post_tags.tag_id is ON DELETE CASCADE.
            for p in s.posts.values_mut().filter(|p| p.tag_ids.contains(&id)) {
                p.tag_ids.retain(|t| *t != id);
                p.version += 1;
                published |= p.status == PostStatus::Published;
            }
            if published {
                s.bump();
            }
            Ok(())
        })
    }

    async fn list_sections(&self) -> Result<Vec<Tag>> {
        Ok(self.read(State::sections))
    }

    async fn set_tag_section(&self, id: TagId, on: bool) -> Result<()> {
        self.write(|s| s.set_tag_section(id, on))
    }

    async fn set_sections(&self, ids: &[TagId]) -> Result<()> {
        crate::check_section_ids(ids)?;
        self.write(|s| s.set_sections(ids))
    }

    async fn create_series(&self, series: NewSeries) -> Result<SeriesId> {
        self.write(|s| {
            if s.series.values().any(|x| x.slug == series.slug) {
                return Err(conflict(format!("series slug {:?} is taken", series.slug)));
            }
            let id = SeriesId(next_seq(&mut s.seq.series));
            s.series.insert(
                id,
                Series {
                    id,
                    slug: series.slug,
                    title: series.title,
                    description: series.description,
                },
            );
            Ok(id)
        })
    }

    async fn update_series(&self, series: &Series, now: i64) -> Result<()> {
        self.write(|s| {
            let Some(old) = s.series.get(&series.id).map(|x| x.slug.clone()) else {
                return Err(not_found("series", series.id.0));
            };
            if s.series
                .values()
                .any(|x| x.id != series.id && x.slug == series.slug)
            {
                return Err(conflict(format!("series slug {:?} is taken", series.slug)));
            }
            let langs = s.series_langs(series.id);
            s.redirect_taxon("series", langs, &old, &series.slug, now);
            s.series.insert(series.id, series.clone());
            if s.posts
                .values()
                .any(|p| p.status == PostStatus::Published && p.series_id == Some(series.id))
            {
                s.bump();
            }
            Ok(())
        })
    }

    #[cfg(any(test, feature = "test-seed"))]
    async fn update_series_stale(&self, series: &Series, now: i64, read_old: &str) -> Result<u32> {
        let current = self.read(|s| s.series.get(&series.id).map(|x| x.slug.clone()));
        let attempts = if current.as_deref().is_some_and(|c| c != read_old) {
            2
        } else {
            1
        };
        self.update_series(series, now).await?;
        Ok(attempts)
    }

    async fn series_usage(&self, id: SeriesId) -> Result<i64> {
        self.read(|s| {
            s.series.get(&id)?;
            let n = s
                .posts
                .values()
                .filter(|p| listed(p) && p.series_id == Some(id))
                .count();
            Some(i64::try_from(n).unwrap_or(i64::MAX))
        })
        .ok_or_else(|| not_found("series", id.0))
    }

    async fn merge_series(&self, from: SeriesId, into: SeriesId, now: i64) -> Result<()> {
        self.write(|s| {
            let src = s
                .series
                .get(&from)
                .ok_or_else(|| not_found("series", from.0))?
                .slug
                .clone();
            if from == into {
                return Err(bad_into("the series itself"));
            }
            let dst = s
                .series
                .get(&into)
                .ok_or_else(|| bad_into("no such series"))?
                .slug
                .clone();
            let langs = s.series_langs(from);
            s.redirect_taxon("series", langs, &src, &dst, now);
            let last = s
                .posts
                .values()
                .filter(|p| p.series_id == Some(into))
                .filter_map(|p| p.series_position)
                .max()
                .unwrap_or(0);
            // Reading order, as the reader and D1's ROW_NUMBER sort it (empty values first).
            let mut moved: Vec<_> = s
                .posts
                .values()
                .filter(|p| p.series_id == Some(from))
                .map(|p| (p.series_position, p.published_at, p.id))
                .collect();
            moved.sort_unstable();
            let mut published = false;
            for (pos, (_, _, id)) in (last + 1..).zip(moved) {
                if let Some(p) = s.posts.get_mut(&id) {
                    p.series_id = Some(into);
                    p.series_position = Some(pos);
                    p.version += 1;
                    published |= p.status == PostStatus::Published;
                }
            }
            s.series.remove(&from);
            if published {
                s.bump();
            }
            Ok(())
        })
    }

    async fn find_series(&self, slug: &str) -> Result<Option<Series>> {
        Ok(self.read(|s| s.series.values().find(|x| x.slug == slug).cloned()))
    }

    async fn list_series(&self) -> Result<Vec<Series>> {
        Ok(self.read(|s| {
            let mut all: Vec<Series> = s.series.values().cloned().collect();
            all.sort_by(|a, b| (&a.title, a.id).cmp(&(&b.title, b.id)));
            all
        }))
    }

    async fn get_series(&self, id: SeriesId) -> Result<Series> {
        self.read(|s| s.series.get(&id).cloned())
            .ok_or_else(|| not_found("series", id.0))
    }

    async fn series_page(&self, after: Option<&str>, limit: u32) -> Result<(Vec<Series>, bool)> {
        Ok(self.read(|s| {
            let mut all: Vec<Series> = s
                .series
                .values()
                .filter(|x| after.is_none_or(|a| x.slug.as_str() > a))
                .cloned()
                .collect();
            all.sort_by(|a, b| a.slug.cmp(&b.slug));
            let n = crate::page_len(limit);
            let more = all.len() > n;
            all.truncate(n);
            (all, more)
        }))
    }

    async fn series_page_counted(
        &self,
        after: Option<&str>,
        limit: u32,
    ) -> Result<(Vec<(Series, i64)>, bool)> {
        let (rows, more) = self.series_page(after, limit).await?;
        let counted = self.read(|s| {
            rows.into_iter()
                .map(|x| {
                    let n = series_posts(s, x.id);
                    (x, n)
                })
                .collect()
        });
        Ok((counted, more))
    }

    async fn series_by_posts(&self, offset: u32, limit: u32) -> Result<(Vec<(Series, i64)>, bool)> {
        Ok(self.read(|s| {
            let mut all: Vec<(i64, Series)> = s
                .series
                .values()
                .map(|x| (series_posts(s, x.id), x.clone()))
                .collect();
            all.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.slug.cmp(&b.1.slug)));
            let n = crate::page_len(limit);
            let mut rows: Vec<(Series, i64)> = all
                .into_iter()
                .skip(offset as usize)
                .take(n + 1)
                .map(|(c, x)| (x, c))
                .collect();
            let more = rows.len() > n;
            rows.truncate(n);
            (rows, more)
        }))
    }

    async fn delete_series(&self, id: SeriesId) -> Result<()> {
        self.write(|s| {
            s.series
                .remove(&id)
                .ok_or_else(|| not_found("series", id.0))?;
            let mut published = false;
            // series_id is ON DELETE SET NULL; the position means nothing without it.
            for p in s.posts.values_mut().filter(|p| p.series_id == Some(id)) {
                p.series_id = None;
                p.series_position = None;
                p.version += 1;
                published |= p.status == PostStatus::Published;
            }
            if published {
                s.bump();
            }
            Ok(())
        })
    }
}
