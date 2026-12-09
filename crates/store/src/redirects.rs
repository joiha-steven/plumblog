//! Old URL -> new URL (`redirects`).

use plumblog_model::Result;

/// A row of `redirects`. Paths start with `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Redirect {
    pub from_path: String,
    pub to_path: String,
    pub created_at: i64,
}

// Workers are single-threaded, so futures need not be `Send` (see plumblog_auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait RedirectStore {
    /// The target of `path`, if redirected.
    async fn find_redirect(&self, path: &str) -> Result<Option<String>>;
    /// The reader's 404 lookup, in one statement: follows the rows from `path` (each URL as
    /// `/<slug>` or `/<default_lang>/<slug>`) up to [`MAX_HOPS`] and answers the last target,
    /// or `refused` on a cycle or a longer chain. `None` when `path` has no row.
    async fn find_redirect_hit(
        &self,
        path: &str,
        default_lang: &str,
    ) -> Result<Option<RedirectHit>>;
    /// `InvalidInput` if `from == to`. Upserts `from -> to` (`created_at = now`), rewrites
    /// every redirect that pointed to `from` to point to `to` (no chains) and deletes the
    /// redirect from `to`, if any (no loops). One atomic write; bumps the content version
    /// (reader responses depend on redirects).
    async fn put_redirect(&self, from: &str, to: &str, now: i64) -> Result<()>;
    /// An edit: deletes the row from `replaces` (either spelling) and writes `from -> to` as
    /// [`Self::put_redirect`] does, in one atomic write with one bump, so a refused write
    /// keeps the old row. `replaces` naming the same row as `from` is a plain upsert; one
    /// without a row only writes.
    async fn replace_redirect(&self, replaces: &str, from: &str, to: &str, now: i64) -> Result<()>;
    /// [`Self::find_redirect_hit`] as if the row from `ignore` (either spelling) were gone:
    /// the loop check of an edit that replaces that row.
    async fn find_redirect_hit_except(
        &self,
        path: &str,
        default_lang: &str,
        ignore: &str,
    ) -> Result<Option<RedirectHit>>;
    /// Writes one row exactly as given: no normalizing, no collapsing, bumps the version.
    /// Only for tests that need rows an older build could have written; never call it
    /// from a request.
    /// Exists only in test builds (feature `test-seed`); a store that does not override it refuses.
    #[cfg(any(test, feature = "test-seed"))]
    async fn put_redirect_raw(&self, from: &str, to: &str, now: i64) -> Result<()> {
        let _ = (from, to, now);
        Err(plumblog_model::Error::new(
            plumblog_model::ErrorCode::InvalidInput,
            "put_redirect_raw is not supported by this store",
        ))
    }
    /// Absent path is Ok and does not bump; otherwise bumps the content version.
    async fn delete_redirect(&self, from: &str) -> Result<()>;
    /// Ordered by `from_path`.
    async fn list_redirects(&self) -> Result<Vec<Redirect>>;
    /// Rows with `from_path` strictly after `after`, ordered by `from_path`; at most `limit`
    /// (capped at [`crate::MAX_PAGE`]) and whether more follow. 1 query, on the primary key.
    async fn redirects_page(
        &self,
        after: Option<&str>,
        limit: u32,
    ) -> Result<(Vec<Redirect>, bool)>;
}

/// Redirects the reader follows for one request, at most.
pub const MAX_HOPS: usize = 5;

/// What the reader's 404 lookup found: where the chain of rows from the request ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedirectHit {
    /// The last target.
    pub to: String,
    /// The chain came back to a URL it had visited, or ran past [`MAX_HOPS`]: not followed.
    pub refused: bool,
}

/// Follows rows from `path` through `get`, both spellings of each URL (exact first), exactly
/// as the D1 statement does: the memory store and the contract share this definition.
pub fn follow_redirects(
    default_lang: &str,
    path: &str,
    get: impl Fn(&str) -> Option<String>,
) -> Option<RedirectHit> {
    let mut seen = vec![path.to_owned(), other_spelling(default_lang, path)];
    let mut cur = path.to_owned();
    let mut hops = 0;
    loop {
        let Some(to) = get(&cur).or_else(|| get(&other_spelling(default_lang, &cur))) else {
            return (hops > 0).then_some(RedirectHit {
                to: cur,
                refused: false,
            });
        };
        hops += 1;
        if hops > MAX_HOPS || seen.contains(&to) {
            return Some(RedirectHit { to, refused: true });
        }
        seen.push(to.clone());
        seen.push(other_spelling(default_lang, &to));
        cur = to;
    }
}

/// The one URL encoder ([`plumblog_model::slug::encode_path`]): a stored path equals the path
/// the reader sees and the links it builds.
fn encode(path: &str) -> String {
    plumblog_model::slug::encode_path(path)
}

