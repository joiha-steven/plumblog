//! Feeds, sitemap, robots.txt and llms.txt: the same posts as the pages, in machine formats.
//! They go through the same versioned cache as pages (see `serve`).

use super::routes::{self, FeedFormat};
use super::source::{Filter, ReaderSource, Settings, SitemapPost, TaxonPage};
use super::{Pages, core_text, err, warn};
use crate::keys;
use plumblog_render::feeds::{self, FeedMeta, SitemapUrl};
use plumblog_render::{Alternate, Post, Theme};
use std::collections::HashMap;
use std::fmt::Write as _;

pub const XML: &str = "application/xml; charset=utf-8";
pub const TEXT: &str = "text/plain; charset=utf-8";
pub const SVG: &str = "image/svg+xml";
pub const MANIFEST: &str = "application/manifest+json";
/// The admin's PNG icons. For this type an `Outcome::Page` body is the inputs hash the stored
/// object must carry, not the bytes: rendering has no R2 binding, `serve` reads them.
pub const PNG: &str = "image/png";

/// Newest posts per feed; readers poll often, so feeds stay small.
const FEED_LIMIT: usize = 20;
/// The sitemap protocol's limit for one file, counting every URL; a bigger site needs a
/// sitemap index (not built yet: past this, the oldest URLs are left out and logged).
const SITEMAP_LIMIT: usize = 50_000;
/// llms.txt is a summary for language models, not a full index; one store page.
const LLMS_LIMIT: usize = 100;

pub fn robots(origin: &str) -> String {
    feeds::robots(origin)
}

/// Used (and logged) when a theme lacks a color token the icon or manifest needs: nothing
/// but `blog theme check`'s contrast pairs expects `bg`, `accent` and `on-accent`, so a
/// pushed theme may omit them and the site must still serve a valid icon.
const FALLBACK_COLOR: &str = "#777777";

/// Name shown under an installed app's icon: the title, cut to what home screens keep.
const SHORT_NAME_CHARS: usize = 12;

/// The web app manifest of the reader site (scope `/`); the admin has its own, told apart by
/// color. `icon` is the owner's icon URL, or the generated mark.
/// `pngs`: the current PNG icons the manifest may list, as `(size, path)`.
pub fn manifest_json(
    title: &str,
    lang: &str,
    icon: &str,
    bg: &str,
    generated: bool,
    pngs: &[(u16, &str)],
) -> String {
    let short = crate::mark::take_clusters(title.trim(), SHORT_NAME_CHARS).trim_end();
    let q = plumblog_i18n::admin::json_string;
    let kind = if generated || icon.to_ascii_lowercase().ends_with(".svg") {
        ",\"type\":\"image/svg+xml\""
    } else {
        ""
    };
    // The generated mark has a padded variant for maskable use: two entries, as Chrome warns
    // against the combined "any maskable". An uploaded icon keeps only "any": its padding is
    // unknown.
    let entry = |icon: &str, purpose: &str| {
        format!(
            "{{\"src\":{icon},\"sizes\":\"any\"{kind},\"purpose\":\"{purpose}\"}}",
            icon = q(icon)
        )
    };
    let mut icons = if generated {
        format!(
            "{},{}",
            entry(icon, "any"),
            entry(routes::ICON_MASKABLE, "maskable")
        )
    } else {
        entry(icon, "any")
    };
    // After the SVG entries, which stay for every browser that reads them: some install
    // prompts want a 192 and a 512 PNG. Transparent corners are allowed, so only "any".
    for (size, path) in pngs {
        let _ = write!(
            icons,
            ",{{\"src\":{src},\"sizes\":\"{size}x{size}\",\"type\":\"{PNG}\",\"purpose\":\"any\"}}",
            src = q(path)
        );
    }
    // The manifest has no dark-mode colors: both are the theme's light background (the
    // `theme-color` metas cover open pages in either mode).
    format!(
        "{{\"name\":{name},\"short_name\":{short},\"lang\":{lang},\"dir\":\"{dir}\",\"start_url\":\"/\",\
\"scope\":\"/\",\"display\":\"standalone\",\"background_color\":{bg},\"theme_color\":{bg},\
\"icons\":[{icons}]}}",
        name = q(title),
        short = q(short),
        lang = q(lang),
        dir = if plumblog_render::is_rtl(lang) {
            "rtl"
        } else {
            "ltr"
        },
        bg = q(bg),
    )
}

