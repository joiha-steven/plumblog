use plumblog_model::{Result, UserId};

use super::{MemoryStore, State, invalid};
use crate::{PostKind, PostStatus, Redirect, RedirectStore};

impl State {
    /// What D1's `author_slug_stmts` does: when user `id`'s slug changes from `old`, redirect
    /// the author URLs of the old slug (the root form, and one per language with published
    /// posts) to the new one; no-op without a published post.
    pub(super) fn redirect_author_slug(&mut self, id: UserId, old: &str, new: &str, now: i64) {
        if old == new {
            return;
        }
        let mut langs: Vec<String> = self
            .posts
            .values()
            .filter(|p| {
                p.author_id == id && p.status == PostStatus::Published && p.kind == PostKind::Post
            })
            .map(|p| p.lang.clone())
            .collect();
        langs.sort();
        langs.dedup();
        if langs.is_empty() {
            return;
        }
        let forms = |slug: &str| -> Vec<String> {
            let mut v = vec![format!("/author/{slug}")];
            v.extend(langs.iter().map(|l| format!("/{l}/author/{slug}")));
            v
        };
        let (olds, news) = (forms(old), forms(new));
        // No loops, no chains: put_redirect handles both per pair, but the pairs of one move
        // must not undo each other, so each is a distinct path.
        for (from, to) in olds.iter().zip(&news) {
            self.redirects.remove(to);
            for r in self.redirects.values_mut().filter(|r| r.to_path == *from) {
                to.clone_into(&mut r.to_path);
            }
            self.redirects.insert(
                from.clone(),
                Redirect {
                    from_path: from.clone(),
                    to_path: to.clone(),
                    created_at: now,
                },
            );
        }
    }

    /// Shared with `save_post`, which moves a published post's old path.
    pub(super) fn put_redirect(&mut self, from: &str, to: &str, now: i64) -> Result<()> {
        if from == to {
            return Err(invalid(format!("redirect {from:?} points to itself")));
        }
        // No loops: `to` is a live target now, so nothing may redirect away from it.
        self.redirects.remove(to);
        // No chains: whatever pointed at `from` now points straight at `to`.
        for r in self.redirects.values_mut().filter(|r| r.to_path == from) {
            to.clone_into(&mut r.to_path);
        }
        self.redirects.insert(
            from.to_owned(),
            Redirect {
                from_path: from.to_owned(),
                to_path: to.to_owned(),
                created_at: now,
            },
        );
        Ok(())
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "in-memory stand-in for async D1 storage"
)]
impl RedirectStore for MemoryStore {
    async fn find_redirect(&self, path: &str) -> Result<Option<String>> {
        Ok(self.read(|s| s.redirects.get(path).map(|r| r.to_path.clone())))
    }

    async fn put_redirect(&self, from: &str, to: &str, now: i64) -> Result<()> {
        // The shared helper does not bump: save_post bumps once for the whole save.
        self.write(|s| {
            s.put_redirect(from, to, now)?;
            s.bump();
            Ok(())
        })
    }

    async fn delete_redirect(&self, from: &str) -> Result<()> {
        self.write(|s| {
            if s.redirects.remove(from).is_some() {
                s.bump();
            }
            Ok(())
        })
    }

    async fn list_redirects(&self) -> Result<Vec<Redirect>> {
        Ok(self.read(|s| s.redirects.values().cloned().collect()))
    }
}
