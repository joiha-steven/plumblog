//! Installed theme versions for the daily update check (`package_updates`).

use plumblog_model::Result;

use super::D1Store;

/// An installed theme version: id, version, document hash, status.
pub(crate) type ThemeRow = (String, String, String, String);

/// Rows read at most; an owner installs a few themes.
const LIMIT: &str = "500";

impl D1Store {
    /// Every installed theme version, by id then version. 1 query.
    pub(crate) async fn installed_themes(&self) -> Result<Vec<ThemeRow>> {
        let sql = format!(
            "SELECT id, version, hash, status FROM packages WHERE kind = 'theme' \
             ORDER BY id, version LIMIT {LIMIT}"
        );
        let s = self.stmt("installed_themes", &sql, &[])?;
        self.rows(s)
            .await?
            .into_iter()
            .map(|mut r| Ok((r.text()?, r.text()?, r.text()?, r.text()?)))
            .collect()
    }
}