/// Bumped when the admin draws the PNG icons differently (web/admin/src/settings-icons.ts), so
/// every stored PNG goes stale and is drawn again.
const ICON_PNG_FORMAT: &str = "1";

/// A color token of the theme's light palette, or [`FALLBACK_COLOR`] (logged when `log`).
fn light<'t>(theme: &'t Theme, token: &str, log: bool) -> &'t str {
    theme.color("light", token).unwrap_or_else(|| {
        if log {
            warn(&format!(
                "theme.color_missing token={token}: using {FALLBACK_COLOR}"
            ));
        }
        FALLBACK_COLOR
    })
}

/// The default site mark for tabs and `purpose: any`: the accent disc, no plate.
fn tab_svg(theme: &Theme, s: &Settings, log: bool) -> String {
    crate::mark::svg_tab(
        &s.title,
        light(theme, "accent", log),
        light(theme, "on-accent", log),
    )
}

/// The same mark on the theme's light plate, inside the maskable safe zone.
fn maskable_svg(theme: &Theme, s: &Settings, log: bool) -> String {
    crate::mark::svg(
        &s.title,
        light(theme, "bg", log),
        light(theme, "accent", log),
        light(theme, "on-accent", log),
    )
}

/// What the admin draws the PNG icons from, and whether each stored size is current.
pub struct IconPngs {
    /// Hex SHA-256 of exactly what the PNGs depend on: both marks (they carry the letter and
    /// the theme's colors), the owner's `site_icon`, the plate color and [`ICON_PNG_FORMAT`].
    /// A PNG stored under another hash was drawn from other inputs and is never served.
    pub hash: String,
    /// The plate the 180 icon is drawn on (iOS fills transparency with black).
    pub plate: String,
    /// Per size, in `ICON_PNG_SIZES` order: its stored hash is `hash`.
    pub fresh: [bool; 3],
}

/// [`IconPngs`] for this theme and these settings. Runs on every page render (the
/// `apple-touch-icon` link), so it stays a few format calls and a hash of under 2 KB
/// (scripts/perf). Silent about missing colors: the icon routes log them.
pub fn icon_pngs(theme: &Theme, s: &Settings) -> IconPngs {
    let plate = light(theme, "bg", false);
    let mut input = Vec::with_capacity(2048);
    // Each part with its length first, so no two input sets hash the same bytes.
    for part in [
        ICON_PNG_FORMAT,
        &tab_svg(theme, s, false),
        &maskable_svg(theme, s, false),
        s.icon.as_deref().unwrap_or(""),
        plate,
    ] {
        input.extend_from_slice(part.len().to_string().as_bytes());
        input.push(b':');
        input.extend_from_slice(part.as_bytes());
    }
    let hash =
        plumblog_auth::sha256::sha256(&input)
            .iter()
            .fold(String::with_capacity(64), |mut h, b| {
                let _ = write!(h, "{b:02x}");
                h
            });
    let fresh = s
        .icon_png
        .each_ref()
        .map(|h| h.as_deref() == Some(hash.as_str()));
    IconPngs {
        hash,
        plate: plate.to_owned(),
        fresh,
    }
}

