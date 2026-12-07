//! Reader reads: published posts only, in the orders D1 uses.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use plumblog_model::zone::Zone;
use plumblog_model::{PostId, Result, SeriesId, TagId, UserId};

use super::{MemoryStore, State, count};
use crate::{
    Media, Post, PostKind, PostStatus, PostSummary, READER_MAX_OFFSET, READER_SITEMAP_MAX,
    RELATED_PER_TAG, RELATED_TAGS, ReaderAuthor, ReaderCover, ReaderFilter, ReaderIndexPresence,
    ReaderLink, ReaderNeighbours, ReaderPage, ReaderPost, ReaderRelated, ReaderRow, ReaderSeries,
    ReaderSitemapRow, ReaderSlugsTaken, ReaderStore, ReaderTag, ReaderTaxonCount, ReaderTaxonPage,
    ReaderYearCount, Tag, page_len, year_bounds_in, year_of_in,
};

/// The cover of `p` as the post page and listings read it (`media` by primary key).
fn cover_of(s: &State, p: &Post) -> Option<ReaderCover> {
    let m = s.media.get(&p.cover_media_id?)?;
    Some(ReaderCover {
        id: m.id,
        r2_key: m.r2_key.clone(),
        width: m.width,
        height: m.height,
        alt: m.alt.clone(),
        variants_json: m.variants_json.clone(),
        mime: m.mime.clone(),
        bytes: m.bytes,
    })
}

/// The `limit` tags (or series) with most posts; ties keep the older one first.
fn most_used(mut found: Vec<ReaderTaxonCount>, limit: u32) -> Vec<ReaderTaxonCount> {
    found.sort_by_key(|c| Reverse(c.count));
    found.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    found
}

/// `(entries, native)` of a tag or series in `lang`: how many of the language's
/// representatives `shown` match (the listing's total), and how many of those are written in
/// `lang` (none: the page is a 404 there, and the index leaves it out).
fn tally(shown: &[&Post], lang: &str, matches: impl Fn(&Post) -> bool) -> (usize, usize) {
    shown
        .iter()
        .filter(|p| matches(p))
        .fold((0, 0), |(n, k), p| (n + 1, k + usize::from(p.lang == lang)))
}

fn count_of(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

fn listed(p: &Post) -> bool {
    p.status == PostStatus::Published && p.kind == PostKind::Post
}

fn link(p: &Post) -> ReaderLink {
    ReaderLink {
        lang: p.lang.clone(),
        slug: p.slug.clone(),
        title: p.title.clone(),
    }
}

/// `(published_at, id)`: the date order every reader list uses.
fn date_key(p: &Post) -> (i64, PostId) {
    (p.published_at.unwrap_or(i64::MIN), p.id)
}

/// The language of a listing that shows each translation group once (see `ReaderFilter`).
fn grouped(filter: ReaderFilter<'_>) -> Option<&str> {
    match filter {
        ReaderFilter::Home(l)
        | ReaderFilter::Tag(_, l)
        | ReaderFilter::Series(_, l)
        | ReaderFilter::Author(_, l) => Some(l),
        ReaderFilter::Lang(_)
        | ReaderFilter::Year(..)
        | ReaderFilter::Reps(_)
        | ReaderFilter::YearReps(..)
        | ReaderFilter::NativeHome(_)
        | ReaderFilter::NativeTag(..)
        | ReaderFilter::NativeSeries(..)
        | ReaderFilter::NativeAuthor(..)
        | ReaderFilter::NativeYear(..) => None,
    }
}

/// Each translation group's representative for `lang` among `candidates` (the rule on
/// `ReaderFilter`): the group's row in `lang`, else its smallest id. Unordered.
pub(super) fn representatives<'p>(
    candidates: impl IntoIterator<Item = &'p Post>,
    lang: &str,
) -> Vec<&'p Post> {
    let rank = |p: &Post| (p.lang == lang, Reverse(p.id));
    let mut best: BTreeMap<PostId, &Post> = BTreeMap::new();
    for p in candidates {
        best.entry(p.translation_group)
            .and_modify(|b| {
                if rank(p) > rank(b) {
                    *b = p;
                }
            })
            .or_insert(p);
    }
    best.into_values().collect()
}

