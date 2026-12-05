use std::cmp::Reverse;

use plumblog_model::{PostId, Result, RevisionId, UserId};

use super::post_save::{post_path, stale_version};
use super::{MemoryStore, invalid, not_found, post_not_found};
use crate::{
    GroupLang, Post, PostCounts, PostKind, PostQuery, PostStatus, PostStore, PostSummary, Revision,
    SavePost, Saved,
};

#[expect(
    clippy::unused_async_trait_impl,
    reason = "in-memory stand-in for async D1 storage"
)]
impl PostStore for MemoryStore {
    async fn save_post_outcome(&self, post: SavePost) -> Result<Saved> {
        self.write(|s| s.save_post(post))
    }

    async fn get_post(&self, id: PostId) -> Result<Post> {
        self.read(|s| s.posts.get(&id).cloned())
            .ok_or_else(|| post_not_found(id))
    }

    async fn get_post_with_tag_names(&self, id: PostId) -> Result<(Post, Vec<String>)> {
        self.read(|s| {
            let post = s.posts.get(&id)?.clone();
            let names = post
                .tag_ids
                .iter()
                .filter_map(|t| s.tags.get(t).map(|t| t.name.clone()))
                .collect();
            Some((post, names))
        })
        .ok_or_else(|| post_not_found(id))
    }

    async fn decide_excerpt_auto(&self, id: PostId, version: i64, auto: bool) -> Result<bool> {
        self.write(|s| {
            Ok(match s.posts.get_mut(&id) {
                Some(p) if p.version == version && p.excerpt_auto.is_none() => {
                    p.excerpt_auto = Some(auto);
                    true
                }
                _ => false,
            })
        })
    }

    async fn find_client_post(&self, author: UserId, client_id: &str) -> Result<Option<PostId>> {
        Ok(self.read(|s| s.client_post(author, client_id)))
    }

    async fn find_post(&self, lang: &str, slug: &str) -> Result<Option<Post>> {
        Ok(self.read(|s| {
            s.posts
                .values()
                .find(|p| p.lang == lang && p.slug == slug)
                .cloned()
        }))
    }

    async fn list_translations(&self, group: PostId) -> Result<Vec<PostSummary>> {
        Ok(self.read(|s| {
            let mut rows: Vec<PostSummary> = s
                .posts
                .values()
                .filter(|p| p.translation_group == group)
                .map(PostSummary::from)
                .collect();
            rows.sort_by(|a, b| (&a.lang, a.id).cmp(&(&b.lang, b.id)));
            rows
        }))
    }

    async fn list_posts(&self, query: &PostQuery) -> Result<Vec<PostSummary>> {
        self.read(|s| s.list_posts(query))
    }

    async fn list_group_langs(&self, groups: &[PostId]) -> Result<Vec<GroupLang>> {
        Ok(self.read(|s| {
            let mut rows: Vec<GroupLang> = s
                .posts
                .values()
                .filter(|p| groups.contains(&p.translation_group))
                .map(|p| GroupLang {
                    group: p.translation_group,
                    id: p.id,
                    lang: p.lang.clone(),
                    status: p.status,
                })
                .collect();
            rows.sort_by(|a, b| (a.group, &a.lang).cmp(&(b.group, &b.lang)));
            rows
        }))
    }

    async fn count_posts_by_status(
        &self,
        kind: Option<PostKind>,
        lang: Option<&str>,
        groups: bool,
    ) -> Result<PostCounts> {
        self.read(|s| {
            let mut counts = PostCounts::default();
            for p in s.posts.values() {
                if kind.is_none_or(|k| p.kind == k) && lang.is_none_or(|l| p.lang == l) {
                    // A group counts once per live status: at its version of the smallest id
                    // in that status (the list shows it there).
                    let later = groups
                        && p.status != PostStatus::Trashed
                        && s.posts.values().any(|x| {
                            x.translation_group == p.translation_group
                                && x.id < p.id
                                && x.status == p.status
                                && kind.is_none_or(|k| x.kind == k)
                                && lang.is_none_or(|l| x.lang == l)
                        });
                    if !later {
                        counts.add(p.status, 1);
                    }
                }
            }
            for n in [
                &mut counts.draft,
                &mut counts.scheduled,
                &mut counts.published,
                &mut counts.trashed,
            ] {
                *n = (*n).min(crate::COUNT_CAP);
            }
            Ok(counts)
        })
    }

    async fn set_word_goal(
        &self,
        id: PostId,
        expected_version: i64,
        goal: Option<i64>,
    ) -> Result<()> {
        self.write(|s| {
            let p = s.posts.get_mut(&id).ok_or_else(|| post_not_found(id))?;
            if p.status == PostStatus::Trashed {
                return Err(invalid(format!(
                    "post {} is trashed; restore it first",
                    id.0
                )));
            }
            if p.version != expected_version {
                return Err(stale_version(id, p.version, Some(expected_version)));
            }
            p.word_goal = goal;
            p.version += 1;
            Ok(())
        })
    }