impl<S: ReaderSource> Pages<'_, S> {
    pub(super) fn icon_svg(&self) -> String {
        tab_svg(&self.theme, self.settings, true)
    }

    pub(super) fn icon_maskable_svg(&self) -> String {
        maskable_svg(&self.theme, self.settings, true)
    }

    /// The `apple-touch-icon` link: only while the stored 180 PNG is current.
    pub(super) fn touch_icon_url(&self) -> Option<String> {
        icon_pngs(&self.theme, self.settings).fresh[0].then(|| routes::ICON_PNGS[0].1.to_owned())
    }

    /// `Some(hash)` when the PNG of `size` is current: `serve` sends the stored object only if
    /// it carries that hash.
    pub(super) fn icon_png(&self, size: u16) -> Option<String> {
        let i = routes::ICON_PNGS.iter().position(|(s, _)| *s == size)?;
        let pngs = icon_pngs(&self.theme, self.settings);
        pngs.fresh[i].then_some(pngs.hash)
    }

    pub(super) fn manifest(&self) -> String {
        let fresh = icon_pngs(&self.theme, self.settings).fresh;
        // 180 is the apple-touch-icon only: iOS reads no manifest, other systems want 192/512.
        let pngs: Vec<(u16, &str)> = routes::ICON_PNGS
            .iter()
            .zip(fresh)
            .filter(|((size, _), f)| *f && *size != 180)
            .map(|(p, _)| *p)
            .collect();
        manifest_json(
            &self.settings.title,
            &self.settings.lang,
            &self.site.icon_url,
            light(&self.theme, "bg", true),
            self.settings.icon.is_none(),
            &pngs,
        )
    }

    fn meta<'m>(
        &'m self,
        s: &'m Settings,
        lang: Option<&'m str>,
        paths: &'m [String; 3],
        updated: Option<i64>,
    ) -> FeedMeta<'m> {
        FeedMeta {
            title: &s.title,
            description: &s.description,
            lang: lang.unwrap_or(&s.lang),
            origin: &self.info.origin,
            home_path: &self.site.home_url,
            atom_path: &paths[0],
            rss_path: &paths[1],
            json_path: &paths[2],
            author: self.site.author.as_deref(),
            updated,
            day_only: s.anonymous,
        }
    }

    /// The feed's date: its newest post, else the site's last real change (its newest setting
    /// write, one query), else none: the store has no site clock, and 1970 is not a date the
    /// site had. Fixed per content version, so cached bytes never drift.
    async fn feed_date(&self, newest: Option<i64>) -> std::result::Result<Option<i64>, String> {
        match newest {
            Some(t) => Ok(Some(t)),
            None => self.src.settings_updated().await.map_err(err),
        }
    }

    /// `None` when the language has no feed: no posts in it, or it is the default language
    /// asked for under `/<lang>/` (its feeds live at the root, one URL each).
    pub(super) async fn feed(
        &self,
        s: &Settings,
        lang: Option<&str>,
        format: FeedFormat,
    ) -> std::result::Result<Option<String>, String> {
        if lang == Some(s.lang.as_str()) {
            return Ok(None);
        }
        // One language: the feed lists each group once, as the home does.
        let stored = if s.one_language() {
            self.src.feed_reps(&s.lang, FEED_LIMIT).await
        } else {
            self.src.feed(lang.unwrap_or(&s.lang), FEED_LIMIT).await
        }
        .map_err(err)?;
        if stored.is_empty() && lang.is_some() {
            return Ok(None);
        }
        let posts = self.render_posts(&stored);
        let refs: Vec<&Post> = posts.iter().collect();
        let paths =
            [FeedFormat::Atom, FeedFormat::Rss, FeedFormat::Json].map(|f| routes::feed(lang, f));
        let updated = self
            .feed_date(stored.first().map(|p| p.published_at))
            .await?;
        let m = self.meta(s, lang, &paths, updated);
        Ok(Some(match format {
            FeedFormat::Atom => feeds::atom(&m, &refs),
            FeedFormat::Rss => feeds::rss(&m, &refs),
            FeedFormat::Json => feeds::json_feed(&m, &refs),
        }))
    }

    /// Home, every post and page (with its language versions), tag, series, author and year pages.
    #[expect(clippy::too_many_lines, reason = "one list of every sitemap URL kind")]
    pub(super) async fn sitemap(&self, s: &Settings) -> std::result::Result<String, String> {
        // One read for every post (a dedicated query, not the listing's 100-row pages).
        // One row past the limit tells a cut list from one that is exactly full.
        let mut posts = self
            .src
            .sitemap_posts(SITEMAP_LIMIT + 1)
            .await
            .map_err(err)?;
        let more = cut_list(&mut posts, SITEMAP_LIMIT);
        // Off: each group's own post is at `/<slug>`, every other version at `/<lang>/<slug>`.
        let reps = if s.one_language() {
            let reps = group_reps(&posts, &s.lang, more);
            // A group whose own post was cut by the limit is left out: its translations would
            // be listed without the page they point back to.
            posts.retain(|p| reps.contains_key(&(p.group, p.is_page)));
            // A translation saved before its slug was router-owned (`archive`, `tag`, ...)
            // cannot be read at `/<lang>/<slug>`: it is no sitemap URL and no hreflang.
            posts.retain(|p| {
                reps.get(&(p.group, p.is_page)) == Some(&p.id) || !routes::is_lang_owned(&p.slug)
            });
            reps
        } else {
            HashMap::new()
        };
        let is_rep = |p: &SitemapPost| reps.get(&(p.group, p.is_page)) == Some(&p.id);
        let url = |p: &SitemapPost| {
            if s.one_language() && is_rep(p) {
                routes::post(&p.slug)
            } else {
                routes::post_in(&p.lang, &s.lang, &p.slug)
            }
        };
        // Only the posts that have a page: off lists every version, so a group's own post is
        // the one not carrying a prefix.
        let homes = lang_homes(&posts, s);
        let names: Vec<String> = homes.iter().map(|(l, _)| l.clone()).collect();
        let home_alternates = |lang: &str| super::home_alternates(s, lang, &names);
        let mut urls = vec![SitemapUrl {
            path: self.site.home_url.clone(),
            // None on a site with no posts: no 1970 date.
            lastmod: posts.iter().map(|p| p.updated_at).max(),
            alternates: home_alternates(&s.lang),
        }];
        for (lang, lastmod) in &homes {
            urls.push(SitemapUrl {
                path: routes::lang_home(lang, 1),
                lastmod: Some(*lastmod),
                alternates: home_alternates(lang),
            });
        }
        let alternates = sitemap_alternates(&posts, url, |p| p.lang == s.lang);
        for (p, alternates) in posts.iter().zip(alternates) {
            urls.push(SitemapUrl {
                path: url(p),
                lastmod: Some(p.updated_at),
                alternates,
            });
        }
        let tags = self
            .src
            .tag_pages(&s.languages, s.reps())
            .await
            .map_err(err)?;
        taxon_urls(&mut urls, s, &tags, routes::tag_in);
        let series = self
            .src
            .series_pages(&s.languages, s.reps())
            .await
            .map_err(err)?;
        taxon_urls(&mut urls, s, &series, routes::series_in);
        let authors = self
            .src
            .author_pages(&s.languages, s.reps())
            .await
            .map_err(err)?;
        taxon_urls(&mut urls, s, &authors, routes::author_in);
        // The index pages, each only where it has something to list, read off the rows above
        // (no query): a language has the tag (series) index when it has a tag (series) page,
        // unless a post is stored at that address, which the page serves instead.
        // By_lang: one archive per language, of its own posts (one read each); off: the one.
        let mut archives: Vec<(String, Vec<i32>)> = Vec::new();
        if s.one_language() {
            let years = self.src.years(s.reps(), s.zone).await.map_err(err)?;
            archives.push((s.lang.clone(), years));
        } else {
            for l in &s.languages {
                let years = self
                    .src
                    .year_counts_native(l, s.zone)
                    .await
                    .map_err(err)?
                    .into_iter()
                    .map(|y| y.year)
                    .collect();
                archives.push((l.clone(), years));
            }
        }
        let taken = |lang: &str, slug: &str| posts.iter().any(|p| p.lang == lang && p.slug == slug);
        for (kind, pages, slug) in [
            (routes::Taxon::Tag, &tags, "tag"),
            (routes::Taxon::Series, &series, "series"),
        ] {
            let with: Vec<String> = s
                .languages
                .iter()
                .filter(|l| pages.iter().any(|p| p.lang == **l))
                // `/tag` of the default language is router-owned: no post can be there.
                .filter(|l| (kind == routes::Taxon::Tag && **l == s.lang) || !taken(l, slug))
                .cloned()
                .collect();
            for l in &with {
                urls.push(SitemapUrl {
                    path: routes::taxon_index_in(kind, l, &s.lang),
                    lastmod: None,
                    alternates: super::taxon_alternates(&s.lang, l, &with, |x| {
                        routes::taxon_index_in(kind, x, &s.lang)
                    }),
                });
            }
        }
        let with: Vec<String> = archives
            .iter()
            .filter(|(l, years)| !years.is_empty() && (**l == s.lang || !taken(l, "archive")))
            .map(|(l, _)| l.clone())
            .collect();
        for (l, years) in &archives {
            if years.is_empty() {
                continue;
            }
            if with.contains(l) {
                urls.push(SitemapUrl {
                    path: routes::archive_index_in(l, &s.lang),
                    lastmod: None,
                    alternates: super::taxon_alternates(&s.lang, l, &with, |x| {
                        routes::archive_index_in(x, &s.lang)
                    }),
                });
            }
            for y in years {
                urls.push(SitemapUrl {
                    path: routes::archive_in(l, &s.lang, *y, 1),
                    lastmod: None,
                    alternates: Vec::new(),
                });
            }
        }
        let mut urls = capped(urls, more, SITEMAP_LIMIT);
        // Anonymity mode: the day only, like the feeds.
        for u in &mut urls {
            u.lastmod = u.lastmod.map(|t| feeds::day_only(t, s.anonymous));
        }
        Ok(feeds::sitemap(&self.info.origin, &urls))
    }

    pub(super) async fn llms(&self, s: &Settings) -> std::result::Result<String, String> {
        let listed = if s.one_language() {
            Filter::Reps(&s.lang)
        } else {
            Filter::Lang(&s.lang)
        };
        let slice = self.src.posts(listed, 0, LLMS_LIMIT).await.map_err(err)?;
        let posts = self.render_posts(&slice.posts);
        let refs: Vec<&Post> = posts.iter().collect();
        let paths =
            [FeedFormat::Atom, FeedFormat::Rss, FeedFormat::Json].map(|f| routes::feed(None, f));
        let heading = core_text(&s.lang, keys::LLMS_POSTS);
        let updated = self
            .feed_date(slice.posts.first().map(|p| p.published_at))
            .await?;
        Ok(feeds::llms(
            &self.meta(s, None, &paths, updated),
            &heading,
            &refs,
        ))
    }
}

