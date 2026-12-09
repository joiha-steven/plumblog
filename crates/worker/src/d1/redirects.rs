use plumblog_model::Result;
use plumblog_store::{
    MAX_HOPS, Redirect, RedirectHit, RedirectStore, SECTIONS, SettingsStore, default_lang,
    from_is_live, normalize_from, normalize_to, other_spelling, post_key,
};

use super::{D1Store, Stmt, bound, int, invalid, text};

/// The default language, as the reader reads it: the key of every path's canonical form.
pub(super) async fn site_lang(store: &D1Store) -> Result<String> {
    Ok(default_lang(
        store.get_setting("site_lang").await?.as_deref(),
    ))
}

/// SQL for [`plumblog_model::is_lang`] on the text `v`: 2-3 letters, then `-` parts of 2-8
/// letters or digits. `lang_sql_matches_is_lang` (worker-test) keeps the two equal.
fn is_lang_sql(v: &str) -> String {
    let part = "[a-z0-9]";
    // D1 caps a GLOB pattern at 50 bytes.
    let nine = "[^-]".repeat(9);
    format!(
        "(typeof({v}) = 'text' AND {v} NOT GLOB '*[^a-z0-9-]*' AND {v} NOT GLOB '*--*' \
         AND {v} NOT GLOB '-*' AND {v} NOT GLOB '*-' \
         AND ({v} GLOB '[a-z][a-z]' OR {v} GLOB '[a-z][a-z][a-z]' \
              OR {v} GLOB '[a-z][a-z]-*' OR {v} GLOB '[a-z][a-z][a-z]-*') \
         AND {v} NOT GLOB '*-{part}' AND {v} NOT GLOB '*-{part}-*' AND {v} NOT GLOB '*-{nine}*')"
    )
}

/// SQL: the default language, as in [`site_lang`] (same check, same fallback), for statements
/// that cannot wait for a read.
pub(super) fn site_lang_sql() -> String {
    let v = "(SELECT json_extract(value_json, '$') FROM settings WHERE key = 'site_lang')";
    format!("(CASE WHEN {} THEN {v} ELSE 'en' END)", is_lang_sql(v))
}

/// SQL for the redirects away from a post's live path in both spellings: `/<lang>/<slug>`
/// and, for the default language, `/<slug>`. `lang` and `slug` are SQL expressions.
pub(super) fn live_paths_sql(lang: &str, slug: &str) -> String {
    format!(
        "('/' || {lang} || '/' || {slug}, \
         CASE WHEN {lang} = {} THEN '/' || {slug} END)",
        site_lang_sql()
    )
}

/// SQL: the live paths (both spellings) of the posts matching `cond`, encoded as rows are
/// keyed; `cond` is bound twice.
pub(super) fn live_paths_of(cond: &str) -> String {
    let slug = encoded_sql("slug");
    format!(
        "(SELECT '/' || lang || '/' || {slug} FROM posts WHERE {cond} \
         UNION ALL SELECT '/' || {slug} FROM posts WHERE ({cond}) AND lang = {})",
        site_lang_sql()
    )
}

/// SQL for [`plumblog_model::slug::encode_path`] of the text column `x` (a slug: no `%`): each
/// non-ASCII char as the `%XX` of its UTF-8 bytes, which `hex()` gives in upper case. An ASCII
/// slug is returned as is, without the walk. `encoded_sql_matches_encode_path` keeps the two
/// equal.
fn encoded_sql(x: &str) -> String {
    let h = format!("hex(substr({x}, e.i, 1))");
    let byte = |n: usize| {
        format!(
            "CASE WHEN length({h}) > {at} THEN '%' || substr({h}, {from}, 2) ELSE '' END",
            at = 2 * n,
            from = 2 * n + 1
        )
    };
    format!(
        "(CASE WHEN {x} NOT GLOB '*[^ -~]*' THEN {x} ELSE \
         (WITH RECURSIVE e(i, o) AS (SELECT 1, '' UNION ALL \
            SELECT e.i + 1, e.o || CASE WHEN unicode(substr({x}, e.i, 1)) < 128 \
              THEN substr({x}, e.i, 1) ELSE {b0} || {b1} || {b2} || {b3} END \
            FROM e WHERE e.i <= length({x})) \
          SELECT o FROM e ORDER BY i DESC LIMIT 1) END)",
        b0 = byte(0),
        b1 = byte(1),
        b2 = byte(2),
        b3 = byte(3),
    )
}