/// A row's `from_path` as the reader matches it: encoded as requests arrive, no trailing
/// slashes (the reader strips them before the lookup). Nothing else changes, so the owner's
/// paths stay as given and a language-scoped row keeps its `/<lang>/` prefix.
#[must_use]
pub fn normalize_from(path: &str) -> String {
    let mut out = encode(path);
    // Every one: the reader turns `/old/` into `/old` before any lookup, so a row ending in
    // `/` could never fire.
    while out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    out
}

/// The stored keys a delete or an edit of `raw` (a `from` as typed or as the list showed it) may
/// remove: `listed` is `raw` as stored rows are spelled, `row` the normalized row and `other` its
/// other spelling. When `listed` differs from `row` (a trailing slash) and a row is stored under
/// `listed` (an older build kept `/old//` as `/old/`), only that stale row goes, never the live
/// `/old` beside it; otherwise `row` and `other` go, as for any spelling of the path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowKeys {
    pub listed: String,
    pub row: String,
    pub other: String,
}

#[must_use]
pub fn rows_for(default_lang: &str, raw: &str) -> RowKeys {
    let row = normalize_from(raw);
    RowKeys {
        listed: normalize_to(raw),
        other: other_spelling(default_lang, &row),
        row,
    }
}

impl RowKeys {
    /// The keys to remove, given whether a row is stored under `listed`.
    #[must_use]
    pub fn to_remove(&self, listed_stored: bool) -> Vec<&str> {
        if listed_stored && self.listed != self.row {
            vec![&self.listed]
        } else {
            vec![&self.row, &self.other]
        }
    }
}

/// A row's `to_path`: only encoded. A trailing slash or a query is part of the target
/// (`/vi/`, `/search?q=a/`), so it is never stripped.
#[must_use]
pub fn normalize_to(path: &str) -> String {
    encode(path)
}

/// The reader sections whose `/<section>/<slug>` page is also `/<default lang>/<section>/<slug>`.
pub const SECTIONS: [&str; 3] = ["author", "tag", "series"];

/// The same URL in its other spelling: `/<slug>` is `/<default lang>/<slug>` and
/// `/<section>/<slug>` ([`SECTIONS`]) is `/<default lang>/<section>/<slug>`, and back. The path
/// itself when it has no other (any other language, any deeper path).
#[must_use]
pub fn other_spelling(default_lang: &str, path: &str) -> String {
    let single = |s: &str| !s.is_empty() && !s.contains('/');
    let section = |r: &str| {
        r.split_once('/')
            .is_some_and(|(sec, slug)| SECTIONS.contains(&sec) && single(slug))
    };
    let Some(rest) = path.strip_prefix('/') else {
        return path.to_owned();
    };
    if single(rest) || section(rest) {
        return format!("/{default_lang}/{rest}");
    }
    match rest
        .strip_prefix(default_lang)
        .and_then(|r| r.strip_prefix('/'))
    {
        Some(r) if single(r) || section(r) => format!("/{r}"),
        _ => path.to_owned(),
    }
}

/// The `(lang, slug)` of the post a path would be: `/<slug>` is the default language's,
/// `/<lang>/<slug>` another's; `None` for any other shape (a deeper path, an author URL...)
/// or a slug that does not decode. The slug is decoded, as posts store it.
#[must_use]
pub fn post_key(default_lang: &str, path: &str) -> Option<(String, String)> {
    let single = |s: &str| !s.is_empty() && !s.contains('/');
    let rest = path.strip_prefix('/')?;
    let (lang, slug) = if single(rest) {
        (default_lang, rest)
    } else {
        let (lang, slug) = rest.split_once('/')?;
        if !(plumblog_model::is_lang(lang) && single(slug)) {
            return None;
        }
        (lang, slug)
    };
    let slug = plumblog_model::slug::decode_segment(slug)?;
    Some((lang.to_owned(), slug))
}

/// The error of a redirect away from a published post's path.
#[must_use]
pub fn from_is_live() -> plumblog_model::Error {
    plumblog_model::Error::new(
        plumblog_model::ErrorCode::RedirectFromLive,
        "from: a published page lives at this address",
    )
    .at("from")
}

