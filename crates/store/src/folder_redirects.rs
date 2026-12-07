//! Folder redirects (`redirect_prefixes`): every missing page under `/old/` goes elsewhere,
//! for the URL shapes an old blog had and plumblog does not (`/category/<name>`).

use plumblog_model::Result;

use crate::{Redirect, normalize_from, normalize_to};

/// Folder rules a site may hold: enough for every section an old blog had, and few enough
/// that an edit checks the whole set for loops in memory.
pub const MAX_FOLDER_RULES: usize = 50;

/// Folders of one request probed at most, from the top: rules sit near the root
/// (`/category/`), and a deep junk path must not grow the reader's query.
pub const MAX_FOLDER_DEPTH: usize = 8;

// Workers are single-threaded, so futures need not be `Send` (see plumblog_auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait FolderRedirectStore {
    /// The rule of the first folder in `folders` that has one, as [`folders_of`] orders them
    /// (deepest first), with `from_path` the folder (`/category/`). 1 query, on the primary key.
    async fn find_folder_redirect(&self, folders: &[&str]) -> Result<Option<Redirect>>;
    /// Upserts `folder -> to` (both as [`folder_rule`] makes them); with `replaces` (a folder)
    /// that row goes in the same write. `RedirectLimit` when [`MAX_FOLDER_RULES`] exist and
    /// `folder` is new, checked in the same write. Bumps the content version.
    async fn put_folder_redirect(
        &self,
        replaces: Option<&str>,
        folder: &str,
        to: &str,
        now: i64,
    ) -> Result<()>;
    /// Absent folder is Ok and does not bump; otherwise bumps the content version.
    async fn delete_folder_redirect(&self, folder: &str) -> Result<()>;
    /// Every rule, ordered by folder; at most [`MAX_FOLDER_RULES`]. 1 query.
    async fn list_folder_redirects(&self) -> Result<Vec<Redirect>>;
}

/// Whether a redirect's `from` is a folder rule (`/category/*`).
#[must_use]
pub fn is_folder_rule(from: &str) -> bool {
    from.ends_with("/*")
}

/// `(folder, to)` as stored, from an owner's `from` (`/category/*`) and `to` (`/tag/*` keeps
/// the rest of the path, any other path takes the whole folder): encoded like exact rows.
/// `None` when `from` is no folder below the root, or a `*` sits anywhere but at the end of
/// `from`, or of `to` after a `/` (whose kept rest then takes no `?` or `#` before it).
#[must_use]
pub fn folder_rule(from: &str, to: &str) -> Option<(String, String)> {
    let folder = from
        .strip_suffix("/*")
        .filter(|f| !f.is_empty() && !f.contains('*'))?;
    let to = match to.strip_suffix("/*") {
        Some(base) if !base.contains(['*', '?', '#']) => format!("{}/*", normalize_from(base)),
        Some(_) => return None,
        None if to.contains('*') => return None,
        None => normalize_to(to),
    };
    Some((format!("{}/", normalize_from(folder)), to))
}

/// The folders `path` lies strictly under (a page, not the folder itself), deepest first,
/// at most [`MAX_FOLDER_DEPTH`] from the top: `/a/b/c` -> `/a/b/`, `/a/`.
#[must_use]
pub fn folders_of(path: &str) -> Vec<&str> {
    // A plain loop: the iterator chain it replaced cost ~1 KB of worker wasm.
    let mut out: Vec<&str> = Vec::new();
    for (i, b) in path.bytes().enumerate().skip(1) {
        if b == b'/' && i + 1 < path.len() && out.len() < MAX_FOLDER_DEPTH {
            out.push(&path[..=i]);
        }
    }
    out.reverse();
    out
}

/// Where a rule sends `path` (which lies under `folder`). A kept rest drops its trailing
/// `/`, as reader URLs have none (`/category/news/` -> `/tag/news`).
#[must_use]
pub fn folder_target(folder: &str, to: &str, path: &str) -> String {
    match to.strip_suffix('*') {
        Some(base) => {
            let rest = path.get(folder.len()..).unwrap_or_default();
            format!("{base}{}", rest.trim_end_matches('/'))
        }
        None => to.to_owned(),
    }
}

/// Where the reader's folder lookup sends `path` (stored spelling) under `rules` as stored:
/// the deepest ruled folder it lies under. For write-side walks over exact rows and rules.
#[must_use]
pub fn folder_hop(rules: &[(String, String)], path: &str) -> Option<String> {
    folders_of(path).into_iter().find_map(|f| {
        rules
            .iter()
            .find(|(from, _)| from == f)
            .map(|(_, to)| folder_target(f, to, path))
    })
}

