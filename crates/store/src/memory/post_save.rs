//! `save_post`: validation first, then every row the save touches.

use plumblog_model::{Error, MediaId, PostId, Result, RevisionId, UserId};

use super::{State, conflict, invalid, next_seq, post_not_found};
use crate::{NewRevision, Post, PostStatus, Revision, SavePost, Saved, search};

/// The `Conflict` of a save from a version that is no longer stored.
pub(crate) fn stale_version(id: PostId, current: i64, expected: Option<i64>) -> Error {
    conflict(format!(
        "post {} is at version {current}, not {}; reload it and edit again",
        id.0,
        expected.unwrap_or_default()
    ))
}

/// Reader URL of a post, encoded as redirects are keyed.
pub(super) fn post_path(lang: &str, slug: &str) -> String {
    format!("/{lang}/{}", plumblog_model::slug::encode_path(slug))
}

/// Checks that need no stored row; D1 makes them before any query.
pub(super) fn check_post_shape(input: &SavePost) -> Result<()> {
    if input.status == PostStatus::Trashed {
        return Err(invalid("save_post cannot trash; use trash_post"));
    }
    if matches!(input.status, PostStatus::Scheduled | PostStatus::Published)
        && input.published_at.is_none()
    {
        return Err(invalid(format!(
            "a {} post needs published_at",
            input.status.as_str()
        )));
    }
    match (input.id, input.expected_version) {
        (None, Some(_)) => Err(invalid("a new post has no version to expect")),
        (Some(id), None) => Err(invalid(format!(
            "updating post {} needs the version it edited",
            id.0
        ))),
        _ => Ok(()),
    }
}

impl State {
    /// The post an insert's `(author_id, client_id)` already made, if any.
    fn replayed(&self, input: &SavePost) -> Option<PostId> {
        let key = input.client_id.as_deref().filter(|_| input.id.is_none())?;
        self.client_post(input.author_id, key)
    }

    /// Like the `(author_id, client_id)` index: the author is the post's current one.
    pub(super) fn client_post(&self, author: UserId, client_id: &str) -> Option<PostId> {
        self.client_ids
            .iter()
            .find(|(id, k)| {
                k.as_str() == client_id && self.posts.get(id).is_some_and(|p| p.author_id == author)
            })
            .map(|(id, _)| *id)
    }

    /// Every FK the `posts`, `post_tags`, `post_media` and `revisions` inserts would hit.
    fn check_post_refs(&self, input: &SavePost) -> Result<()> {
        if !self.user_exists(input.author_id) {
            return Err(invalid(format!(
                "author {} does not exist",
                input.author_id.0
            )));
        }
        if let Some(m) = input.cover_media_id
            && !self.media.contains_key(&m)
        {
            return Err(invalid(format!("cover media {} does not exist", m.0)));
        }
        if let Some(x) = input.series_id
            && !self.series.contains_key(&x)
        {
            return Err(invalid(format!("series {} does not exist", x.0)));
        }
        if let Some(t) = input.tag_ids.iter().find(|t| !self.tags.contains_key(t)) {
            return Err(invalid(format!("tag {} does not exist", t.0)));
        }
        if let Some(m) = input.media_ids.iter().find(|m| !self.media.contains_key(m)) {
            return Err(invalid(format!("media {} does not exist", m.0)));
        }
        if let Some(u) = input.revision.and_then(|r| r.author_id)
            && !self.user_exists(u)
        {
            return Err(invalid(format!("revision author {} does not exist", u.0)));
        }
        Ok(())
    }

    pub(super) fn save_post(&mut self, input: SavePost) -> Result<Saved> {
        check_post_shape(&input)?;
        if let Some(id) = self.replayed(&input) {
            return Ok(Saved { id, wrote: false });
        }
        let old = match input.id {
            Some(id) => {
                let old = self.posts.get(&id).ok_or_else(|| post_not_found(id))?;
                if old.status == PostStatus::Trashed {
                    return Err(invalid(format!(
                        "post {} is trashed; restore it first",
                        id.0
                    )));
                }
                if input.expected_version != Some(old.version) {
                    // The same save again (its answer was lost): nothing to write.
                    if input.matches(old) {
                        return Ok(Saved { id, wrote: false });
                    }
                    return Err(stale_version(id, old.version, input.expected_version));
                }
                Some(old.clone())
            }
            None => None,
        };
        self.check_post_refs(&input)?;
        if old.is_none() {
            self.group_accepts(&input)?;
        }
        // Only reserved once the input is valid; `write` discards it on a later error anyway.
        let id = input
            .id
            .unwrap_or_else(|| PostId(next_seq(&mut self.seq.posts)));
        let group = old
            .as_ref()
            .map(|o| o.translation_group)
            .or(input.translation_group)
            .unwrap_or(id);
        for p in self.posts.values().filter(|p| p.id != id) {
            if p.lang == input.lang && p.slug == input.slug {
                return Err(conflict(format!(
                    "{} is taken by post {}",
                    post_path(&input.lang, &input.slug),
                    p.id.0
                )));
            }
            if p.translation_group == group && p.lang == input.lang {
                return Err(conflict(format!(
                    "translation group {} already has {:?} (post {})",
                    group.0, input.lang, p.id.0
                )));
            }
        }

        let tag_ids = crate::ordered_tag_ids(&input.tag_ids);
        let post = Post {
            id,
            kind: input.kind,
            translation_group: group,
            lang: input.lang,
            slug: input.slug,
            status: input.status,
            trashed_from: None,
            published_at: input.published_at,
            author_id: input.author_id,
            title: input.title,
            markdown: input.markdown,
            html: input.html,
            toc_json: input.toc_json,
            excerpt: input.excerpt,
            excerpt_auto: input.excerpt_auto,
            word_count: input.word_count,
            reading_minutes: input.reading_minutes,
            pinned: input.pinned,
            comments_enabled: input.comments_enabled,
            cover_media_id: input.cover_media_id,
            series_id: input.series_id,
            series_position: input.series_position,
            word_goal: input.word_goal,
            created_at: old.as_ref().map_or(input.now, |o| o.created_at),
            updated_at: input.now,
            version: old.as_ref().map_or(1, |o| o.version + 1),
            tag_ids,
        };
        self.index_and_link(
            &post,
            old.as_ref(),
            &input.search_text,
            input.revision,
            (input.now, &input.media_ids),
        )?;
        self.group_takes_kind(&post, old.as_ref());
        self.posts.insert(id, post);
        if let Some(k) = input.client_id.filter(|_| old.is_none()) {
            self.client_ids.insert(id, k);
        }
        self.post_media.retain(|(p, _)| *p != id);
        self.post_media
            .extend(input.media_ids.into_iter().map(|m| (id, m)));
        Ok(Saved { id, wrote: true })
    }