impl State {
    /// [`representatives`] as D1's listing tables hold them (migration 0028): while multilang
    /// is `"by_lang"` they keep no fallback row, so only posts written in `lang` are there.
    fn listing_reps(&self, lang: &str) -> Vec<&Post> {
        let strict = self
            .settings
            .get("multilang")
            .is_some_and(|(v, _)| v.trim() == "\"by_lang\"");
        representatives(
            self.posts
                .values()
                .filter(|p| listed(p) && (!strict || p.lang == lang)),
            lang,
        )
    }

    fn slug_taken(&self, lang: &str, slug: &str) -> bool {
        self.posts
            .values()
            .any(|p| p.status == PostStatus::Published && p.lang == lang && p.slug == slug)
    }

    /// A published row with what the post page reads beside it.
    fn reader_full(&self, p: &Post) -> ReaderPost {
        let s = self;
        ReaderPost {
            post: p.clone(),
            tags: s.reader_tags_of(p),
            author: s.users.get(&p.author_id).map(|u| ReaderAuthor {
                id: u.id,
                slug: u.slug.clone(),
                display_name: u.display_name.clone(),
            }),
            series: p
                .series_id
                .and_then(|id| s.series.get(&id))
                .map(|x| ReaderSeries {
                    slug: x.slug.clone(),
                    title: x.title.clone(),
                }),
            cover: cover_of(s, p),
        }
    }

    /// Whether `p` stands for its group for `main`: it is written in `main`, or no other
    /// published row of its kind is in `main` or older (the rule on `ReaderFilter`).
    pub(super) fn represents(&self, p: &Post, main: &str) -> bool {
        p.lang == main
            || !self.posts.values().any(|o| {
                o.translation_group == p.translation_group
                    && o.status == PostStatus::Published
                    && o.kind == p.kind
                    && (o.lang == main || o.id < p.id)
            })
    }

    /// The listed posts that pass `keep`, counted per year in `zone` (years outside 1..=9999
    /// left out), newest year first.
    fn year_counts(&self, zone: Zone, keep: impl Fn(&Post) -> bool) -> Vec<ReaderYearCount> {
        let mut years: BTreeMap<i32, u64> = BTreeMap::default();
        for p in self.posts.values().filter(|p| listed(p) && keep(p)) {
            let year = p
                .published_at
                .and_then(|at| i32::try_from(year_of_in(at, zone)).ok())
                .filter(|y| (1..=9999).contains(y));
            if let Some(y) = year {
                *years.entry(y).or_default() += 1;
            }
        }
        years
            .into_iter()
            .rev()
            .map(|(year, count)| ReaderYearCount { year, count })
            .collect()
    }

    /// [`ReaderStore::reader_related`] with `ok(me, p)` choosing which candidates may be shown.
    fn related(
        &self,
        post: PostId,
        limit: u32,
        ok: impl Fn(&Post, &Post) -> bool,
    ) -> Vec<ReaderRelated> {
        let Some(me) = self.posts.get(&post).filter(|p| listed(p)) else {
            return Vec::new();
        };
        // The same bounds as the SQL: the first tags by id, and of each the posts last
        // created (highest id), whatever their status or language.
        let mut mine = me.tag_ids.clone();
        mine.sort_unstable();
        mine.truncate(RELATED_TAGS);
        let mut shared: BTreeMap<PostId, (usize, &Post)> = BTreeMap::new();
        for t in mine {
            let mut with: Vec<&Post> = self
                .posts
                .values()
                .filter(|p| p.tag_ids.contains(&t))
                .collect();
            with.sort_by_key(|p| Reverse(p.id));
            for p in with.into_iter().take(RELATED_PER_TAG) {
                if listed(p) && ok(me, p) && p.translation_group != me.translation_group {
                    shared.entry(p.id).or_insert((0, p)).0 += 1;
                }
            }
        }
        let mut found: Vec<(usize, &Post)> = shared.into_values().collect();
        found.sort_by_key(|(n, p)| Reverse((*n, date_key(p))));
        found
            .into_iter()
            .take(usize::try_from(limit).unwrap_or(usize::MAX))
            .map(|(_, p)| ReaderRelated {
                lang: p.lang.clone(),
                slug: p.slug.clone(),
                title: p.title.clone(),
                published_at: p.published_at.unwrap_or(0),
            })
            .collect()
    }