/// SQL for [`other_spelling`] of the expression `x`, with the default language as `?2`; NULL
/// when the URL has no other spelling. `other_sql_matches_other_spelling` keeps the two equal.
fn other_sql(x: &str) -> String {
    // `/<sec>/` is `n + 2` characters, so the slug starts at `n + 3` (`n + L + 4` after
    // `/<lang>`).
    let root = SECTIONS
        .iter()
        .map(|sec| {
            format!(
                "WHEN {x} GLOB '/{sec}/?*' AND instr(substr({x}, {a}), '/') = 0 \
                 THEN '/' || ?2 || {x} ",
                a = sec.len() + 3
            )
        })
        .collect::<Vec<_>>()
        .concat();
    let prefixed = SECTIONS
        .iter()
        .map(|sec| {
            format!(
                "WHEN {x} GLOB ('/' || ?2 || '/{sec}/?*') \
                 AND instr(substr({x}, length(?2) + {b}), '/') = 0 \
                 THEN '/{sec}/' || substr({x}, length(?2) + {b}) ",
                b = sec.len() + 4
            )
        })
        .collect::<Vec<_>>()
        .concat();
    format!(
        "CASE WHEN length({x}) > 1 AND instr(substr({x}, 2), '/') = 0 THEN '/' || ?2 || {x} \
         {root}\
         WHEN {x} GLOB ('/' || ?2 || '/?*') AND instr(substr({x}, length(?2) + 3), '/') = 0 \
         THEN '/' || substr({x}, length(?2) + 3) \
         {prefixed}END"
    )
}

/// SQL of the reader's lookup (`?1` path, `?2` default language, `?3` `MAX_HOPS`): the last
/// target, and whether the walk met a visited URL or ran past the hop limit. With `except`,
/// the rows from `?4` and `?5` (one row's two spellings) count as absent.
fn walk_sql(except: bool) -> String {
    let skip = |r: &str| {
        if except {
            format!(" AND {r}.from_path NOT IN (?4, ?5)")
        } else {
            String::new()
        }
    };
    format!(
        "WITH RECURSIVE w(n, cur, seen, bad) AS ( \
           SELECT 0, ?1, '|' || ?1 || '|' || COALESCE({o1}, ?1) || '|', 0 \
           UNION ALL \
           SELECT w.n + 1, r.to_path, \
                  w.seen || r.to_path || '|' || COALESCE({o2}, r.to_path) || '|', \
                  instr(w.seen, '|' || r.to_path || '|') > 0 \
           FROM w JOIN redirects r ON (r.from_path = w.cur OR (r.from_path = {o3} \
                AND NOT EXISTS (SELECT 1 FROM redirects e WHERE e.from_path = w.cur{se}))){sr} \
           WHERE w.n <= ?3 AND w.bad = 0) \
         SELECT cur, bad OR n > ?3 FROM w WHERE n > 0 ORDER BY n DESC LIMIT 1",
        o1 = other_sql("?1"),
        o2 = other_sql("r.to_path"),
        o3 = other_sql("w.cur"),
        se = skip("e"),
        sr = skip("r"),
    )
}

