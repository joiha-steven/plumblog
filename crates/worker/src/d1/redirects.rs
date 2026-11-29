use plumblog_model::Result;
use plumblog_store::{
    Redirect, RedirectStore, SettingsStore, canonical_path, default_lang, legacy_path,
};

use super::{D1Store, Stmt, bump, bump_if, int, invalid, text};

/// The default language, as the reader reads it: the key of every path's canonical form.
pub(super) async fn site_lang(store: &D1Store) -> Result<String> {
    Ok(default_lang(
        store.get_setting("site_lang").await?.as_deref(),
    ))
}

/// SQL: the default language, as in [`site_lang`], for statements that cannot wait for a read.
pub(super) const SITE_LANG_SQL: &str =
    "COALESCE((SELECT json_extract(value_json, '$') FROM settings WHERE key = 'site_lang'), 'en')";

/// SQL for the redirects away from a post's live path in both spellings: `/<lang>/<slug>`
/// and, for the default language, `/<slug>`. `lang` and `slug` are SQL expressions.
pub(super) fn live_paths_sql(lang: &str, slug: &str) -> String {
    format!(
        "('/' || {lang} || '/' || {slug}, \
         CASE WHEN {lang} = {SITE_LANG_SQL} THEN '/' || {slug} END)"
    )
}

/// SQL: the live paths (both spellings) of the posts matching `cond`; `cond` is bound twice.
pub(super) fn live_paths_of(cond: &str) -> String {
    format!(
        "(SELECT '/' || lang || '/' || slug FROM posts WHERE {cond} \
         UNION ALL SELECT '/' || slug FROM posts WHERE ({cond}) AND lang = {SITE_LANG_SQL})"
    )
}

/// The statements of `put_redirect`, for its own batch and for `save_post`'s. `lang` is the
/// site's default language; both paths are stored in their canonical form.
pub(super) fn put_redirect_stmts(
    store: &D1Store,
    lang: &str,
    from: &str,
    to: &str,
    now: i64,
) -> Result<Vec<Stmt>> {
    let (from, to) = (canonical_path(lang, from), canonical_path(lang, to));
    let (old_from, old_to) = (legacy_path(lang, &from), legacy_path(lang, &to));
    let (from, to) = (from.as_str(), to.as_str());
    if from == to {
        return Err(invalid(format!("redirect {from:?} points to itself")));
    }
    Ok(vec![
        // No loops: `to` is a live target now, so nothing may redirect away from it.
        store.stmt(
            "put_redirect_unloop",
            "DELETE FROM redirects WHERE from_path IN (?, ?, ?)",
            &[text(to), text(&old_to), text(&old_from)],
        )?,
        // No chains: whatever pointed at `from` now points straight at `to`.
        store.stmt(
            "put_redirect_unchain",
            "UPDATE redirects SET to_path = ? WHERE to_path IN (?, ?)",
            &[text(to), text(from), text(&old_from)],
        )?,
        store.stmt(
            "put_redirect",
            "INSERT INTO redirects (from_path, to_path, created_at) VALUES (?, ?, ?) \
             ON CONFLICT (from_path) DO UPDATE SET to_path = excluded.to_path, \
             created_at = excluded.created_at",
            &[text(from), text(to), int(now)?],
        )?,
    ])
}

impl RedirectStore for D1Store {
    // 1 query (before every reader 404).
    async fn find_redirect(&self, path: &str) -> Result<Option<String>> {
        let s = self.stmt(
            "find_redirect",
            "SELECT to_path FROM redirects WHERE from_path = ?",
            &[text(path)],
        )?;
        self.row(s).await?.map(|mut r| r.text()).transpose()
    }

    // 1 query, by primary key; `first` wins when both exist.
    async fn find_redirect_either(&self, first: &str, second: &str) -> Result<Option<String>> {
        let s = self.stmt(
            "find_redirect_either",
            "SELECT to_path FROM redirects WHERE from_path IN (?, ?) \
             ORDER BY from_path = ? DESC LIMIT 1",
            &[text(first), text(second), text(first)],
        )?;
        self.row(s).await?.map(|mut r| r.text()).transpose()
    }

    async fn put_redirect(&self, from: &str, to: &str, now: i64) -> Result<()> {
        // save_post shares the statements and bumps once itself, so the bump is added here.
        let lang = site_lang(self).await?;
        let mut stmts = put_redirect_stmts(self, &lang, from, to, now)?;
        stmts.push(bump(self)?);
        self.batch("put_redirect", stmts).await.map(drop)
    }

    async fn delete_redirect(&self, from: &str) -> Result<()> {
        let lang = site_lang(self).await?;
        let canonical = canonical_path(&lang, from);
        let both = [text(&canonical), text(&legacy_path(&lang, &canonical))];
        let bump = bump_if(
            self,
            "EXISTS (SELECT 1 FROM redirects WHERE from_path IN (?, ?))",
            &both,
        )?;
        let del = self.stmt(
            "delete_redirect",
            "DELETE FROM redirects WHERE from_path IN (?, ?)",
            &both,
        )?;
        self.batch("delete_redirect", vec![bump, del])
            .await
            .map(drop)
    }

    // 1 query.
    async fn list_redirects(&self) -> Result<Vec<Redirect>> {
        let s = self.stmt(
            "list_redirects",
            "SELECT from_path, to_path, created_at FROM redirects ORDER BY from_path",
            &[],
        )?;
        self.rows(s)
            .await?
            .iter_mut()
            .map(|r| {
                Ok(Redirect {
                    from_path: r.text()?,
                    to_path: r.text()?,
                    created_at: r.int()?,
                })
            })
            .collect()
    }
}
