//! Installed theme and plugin versions for the daily update check (`package_updates`), and the
//! pages a theme update is tried on (`api::v1::package_smoke`).

use plumblog_model::Result;
use plumblog_model::package_store::PackageKind;

use super::D1Store;

/// An installed package version: id, version, document hash, status.
pub(crate) type ThemeRow = (String, String, String, String);

/// Rows read at most; an owner installs a few themes and plugins.
const LIMIT: &str = "500";
/// [`LIMIT`] as a count: a list this long may be cut short.
pub(crate) const INSTALLED_MAX: usize = 500;

impl D1Store {
    /// Every installed theme and plugin version, by kind, id then version. 1 query.
    pub(crate) async fn installed_packages(&self) -> Result<Vec<(PackageKind, ThemeRow)>> {
        let sql = format!(
            "SELECT kind, id, version, hash, status FROM packages \
             WHERE kind IN ('theme', 'plugin') ORDER BY kind, id, version LIMIT {LIMIT}"
        );
        let s = self.stmt("installed_packages", &sql, &[])?;
        let mut out = Vec::new();
        for mut r in self.rows(s).await? {
            let kind = r.text()?;
            let row = (r.text()?, r.text()?, r.text()?, r.text()?);
            // The query reads only these two kinds; anything else is skipped, not guessed.
            if let Some(kind) = PackageKind::parse(&kind) {
                out.push((kind, row));
            }
        }
        Ok(out)
    }
}

/// What the smoke render of a theme update reads (`api::v1::package_smoke`): the newest
/// published post in `lang`, its language and slug, through `posts_listing` (one row read).
const SMOKE_POST: &str = "SELECT lang, slug FROM posts \
     WHERE status = 'published' AND kind = 'post' AND lang = ?1 \
     ORDER BY published_at DESC LIMIT 1";

impl D1Store {
    /// The newest published post in `lang`, `(lang, slug)`, for the update smoke. 1 query.
    pub(crate) async fn smoke_post(&self, lang: &str) -> Result<Option<(String, String)>> {
        let s = self.stmt("smoke_post", SMOKE_POST, &[super::text(lang)])?;
        let Some(mut r) = self.rows(s).await?.into_iter().next() else {
            return Ok(None);
        };
        Ok(Some((r.text()?, r.text()?)))
    }
}