    /// The tags of `lang`'s `/tag` page with their entry counts; `any` lists every tag with an
    /// entry (a site in one language), else only those with a post written in `lang`.
    fn tag_counts(&self, lang: &str, limit: u32, any: bool) -> Vec<ReaderTaxonCount> {
        let shown = self.listing_reps(lang);
        let found = self
            .tags
            .values()
            .filter_map(|t| {
                let (entries, native) = tally(&shown, lang, |p| p.tag_ids.contains(&t.id));
                (if any { entries } else { native } > 0).then(|| ReaderTaxonCount {
                    slug: t.slug.clone(),
                    name: t.name.clone(),
                    description: String::new(),
                    count: count_of(if any { entries } else { native }),
                })
            })
            .collect();
        most_used(found, limit)
    }

    /// The tags among `ids` with a tag page in `lang` (see `ReaderStore::reader_menu_tags`).
    fn menu_tags(&self, lang: &str, ids: &[TagId], any: bool) -> Vec<(TagId, ReaderTag)> {
        let shown = self.listing_reps(lang);
        ids.iter()
            .filter_map(|id| {
                let t = self.tags.get(id)?;
                let (entries, native) = tally(&shown, lang, |p| p.tag_ids.contains(&t.id));
                (if any { entries } else { native } > 0).then(|| {
                    (
                        t.id,
                        ReaderTag {
                            slug: t.slug.clone(),
                            name: t.name.clone(),
                        },
                    )
                })
            })
            .collect()
    }

    /// As [`State::tag_counts`] for series.
    fn series_counts(&self, lang: &str, limit: u32, any: bool) -> Vec<ReaderTaxonCount> {
        let shown = self.listing_reps(lang);
        let found = self
            .series
            .values()
            .filter_map(|x| {
                let (entries, native) = tally(&shown, lang, |p| p.series_id == Some(x.id));
                (if any { entries } else { native } > 0).then(|| ReaderTaxonCount {
                    slug: x.slug.clone(),
                    name: x.title.clone(),
                    description: x.description.clone(),
                    count: count_of(if any { entries } else { native }),
                })
            })
            .collect();
        most_used(found, limit)
    }

    /// Tags of `p` ascending by id, as D1 returns them.
    fn reader_tags_of(&self, p: &Post) -> Vec<ReaderTag> {
        p.tag_ids
            .iter()
            .filter_map(|t| self.tags.get(t))
            .map(|t| ReaderTag {
                slug: t.slug.clone(),
                name: t.name.clone(),
            })
            .collect()
    }

    /// The filter on one row; for the filters that list translation groups the language is
    /// not checked here: it chose the group's representative (see [`representatives`]).
    fn matches(filter: ReaderFilter<'_>, p: &Post) -> bool {
        match filter {
            ReaderFilter::Home(_) | ReaderFilter::Reps(_) => true,
            ReaderFilter::NativeHome(l) | ReaderFilter::Lang(l) => p.lang == l,
            ReaderFilter::Tag(t, _) => p.tag_ids.contains(&t),
            ReaderFilter::NativeTag(t, l) => p.lang == l && p.tag_ids.contains(&t),
            ReaderFilter::Series(id, _) => p.series_id == Some(id),
            ReaderFilter::NativeSeries(id, l) => p.lang == l && p.series_id == Some(id),
            ReaderFilter::Author(u, _) => p.author_id == u,
            ReaderFilter::NativeAuthor(u, l) => p.lang == l && p.author_id == u,
            ReaderFilter::Year(y, zone) | ReaderFilter::YearReps(y, _, zone) => {
                year_bounds_in(y, zone)
                    .is_some_and(|(a, b)| p.published_at.is_some_and(|at| (a..b).contains(&at)))
            }
            ReaderFilter::NativeYear(y, l, zone) => {
                p.lang == l
                    && year_bounds_in(y, zone)
                        .is_some_and(|(a, b)| p.published_at.is_some_and(|at| (a..b).contains(&at)))
            }
        }
    }
}