/// One sitemap URL per tag or series page that exists (a language with posts), each with the
/// hreflang set of the languages that have it.
fn taxon_urls(
    urls: &mut Vec<SitemapUrl>,
    s: &Settings,
    pages: &[TaxonPage],
    url: fn(&str, &str, &str, usize) -> String,
) {
    let mut langs: HashMap<&str, Vec<String>> = HashMap::new();
    for p in pages {
        langs.entry(&p.slug).or_default().push(p.lang.clone());
    }
    for p in pages {
        urls.push(SitemapUrl {
            path: url(&p.lang, &s.lang, &p.slug, 1),
            lastmod: None,
            alternates: super::taxon_alternates(&s.lang, &p.lang, &langs[p.slug.as_str()], |l| {
                url(l, &s.lang, &p.slug, 1)
            }),
        });
    }
}

/// The site's non-default languages that have a published post (a static page makes no home),
/// in the order of `Settings::languages`, each with its newest change. Read off the rows the
/// sitemap already has, so a language home costs no query.
fn lang_homes(posts: &[SitemapPost], s: &Settings) -> Vec<(String, i64)> {
    s.languages
        .iter()
        .filter(|l| **l != s.lang)
        .filter_map(|l| {
            posts
                .iter()
                .filter(|p| !p.is_page && p.lang == *l)
                .map(|p| p.updated_at)
                .max()
                .map(|t| (l.clone(), t))
        })
        .collect()
}