/// A pair of rules where every visitor of the first is sent into the second's folder (a loop
/// or a chain the reader never follows): its target, or the base its kept rest follows, lies
/// under that folder. `rules` are `(folder, to)` as stored; the first such pair, as folders.
/// A target that only some paths carry into a folder (`/a/*` -> `/b/*` beside `/b/x/*`) is
/// left to the reader, which refuses a folder hop into another rule.
#[must_use]
pub fn folder_conflict(rules: &[(String, String)]) -> Option<(String, String)> {
    for (from, to) in rules {
        for (folder, _) in rules {
            let lands = match to.strip_suffix('*') {
                Some(base) => base.starts_with(folder.as_str()),
                None => to.len() > folder.len() && to.starts_with(folder.as_str()),
            };
            if lands {
                return Some((from.clone(), folder.clone()));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(r: &[(&str, &str)]) -> Vec<(String, String)> {
        r.iter().map(|(f, t)| folder_rule(f, t).unwrap()).collect()
    }

    #[test]
    fn a_folder_rule_is_encoded_and_keeps_its_star() {
        assert_eq!(
            folder_rule("/ch\u{1ee7}-\u{111}\u{1ec1}/*", "/tag/*"),
            Some(("/ch%E1%BB%A7-%C4%91%E1%BB%81/".into(), "/tag/*".into()))
        );
        assert_eq!(
            folder_rule("/shop/*", "/"),
            Some(("/shop/".into(), "/".into()))
        );
        for (from, to) in [
            ("/*", "/"),
            ("/shop", "/"),
            ("/shop*", "/"),
            ("/a*/*", "/"),
            ("/shop/*", "/x*"),
            ("/shop/*", "/x/*/*"),
            ("/shop/*", "/x?a=/*"),
        ] {
            assert_eq!(folder_rule(from, to), None, "{from} -> {to}");
        }
    }

    #[test]
    fn folders_are_listed_deepest_first_and_bounded() {
        assert_eq!(folders_of("/category/a/b"), ["/category/a/", "/category/"]);
        assert_eq!(folders_of("/category/a/"), ["/category/"]);
        assert!(folders_of("/about").is_empty());
        assert!(folders_of("/").is_empty());
        let deep = "/a".repeat(40);
        let found = folders_of(&deep);
        assert_eq!(found.len(), MAX_FOLDER_DEPTH);
        assert_eq!(found.last(), Some(&"/a/"));
    }

    #[test]
    fn a_target_keeps_the_rest_only_with_a_star() {
        assert_eq!(
            folder_target("/category/", "/tag/*", "/category/news/x"),
            "/tag/news/x"
        );
        assert_eq!(
            folder_target("/category/", "/tag/*", "/category/news/"),
            "/tag/news"
        );
        assert_eq!(folder_target("/shop/", "/", "/shop/cart"), "/");
    }

    #[test]
    fn a_hop_takes_the_deepest_rule() {
        let r = rules(&[("/a/*", "/c"), ("/a/b/*", "/d/*")]);
        assert_eq!(folder_hop(&r, "/a/x").as_deref(), Some("/c"));
        assert_eq!(folder_hop(&r, "/a/b/y").as_deref(), Some("/d/y"));
        assert_eq!(folder_hop(&r, "/a"), None);
        assert_eq!(folder_hop(&r, "/z/x"), None);
    }

    #[test]
    fn rules_that_lead_into_a_folder_rule_conflict() {
        assert_eq!(folder_conflict(&rules(&[("/category/*", "/tag/*")])), None);
        // Only some paths reach `/b/x/`: the reader refuses those hops.
        for set in [
            &[("/a/*", "/b/*"), ("/c/*", "/about")][..],
            &[("/a/*", "/b/*"), ("/b/x/*", "/")],
            &[("/blog/*", "/*")],
        ] {
            assert_eq!(folder_conflict(&rules(set)), None, "{set:?}");
        }
        for set in [
            &[("/a/*", "/a/b/*")][..],
            &[("/a/*", "/b/*"), ("/b/*", "/c/*")],
            &[("/a/*", "/b/page"), ("/b/*", "/")],
        ] {
            assert!(folder_conflict(&rules(set)).is_some(), "{set:?}");
        }
    }
}