#[expect(
    clippy::unused_async_trait_impl,
    reason = "in-memory stand-in for async D1 storage"
)]
impl ReaderStore for MemoryStore {
    async fn reader_posts(
        &self,
        filter: ReaderFilter<'_>,
        offset: u32,
        limit: u32,
    ) -> Result<ReaderPage> {
        Ok(self.read(|s| {
            let candidates = s.posts.values().filter(|p| listed(p));
            let mut rows: Vec<&Post> = match (filter, grouped(filter)) {
                (ReaderFilter::Reps(lang), _) => representatives(candidates, lang),
                (_, Some(lang)) => s.listing_reps(lang),
                (ReaderFilter::YearReps(_, main, _), _) => {
                    candidates.filter(|p| s.represents(p, main)).collect()
                }
                (_, None) => candidates.collect(),
            };
            rows.retain(|p| State::matches(filter, p));
            let total = count(rows.len());
            let in_lang = match filter {
                ReaderFilter::Tag(_, l)
                | ReaderFilter::Series(_, l)
                | ReaderFilter::Author(_, l) => count(rows.iter().filter(|p| p.lang == l).count()),
                _ => total,
            };
            if u64::from(offset) >= total || offset >= READER_MAX_OFFSET {
                return ReaderPage {
                    total,
                    in_lang,
                    rows: Vec::new(),
                };
            }
            if matches!(
                filter,
                ReaderFilter::Series(..) | ReaderFilter::NativeSeries(..)
            ) {
                rows.sort_by_key(|p| (p.series_position, date_key(p)));
            } else {
                let pinned_first =
                    matches!(filter, ReaderFilter::Home(_) | ReaderFilter::NativeHome(_));
                rows.sort_by_key(|p| Reverse((pinned_first && p.pinned, date_key(p))));
            }
            let rows = rows
                .into_iter()
                .skip(usize::try_from(offset).unwrap_or(usize::MAX))
                .take(page_len(limit))
                .map(|p| ReaderRow {
                    post: PostSummary::from(p),
                    tags: s.reader_tags_of(p),
                    cover: cover_of(s, p),
                })
                .collect();
            ReaderPage {
                total,
                in_lang,
                rows,
            }
        }))
    }

    async fn reader_post(&self, lang: &str, slug: &str) -> Result<Option<ReaderPost>> {
        Ok(self.read(|s| {
            s.posts
                .values()
                .find(|p| p.lang == lang && p.slug == slug && p.status == PostStatus::Published)
                .map(|p| s.reader_full(p))
        }))
    }

    async fn reader_post_media(&self, post: PostId) -> Result<Vec<Media>> {
        Ok(self.read(|s| {
            s.post_media
                .iter()
                .filter(|(p, _)| *p == post)
                .filter_map(|(_, m)| s.media.get(m).cloned())
                .collect()
        }))
    }

    async fn reader_translations(&self, group: PostId) -> Result<Vec<ReaderLink>> {
        Ok(self.read(|s| {
            let mut rows: Vec<&Post> = s
                .posts
                .values()
                .filter(|p| p.translation_group == group && p.status == PostStatus::Published)
                .collect();
            rows.sort_by(|a, b| a.lang.cmp(&b.lang));
            rows.into_iter().map(link).collect()
        }))
    }

    async fn reader_versions(&self, posts: &[PostId]) -> Result<Vec<(PostId, ReaderLink)>> {
        Ok(self.read(|s| {
            let mut out: Vec<(PostId, ReaderLink)> = Vec::new();
            for id in posts {
                let Some(me) = s
                    .posts
                    .get(id)
                    .filter(|p| p.status == PostStatus::Published)
                else {
                    continue;
                };
                let mut group: Vec<&Post> = s
                    .posts
                    .values()
                    .filter(|p| {
                        p.translation_group == me.translation_group
                            && p.status == PostStatus::Published
                    })
                    .collect();
                group.sort_by(|a, b| a.lang.cmp(&b.lang));
                out.extend(group.into_iter().map(|p| (*id, link(p))));
            }
            out.sort_by_key(|(id, _)| *id);
            out
        }))
    }