/// The statements of `put_redirect`, for its own batch and for `save_post`'s. `lang` is the
/// site's default language. The caller spells the paths (a post's are `/<lang>/<slug>`,
/// whatever the default language); chains and loops are removed across both spellings.
pub(super) fn put_redirect_stmts(
    store: &D1Store,
    lang: &str,
    from: &str,
    to: &str,
    now: i64,
) -> Result<Vec<Stmt>> {
    let (from, to) = (normalize_from(from), normalize_to(to));
    let (old_from, old_to) = (other_spelling(lang, &from), other_spelling(lang, &to));
    let (from, to) = (from.as_str(), to.as_str());
    if from == to || old_from == to {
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

/// A user's slug change as one batch's statements, plus the slug they were built from.
pub(super) struct AuthorMove {
    /// The slug read before the batch; `None` when the user does not exist. The batch must
    /// start with [`AuthorMove::guard`], so a rename that landed in between aborts it (the
    /// caller reads again and retries) instead of leaving rows built from a stale slug.
    pub old: Option<String>,
    pub stmts: Vec<Stmt>,
}

impl AuthorMove {
    /// The batch's first statement: aborts unless the user still has the slug read.
    pub fn guard(&self, store: &D1Store, id: i64) -> Result<Option<Stmt>> {
        self.old
            .as_ref()
            .map(|old| {
                super::guard(
                    store,
                    "author_slug_guard",
                    "EXISTS (SELECT 1 FROM users WHERE id = ? AND slug = ?)",
                    &[bound(id), text(old)],
                )
            })
            .transpose()
    }
}

/// How many times a profile write re-reads the slug after losing a race with another rename.
pub(super) const SLUG_TRIES: usize = 3;

/// The statements that keep a user's old author URLs working when their slug changes, to run
/// in the same batch as the `UPDATE users`, after [`AuthorMove::guard`]. No rows when the slug
/// is unchanged or the user has no published post. One row per language the user has published
/// posts in, `/<lang>/author/<old>` -> `/<lang>/author/<new>` (the default language included,
/// so a row never depends on `site_lang`), written by [`put_redirect_stmts`] like a post's
/// move: chains and loops collapsed across both spellings. Reads first: the old slug, the
/// languages.
pub(super) async fn author_slug_stmts(
    store: &D1Store,
    id: i64,
    new_slug: &str,
    now: i64,
    read_old: Option<&str>,
) -> Result<AuthorMove> {
    // `read_old` stands in for the read: a test's way to be the loser of a rename race.
    let old = match read_old {
        Some(o) => Some(o.to_owned()),
        None => store
            .row(store.stmt(
                "author_slug_old",
                "SELECT slug FROM users WHERE id = ?",
                &[bound(id)],
            )?)
            .await?
            .map(|mut r| r.text())
            .transpose()?,
    };
    let none = |old| AuthorMove {
        old,
        stmts: Vec::new(),
    };
    let Some(old_slug) = old.clone().filter(|o| o != new_slug) else {
        return Ok(none(old));
    };
    let langs = store
        .rows(store.stmt(
            "author_slug_langs",
            "SELECT DISTINCT lang FROM posts INDEXED BY posts_author_listing \
             WHERE author_id = ? AND status = 'published' AND kind = 'post' ORDER BY lang",
            &[bound(id)],
        )?)
        .await?
        .iter_mut()
        .map(super::Row::text)
        .collect::<Result<Vec<_>>>()?;
    if langs.is_empty() {
        return Ok(none(old));
    }
    let default = site_lang(store).await?;
    let mut stmts = Vec::new();
    for l in langs {
        let (from, to) = (
            format!("/{l}/author/{old_slug}"),
            format!("/{l}/author/{new_slug}"),
        );
        stmts.extend(put_redirect_stmts(store, &default, &from, &to, now)?);
    }
    Ok(AuthorMove { old, stmts })
}

/// A tag or a series: the table, its reader section and how to find its published posts.
#[derive(Clone, Copy)]
pub(super) enum Taxon {
    Tag,
    Series,
}

impl Taxon {
    pub(super) const fn table(self) -> &'static str {
        match self {
            Self::Tag => "tags",
            Self::Series => "series",
        }
    }

    /// The reader's path segment (`/<lang>/tag/<slug>`, `/<lang>/series/<slug>`), also the
    /// noun of error details.
    pub(super) const fn section(self) -> &'static str {
        match self {
            Self::Tag => "tag",
            Self::Series => "series",
        }
    }

    /// The languages with a page for taxon `?` (published posts of kind `post`), as the reader
    /// decides it (`reader_sql::tag_langs`, `series_langs`).
    const fn langs_sql(self) -> &'static str {
        match self {
            Self::Tag => {
                "SELECT DISTINCT p.lang FROM post_tags pt CROSS JOIN posts p ON p.id = pt.post_id \
                 WHERE pt.tag_id = ? AND p.status = 'published' AND p.kind = 'post' ORDER BY p.lang"
            }
            Self::Series => {
                "SELECT DISTINCT lang FROM posts INDEXED BY posts_series \
                 WHERE series_id = ? AND status = 'published' AND kind = 'post' ORDER BY lang"
            }
        }
    }

    /// The batch statement that aborts unless row `id` still has `slug`.
    pub(super) fn guard_sql(self) -> String {
        format!(
            "EXISTS (SELECT 1 FROM {} WHERE id = ? AND slug = ?)",
            self.table()
        )
    }

    /// The slug of row `id`; `None` when there is none. 1 query.
    pub(super) async fn slug(self, store: &D1Store, id: i64) -> Result<Option<String>> {
        let sql = format!("SELECT slug FROM {} WHERE id = ?", self.table());
        store
            .row(store.stmt("taxon_slug", &sql, &[bound(id)])?)
            .await?
            .map(|mut r| r.text())
            .transpose()
    }
}

