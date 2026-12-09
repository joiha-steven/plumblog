//! Reader search (`/search?q=`): one store query per search. `crates/worker/js/entry.mjs` keeps
//! anonymous 200s in the Cache API under the page key plus the [`clean`] query, so every query
//! sharing a key renders the same page (`tools/worker-test/search-cache.test.mjs`).
//! The FTS query is built by `plumblog_store::search::to_fts_query`, which quotes every word.

use super::source::Settings;
use super::{PageResult, Pages};
use plumblog_markdown::Rendered;
use plumblog_render::{Body, Post};
use plumblog_store::{PostSummary, search};

/// Longest query kept, in characters. The store keeps at most `search::MAX_QUERY_WORDS`
/// words anyway; this bounds the work and the text echoed on the page.
pub const MAX_QUERY_CHARS: usize = 100;
/// Most results shown: one page, rendered well inside the CPU budget. A wider query is
/// told to add a word rather than paged.
pub const RESULT_LIMIT: usize = 20;

/// Where search reads from: `db::Db` over D1 in the Worker, over the in-memory store in host
/// tests.
// Workers are single-threaded, so futures need not be `Send` (see auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait SearchSource {
    async fn search(
        &self,
        lang: &str,
        query: &str,
        limit: u32,
    ) -> std::result::Result<Vec<PostSummary>, String>;
    /// As [`SearchSource::search`] for `multilang` = `by_lang`: posts written in `lang` only.
    /// The default is `search`, for sources that hold one language.
    async fn search_native(
        &self,
        lang: &str,
        query: &str,
        limit: u32,
    ) -> std::result::Result<Vec<PostSummary>, String> {
        self.search(lang, query, limit).await
    }
    /// The tags among `ids` (1 query), for the hits' primary tags. The default has none, for
    /// sources without a store.
    async fn tags_by_ids(
        &self,
        _ids: &[plumblog_model::TagId],
    ) -> std::result::Result<Vec<plumblog_store::Tag>, String> {
        Ok(Vec::new())
    }
}

/// The query as shown and searched: whitespace runs as one space, trimmed, at most
/// [`MAX_QUERY_CHARS`] characters, case kept (the store matches case-insensitively). entry.mjs
/// `norm` repeats these steps for the cache key: change both.
pub fn clean(raw: &str) -> String {
    let q = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    match q.char_indices().nth(MAX_QUERY_CHARS) {
        Some((i, _)) => q[..i].trim_end().to_owned(),
        None => q,
    }
}

impl<S: super::source::ReaderSource> Pages<'_, S> {
    /// Empty or word-less queries show the form (or "nothing found") without a store query.
    pub(super) async fn search(
        &self,
        from: &impl SearchSource,
        raw: &str,
        lang: &str,
    ) -> PageResult {
        let query = &clean(raw);
        let mut found = if search::query_words(query).is_empty() {
            Vec::new()
        } else {
            let limit = u32::try_from(RESULT_LIMIT + 1).unwrap_or(u32::MAX);
            if self.settings.one_language() {
                from.search(lang, query, limit).await?
            } else {
                from.search_native(lang, query, limit).await?
            }
        };
        let more = found.len() > RESULT_LIMIT;
        found.truncate(RESULT_LIMIT);
        let tags = tags_of(from, &found).await?;
        let posts: Vec<Post> = found
            .iter()
            .map(|s| to_render(s, self.settings, &tags))
            .collect();
        let refs: Vec<&Post> = posts.iter().collect();
        // The header menu is read here, by the pages that print it only.
        self.ensure_menu().await;
        self.render_in(
            lang,
            &Body::Search {
                query,
                posts: &refs,
                more,
            },
            &[],
        )
        .map(Some)
    }
}

/// The tags of the hits' first tag ids: 1 more query, none when no hit has a tag. Only the
/// primary tag is shown on a hit, so only that one is read.
pub(super) async fn tags_of(
    from: &impl SearchSource,
    found: &[PostSummary],
) -> std::result::Result<Vec<plumblog_store::Tag>, String> {
    let mut ids: Vec<plumblog_model::TagId> = found
        .iter()
        .filter_map(|s| s.tag_ids.first().copied())
        .collect();
    ids.sort_unstable_by_key(|t| t.0);
    ids.dedup();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    from.tags_by_ids(&ids).await
}

/// A search hit as a list entry. Only its primary tag is filled (`tags` stays empty).
pub(super) fn to_render(
    s: &PostSummary,
    settings: &Settings,
    tags: &[plumblog_store::Tag],
) -> Post {
    let default_lang = settings.lang.as_str();
    let taxon_lang = if settings.one_language() {
        default_lang
    } else {
        s.lang.as_str()
    };
    let primary = s
        .tag_ids
        .first()
        .and_then(|id| tags.iter().find(|t| t.id == *id))
        .and_then(|t| {
            let t = super::source::Tag {
                id: t.id,
                slug: t.slug.clone(),
                name: t.name.clone(),
            };
            super::sections::primary(&[t], taxon_lang, default_lang)
        });
    Post {
        url: settings.post_url(&s.lang, &s.slug),
        title: s.title.clone(),
        lang: s.lang.clone(),
        // The store keeps milliseconds; pages use seconds.
        published_at: s.published_at.unwrap_or(s.created_at).div_euclid(1000),
        pinned: false,
        excerpt: (!s.excerpt.trim().is_empty()).then(|| s.excerpt.clone()),
        body: Rendered {
            reading_minutes: u32::try_from(s.reading_minutes).unwrap_or(0),
            ..Rendered::default()
        },
        tags: Vec::new(),
        primary_tag: primary,
        cover: None,
        thumb: None,
        media: std::collections::BTreeMap::default(),
        translations: Vec::new(),
        notices: Vec::new(),
        series: None,
        related: Vec::new(),
        author: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_QUERY_CHARS, clean};

    #[test]
    fn queries_are_trimmed_and_capped_on_a_char_boundary() {
        assert_eq!(clean("  da lat  "), "da lat");
        let long = "\u{0111}".repeat(MAX_QUERY_CHARS + 50);
        assert_eq!(clean(&long).chars().count(), MAX_QUERY_CHARS);
        assert_eq!(clean(""), "");
    }

    #[test]
    fn queries_are_collapsed_before_the_cap_and_keep_their_case() {
        assert_eq!(clean(" Da\t\u{3000}\u{85}LAT\n"), "Da LAT");
        // U+FEFF is no whitespace (entry.mjs must not treat it as one either).
        assert_eq!(clean("\u{feff}A"), "\u{feff}A");
        assert_eq!(
            clean("\u{110}\u{e0} L\u{1ea1}t"),
            "\u{110}\u{e0} L\u{1ea1}t"
        );
        // A cut on a space leaves no trailing space.
        assert_eq!(clean(&format!("{} bc", "a".repeat(99))), "a".repeat(99));
    }
}
