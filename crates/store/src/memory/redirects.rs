use plumblog_model::{Result, UserId};

use super::{MemoryStore, State, invalid};
use crate::{
    PostKind, PostStatus, Redirect, RedirectHit, RedirectStore, default_lang, follow_redirects,
    from_is_live, normalize_from, normalize_to, other_spelling, post_key,
};

impl State {
    /// What D1's `author_slug_stmts` does: when user `id`'s slug changes from `old`, redirect
    /// the author URL of the old slug in each language with published posts (the default
    /// one included, always `/<lang>/author/<slug>`) to the new one; no-op without a
    /// published post.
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
        // One row per author page that existed, written like a post's move: normalized,
        // chains and loops collapsed across both spellings (`put_redirect`).
        for l in langs {
            let (from, to) = (format!("/{l}/author/{old}"), format!("/{l}/author/{new}"));
            if self.put_redirect(&from, &to, now).is_err() {
                // Only from == to can fail, and the slugs differ.
                unreachable!("author slug rows differ");
            }
        }
    }

    /// What D1's `taxon_redirect_stmts` does: one row per language with published posts
    /// (`langs`), `/<lang>/<section>/<old>` -> `/<lang>/<section>/<new>`; no-op when the
    /// slugs are equal.
    pub(super) fn redirect_taxon(
        &mut self,
        section: &str,
        mut langs: Vec<String>,
        old: &str,
        new: &str,
        now: i64,
    ) {
        if old == new {
            return;
        }
        langs.sort();
        langs.dedup();
        for l in langs {
            let (from, to) = (
                format!("/{l}/{section}/{old}"),
                format!("/{l}/{section}/{new}"),
            );
            if self.put_redirect(&from, &to, now).is_err() {
                // Only from == to can fail, and the slugs differ.
                unreachable!("taxon slug rows differ");
            }
        }
    }

    /// Shared with `save_post`, which moves a published post's old path.
    pub(super) fn default_lang(&self) -> String {
        default_lang(self.settings.get("site_lang").map(|(v, _)| v.as_str()))
    }

    /// Drops the redirects away from a live path, in both spellings.
    pub(super) fn take_path(&mut self, path: &str) {
        let lang = self.default_lang();
        self.redirects.remove(&other_spelling(&lang, path));
        self.redirects.remove(path);
    }

    /// The owner's rows must not hide a published post.
    fn refuse_live_from(&self, from: &str) -> Result<()> {
        let lang = self.default_lang();
        if let Some((l, slug)) = post_key(&lang, &normalize_from(from)) {
            let live = self
                .posts
                .values()
                .any(|p| p.status == PostStatus::Published && p.lang == l && p.slug == slug);
            if live {
                return Err(from_is_live());
            }
        }
        Ok(())
    }

    /// Rows are keyed as the caller spells them (`from` without a trailing slash, `to` as
    /// given); chains and loops are removed across both spellings of a URL.
    pub(super) fn put_redirect(&mut self, from: &str, to: &str, now: i64) -> Result<()> {
        let lang = self.default_lang();
        let (from, to) = (normalize_from(from), normalize_to(to));
        let (from, to) = (from.as_str(), to.as_str());
        let (other_from, other_to) = (other_spelling(&lang, from), other_spelling(&lang, to));
        if from == to || other_from == to {
            return Err(invalid(format!("redirect {from:?} points to itself")));
        }
        // No loops: `to` is a live target now, so nothing may redirect away from it.
        self.redirects.remove(to);
        self.redirects.remove(&other_to);
        // The row replaces one stored in the other spelling.
        self.redirects.remove(&other_from);
        let old_from = other_from;
        // No chains: whatever pointed at `from` now points straight at `to`.
        for r in self
            .redirects
            .values_mut()
            .filter(|r| r.to_path == from || r.to_path == old_from)
        {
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

    async fn find_redirect_hit(
        &self,
        path: &str,
        default_lang: &str,
    ) -> Result<Option<RedirectHit>> {
        Ok(self.read(|s| {
            follow_redirects(default_lang, path, |p| {
                s.redirects.get(p).map(|r| r.to_path.clone())
            })
        }))
    }

    #[cfg(any(test, feature = "test-seed"))]
    async fn put_redirect_raw(&self, from: &str, to: &str, now: i64) -> Result<()> {
        self.write(|s| {
            s.redirects.insert(
                from.to_owned(),
                Redirect {
                    from_path: from.to_owned(),
                    to_path: to.to_owned(),
                    created_at: now,
                },
            );
            s.bump();
            Ok(())
        })
    }

    async fn put_redirect(&self, from: &str, to: &str, now: i64) -> Result<()> {
        // The shared helper does not bump: save_post bumps once for the whole save.
        self.write(|s| {
            s.refuse_live_from(from)?;
            s.put_redirect(from, to, now)?;
            s.bump();
            Ok(())
        })
    }

    async fn replace_redirect(&self, replaces: &str, from: &str, to: &str, now: i64) -> Result<()> {
        // `write` keeps nothing of a refused draft: the delete goes only with the new row.
        self.write(|s| {
            s.refuse_live_from(from)?;
            let lang = s.default_lang();
            let old = normalize_from(replaces);
            s.redirects.remove(&other_spelling(&lang, &old));
            s.redirects.remove(&old);
            // A row as listed: rows from before every trailing slash was dropped kept one.
            s.redirects.remove(&normalize_to(replaces));
            s.put_redirect(from, to, now)?;
            s.bump();
            Ok(())
        })
    }

    async fn find_redirect_hit_except(
        &self,
        path: &str,
        default_lang: &str,
        ignore: &str,
    ) -> Result<Option<RedirectHit>> {
        let ignore = normalize_from(ignore);
        let other = other_spelling(default_lang, &ignore);
        Ok(self.read(|s| {
            follow_redirects(default_lang, path, |p| {
                if p == ignore || p == other {
                    return None;
                }
                s.redirects.get(p).map(|r| r.to_path.clone())
            })
        }))
    }

    async fn delete_redirect(&self, raw: &str) -> Result<()> {
        self.write(|s| {
            let lang = s.default_lang();
            let from = normalize_from(raw);
            let a = s.redirects.remove(&other_spelling(&lang, &from));
            let b = s.redirects.remove(&from);
            // A row as listed: rows from before every trailing slash was dropped kept one.
            let c = s.redirects.remove(&normalize_to(raw));
            if a.is_some() || b.is_some() || c.is_some() {
                s.bump();
            }
            Ok(())
        })
    }

    async fn redirects_page(
        &self,
        after: Option<&str>,
        limit: u32,
    ) -> Result<(Vec<Redirect>, bool)> {
        Ok(self.read(|s| {
            let n = crate::page_len(limit);
            let mut rows: Vec<Redirect> = s
                .redirects
                .values()
                .filter(|r| after.is_none_or(|a| r.from_path.as_str() > a))
                .take(n + 1)
                .cloned()
                .collect();
            let more = rows.len() > n;
            rows.truncate(n);
            (rows, more)
        }))
    }

    async fn list_redirects(&self) -> Result<Vec<Redirect>> {
        Ok(self.read(|s| s.redirects.values().cloned().collect()))
    }
}