/// The default language from the stored `site_lang` JSON (`"vi"`), as the reader reads it:
/// the stored value when it is a language code ([`plumblog_model::is_lang`]), else `en`.
#[must_use]
pub fn default_lang(value_json: Option<&str>) -> String {
    value_json
        .and_then(|v| v.strip_prefix('"')?.strip_suffix('"'))
        .filter(|l| plumblog_model::is_lang(l))
        .map_or_else(|| "en".to_owned(), str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::{default_lang, normalize_from, normalize_to, other_spelling, rows_for};

    /// Found by the `redirects` fuzz target: one slash popped left `/old//` stored as `/old/`,
    /// which no request reaches (`/old/` is a 301 to `/old` before any lookup), so the
    /// owner's redirect never fired.
    #[test]
    fn from_drops_every_trailing_slash_and_is_stable() {
        assert_eq!(normalize_from("/old//"), "/old");
        assert_eq!(normalize_from("/old///"), "/old");
        assert_eq!(normalize_from("/"), "/");
        for p in ["/old//", "/a/b//", "/\0/\0//", "/"] {
            let once = normalize_from(p);
            assert_eq!(normalize_from(&once), once, "{p:?}");
        }
    }

    #[test]
    fn a_stale_listed_row_is_removed_alone() {
        let k = rows_for("en", "/x/");
        assert_eq!(
            (k.listed.as_str(), k.row.as_str(), k.other.as_str()),
            ("/x/", "/x", "/en/x")
        );
        assert_eq!(k.to_remove(true), ["/x/"], "a stale /x/ goes alone");
        assert_eq!(
            k.to_remove(false),
            ["/x", "/en/x"],
            "no stale row: /x/ means the live /x"
        );
        let k = rows_for("en", "/x");
        assert_eq!(k.to_remove(true), ["/x", "/en/x"]);
        assert_eq!(rows_for("en", "/en/x").to_remove(false), ["/en/x", "/x"]);
        assert_eq!(
            rows_for("en", "/b\u{e0}i").to_remove(false),
            ["/b%C3%A0i", "/en/b%C3%A0i"]
        );
    }

    #[test]
    fn from_is_normalized_and_to_only_encoded() {
        assert_eq!(normalize_from("/old/"), "/old");
        assert_eq!(normalize_from("/"), "/");
        assert_eq!(normalize_from("/en/a"), "/en/a");
        assert_eq!(normalize_from("/b\u{e0}i"), "/b%C3%A0i");
        assert_eq!(normalize_from("/c%c3%a0/"), "/c%C3%A0");
        assert_eq!(normalize_from("/100%"), "/100%");
        assert_eq!(normalize_to("/vi/"), "/vi/");
        assert_eq!(normalize_to("/search?q=a/"), "/search?q=a/");
        assert_eq!(normalize_to("/b\u{e0}i"), "/b%C3%A0i");
    }

    #[test]
    fn a_url_has_at_most_two_spellings() {
        assert_eq!(other_spelling("en", "/a"), "/en/a");
        assert_eq!(other_spelling("en", "/en/a"), "/a");
        assert_eq!(other_spelling("en", "/vi/a"), "/vi/a");
        assert_eq!(other_spelling("en", "/en/a/b"), "/en/a/b");
        assert_eq!(other_spelling("en", "/enigma"), "/en/enigma");
        assert_eq!(other_spelling("en", "/"), "/");
        assert_eq!(other_spelling("en", "/author/mai"), "/en/author/mai");
        assert_eq!(other_spelling("en", "/en/author/mai"), "/author/mai");
        assert_eq!(other_spelling("en", "/vi/author/mai"), "/vi/author/mai");
        assert_eq!(other_spelling("en", "/author/mai/x"), "/author/mai/x");
        assert_eq!(other_spelling("en", "/tag/rust"), "/en/tag/rust");
        assert_eq!(other_spelling("en", "/en/tag/rust"), "/tag/rust");
        assert_eq!(other_spelling("en", "/vi/tag/rust"), "/vi/tag/rust");
        assert_eq!(other_spelling("en", "/tag/rust/page/2"), "/tag/rust/page/2");
        assert_eq!(other_spelling("en", "/series/go"), "/en/series/go");
        assert_eq!(other_spelling("vi", "/vi/series/go"), "/series/go");
        assert_eq!(other_spelling("en", "/en/series/go/x"), "/en/series/go/x");
        assert_eq!(other_spelling("en", "/tags/rust"), "/tags/rust");
        assert_eq!(other_spelling("en", "/tag"), "/en/tag");
        assert_eq!(other_spelling("en", "/en/tag"), "/tag");
        assert_eq!(other_spelling("en", "/tag/"), "/tag/");
    }

    #[test]
    fn the_default_language_reads_like_the_reader() {
        assert_eq!(default_lang(Some("\"vi\"")), "vi");
        assert_eq!(default_lang(Some("\"es-419\"")), "es-419");
        assert_eq!(default_lang(Some("\"EN\"")), "en");
        assert_eq!(default_lang(Some("\"e\"")), "en");
        assert_eq!(default_lang(Some("42")), "en");
        assert_eq!(default_lang(None), "en");
    }
}