/// The hreflang set of each post (empty when it has no translation): its group's versions,
/// itself included, plus `x-default` for the version `is_default` picks. Groups are indexed
/// once, so the cost is linear in the number of posts. `url` is where a version is served.
fn sitemap_alternates(
    posts: &[SitemapPost],
    url: impl Fn(&SitemapPost) -> String,
    is_default: impl Fn(&SitemapPost) -> bool,
) -> Vec<Vec<Alternate>> {
    let mut groups: HashMap<i64, Vec<&SitemapPost>> = HashMap::new();
    for p in posts {
        groups.entry(p.group).or_default().push(p);
    }
    posts
        .iter()
        .map(|p| {
            let versions = &groups[&p.group];
            if versions.len() < 2 {
                return Vec::new();
            }
            // This post first, then the others in list order.
            let mut all = vec![Alternate {
                lang: p.lang.clone(),
                url: url(p),
            }];
            all.extend(
                versions
                    .iter()
                    .filter(|q| q.lang != p.lang || q.slug != p.slug)
                    .map(|q| Alternate {
                        lang: q.lang.clone(),
                        url: url(q),
                    }),
            );
            if let Some(d) = versions.iter().find(|q| is_default(q)) {
                all.push(Alternate {
                    lang: "x-default".to_owned(),
                    url: url(d),
                });
            }
            all
        })
        .collect()
}

