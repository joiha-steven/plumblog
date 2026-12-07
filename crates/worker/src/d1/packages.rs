//! Installed packages (`packages` table, migration 0033) and the active theme's
//! `site.theme_package`. Only the packages API uses these, so they are plain methods.

use super::{D1Store, text};
use plumblog_model::Result;

/// One installed version.
pub struct PackageRow {
    pub kind: String,
    pub id: String,
    pub version: String,
    pub hash: String,
    pub status: String,
    pub installed_at: i64,
}

/// Rows a list answers at most: far more than a site keeps.
const MAX_ROWS: i64 = 500;
const COLUMNS: &str = "kind, id, version, hash, status, installed_at";

/// Statements [`D1Store::activate_theme`] runs when a theme `?1`@`?2` is to become active
/// (`?3` the `site.theme_package` value). Each holds only while that row exists and is not
/// already active, so a repeated request changes nothing. In this order the partial unique
/// indexes hold after every statement: the previous slot is freed before the active one moves
/// into it, and the active slot before the new theme takes it.
const ACTIVATE: [(&str, &str); 4] = [
    (
        "activate_site",
        "UPDATE site SET theme_package = ?3, content_version = content_version + 1 \
         WHERE id = 1 AND EXISTS (SELECT 1 FROM packages WHERE kind = 'theme' AND id = ?1 \
         AND version = ?2 AND status <> 'active')",
    ),
    (
        "activate_free_previous",
        "UPDATE packages SET status = 'installed' WHERE kind = 'theme' AND status = 'previous' \
         AND EXISTS (SELECT 1 FROM packages WHERE kind = 'theme' AND id = ?1 AND version = ?2 \
         AND status <> 'active')",
    ),
    (
        "activate_demote",
        "UPDATE packages SET status = 'previous' WHERE kind = 'theme' AND status = 'active' \
         AND EXISTS (SELECT 1 FROM packages WHERE kind = 'theme' AND id = ?1 AND version = ?2 \
         AND status <> 'active')",
    ),
    (
        "activate_promote",
        "UPDATE packages SET status = 'active' WHERE kind = 'theme' AND id = ?1 AND version = ?2 \
         AND status <> 'active'",
    ),
];

/// Back to the bundled theme: the active one becomes `previous`. The site row is cleared even
/// without an active row, so a value left by a restore cannot pin a theme.
const DEACTIVATE: [(&str, &str); 3] = [
    (
        "deactivate_site",
        "UPDATE site SET theme_package = NULL, content_version = content_version + 1 \
         WHERE id = 1 AND (theme_package IS NOT NULL OR EXISTS (SELECT 1 FROM packages \
         WHERE kind = 'theme' AND status = 'active'))",
    ),
    (
        "deactivate_free_previous",
        "UPDATE packages SET status = 'installed' WHERE kind = 'theme' AND status = 'previous' \
         AND EXISTS (SELECT 1 FROM packages WHERE kind = 'theme' AND status = 'active')",
    ),
    (
        "deactivate_demote",
        "UPDATE packages SET status = 'previous' WHERE kind = 'theme' AND status = 'active'",
    ),
];

impl D1Store {
    fn package_rows_of(rows: Vec<super::row::Row>) -> Result<Vec<PackageRow>> {
        rows.into_iter()
            .map(|mut r| {
                Ok(PackageRow {
                    kind: r.text()?,
                    id: r.text()?,
                    version: r.text()?,
                    hash: r.text()?,
                    status: r.text()?,
                    installed_at: r.int()?,
                })
            })
            .collect()
    }

    // 1 query.
    pub(crate) async fn packages(&self) -> Result<Vec<PackageRow>> {
        let s = self.stmt(
            "packages",
            &format!(
                "SELECT {COLUMNS} FROM packages ORDER BY kind, id, installed_at DESC, version \
                 LIMIT ?1"
            ),
            &[super::bound(MAX_ROWS)],
        )?;
        Self::package_rows_of(self.rows(s).await?)
    }

    // 1 query.
    pub(crate) async fn package(
        &self,
        kind: &str,
        id: &str,
        version: &str,
    ) -> Result<Option<PackageRow>> {
        let s = self.stmt(
            "package",
            &format!("SELECT {COLUMNS} FROM packages WHERE kind = ?1 AND id = ?2 AND version = ?3"),
            &[text(kind), text(id), text(version)],
        )?;
        Ok(Self::package_rows_of(self.rows(s).await?)?.pop())
    }

    /// Adds an `installed` row; false when that version already has one (a concurrent install).
    // 1 query.
    pub(crate) async fn insert_package(
        &self,
        kind: &str,
        id: &str,
        version: &str,
        hash: &str,
        now: i64,
    ) -> Result<bool> {
        let s = self.stmt(
            "insert_package",
            "INSERT INTO packages (kind, id, version, hash, status, installed_at) \
             VALUES (?1, ?2, ?3, ?4, 'installed', ?5) ON CONFLICT DO NOTHING",
            &[
                text(kind),
                text(id),
                text(version),
                text(hash),
                super::int(now)?,
            ],
        )?;
        let r = self.exec(s).await?;
        Ok(Self::changes("insert_package", &r)? == 1)
    }

    /// Makes theme `id`@`version` active (`value` its `site.theme_package`), or the bundled
    /// theme when `None`, in one batch with the content version bump, so pages and statuses move
    /// together or not at all. False when nothing changed (already so).
    // 1 batch.
    pub(crate) async fn activate_theme(&self, to: Option<(&str, &str, &str)>) -> Result<bool> {
        let stmts = match to {
            Some((id, version, value)) => ACTIVATE
                .iter()
                .enumerate()
                .map(|(i, (n, sql))| {
                    // D1 refuses more bindings than a statement uses: only the first takes ?3.
                    let all = [text(id), text(version), text(value)];
                    self.stmt(n, sql, &all[..if i == 0 { 3 } else { 2 }])
                })
                .collect::<Result<Vec<_>>>()?,
            None => DEACTIVATE
                .iter()
                .map(|(n, sql)| self.stmt(n, sql, &[]))
                .collect::<Result<Vec<_>>>()?,
        };
        let r = self.batch("activate_theme", stmts).await?;
        let first = r.first().map(|r| Self::changes("activate_theme", r));
        Ok(first.transpose()?.unwrap_or(0) > 0)
    }
}