/// The statements that keep taxon `of`'s pages working at `new_slug` instead of `old_slug`
/// (a rename, or a merge into another taxon): one row per language `of` has published posts in,
/// `/<lang>/<section>/<old>` -> `/<lang>/<section>/<new>`, written by [`put_redirect_stmts`] as
/// an author's rows are. None when the slugs are equal or there is no such language. Reads the
/// languages and the default language first (2 queries).
pub(super) async fn taxon_redirect_stmts(
    store: &D1Store,
    taxon: Taxon,
    of: i64,
    old_slug: &str,
    new_slug: &str,
    now: i64,
) -> Result<Vec<Stmt>> {
    if old_slug == new_slug {
        return Ok(Vec::new());
    }
    let langs = store
        .rows(store.stmt("taxon_langs", taxon.langs_sql(), &[bound(of)])?)
        .await?
        .iter_mut()
        .map(super::Row::text)
        .collect::<Result<Vec<_>>>()?;
    if langs.is_empty() {
        return Ok(Vec::new());
    }
    let default = site_lang(store).await?;
    let sec = taxon.section();
    let mut stmts = Vec::new();
    for l in langs {
        let (from, to) = (
            format!("/{l}/{sec}/{old_slug}"),
            format!("/{l}/{sec}/{new_slug}"),
        );
        stmts.extend(put_redirect_stmts(store, &default, &from, &to, now)?);
    }
    Ok(stmts)
}

impl D1Store {
    /// The one row of a walk statement ([`walk_sql`]), if any.
    async fn hit(&self, s: Stmt) -> Result<Option<RedirectHit>> {
        self.row(s)
            .await?
            .map(|mut r| {
                Ok(RedirectHit {
                    to: r.text()?,
                    refused: r.int()? != 0,
                })
            })
            .transpose()
    }