    async fn reader_neighbours(&self, post: PostId) -> Result<ReaderNeighbours> {
        Ok(self.read(|s| {
            let Some(me) = s.posts.get(&post).filter(|p| listed(p)) else {
                return ReaderNeighbours {
                    older: None,
                    newer: None,
                };
            };
            let here = date_key(me);
            let same = || s.posts.values().filter(|p| listed(p) && p.lang == me.lang);
            ReaderNeighbours {
                older: same()
                    .filter(|p| date_key(p) < here)
                    .max_by_key(|p| date_key(p))
                    .map(link),
                newer: same()
                    .filter(|p| date_key(p) > here)
                    .min_by_key(|p| date_key(p))
                    .map(link),
            }
        }))
    }

    async fn reader_neighbours_reps(&self, post: PostId, main: &str) -> Result<ReaderNeighbours> {
        Ok(self.read(|s| {
            let Some(me) = s.posts.get(&post).filter(|p| listed(p)) else {
                return ReaderNeighbours {
                    older: None,
                    newer: None,
                };
            };
            let here = date_key(me);
            let reps = || {
                s.posts
                    .values()
                    .filter(|p| listed(p) && s.represents(p, main))
            };
            ReaderNeighbours {
                older: reps()
                    .filter(|p| date_key(p) < here)
                    .max_by_key(|p| date_key(p))
                    .map(link),
                newer: reps()
                    .filter(|p| date_key(p) > here)
                    .min_by_key(|p| date_key(p))
                    .map(link),
            }
        }))
    }

    async fn reader_post_exists(&self, lang: &str, slug: &str) -> Result<bool> {
        Ok(self.read(|s| {
            s.posts
                .values()
                .any(|p| p.status == PostStatus::Published && p.lang == lang && p.slug == slug)
        }))
    }

    async fn reader_post_rep(&self, main: &str, slug: &str) -> Result<Option<ReaderPost>> {
        Ok(self.read(|s| {
            s.posts
                .values()
                .filter(|p| p.slug == slug && p.status == PostStatus::Published)
                .filter(|p| s.represents(p, main))
                // A row in `main` wins over a stand-in in another language (they cannot both
                // be a group's, but two groups may share a slug).
                .min_by_key(|p| (p.lang != main, p.id))
                .map(|p| s.reader_full(p))
        }))
    }

    async fn reader_rep_link(
        &self,
        main: &str,
        lang: &str,
        slug: &str,
    ) -> Result<Option<ReaderLink>> {
        Ok(self.read(|s| {
            let p = s
                .posts
                .values()
                .find(|p| p.lang == lang && p.slug == slug && p.status == PostStatus::Published)?;
            s.posts
                .values()
                .filter(|o| {
                    o.translation_group == p.translation_group
                        && o.status == PostStatus::Published
                        && o.kind == p.kind
                })
                .min_by_key(|o| (o.lang != main, o.id))
                .map(link)
        }))
    }

    async fn reader_feed_reps(&self, main: &str, limit: u32) -> Result<Vec<ReaderPost>> {
        Ok(self.read(|s| {
            let mut rows = representatives(s.posts.values().filter(|p| listed(p)), main);
            rows.sort_by_key(|p| Reverse(date_key(p)));
            rows.into_iter()
                .take(page_len(limit))
                .map(|p| ReaderPost {
                    post: p.clone(),
                    tags: s.reader_tags_of(p),
                    series: None,
                    author: None,
                    cover: None,
                })
                .collect()
        }))
    }

    async fn reader_langs_with_posts(&self, langs: &[String]) -> Result<Vec<String>> {
        Ok(self.read(|s| {
            langs
                .iter()
                .filter(|l| s.posts.values().any(|p| listed(p) && p.lang == **l))
                .cloned()
                .collect()
        }))
    }

    async fn reader_years(&self, zone: Zone) -> Result<Vec<i32>> {
        Ok(self.read(|s| {
            let mut years: Vec<i32> = s
                .posts
                .values()
                .filter(|p| listed(p))
                .filter_map(|p| p.published_at)
                .map(|at| year_of_in(at, zone))
                .filter(|y| (1..=9999).contains(y))
                .filter_map(|y| i32::try_from(y).ok())
                .collect();
            years.sort_unstable_by(|a, b| b.cmp(a));
            years.dedup();
            years
        }))
    }

