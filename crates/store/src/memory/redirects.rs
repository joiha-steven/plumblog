use plumblog_model::Result;

use super::{MemoryStore, State, invalid};
use crate::{Redirect, RedirectStore, canonical_path, default_lang, legacy_path};

impl State {
    /// Shared with `save_post`, which moves a published post's old path.
    pub(super) fn default_lang(&self) -> String {
        default_lang(self.settings.get("site_lang").map(|(v, _)| v.as_str()))
    }

    /// Drops the redirects away from a live path, in both spellings.
    pub(super) fn take_path(&mut self, path: &str) {
        let lang = self.default_lang();
        let canonical = canonical_path(&lang, path);
        self.redirects.remove(&legacy_path(&lang, &canonical));
        self.redirects.remove(&canonical);
    }

    pub(super) fn put_redirect(&mut self, from: &str, to: &str, now: i64) -> Result<()> {
        let lang = self.default_lang();
        let (from, to) = (canonical_path(&lang, from), canonical_path(&lang, to));
        let (from, to) = (from.as_str(), to.as_str());
        if from == to {
            return Err(invalid(format!("redirect {from:?} points to itself")));
        }
        // No loops: `to` is a live target now, so nothing may redirect away from it.
        self.redirects.remove(to);
        self.redirects.remove(&legacy_path(&lang, to));
        // The row replaces one stored in the old spelling.
        self.redirects.remove(&legacy_path(&lang, from));
        // No chains: whatever pointed at `from` now points straight at `to`.
        let old_from = legacy_path(&lang, from);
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

    async fn find_redirect_either(&self, first: &str, second: &str) -> Result<Option<String>> {
        Ok(self.read(|s| {
            [first, second]
                .iter()
                .find_map(|p| s.redirects.get(*p).map(|r| r.to_path.clone()))
        }))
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
            let lang = s.default_lang();
            let canonical = canonical_path(&lang, from);
            let a = s.redirects.remove(&legacy_path(&lang, &canonical));
            let b = s.redirects.remove(&canonical);
            if a.is_some() || b.is_some() {
                s.bump();
            }
            Ok(())
        })
    }

    async fn list_redirects(&self) -> Result<Vec<Redirect>> {
        Ok(self.read(|s| s.redirects.values().cloned().collect()))
    }
}
