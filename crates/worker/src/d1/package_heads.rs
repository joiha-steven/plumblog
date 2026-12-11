//! Installed theme and plugin versions for the daily update check (`package_updates`).

use plumblog_model::Result;
use plumblog_model::package_store::PackageKind;

use super::D1Store;

/// An installed package version: id, version, document hash, status.
pub(crate) type ThemeRow = (String, String, String, String);

/// Rows read at most; an owner installs a few themes and plugins.
const LIMIT: &str = "500";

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