    async fn reader_years_reps(&self, main: &str, zone: Zone) -> Result<Vec<i32>> {
        Ok(self
            .reader_year_counts_reps(main, zone)
            .await?
            .into_iter()
            .map(|y| y.year)
            .collect())
    }

    async fn reader_feed(&self, lang: &str, limit: u32) -> Result<Vec<ReaderPost>> {
        Ok(self.read(|s| {
            let mut rows: Vec<&Post> = s
                .posts
                .values()
                .filter(|p| listed(p) && p.lang == lang)
                .collect();
            rows.sort_by_key(|p| Reverse(date_key(p)));
            rows.into_iter()
                .take(page_len(limit))
                .map(|p| ReaderPost {
                    post: p.clone(),
                    tags: s.reader_tags_of(p),
                    series: None,
                    author: None,
                    cover: None,
                })
                .collect()
        }))
    }

    async fn reader_sitemap(&self, limit: u32) -> Result<Vec<ReaderSitemapRow>> {
        Ok(self.read(|s| {
            let mut rows: Vec<&Post> = s
                .posts
                .values()
                .filter(|p| p.status == PostStatus::Published)
                .collect();
            rows.sort_by_key(|p| Reverse(date_key(p)));
            rows.into_iter()
                .take(usize::try_from(limit.min(READER_SITEMAP_MAX)).unwrap_or(0))
                .map(|p| ReaderSitemapRow {
                    id: p.id,
                    lang: p.lang.clone(),
                    slug: p.slug.clone(),
                    updated_at: p.updated_at,
                    translation_group: p.translation_group,
                    is_page: p.kind == PostKind::Page,
                })
                .collect()
        }))
    }

    async fn reader_tag_pages(&self, langs: &[String]) -> Result<Vec<ReaderTaxonPage>> {
        Ok(self.read(|s| {
            let mut tags: Vec<&Tag> = s.tags.values().collect();
            tags.sort_by(|a, b| (&a.name, a.id).cmp(&(&b.name, b.id)));
            let mut out = Vec::new();
            for t in tags {
                for l in langs {
                    if s.posts
                        .values()
                        .any(|p| listed(p) && p.lang == *l && p.tag_ids.contains(&t.id))
                    {
                        out.push(ReaderTaxonPage {
                            slug: t.slug.clone(),
                            name: t.name.clone(),
                            lang: l.clone(),
                        });
                    }
                }
            }
            out
        }))
    }

    async fn reader_series_pages(&self, langs: &[String]) -> Result<Vec<ReaderTaxonPage>> {
        Ok(self.read(|s| {
            let mut all: Vec<_> = s.series.values().collect();
            all.sort_by(|a, b| (&a.title, a.id).cmp(&(&b.title, b.id)));
            let mut out = Vec::new();
            for x in all {
                for l in langs {
                    if s.posts
                        .values()
                        .any(|p| listed(p) && p.lang == *l && p.series_id == Some(x.id))
                    {
                        out.push(ReaderTaxonPage {
                            slug: x.slug.clone(),
                            name: x.title.clone(),
                            lang: l.clone(),
                        });
                    }
                }
            }
            out
        }))
    }

    async fn reader_author(&self, slug: &str) -> Result<Option<ReaderAuthor>> {
        Ok(self.read(|s| {
            s.users
                .values()
                .find(|u| u.slug == slug)
                .map(|u| ReaderAuthor {
                    id: u.id,
                    slug: u.slug.clone(),
                    display_name: u.display_name.clone(),
                })
        }))
    }

    async fn reader_author_pages(&self, langs: &[String]) -> Result<Vec<ReaderTaxonPage>> {
        Ok(self.read(|s| {
            let mut users: Vec<_> = s.users.values().collect();
            users.sort_by(|a, b| (&a.slug, a.id).cmp(&(&b.slug, b.id)));
            let mut out = Vec::new();
            for u in users {
                for l in langs {
                    if s.posts
                        .values()
                        .any(|p| listed(p) && p.lang == *l && p.author_id == u.id)
                    {
                        out.push(ReaderTaxonPage {
                            slug: u.slug.clone(),
                            name: u.display_name.clone(),
                            lang: l.clone(),
                        });
                    }
                }
            }
            out
        }))
    }