    /// `put_redirect`, after deleting the row from `replaces` (both spellings) in the same
    /// batch: a refused write rolls the delete back. Deleting first makes a `replaces` that
    /// is the same row as `from` a plain upsert.
    async fn put_redirect_after(
        &self,
        replaces: Option<&str>,
        from: &str,
        to: &str,
        now: i64,
    ) -> Result<()> {
        let lang = site_lang(self).await?;
        let mut stmts = Vec::new();
        // The owner's rows must not hide a published post: refused while one lives there.
        if let Some((l, slug)) = post_key(&lang, &normalize_from(from)) {
            stmts.push(super::guard(
                self,
                "put_redirect_not_live",
                "NOT EXISTS (SELECT 1 FROM posts WHERE status = 'published' AND lang = ? AND slug = ?)",
                &[text(&l), text(&slug)],
            )?);
        }
        if let Some(old) = replaces {
            // The row as listed too: rows from before every trailing slash was dropped kept one.
            let listed = normalize_to(old);
            let old = normalize_from(old);
            stmts.push(self.stmt(
                "replace_redirect_old",
                "DELETE FROM redirects WHERE from_path IN (?, ?, ?)",
                &[
                    text(&old),
                    text(&other_spelling(&lang, &old)),
                    text(&listed),
                ],
            )?);
        }
        stmts.extend(put_redirect_stmts(self, &lang, from, to, now)?);
        match self.batch_guarded("put_redirect", stmts).await {
            Ok(_) => Ok(()),
            Err(super::Failure::Guard) => Err(from_is_live()),
            Err(super::Failure::Error(e)) => Err(e),
        }
    }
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

    // 1 query: a recursive walk over the primary key, at most MAX_HOPS + 1 steps of <= 2
    // probes. `seen` holds both spellings of every URL visited, like `follow_redirects`.
    async fn find_redirect_hit(
        &self,
        path: &str,
        default_lang: &str,
    ) -> Result<Option<RedirectHit>> {
        let s = self.stmt(
            "find_redirect_hit",
            &walk_sql(false),
            &[
                text(path),
                text(default_lang),
                int(i64::try_from(MAX_HOPS).unwrap_or(5))?,
            ],
        )?;
        self.hit(s).await
    }

    // 1 query, as `find_redirect_hit`; only the owner's redirect edits ask it.
    async fn find_redirect_hit_except(
        &self,
        path: &str,
        default_lang: &str,
        ignore: &str,
    ) -> Result<Option<RedirectHit>> {
        let ignore = normalize_from(ignore);
        let other = other_spelling(default_lang, &ignore);
        let s = self.stmt(
            "find_redirect_hit_except",
            &walk_sql(true),
            &[
                text(path),
                text(default_lang),
                int(i64::try_from(MAX_HOPS).unwrap_or(5))?,
                text(&ignore),
                text(&other),
            ],
        )?;
        self.hit(s).await
    }

    #[cfg(any(test, feature = "contract-tests"))]
    async fn put_redirect_raw(&self, from: &str, to: &str, now: i64) -> Result<()> {
        let put = self.stmt(
            "put_redirect_raw",
            "INSERT INTO redirects (from_path, to_path, created_at) VALUES (?, ?, ?) \
             ON CONFLICT (from_path) DO UPDATE SET to_path = excluded.to_path",
            &[text(from), text(to), int(now)?],
        )?;
        self.batch("put_redirect_raw", vec![put]).await.map(drop)
    }

    async fn put_redirect(&self, from: &str, to: &str, now: i64) -> Result<()> {
        self.put_redirect_after(None, from, to, now).await
    }

    async fn replace_redirect(&self, replaces: &str, from: &str, to: &str, now: i64) -> Result<()> {
        self.put_redirect_after(Some(replaces), from, to, now).await
    }

    async fn delete_redirect(&self, raw: &str) -> Result<()> {
        let lang = site_lang(self).await?;
        let from = normalize_from(raw);
        // The row as listed too: rows from before every trailing slash was dropped kept one
        // (`/old//` was stored as `/old/`), which no request reaches and only this removes.
        let all = [
            text(&from),
            text(&other_spelling(&lang, &from)),
            text(&normalize_to(raw)),
        ];
        let del = self.stmt(
            "delete_redirect",
            "DELETE FROM redirects WHERE from_path IN (?, ?, ?)",
            &all,
        )?;
        self.batch("delete_redirect", vec![del]).await.map(drop)
    }