    async fn trash_post(&self, id: PostId, now: i64) -> Result<()> {
        self.write(|s| {
            let p = s.posts.get_mut(&id).ok_or_else(|| post_not_found(id))?;
            if p.status == PostStatus::Trashed {
                return Err(invalid(format!("post {} is already trashed", id.0)));
            }
            let was_published = p.status == PostStatus::Published;
            p.trashed_from = Some(p.status);
            p.status = PostStatus::Trashed;
            p.updated_at = now;
            p.version += 1;
            if was_published {
                s.bump();
            }
            Ok(())
        })
    }

    async fn restore_post(&self, id: PostId, now: i64) -> Result<()> {
        self.write(|s| {
            let p = s.posts.get_mut(&id).ok_or_else(|| post_not_found(id))?;
            let Some(to) = p.trashed_from.filter(|_| p.status == PostStatus::Trashed) else {
                return Err(invalid(format!("post {} is not trashed", id.0)));
            };
            p.status = to;
            p.trashed_from = None;
            p.updated_at = now;
            p.version += 1;
            if to == PostStatus::Published {
                // Live again: its path wins over a redirect away from it (see save_post).
                let path = post_path(&p.lang, &p.slug);
                s.take_path(&path);
                s.bump();
            }
            Ok(())
        })
    }

    async fn delete_post(&self, id: PostId) -> Result<()> {
        self.write(|s| {
            let p = s.posts.get(&id).ok_or_else(|| post_not_found(id))?;
            if p.status != PostStatus::Trashed {
                return Err(invalid(format!(
                    "post {} must be trashed before it is deleted",
                    id.0
                )));
            }
            // Rows that pointed at the deleted post's path (either spelling) have no page to
            // reach; while it only sat in the trash they stayed, for a restore.
            let path = post_path(&p.lang, &p.slug);
            let lang = s.default_lang();
            let other = crate::other_spelling(&lang, &path);
            s.redirects
                .retain(|_, r| r.to_path != path && r.to_path != other);
            s.posts.remove(&id);
            s.fts.remove(&id);
            s.client_ids.remove(&id);
            // ON DELETE CASCADE: post_tags (inside the post), post_media, revisions, comments.
            s.post_media.retain(|(p, _)| *p != id);
            s.revisions.retain(|_, r| r.post_id != id);
            s.comments.retain(|_, c| c.post_id != id);
            Ok(())
        })
    }

    async fn publish_due(&self, now: i64, limit: u32) -> Result<Vec<PostId>> {
        self.write(|s| {
            let mut due: Vec<(i64, PostId)> = s
                .posts
                .values()
                .filter(|p| p.status == PostStatus::Scheduled)
                .filter_map(|p| p.published_at.filter(|t| *t <= now).map(|t| (t, p.id)))
                .collect();
            due.sort_unstable();
            due.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
            let mut ids: Vec<PostId> = due.into_iter().map(|(_, id)| id).collect();
            ids.sort_unstable();
            for id in &ids {
                if let Some(p) = s.posts.get_mut(id) {
                    p.status = PostStatus::Published;
                    p.version += 1;
                }
            }
            // Each newly live path takes over from any redirect away from it (see save_post).
            for id in &ids {
                if let Some(p) = s.posts.get(id) {
                    let path = post_path(&p.lang, &p.slug);
                    s.take_path(&path);
                }
            }
            if !ids.is_empty() {
                s.bump();
            }
            Ok(ids)
        })
    }

    async fn list_revisions(&self, post: PostId) -> Result<Vec<Revision>> {
        Ok(self.read(|s| {
            let mut rows: Vec<Revision> = s
                .revisions
                .values()
                .filter(|r| r.post_id == post)
                .cloned()
                .collect();
            rows.sort_by_key(|r| Reverse((r.created_at, r.id)));
            rows
        }))
    }

    async fn get_revision(&self, id: RevisionId) -> Result<Revision> {
        self.read(|s| s.revisions.get(&id).cloned())
            .ok_or_else(|| not_found("revision", id.0))
    }

    async fn search(&self, lang: &str, query: &str, limit: u32) -> Result<Vec<PostSummary>> {
        Ok(self.read(|s| s.search(lang, query, limit)))
    }

    async fn search_native(&self, lang: &str, query: &str, limit: u32) -> Result<Vec<PostSummary>> {
        Ok(self.read(|s| s.search_native(lang, query, limit)))
    }
}