    /// A new post's group must exist and hold its kind, as D1's insert guard: any member may have
    /// it (a version before #911 could leave a group mixed); a stale one is a retryable conflict.
    fn group_accepts(&self, input: &SavePost) -> Result<()> {
        let Some(g) = input.translation_group else {
            return Ok(());
        };
        let members = || self.posts.values().filter(|p| p.translation_group == g);
        if members().next().is_none() {
            return Err(invalid(format!("translation group {} does not exist", g.0)));
        }
        if members().any(|p| p.kind == input.kind) {
            return Ok(());
        }
        Err(conflict(format!("translation group {} changed kind; retry", g.0)).at("translation_of"))
    }

    /// The kind belongs to the whole translation group (#911), as D1's one batch does it. A
    /// published version that moved is a change readers see, whatever post was edited.
    fn group_takes_kind(&mut self, post: &Post, old: Option<&Post>) {
        let Some(old) = old.filter(|o| o.kind != post.kind) else {
            return;
        };
        let mut seen = false;
        for other in self.posts.values_mut().filter(|p| {
            p.translation_group == old.translation_group && p.id != post.id && p.kind != post.kind
        }) {
            other.kind = post.kind;
            other.updated_at = post.updated_at;
            other.version += 1;
            seen |= other.status == PostStatus::Published;
        }
        if seen {
            self.bump();
        }
    }

    /// Whether post `id`'s media links would change to `ids` (D1's `post_media` triggers).
    fn media_changed(&self, id: PostId, ids: &[MediaId]) -> bool {
        let mut was: Vec<MediaId> = (self.post_media.iter())
            .filter(|(p, _)| *p == id)
            .map(|(_, m)| *m)
            .collect();
        let mut now = ids.to_vec();
        was.sort_unstable();
        now.sort_unstable();
        now.dedup();
        was != now
    }

    /// Rows that follow a saved post: search text, revision, redirects, version.
    fn index_and_link(
        &mut self,
        post: &Post,
        old: Option<&Post>,
        search_text: &str,
        revision: Option<NewRevision>,
        (now, media_ids): (i64, &[MediaId]),
    ) -> Result<()> {
        let seen = shown_changed(old, post) || self.media_changed(post.id, media_ids);
        let id = post.id;
        self.fts
            .insert(id, (search::fold(&post.title), search::fold(search_text)));
        if let Some(r) = revision {
            let rid = RevisionId(next_seq(&mut self.seq.revisions));
            self.revisions.insert(
                rid,
                Revision {
                    id: rid,
                    post_id: id,
                    author_id: r.author_id,
                    title: post.title.clone(),
                    markdown: post.markdown.clone(),
                    created_at: r.created_at,
                },
            );
        }
        let new_path = post_path(&post.lang, &post.slug);
        let was_published = old.is_some_and(|o| o.status == PostStatus::Published);
        if let Some(o) = old.filter(|_| was_published) {
            let old_path = post_path(&o.lang, &o.slug);
            if old_path != new_path {
                self.put_redirect(&old_path, &new_path, now)?;
            }
        }
        // A live path must not redirect away, but a draft must not turn a working old URL
        // into a 404 either: only a published save takes the path over.
        if post.status == PostStatus::Published {
            self.take_path(&new_path);
        }
        // As D1's triggers (migration 0039): only a change a reader could see moves it.
        if (was_published || post.status == PostStatus::Published) && seen {
            self.bump();
        }
        Ok(())
    }
}

/// Whether `new` differs from `old` in anything a reader page shows: every field but the
/// ones D1's posts trigger ignores (`version_rules.rs`: ids, times, version, word goal, the
/// excerpt decision).
fn shown_changed(old: Option<&Post>, new: &Post) -> bool {
    let Some(old) = old else { return true };
    let view = |p: &Post| Post {
        trashed_from: None,
        created_at: 0,
        updated_at: 0,
        version: 0,
        word_goal: None,
        excerpt_auto: None,
        ..p.clone()
    };
    view(old) != view(new)
}