/// The id of each group's own post while `multilang` is off, keyed by (group, is page): its
/// `main` version, else the smallest id (the order every off listing and `/<slug>` lookup
/// use). When the list was cut (`cut`), a group with no `main` version is left out: its own
/// post may be among the posts that were not read.
fn group_reps(posts: &[SitemapPost], main: &str, cut: bool) -> HashMap<(i64, bool), i64> {
    let mut reps: HashMap<(i64, bool), (bool, i64)> = HashMap::new();
    for p in posts {
        let key = (p.lang != main, p.id);
        let best = reps.entry((p.group, p.is_page)).or_insert(key);
        if key < *best {
            *best = key;
        }
    }
    reps.into_iter()
        .filter(|(_, (away, _))| !(cut && *away))
        .map(|(g, (_, id))| (g, id))
        .collect()
}

/// Keeps the first `limit` posts; whether the read had more (it asked for one past the limit).
fn cut_list(posts: &mut Vec<SitemapPost>, limit: usize) -> bool {
    let more = posts.len() > limit;
    posts.truncate(limit);
    more
}

/// At most `limit` URLs; anything left out (including posts past the query limit, `more`) is
/// logged so the owner learns the site needs a sitemap index.
fn capped(mut urls: Vec<SitemapUrl>, more: bool, limit: usize) -> Vec<SitemapUrl> {
    if urls.len() > limit || more {
        let dropped = urls.len().saturating_sub(limit);
        urls.truncate(limit);
        warn(&format!(
            "sitemap.truncated limit={limit} dropped={dropped} more_posts={more}: a sitemap index is needed"
        ));
    }
    urls
}

#[cfg(test)]
mod tests {
    use super::{SitemapPost, SitemapUrl, capped, cut_list, group_reps, sitemap_alternates};

    fn row(lang: &str, slug: &str, group: i64) -> SitemapPost {
        SitemapPost {
            id: group,
            lang: lang.into(),
            slug: slug.into(),
            updated_at: 0,
            group,
            is_page: false,
        }
    }

    fn version(id: i64, lang: &str, group: i64, is_page: bool) -> SitemapPost {
        SitemapPost {
            id,
            is_page,
            ..row(lang, "s", group)
        }
    }

    #[test]
    fn group_reps_prefer_the_main_language_then_the_smallest_id_per_kind() {
        let posts = [
            version(5, "vi", 1, false),
            version(7, "en", 1, false),
            version(3, "vi", 2, false),
            version(4, "fr", 2, false),
            // A page that shares a group number with a post is its own group.
            version(2, "vi", 1, true),
        ];
        let reps = group_reps(&posts, "en", false);
        assert_eq!(reps[&(1, false)], 7);
        assert_eq!(reps[&(2, false)], 3);
        assert_eq!(reps[&(1, true)], 2);
    }

    #[test]
    fn a_list_is_cut_only_when_a_row_came_back_past_the_limit() {
        let mut full: Vec<_> = (1..=3).map(|i| version(i, "en", i, false)).collect();
        assert!(!cut_list(&mut full, 3), "exactly full is not cut");
        assert_eq!(full.len(), 3);
        let mut over: Vec<_> = (1..=4).map(|i| version(i, "en", i, false)).collect();
        assert!(cut_list(&mut over, 3));
        assert_eq!(over.len(), 3);
    }