    // 1 query, on the primary key: one row past the page tells whether more follow.
    async fn redirects_page(
        &self,
        after: Option<&str>,
        limit: u32,
    ) -> Result<(Vec<Redirect>, bool)> {
        let n = limit.min(plumblog_store::MAX_PAGE);
        // Every stored path starts with `/`, so the first page starts after ''.
        let s = self.stmt(
            "redirects_page",
            "SELECT from_path, to_path, created_at FROM redirects WHERE from_path > ? \
             ORDER BY from_path LIMIT ?",
            &[text(after.unwrap_or_default()), int(i64::from(n) + 1)?],
        )?;
        let mut rows: Vec<Redirect> = self
            .rows(s)
            .await?
            .iter_mut()
            .map(read_redirect)
            .collect::<Result<_>>()?;
        let more = rows.len() > n as usize;
        rows.truncate(n as usize);
        Ok((rows, more))
    }

    // 1 query.
    async fn list_redirects(&self) -> Result<Vec<Redirect>> {
        let s = self.stmt(
            "list_redirects",
            "SELECT from_path, to_path, created_at FROM redirects ORDER BY from_path",
            &[],
        )?;
        self.rows(s).await?.iter_mut().map(read_redirect).collect()
    }
}

fn read_redirect(r: &mut super::Row) -> Result<Redirect> {
    Ok(Redirect {
        from_path: r.text()?,
        to_path: r.text()?,
        created_at: r.int()?,
    })
}

#[cfg(test)]
mod tests {
    use plumblog_store::other_spelling;
    use rusqlite::Connection;

    use super::{encoded_sql, other_sql};

    /// The paths SQL builds from stored slugs must be the ones Rust writes rows under.
    #[test]
    fn encoded_sql_matches_encode_path() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE p (slug TEXT)").unwrap();
        let sql = format!("SELECT {} FROM p", encoded_sql("slug"));
        for s in [
            "hello-world",
            "a--b",
            "\u{65e5}\u{672c}\u{8a9e}",
            "\u{43f}\u{440}\u{438}\u{432}\u{435}\u{442}-\u{43c}\u{438}\u{440}",
            "\u{645}\u{631}\u{62d}\u{628}\u{627}-\u{628}\u{627}\u{644}\u{639}\u{627}\u{644}\u{645}",
            "\u{928}\u{92e}\u{938}\u{94d}\u{924}\u{947}",
            "a-\u{e9}-1",
            "\u{10348}-x",
        ] {
            c.execute("DELETE FROM p", []).unwrap();
            c.execute("INSERT INTO p VALUES (?1)", [s]).unwrap();
            let got: String = c.query_row(&sql, [], |r| r.get(0)).unwrap();
            assert_eq!(got, plumblog_model::slug::encode_path(s), "{s}");
        }
    }

    /// The SQL the reader's walk uses and the Rust the memory store and the writes use must
    /// agree on every shape of path, or the stores would follow different rows.
    #[test]
    fn other_sql_matches_other_spelling() {
        let c = Connection::open_in_memory().unwrap();
        let sql = format!("SELECT {}", other_sql("?1"));
        let paths = [
            "/",
            "/a",
            "/en",
            "/en/",
            "/en/a",
            "/en/a/b",
            "/vi/a",
            "/enigma",
            "/a/",
            "/a/b",
            "/author",
            "/author/",
            "/author/mai",
            "/author/mai/x",
            "/en/author/mai",
            "/en/author/mai/x",
            "/vi/author/mai",
            "/tag",
            "/tag/",
            "/tag/rust",
            "/tag/rust/page/2",
            "/en/tag",
            "/en/tag/rust",
            "/en/tag/rust/x",
            "/vi/tag/rust",
            "/series/go",
            "/en/series/go",
            "/es-419/series/go",
            "/vi/series/go",
            "/tags/rust",
            "/en/tags/rust",
            "/series",
            "/en/series",
            "/authors/x",
        ];
        for lang in ["en", "vi", "es-419"] {
            for p in paths {
                let got: Option<String> = c.query_row(&sql, [p, lang], |r| r.get(0)).unwrap();
                assert_eq!(
                    got.unwrap_or_else(|| p.to_owned()),
                    other_spelling(lang, p),
                    "{lang} {p}"
                );
            }
        }
    }
}
