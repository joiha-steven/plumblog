//! The reader's folder redirects (#450): a missing page under a folder rule's folder.

use plumblog_store::{folder_target, folders_of};

use super::{Pages, ReaderSource, err, warn};

impl<S: ReaderSource> Pages<'_, S> {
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
        let site_path = to.starts_with('/')
            && !to.starts_with("//")
            && !to
                .chars()
                .any(|c| c == '\\' || c.is_whitespace() || c.is_control());
        if !site_path || to == path {
            warn(&format!("redirect.refused from={path:?} to={to:?}"));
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