    #[test]
    fn a_cut_list_drops_the_groups_whose_own_post_may_be_missing() {
        let posts = [version(5, "vi", 1, false), version(7, "en", 2, false)];
        let reps = group_reps(&posts, "en", true);
        assert!(!reps.contains_key(&(1, false)), "the rep may have been cut");
        assert_eq!(reps[&(2, false)], 7);
    }

    #[test]
    fn sitemap_alternates_link_translations_both_ways() {
        let posts = [row("en", "a", 1), row("vi", "b", 1), row("en", "solo", 2)];
        let alt = sitemap_alternates(
            &posts,
            |q| super::routes::post_in(&q.lang, "en", &q.slug),
            |q| q.lang == "en",
        );
        let set = |i: usize| -> Vec<(String, String)> {
            alt[i]
                .iter()
                .map(|a| (a.lang.clone(), a.url.clone()))
                .collect()
        };
        let want = |first: (&str, &str), second: (&str, &str)| {
            [first, second, ("x-default", "/a")].map(|(l, u)| (l.to_owned(), u.to_owned()))
        };
        assert_eq!(set(0), want(("en", "/a"), ("vi", "/vi/b")));
        assert_eq!(set(1), want(("vi", "/vi/b"), ("en", "/a")));
        assert!(alt[2].is_empty(), "no translation, no alternates");
    }

    #[test]
    fn sitemap_alternates_stay_linear_at_the_sitemap_limit() {
        // Pairs of translations. Gate on how work grows, never on wall-clock (#57): 16 runs
        // over 780 posts against one run over 16x the posts. Linear work makes both sides equal
        // (ratio about 1), a per-post scan of the list makes the large side 16x; the bound of 4
        // leaves 4x of room each way. Both sides do the same work in about 11 ms, interleaved,
        // best of 30, so a loaded machine's time slices land on both alike: ratio 0.99-1.02
        // with 64 copies on 16 cores. A 4x input gap timed run against run failed at 9.0 under
        // load (#119). At the 50,000-post sitemap limit a scan would be 2.5e9 steps.
        let posts = |n: i64| -> Vec<SitemapPost> {
            (0..n)
                .map(|i| {
                    row(
                        if i % 2 == 0 { "en" } else { "vi" },
                        &format!("p{i}"),
                        i / 2,
                    )
                })
                .collect()
        };
        let time = |list: &[SitemapPost], times: usize| {
            let t = std::time::Instant::now();
            for _ in 0..times {
                let alt = sitemap_alternates(
                    std::hint::black_box(list),
                    |q| super::routes::post_in(&q.lang, "en", &q.slug),
                    |q| q.lang == "en",
                );
                assert!(alt.iter().all(|a| a.len() == 3));
            }
            t.elapsed()
        };
        let (small, large) = (posts(780), posts(12_480));
        let (mut s, mut l) = (std::time::Duration::MAX, std::time::Duration::MAX);
        // Interleaved, best of each: the minimum is the run least disturbed by other work.
        for _ in 0..30 {
            s = s.min(time(&small, 16));
            l = l.min(time(&large, 1));
        }
        let ratio = l.as_secs_f64() / s.as_secs_f64();
        eprintln!(
            "sitemap alternates: 16 x 780 posts {s:?}, 1 x 12,480 {l:?}, ratio {ratio:.2} (limit 4)"
        );
        assert!(
            ratio < 4.0,
            "16x the posts took {ratio:.1}x the time of 16 small runs"
        );
    }

    #[test]
    fn sitemap_never_exceeds_the_limit() {
        let urls = |n: usize| {
            (0..n)
                .map(|i| SitemapUrl {
                    path: format!("/{i}"),
                    lastmod: None,
                    alternates: Vec::new(),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(capped(urls(3), false, 3).len(), 3);
        let cut = capped(urls(5), false, 3);
        assert_eq!(
            cut.iter().map(|u| u.path.as_str()).collect::<Vec<_>>(),
            ["/0", "/1", "/2"],
            "home and newest posts are kept"
        );
        assert_eq!(capped(urls(3), true, 3).len(), 3);
    }
}