    async fn reader_author_langs(&self, author: UserId, langs: &[String]) -> Result<Vec<String>> {
        Ok(self.read(|s| {
            langs
                .iter()
                .filter(|l| {
                    s.posts
                        .values()
                        .any(|p| listed(p) && p.lang == **l && p.author_id == author)
                })
                .cloned()
                .collect()
        }))
    }

    async fn reader_tag_langs(&self, tag: TagId, langs: &[String]) -> Result<Vec<String>> {
        Ok(self.read(|s| {
            langs
                .iter()
                .filter(|l| {
                    s.posts
                        .values()
                        .any(|p| listed(p) && p.lang == **l && p.tag_ids.contains(&tag))
                })
                .cloned()
                .collect()
        }))
    }

    async fn reader_series_langs(&self, series: SeriesId, langs: &[String]) -> Result<Vec<String>> {
        Ok(self.read(|s| {
            langs
                .iter()
                .filter(|l| {
                    s.posts
                        .values()
                        .any(|p| listed(p) && p.lang == **l && p.series_id == Some(series))
                })
                .cloned()
                .collect()
        }))
    }
    async fn reader_tag_pages_reps(&self, main: &str) -> Result<Vec<ReaderTaxonPage>> {
        Ok(self.read(|s| {
            let shown = s.listing_reps(main);
            let mut tags: Vec<&Tag> = s.tags.values().collect();
            tags.sort_by(|a, b| (&a.name, a.id).cmp(&(&b.name, b.id)));
            tags.into_iter()
                .filter(|t| shown.iter().any(|p| p.tag_ids.contains(&t.id)))
                .map(|t| ReaderTaxonPage {
                    slug: t.slug.clone(),
                    name: t.name.clone(),
                    lang: main.to_owned(),
                })
                .collect()
        }))
    }

    async fn reader_series_pages_reps(&self, main: &str) -> Result<Vec<ReaderTaxonPage>> {
        Ok(self.read(|s| {
            let shown = s.listing_reps(main);
            let mut all: Vec<_> = s.series.values().collect();
            all.sort_by(|a, b| (&a.title, a.id).cmp(&(&b.title, b.id)));
            all.into_iter()
                .filter(|x| shown.iter().any(|p| p.series_id == Some(x.id)))
                .map(|x| ReaderTaxonPage {
                    slug: x.slug.clone(),
                    name: x.title.clone(),
                    lang: main.to_owned(),
                })
                .collect()
        }))
    }

    async fn reader_author_pages_reps(&self, main: &str) -> Result<Vec<ReaderTaxonPage>> {
        Ok(self.read(|s| {
            let shown = s.listing_reps(main);
            let mut users: Vec<_> = s.users.values().collect();
            users.sort_by(|a, b| (&a.slug, a.id).cmp(&(&b.slug, b.id)));
            users
                .into_iter()
                .filter(|u| shown.iter().any(|p| p.author_id == u.id))
                .map(|u| ReaderTaxonPage {
                    slug: u.slug.clone(),
                    name: u.display_name.clone(),
                    lang: main.to_owned(),
                })
                .collect()
        }))
    }

    async fn reader_tag_counts_reps(
        &self,
        main: &str,
        limit: u32,
    ) -> Result<Vec<ReaderTaxonCount>> {
        Ok(self.read(|s| s.tag_counts(main, limit, true)))
    }

    async fn reader_series_counts_reps(
        &self,
        main: &str,
        limit: u32,
    ) -> Result<Vec<ReaderTaxonCount>> {
        Ok(self.read(|s| s.series_counts(main, limit, true)))
    }

    async fn reader_menu_tags(
        &self,
        lang: &str,
        ids: &[TagId],
        reps: bool,
    ) -> Result<Vec<(TagId, ReaderTag)>> {
        Ok(self.read(|s| s.menu_tags(lang, ids, reps)))
    }

