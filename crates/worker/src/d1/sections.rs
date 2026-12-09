//! Sections in D1: `tags.section_order` (migration 0042; NULL = not a section). Each change
//! bumps the content version in its own batch: the 0039 triggers only watch tags that a
//! published post carries, and the sections list shows a tag no post has too.

use plumblog_model::{Result, TagId};
use plumblog_store::{MAX_SECTIONS, Tag, TaxonomyStore, check_section_ids, section_limit};

use super::taxonomy::{TAG_COLS, read_tag};
use super::{D1Store, Failure, Stmt, bound, guard, not_found, text};

/// Moves the content version once, unconditionally.
const BUMP: &str = "UPDATE site SET content_version = content_version + 1 WHERE id = 1";

/// The sections in order: the partial index `tags_section` answers it with no sort.
pub(super) fn list_sql() -> String {
    format!(
        "SELECT {TAG_COLS} FROM tags WHERE section_order IS NOT NULL ORDER BY section_order, id"
    )
}

impl D1Store {
    /// The version moves when tag `id` is a section (a rename, a delete, a merge of one).
    pub(super) fn bump_if_section(&self, id: TagId) -> Result<Stmt> {
        self.stmt(
            "bump_if_section",
            &format!(
                "{BUMP} AND EXISTS (SELECT 1 FROM tags WHERE id = ? AND section_order IS NOT NULL)"
            ),
            &[bound(id.0)],
        )
    }

    // 1 query, on `tags_section`.
    pub(super) async fn sections_list(&self) -> Result<Vec<Tag>> {
        let s = self.stmt("list_sections", &list_sql(), &[])?;
        self.rows(s).await?.iter_mut().map(read_tag).collect()
    }

    /// One batch: the cap (for `on`), the write, the version. A tag already in the wanted
    /// state writes nothing.
    pub(super) async fn section_flag(&self, id: TagId, on: bool) -> Result<()> {
        let tag = self.get_tag(id).await?;
        if tag.section_order.is_some() == on {
            return Ok(());
        }
        let mut stmts = Vec::new();
        let write = if on {
            stmts.push(guard(
                self,
                "section_cap",
                &format!(
                    "(SELECT COUNT(*) FROM tags WHERE section_order IS NOT NULL) < {MAX_SECTIONS}"
                ),
                &[],
            )?);
            "UPDATE tags SET section_order = \
             (SELECT COALESCE(MAX(section_order), 0) + 1 FROM tags) \
             WHERE id = ? AND section_order IS NULL"
        } else {
            "UPDATE tags SET section_order = NULL WHERE id = ? AND section_order IS NOT NULL"
        };
        stmts.push(self.stmt("set_tag_section", write, &[bound(id.0)])?);
        stmts.push(self.stmt("section_bump", BUMP, &[])?);
        self.section_batch("set_tag_section", stmts, id).await
    }

    /// Exactly `ids` are sections, in order: all but them cleared, theirs numbered 1, 2, ...
    /// One batch, guarded on every id still existing.
    pub(super) async fn sections_replace(&self, ids: &[TagId]) -> Result<()> {
        check_section_ids(ids)?;
        let now: Vec<TagId> = self.sections_list().await?.iter().map(|t| t.id).collect();
        if now == ids {
            return Ok(());
        }
        if let Some(missing) = self.first_missing(ids).await? {
            return Err(not_found("tag", missing.0));
        }
        let list = format!(
            "[{}]",
            ids.iter()
                .map(|i| i.0.to_string())
                .collect::<Vec<_>>()
                .join(",")
        );
        let n = i64::try_from(ids.len()).unwrap_or(i64::MAX);
        let place = "(SELECT key + 1 FROM json_each(?1) WHERE value = tags.id)";
        let stmts = vec![
            guard(
                self,
                "sections_exist",
                "(SELECT COUNT(*) FROM tags WHERE id IN (SELECT value FROM json_each(?))) = ?",
                &[text(&list), bound(n)],
            )?,
            self.stmt(
                "sections_clear",
                "UPDATE tags SET section_order = NULL WHERE section_order IS NOT NULL \
                 AND id NOT IN (SELECT value FROM json_each(?))",
                &[text(&list)],
            )?,
            self.stmt(
                "sections_place",
                &format!(
                    "UPDATE tags SET section_order = {place} \
                     WHERE id IN (SELECT value FROM json_each(?1)) \
                     AND section_order IS NOT {place}"
                ),
                &[text(&list)],
            )?,
            self.stmt("section_bump", BUMP, &[])?,
        ];
        self.section_batch(
            "set_sections",
            stmts,
            ids.first().copied().unwrap_or(TagId(0)),
        )
        .await
    }

    /// The first of `ids` that does not exist, if any (one query, `ids` at most the cap).
    async fn first_missing(&self, ids: &[TagId]) -> Result<Option<TagId>> {
        let found = self.tags_by_ids(ids).await?;
        Ok(ids
            .iter()
            .copied()
            .find(|i| !found.iter().any(|t| t.id == *i)))
    }

    /// Runs `stmts`; a fired guard is the cap (flag) or a vanished tag (replace).
    async fn section_batch(&self, what: &'static str, stmts: Vec<Stmt>, id: TagId) -> Result<()> {
        match self.batch_guarded(what, stmts).await {
            Ok(_) => Ok(()),
            Err(Failure::Guard) if what == "set_tag_section" => Err(section_limit()),
            Err(Failure::Guard) => Err(not_found("tag", id.0)),
            Err(Failure::Error(e)) => Err(e),
        }
    }
}
