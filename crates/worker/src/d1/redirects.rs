use plumblog_model::Result;
use plumblog_store::{Redirect, RedirectStore};

use super::{D1Store, Stmt, bound, bump, bump_if, int, invalid, text};

/// The statements of `put_redirect`, for its own batch and for `save_post`'s.
pub(super) fn put_redirect_stmts(
    store: &D1Store,
    from: &str,
    to: &str,
    now: i64,
) -> Result<Vec<Stmt>> {
    if from == to {
        return Err(invalid(format!("redirect {from:?} points to itself")));
    }
    Ok(vec![
        // No loops: `to` is a live target now, so nothing may redirect away from it.
        store.stmt(
            "put_redirect_unloop",
            "DELETE FROM redirects WHERE from_path = ?",
            &[text(to)],
        )?,
        // No chains: whatever pointed at `from` now points straight at `to`.
        store.stmt(
            "put_redirect_unchain",
            "UPDATE redirects SET to_path = ? WHERE to_path = ?",
            &[text(to), text(from)],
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

/// The statements that keep a user's old author URLs working when their slug changes, run in
/// the same batch and BEFORE the `UPDATE users` (they read the old slug from the row). Nothing
/// happens when the slug is unchanged or the user has no published post. Rows:
/// `/author/<old>` -> `/author/<new>` and, for each language the user has published posts in,
/// `/<lang>/author/<old>` -> `/<lang>/author/<new>` (the store does not know the default
/// language, so the root form is written whenever any language has posts). Like a post's move:
/// no loops (nothing redirects away from the new URLs) and no chains (rows that pointed at an
/// old URL now point at the new one). 4 statements.
pub(super) fn author_slug_stmts(
    store: &D1Store,
    id: i64,
    new_slug: &str,
    now: i64,
) -> Result<Vec<Stmt>> {
    let old = "(SELECT slug FROM users WHERE id = ?)";
    let live = "EXISTS (SELECT 1 FROM posts INDEXED BY posts_author_listing WHERE author_id = ? \
                AND status = 'published' AND kind = 'post')";
    let upsert = "ON CONFLICT (from_path) DO UPDATE SET to_path = excluded.to_path, \
                  created_at = excluded.created_at";
    Ok(vec![
        store.stmt(
            "author_slug_unloop",
            &format!(
                "DELETE FROM redirects WHERE {old} <> ? AND \
                 (from_path = '/author/' || ? OR from_path GLOB '/*/author/' || ?)"
            ),
            &[bound(id), text(new_slug), text(new_slug), text(new_slug)],
        )?,
        store.stmt(
            "author_slug_unchain",
            &format!(
                "UPDATE redirects SET to_path = replace(to_path, '/author/' || {old}, \
                 '/author/' || ?) WHERE {old} <> ? AND \
                 (to_path = '/author/' || {old} OR to_path GLOB '/*/author/' || {old})"
            ),
            &[
                bound(id),
                text(new_slug),
                bound(id),
                text(new_slug),
                bound(id),
                bound(id),
            ],
        )?,
        store.stmt(
            "author_slug_redirect",
            &format!(
                "INSERT INTO redirects (from_path, to_path, created_at) \
                 SELECT '/author/' || u.slug, '/author/' || ?, ? FROM users u \
                 WHERE u.id = ? AND u.slug <> ? AND {live} {upsert}"
            ),
            &[text(new_slug), int(now)?, bound(id), text(new_slug), bound(id)],
        )?,
        store.stmt(
            "author_slug_redirect_langs",
            &format!(
                "INSERT INTO redirects (from_path, to_path, created_at) \
                 SELECT '/' || l.lang || '/author/' || u.slug, '/' || l.lang || '/author/' || ?, ? \
                 FROM users u JOIN (SELECT DISTINCT lang FROM posts INDEXED BY posts_author_listing \
                 WHERE author_id = ? AND status = 'published' AND kind = 'post') l \
                 WHERE u.id = ? AND u.slug <> ? {upsert}"
            ),
            &[text(new_slug), int(now)?, bound(id), bound(id), text(new_slug)],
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

    async fn put_redirect(&self, from: &str, to: &str, now: i64) -> Result<()> {
        // save_post shares the statements and bumps once itself, so the bump is added here.
        let mut stmts = put_redirect_stmts(self, from, to, now)?;
        stmts.push(bump(self)?);
        self.batch("put_redirect", stmts).await.map(drop)
    }

    async fn delete_redirect(&self, from: &str) -> Result<()> {
        let bump = bump_if(
            self,
            "EXISTS (SELECT 1 FROM redirects WHERE from_path = ?)",
            &[text(from)],
        )?;
        let del = self.stmt(
            "delete_redirect",
            "DELETE FROM redirects WHERE from_path = ?",
            &[text(from)],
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
