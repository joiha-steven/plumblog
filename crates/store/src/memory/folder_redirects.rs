use plumblog_model::{Error, ErrorCode, Result};

use super::MemoryStore;
use crate::{FolderRedirectStore, MAX_FOLDER_RULES, Redirect};

#[expect(
    clippy::unused_async_trait_impl,
    reason = "in-memory stand-in for async D1 storage"
)]
impl FolderRedirectStore for MemoryStore {
    async fn find_folder_redirect(&self, folders: &[&str]) -> Result<Option<Redirect>> {
        Ok(self.read(|s| {
            folders
                .iter()
                .find_map(|f| s.folder_redirects.get(*f).cloned())
        }))
    }

    async fn put_folder_redirect(
        &self,
        replaces: Option<&str>,
        folder: &str,
        to: &str,
        now: i64,
    ) -> Result<()> {
        // `write` keeps nothing of a refused draft: the delete goes only with the new row.
        self.write(|s| {
            if let Some(old) = replaces {
                s.folder_redirects.remove(old);
            }
            if !s.folder_redirects.contains_key(folder)
                && s.folder_redirects.len() >= MAX_FOLDER_RULES
            {
                return Err(Error::new(
                    ErrorCode::RedirectLimit,
                    format!("the site already has {MAX_FOLDER_RULES} folder redirects"),
                ));
            }
            s.folder_redirects.insert(
                folder.to_owned(),
                Redirect {
                    from_path: folder.to_owned(),
                    to_path: to.to_owned(),
                    created_at: now,
                },
            );
            s.bump();
            Ok(())
        })
    }

    async fn delete_folder_redirect(&self, folder: &str) -> Result<()> {
        self.write(|s| {
            if s.folder_redirects.remove(folder).is_some() {
                s.bump();
            }
            Ok(())
        })
    }

    async fn list_folder_redirects(&self) -> Result<Vec<Redirect>> {
        Ok(self.read(|s| s.folder_redirects.values().cloned().collect()))
    }
}