    async fn reader_tag_counts(&self, lang: &str, limit: u32) -> Result<Vec<ReaderTaxonCount>> {
        Ok(self.read(|s| s.tag_counts(lang, limit, false)))
    }

    async fn reader_series_counts(&self, lang: &str, limit: u32) -> Result<Vec<ReaderTaxonCount>> {
        Ok(self.read(|s| s.series_counts(lang, limit, false)))
    }

    async fn reader_year_counts(&self, zone: Zone) -> Result<Vec<ReaderYearCount>> {
        Ok(self.read(|s| s.year_counts(zone, |_| true)))
    }

    async fn reader_year_counts_native(
        &self,
        lang: &str,
        zone: Zone,
    ) -> Result<Vec<ReaderYearCount>> {
        Ok(self.read(|s| s.year_counts(zone, |p| p.lang == lang)))
    }

    async fn reader_year_counts_reps(
        &self,
        main: &str,
        zone: Zone,
    ) -> Result<Vec<ReaderYearCount>> {
        Ok(self.read(|s| s.year_counts(zone, |p| s.represents(p, main))))
    }

    async fn reader_index_presence(&self, langs: &[String]) -> Result<Vec<ReaderIndexPresence>> {
        Ok(self.read(|s| {
            langs
                .iter()
                .map(|l| {
                    // A recount, as the D1 counters (migration 0016) hold.
                    let mut mine = s.posts.values().filter(|p| listed(p) && p.lang == *l);
                    let tags = mine.clone().any(|p| !p.tag_ids.is_empty());
                    let series = mine.clone().any(|p| p.series_id.is_some());
                    // The archive of a language lists its own posts (by_lang).
                    let archive = mine.next().is_some();
                    ReaderIndexPresence {
                        lang: l.clone(),
                        tags,
                        series,
                        archive,
                        taken: ReaderSlugsTaken {
                            tag: s.slug_taken(l, "tag"),
                            series: s.slug_taken(l, "series"),
                            archive: s.slug_taken(l, "archive"),
                        },
                    }
                })
                .collect()
        }))
    }

    async fn reader_settings(
        &self,
        lang: Option<&str>,
    ) -> Result<(Vec<(String, String)>, ReaderIndexPresence)> {
        let rows = crate::SettingsStore::all_settings(self).await?;
        let lang = lang.map_or_else(
            || {
                rows.iter()
                    .find(|(k, _)| k == "site_lang")
                    .and_then(|(_, v)| v.trim().strip_prefix('"')?.strip_suffix('"'))
                    .unwrap_or("en")
                    .to_owned()
            },
            str::to_owned,
        );
        let found = self
            .reader_index_presence(std::slice::from_ref(&lang))
            .await?;
        let mut presence = found.into_iter().next().ok_or_else(|| {
            plumblog_model::Error::new(
                plumblog_model::ErrorCode::Storage,
                "reader_settings: no presence row",
            )
        })?;
        // A site in one language links Tags and Series when its listing has such an entry,
        // whatever the entry's own language (the basis of `/tag` and `/series`).
        let by_lang = rows
            .iter()
            .any(|(k, v)| k == "multilang" && v.trim() == "\"by_lang\"");
        if !by_lang {
            self.read(|s| {
                let shown = representatives(s.posts.values().filter(|p| listed(p)), &lang);
                presence.tags = shown.iter().any(|p| !p.tag_ids.is_empty());
                presence.series = shown.iter().any(|p| p.series_id.is_some());
                // One archive lists every group: it exists with any listed post.
                presence.archive = !shown.is_empty();
            });
        }
        Ok((rows, presence))
    }

    async fn reader_related(&self, post: PostId, limit: u32) -> Result<Vec<ReaderRelated>> {
        Ok(self.read(|s| s.related(post, limit, |me, p| p.lang == me.lang)))
    }

    async fn reader_related_reps(
        &self,
        post: PostId,
        main: &str,
        limit: u32,
    ) -> Result<Vec<ReaderRelated>> {
        Ok(self.read(|s| s.related(post, limit, |_, p| s.represents(p, main))))
    }
}
