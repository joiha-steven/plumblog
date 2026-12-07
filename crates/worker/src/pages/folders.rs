//! The reader's 404s: an exact redirect row, then a folder rule (#450) for a missing page under
//! its folder, else the theme's 404 page.

use plumblog_store::{folder_target, folders_of};

use super::{Outcome, Pages, ReaderSource, err, warn};

/// Whether a stored target (an exact row's or a folder rule's) may be followed from `path`: a
/// site path (no `//host`, backslash, whitespace or control) other than `path`; else logged.
pub(super) fn followable(to: &str, path: &str) -> bool {
    let ok = to.starts_with('/')
        && !to.starts_with("//")
        && !to
            .chars()
            .any(|c| c == '\\' || c.is_whitespace() || c.is_control())
        && to != path;
    if !ok {
        warn(&format!("redirect.refused from={path:?} to={to:?}"));
    }
    ok
}

impl<S: ReaderSource> Pages<'_, S> {
    /// The one place a reader 404 is decided (the feed's included): a stored redirect
    /// answers first, then a folder rule ([`Self::folder_redirect`]), else the theme's 404 page.
    pub(super) async fn missing(&self, path: &str) -> std::result::Result<Outcome, String> {
        if let Some(to) = self.redirect(path).await? {
            return Ok(Outcome::Stored(to));
        }
        match self.folder_redirect(path).await? {
            Some(to) => Ok(Outcome::Stored(to)),
            None => self.not_found_page(self.path_lang(path)).await,
        }
    }

    /// Where a folder rule sends `path`, for a path with no page and no exact row: the
    /// deepest ruled folder it lies under. No query for a path with no folder (`/old-post`).
    /// A target that is no site path, is the request itself or lies under a ruled folder is
    /// refused (logged, the 404 stays): one folder hop per visit, so no set of rules can
    /// send visitors round in a circle.
    pub(super) async fn folder_redirect(
        &self,
        path: &str,
    ) -> std::result::Result<Option<String>, String> {
        // Rules are stored encoded, as exact rows are.
        let path = plumblog_model::slug::encode_path(path);
        let folders = folders_of(&path);
        if folders.is_empty() {
            return Ok(None);
        }
        let Some(rule) = self.src.folder_redirect(&folders).await.map_err(err)? else {
            return Ok(None);
        };
        let to = folder_target(&rule.from_path, &rule.to_path, &path);
        if !followable(&to, &path) {
            return Ok(None);
        }
        let next = folders_of(&to);
        if !next.is_empty()
            && self
                .src
                .folder_redirect(&next)
                .await
                .map_err(err)?
                .is_some()
        {
            warn(&format!("redirect.folder_chain from={path:?} to={to:?}"));
            return Ok(None);
        }
        Ok(Some(to))
    }
}
