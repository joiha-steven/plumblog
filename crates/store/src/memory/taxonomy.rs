use plumblog_model::sort_key::tag_sort_key;
use plumblog_model::{Result, SeriesId, TagId};

use super::{MemoryStore, conflict, next_seq, not_found};
use crate::{
    NewSeries, PostKind, PostStatus, Series, TAG_COUNT_CAP, TOP_TAG_CANDIDATES, TOP_TAG_WINDOW,
    TOP_TAGS, Tag, TagCursor, TagUse, TaxonomyStore,
};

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
                },
            );
            Ok(id)
        })
    }

    async fn update_tag(&self, tag: &Tag) -> Result<()> {
        self.write(|s| {
            if !s.tags.contains_key(&tag.id) {
                return Err(not_found("tag", tag.id.0));
            }
            if s.tags
                .values()
                .any(|t| t.id != tag.id && t.slug == tag.slug)
            {
                return Err(conflict(format!("tag slug {:?} is taken", tag.slug)));
            }
            s.tags.insert(tag.id, tag.clone());
            s.tag_keys.insert(tag.id, tag_sort_key(&tag.name));
            if s.posts
                .values()
                .any(|p| p.status == PostStatus::Published && p.tag_ids.contains(&tag.id))
            {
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

    // Mirrors the D1 statement step by step, so both stores pick the same tags.
    async fn top_tags(&self) -> Result<(Vec<TagUse>, bool)> {
        fn listed(p: &crate::Post) -> bool {
            p.kind == PostKind::Post && p.status != PostStatus::Trashed
        }
        Ok(self.read(|s| {
            // The newest links: posts by id descending, each post's tags descending; only
            // posts of kind post outside the trash count.
            let window: Vec<TagId> = s
                .posts
                .values()
                .rev()
                .flat_map(|p| p.tag_ids.iter().rev().map(move |t| (p, *t)))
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
            s.tags.remove(&id).ok_or_else(|| not_found("tag", id.0))?;
            s.tag_keys.remove(&id);
            let mut published = false;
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

    async fn update_series(&self, series: &Series) -> Result<()> {
        self.write(|s| {
            if !s.series.contains_key(&series.id) {
                return Err(not_found("series", series.id.0));
            }
            if s.series
                .values()
                .any(|x| x.id != series.id && x.slug == series.slug)
            {
                return Err(conflict(format!("series slug {:?} is taken", series.slug)));
            }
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
