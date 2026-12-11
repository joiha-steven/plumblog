//! Reader reads: published posts only, in the orders D1 uses.

mod store;

use std::cmp::Reverse;
use std::collections::BTreeMap;

use plumblog_model::zone::Zone;
use plumblog_model::{PostId, TagId};

use super::State;
use crate::{
    Post, PostKind, PostStatus, RELATED_PER_TAG, RELATED_TAGS, ReaderAuthor, ReaderCover,
    ReaderFilter, ReaderLink, ReaderPost, ReaderRelated, ReaderSeries, ReaderTag, ReaderTaxonCount,
    ReaderYearCount, year_bounds_in, year_of_in,
};

/// The author of `p` as the post page and listings read it (`users` by primary key).
pub(super) fn author_of(s: &State, p: &Post) -> Option<ReaderAuthor> {
    s.users.get(&p.author_id).map(|u| ReaderAuthor {
        id: u.id,
        slug: u.slug.clone(),
        display_name: u.display_name.clone(),
    })
}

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
            author: author_of(s, p),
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
        // The same bounds as the SQL: the first tags in the post's order, and of each the
        // posts last created (highest id), whatever their status or language.
        let mut mine = me.tag_ids.clone();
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

    /// Tags of `p` in the post's order, as D1 returns them.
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
