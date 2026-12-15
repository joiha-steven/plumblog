//! The reader's posts and site settings, read from the store (D1 in the Worker, the in-memory
//! store in host tests). Query counts per method are in docs/ARCHITECTURE.md (Storage).

mod convert;
use convert::{
    array_items, entries, from_full, from_link, from_related, from_summary, image_url, pages,
    post_images, sitemap_posts,
};
use std::collections::BTreeMap;

use super::db::Db;
use super::routes::is_lang;
use super::source::{
    AuthorInfo, Filter, IndexEntry, IndexPresence, Neighbours, RELATED_POSTS, ReaderSource,
    SeriesInfo, Settings, SitemapPost, Slice, StoredPost, Tag, TaxonPage, YearCount,
};
#[cfg(test)]
use super::stored_toc::toc_from_json;
use super::{core_text, warn};
use crate::api::body::json_string;
use crate::keys;
use plumblog_model::api::Multilang;
use plumblog_model::logo::{LOGO_SETTINGS, LOGO_SIZE_SETTINGS, recorded_size};
use plumblog_model::zone::Zone;
use plumblog_model::{MediaId, PostId, Result, TagId};
use plumblog_render::PostImage;
use plumblog_store::{
    FolderRedirectStore, MEDIA_BY_IDS_MAX, MediaStore, ORIGIN_KEY, PluginResultStore, PostKind,
    ReaderFilter, ReaderPost, ReaderStore, Redirect, RedirectHit, RedirectStore, SettingsStore,
    TaxonomyStore,
};

#[cfg(test)]
thread_local! {
    /// Redirect lookups made on this thread: tests assert that pages that exist make none.
    pub(super) static REDIRECT_LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Site settings keys (JSON values). Every one has a default, so a fresh site renders.
pub const SITE_TITLE_KEY: &str = "site_title";
pub const SITE_DESCRIPTION_KEY: &str = "site_description";
pub const SITE_FOOTER_KEY: &str = "site_footer";
/// The default language: its posts live at `/<slug>`.
pub const SITE_LANG_KEY: &str = "site_lang";
/// JSON array of language codes the site offers; counts only while `multilang` is `by_lang`.
pub const SITE_LANGUAGES_KEY: &str = "site_languages";
/// `"off"` or `"by_lang"` (`api::Multilang`).
pub const MULTILANG_KEY: &str = plumblog_model::api::MULTILANG_SETTING;
/// Posts per listing page, a JSON integer.
pub const SITE_PER_PAGE_KEY: &str = "site_per_page";
/// An IANA zone name; absent is UTC (`plumblog_model::zone`).
pub const SITE_TIMEZONE_KEY: &str = plumblog_model::zone::SETTING;

/// Deprecated: the main menu's tag ids (`api::SITE_MENU_TAGS_SETTING`), while [`MENU_KEY`] is unset.
pub const MENU_TAGS_KEY: &str = plumblog_model::api::SITE_MENU_TAGS_SETTING;
/// The main menu, a JSON array of items (`api::SITE_MENU_SETTING`).
pub const MENU_KEY: &str = plumblog_model::api::SITE_MENU_SETTING;

/// The owner's site icon: an uploaded image's URL (`/media/...`) or an absolute https URL.
pub const SITE_ICON_KEY: &str = "site_icon";
/// Default social card image (same URL forms), used by pages without a cover.
pub const SITE_IMAGE_KEY: &str = "site_image";

pub(crate) const DEFAULT_LANG: &str = "en";
const DEFAULT_PER_PAGE: usize = 10;
const MAX_PER_PAGE: usize = 50;

/// The header logo and its dark variant, each with the size read when it was saved.
fn logos(text: &impl Fn(&str) -> Option<String>, alt: &str) -> [Option<plumblog_render::Logo>; 2] {
    let read = |i: usize| {
        let url = image_url(LOGO_SETTINGS[i], text(LOGO_SETTINGS[i]))?;
        Some(logo(url, text(LOGO_SIZE_SETTINGS[i]), alt))
    };
    let light = read(0);
    // A dark variant of no logo has nothing to vary.
    let dark = light.as_ref().and_then(|_| read(1));
    [light, dark]
}

/// Out of line: inlined per variant it doubled.
#[inline(never)]
fn logo(url: String, record: Option<String>, alt: &str) -> plumblog_render::Logo {
    let size = record.and_then(|r| recorded_size(&r, &url));
    plumblog_render::Logo {
        url,
        width: size.map(|s| s.0),
        height: size.map(|s| s.1),
        alt: alt.to_owned(),
    }
}

/// [`Settings`] from the `(key, value_json)` rows; a missing or malformed value falls back
/// to its default (the bad ones are logged), so no stored value can break a page.
pub fn parse_settings(rows: &[(String, String)]) -> Settings {
    let raw = |key: &str| rows.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    let text = |key: &str| {
        raw(key).and_then(|v| {
            let s = json_string(v);
            if s.is_none() {
                warn(&format!("settings.bad_value key={key}: expected a string"));
            }
            s
        })
    };
    let mut lang_set = false;
    let lang = match text(SITE_LANG_KEY) {
        Some(l) if is_lang(&l) => {
            lang_set = true;
            l
        }
        Some(l) => {
            warn(&format!(
                "settings.bad_value key={SITE_LANG_KEY} value={l:?}"
            ));
            DEFAULT_LANG.to_owned()
        }
        None => DEFAULT_LANG.to_owned(),
    };
    // The same rule as migration 0021's `listing_langs` view: anything but "by_lang" is off,
    // and off keeps `site_languages` stored but lists the main language only.
    let multilang = match text(MULTILANG_KEY) {
        Some(m) => Multilang::parse(&m).unwrap_or_else(|| {
            warn(&format!(
                "settings.bad_value key={MULTILANG_KEY} value={m:?}"
            ));
            Multilang::Off
        }),
        None => Multilang::Off,
    };
    let mut stored_languages = vec![lang.clone()];
    if let Some(v) = raw(SITE_LANGUAGES_KEY) {
        for item in array_items(v) {
            match json_string(item).filter(|l| is_lang(l)) {
                Some(l) if !stored_languages.contains(&l) => stored_languages.push(l),
                Some(_) => {}
                None => warn(&format!(
                    "settings.bad_value key={SITE_LANGUAGES_KEY} item={item}"
                )),
            }
        }
    }
    // Off keeps `site_languages` stored but lists the main language only.
    let languages = if multilang == Multilang::ByLang {
        stored_languages.clone()
    } else {
        vec![lang.clone()]
    };
    let per_page = raw(SITE_PER_PAGE_KEY).map_or(DEFAULT_PER_PAGE, |v| {
        v.trim().parse::<usize>().map_or_else(
            |_| {
                warn(&format!(
                    "settings.bad_value key={SITE_PER_PAGE_KEY} value={v}"
                ));
                DEFAULT_PER_PAGE
            },
            |n| n.clamp(1, MAX_PER_PAGE),
        )
    });
    // Anonymity mode runs the site on UTC even if a zone row survived (the switch, sweep drop it).
    let anonymous = plumblog_store::anonymity::on_in(rows);
    let zone = text(SITE_TIMEZONE_KEY)
        .filter(|_| !anonymous)
        .map_or(Zone::UTC, |n| {
            Zone::parse(&n).unwrap_or_else(|| {
                warn(&format!(
                    "settings.bad_value key={SITE_TIMEZONE_KEY}: not a known time zone"
                ));
                Zone::UTC
            })
        });
    let title = text(SITE_TITLE_KEY)
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| core_text(&lang, keys::SITE_TITLE_FALLBACK));
    Settings {
        anonymous,
        this_year: raw(plumblog_model::api::THIS_YEAR_SETTING).and_then(|v| v.trim().parse().ok()),
        plan: plumblog_model::plan::Plan::from_value_json(raw(plumblog_model::plan::PLAN_SETTING)),
        logo: logos(&text, &title),
        title,
        description: text(SITE_DESCRIPTION_KEY).unwrap_or_default(),
        footer: text(SITE_FOOTER_KEY).unwrap_or_default(),
        lang,
        lang_set,
        languages,
        stored_languages,
        multilang,
        per_page,
        zone,
        origin: text(ORIGIN_KEY).filter(|o| !o.is_empty()),
        icon: image_url(SITE_ICON_KEY, text(SITE_ICON_KEY)),
        image: image_url(SITE_IMAGE_KEY, text(SITE_IMAGE_KEY)),
        icon_png: plumblog_model::api::ICON_PNG_SETTINGS.map(text),
        menu: super::menu::from_settings(raw(MENU_KEY), raw(MENU_TAGS_KEY)),
        footer_menu: super::menu::footer_from_settings(raw(super::menu::FOOTER_KEY)),
    }
}

impl<S: ReaderStore> Db<'_, S> {
    /// What the post page reads beside `found`: its media, translations, neighbours and
    /// related posts. `off` is the site language while `multilang` is off: neighbours and
    /// related posts are the representatives for it, whatever their language (the rows the
    /// listings show). `versions`: the group's other published versions are read too.
    async fn with_context(
        &self,
        found: ReaderPost,
        off: Option<&str>,
        versions: bool,
    ) -> Result<Neighbours> {
        let group = found.post.translation_group;
        let is_post = found.post.kind == PostKind::Post;
        let mut post = from_full(found);
        let media = post_images(self.0.reader_post_media(post.id).await?);
        if versions {
            post.translations = self
                .0
                .reader_translations(group)
                .await?
                .into_iter()
                .filter(|l| !(l.lang == post.lang && l.slug == post.slug))
                // A legacy translation whose slug the router answers under a language prefix
                // (`/vi/tag`...) cannot be read at its URL.
                .filter(|l| !super::routes::is_lang_owned(&l.slug))
                .map(|l| (l.lang, l.slug))
                .collect();
        }
        // Pages have no tags to share; a post without tags has nothing in common with any.
        let related = if is_post && !post.tags.is_empty() {
            let n = u32::try_from(RELATED_POSTS).unwrap_or(u32::MAX);
            let found = match off {
                Some(main) => self.0.reader_related_reps(post.id, main, n).await?,
                None => self.0.reader_related(post.id, n).await?,
            };
            found.into_iter().map(from_related).collect()
        } else {
            Vec::new()
        };
        let (older, newer) = if is_post {
            let n = match off {
                Some(main) => self.0.reader_neighbours_reps(post.id, main).await?,
                None => self.0.reader_neighbours(post.id).await?,
            };
            (n.older.map(from_link), n.newer.map(from_link))
        } else {
            (None, None)
        };
        Ok(Neighbours {
            post,
            older,
            newer,
            media,
            related,
        })
    }
}

fn clamp(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

impl<
    S: SettingsStore
        + ReaderStore
        + TaxonomyStore
        + RedirectStore
        + FolderRedirectStore
        + PluginResultStore
        + MediaStore,
> ReaderSource for Db<'_, S>
{
    // 1 query per MEDIA_BY_IDS_MAX pictures, none for a draft without any.
    async fn draft_media(&self, ids: &[i64]) -> Result<BTreeMap<i64, PostImage>> {
        let ids: Vec<MediaId> = ids.iter().copied().map(MediaId).collect();
        let mut rows = Vec::new();
        for some in ids.chunks(MEDIA_BY_IDS_MAX) {
            rows.extend(self.0.media_by_ids(some).await?);
        }
        Ok(post_images(rows))
    }

    // 1 query, only on a site with a switched-on server part.
    async fn plugin_results(
        &self,
        plugins: &[&str],
        keys: &[&str],
    ) -> Result<Vec<plumblog_store::PluginResultRow>> {
        self.0.plugin_results(plugins, keys).await
    }

    // 1 query.
    async fn redirect(&self, path: &str, default_lang: &str) -> Result<Option<RedirectHit>> {
        #[cfg(test)]
        REDIRECT_LOOKUPS.with(|c| c.set(c.get() + 1));
        self.0.find_redirect_hit(path, default_lang).await
    }

    // 1 query.
    async fn folder_redirect(&self, folders: &[&str]) -> Result<Option<Redirect>> {
        #[cfg(test)]
        REDIRECT_LOOKUPS.with(|c| c.set(c.get() + 1));
        self.0.find_folder_redirect(folders).await
    }

    // 1 query.
    async fn settings(&self) -> Result<Settings> {
        Ok(parse_settings(&self.0.all_settings().await?))
    }

    // 1 query: the settings and the footer flags of one language.
    async fn settings_and_presence(&self, lang: Option<&str>) -> Result<(Settings, IndexPresence)> {
        let (rows, p) = self.0.reader_settings(lang).await?;
        Ok((
            parse_settings(&rows),
            IndexPresence {
                lang: p.lang,
                tags: p.tags,
                series: p.series,
                archive: p.archive,
                taken: p.taken,
            },
        ))
    }

    // 1 query.
    async fn settings_updated(&self) -> Result<Option<i64>> {
        Ok(self
            .0
            .settings_updated_at()
            .await?
            .map(|ms| ms.div_euclid(1000)))
    }

    // 2 queries (count, rows); 1 when the page is past the end or the offset cap.
    async fn posts(&self, filter: Filter<'_>, offset: usize, limit: usize) -> Result<Slice> {
        let f = match filter {
            Filter::Home(l) => ReaderFilter::Home(l),
            Filter::Tag(t, l) => ReaderFilter::Tag(t.id, l),
            Filter::Series(s, l) => ReaderFilter::Series(s.id, l),
            Filter::Author(a, l) => ReaderFilter::Author(a.id, l),
            Filter::Lang(l) => ReaderFilter::Lang(l),
            Filter::Reps(l) => ReaderFilter::Reps(l),
            Filter::YearReps(y, l, zone) => ReaderFilter::YearReps(y, l, zone),
            Filter::NativeHome(l) => ReaderFilter::NativeHome(l),
            Filter::NativeTag(t, l) => ReaderFilter::NativeTag(t.id, l),
            Filter::NativeSeries(s, l) => ReaderFilter::NativeSeries(s.id, l),
            Filter::NativeAuthor(a, l) => ReaderFilter::NativeAuthor(a.id, l),
            Filter::NativeYear(y, l, zone) => ReaderFilter::NativeYear(y, l, zone),
        };
        let page = self.0.reader_posts(f, clamp(offset), clamp(limit)).await?;
        Ok(Slice {
            total: usize::try_from(page.total).unwrap_or(usize::MAX),
            in_lang: usize::try_from(page.in_lang).unwrap_or(usize::MAX),
            posts: page
                .rows
                .into_iter()
                .map(|r| from_summary(r.post, r.tags, r.cover.as_ref(), r.author))
                .collect(),
        })
    }

    // 1 query when there is no such post; else 4 (post, media, translations, neighbours); 3
    // for a page, which has no neighbours.
    async fn post(&self, lang: &str, slug: &str) -> Result<Option<Neighbours>> {
        let Some(found) = self.0.reader_post(lang, slug).await? else {
            return Ok(None);
        };
        self.with_context(found, None, true).await.map(Some)
    }

    // 1 query when there is none; else the post's media, and its neighbours and related posts
    // when it is a post (among the representatives for `main`).
    async fn post_rep(&self, main: &str, slug: &str, versions: bool) -> Result<Option<Neighbours>> {
        let Some(found) = self.0.reader_post_rep(main, slug).await? else {
            return Ok(None);
        };
        self.with_context(found, Some(main), versions)
            .await
            .map(Some)
    }

    // 1 query when there is none; else as `post_rep`, with the translations.
    async fn post_away(&self, main: &str, lang: &str, slug: &str) -> Result<Option<Neighbours>> {
        let Some(found) = self.0.reader_post(lang, slug).await? else {
            return Ok(None);
        };
        self.with_context(found, Some(main), true).await.map(Some)
    }

    // 1 query.
    async fn rep_link(
        &self,
        main: &str,
        lang: &str,
        slug: &str,
    ) -> Result<Option<(String, String)>> {
        Ok(self
            .0
            .reader_rep_link(main, lang, slug)
            .await?
            .map(|l| (l.lang, l.slug)))
    }

    // 1 query.
    async fn feed_reps(&self, main: &str, limit: usize) -> Result<Vec<StoredPost>> {
        Ok(self
            .0
            .reader_feed_reps(main, clamp(limit))
            .await?
            .into_iter()
            .map(from_full)
            .collect())
    }

    // 1 query (none for no posts).
    async fn versions(&self, posts: &mut [StoredPost]) -> Result<()> {
        let ids: Vec<PostId> = posts.iter().map(|p| p.id).collect();
        let found = self.0.reader_versions(&ids).await?;
        for p in posts {
            p.translations = found
                .iter()
                .filter(|(id, l)| *id == p.id && !(l.lang == p.lang && l.slug == p.slug))
                // As on the post page: a legacy translation the router answers under its
                // prefix cannot be read, so it is no label either.
                .filter(|(_, l)| !super::routes::is_lang_owned(&l.slug))
                .map(|(_, l)| (l.lang.clone(), l.slug.clone()))
                .collect();
        }
        Ok(())
    }

    // 1 query.
    async fn feed(&self, lang: &str, limit: usize) -> Result<Vec<StoredPost>> {
        Ok(self
            .0
            .reader_feed(lang, clamp(limit))
            .await?
            .into_iter()
            .map(from_full)
            .collect())
    }

    // 1 query.
    async fn sitemap_posts(&self, limit: usize) -> Result<Vec<SitemapPost>> {
        Ok(sitemap_posts(self.0.reader_sitemap(clamp(limit)).await?))
    }

    // 1 query.
    async fn tag(&self, slug: &str) -> Result<Option<Tag>> {
        Ok(self.0.find_tag(slug).await?.map(|t| Tag {
            id: t.id,
            slug: t.slug,
            name: t.name,
        }))
    }

    // 1 query (none for no ids): one counter row per id by primary key.
    async fn menu_tags(&self, lang: &str, ids: &[TagId], reps: bool) -> Result<Vec<Tag>> {
        let mut found = self.0.reader_menu_tags(lang, ids, reps).await?;
        // The owner's order; the ids are distinct, so there are no ties.
        found.sort_by_key(|(id, _)| ids.iter().position(|i| i == id));
        Ok(found
            .into_iter()
            .map(|(id, t)| Tag {
                id,
                slug: t.slug,
                name: t.name,
            })
            .collect())
    }

    // 1 query, on `tags_section`.
    async fn sections(&self) -> Result<Vec<Tag>> {
        super::sections::read(self.0).await
    }

    // 1 query, by `posts_group_lang` (none for no ids).
    async fn menu_pages(&self, ids: &[PostId]) -> Result<Vec<(PostId, super::menu::PageLink)>> {
        Ok(self
            .0
            .reader_versions(ids)
            .await?
            .into_iter()
            // As in list labels: a legacy version the router answers under its prefix cannot
            // be read, so the menu does not link it.
            .filter(|(_, l)| !super::routes::is_lang_owned(&l.slug))
            .map(|(id, l)| {
                (
                    id,
                    super::menu::PageLink {
                        lang: l.lang,
                        slug: l.slug,
                        title: l.title,
                    },
                )
            })
            .collect())
    }

    // 1 query.
    async fn series(&self, slug: &str) -> Result<Option<SeriesInfo>> {
        Ok(self.0.find_series(slug).await?.map(|s| SeriesInfo {
            id: s.id,
            slug: s.slug,
            title: s.title,
            description: s.description,
        }))
    }

    // 1 query.
    async fn author(&self, slug: &str) -> Result<Option<AuthorInfo>> {
        Ok(self.0.reader_author(slug).await?.map(|a| AuthorInfo {
            id: a.id,
            slug: a.slug,
            name: a.display_name,
        }))
    }

    // 1 query.
    async fn tag_pages(&self, langs: &[String], reps: Option<&str>) -> Result<Vec<TaxonPage>> {
        Ok(pages(match reps {
            Some(main) => self.0.reader_tag_pages_reps(main).await?,
            None => self.0.reader_tag_pages(langs).await?,
        }))
    }

    // 1 query.
    async fn series_pages(&self, langs: &[String], reps: Option<&str>) -> Result<Vec<TaxonPage>> {
        Ok(pages(match reps {
            Some(main) => self.0.reader_series_pages_reps(main).await?,
            None => self.0.reader_series_pages(langs).await?,
        }))
    }

    // 1 query.
    async fn tag_langs(&self, tag: &Tag, langs: &[String]) -> Result<Vec<String>> {
        self.0.reader_tag_langs(tag.id, langs).await
    }

    // 1 query.
    async fn series_langs(&self, series: &SeriesInfo, langs: &[String]) -> Result<Vec<String>> {
        self.0.reader_series_langs(series.id, langs).await
    }

    // 1 query.
    async fn author_pages(&self, langs: &[String], reps: Option<&str>) -> Result<Vec<TaxonPage>> {
        Ok(pages(match reps {
            Some(main) => self.0.reader_author_pages_reps(main).await?,
            None => self.0.reader_author_pages(langs).await?,
        }))
    }

    // 1 query.
    async fn author_langs(&self, author: &AuthorInfo, langs: &[String]) -> Result<Vec<String>> {
        self.0.reader_author_langs(author.id, langs).await
    }

    // 1 query.
    async fn years(&self, reps: Option<&str>, zone: Zone) -> Result<Vec<i32>> {
        match reps {
            Some(main) => self.0.reader_years_reps(main, zone).await,
            None => self.0.reader_years(zone).await,
        }
    }

    // 1 query.
    async fn tag_index(&self, lang: &str, limit: usize, reps: bool) -> Result<Vec<IndexEntry>> {
        let found = if reps {
            self.0.reader_tag_counts_reps(lang, clamp(limit)).await?
        } else {
            self.0.reader_tag_counts(lang, clamp(limit)).await?
        };
        Ok(entries(found))
    }

    // 1 query.
    async fn series_index(&self, lang: &str, limit: usize, reps: bool) -> Result<Vec<IndexEntry>> {
        let found = if reps {
            self.0.reader_series_counts_reps(lang, clamp(limit)).await?
        } else {
            self.0.reader_series_counts(lang, clamp(limit)).await?
        };
        Ok(entries(found))
    }

    // 1 query.
    async fn year_counts(&self, reps: Option<&str>, zone: Zone) -> Result<Vec<YearCount>> {
        let counts = match reps {
            Some(main) => self.0.reader_year_counts_reps(main, zone).await?,
            None => self.0.reader_year_counts(zone).await?,
        };
        Ok(counts
            .into_iter()
            .map(|y| YearCount {
                year: y.year,
                count: usize::try_from(y.count).unwrap_or(usize::MAX),
            })
            .collect())
    }

    // 1 query.
    async fn year_counts_native(&self, lang: &str, zone: Zone) -> Result<Vec<YearCount>> {
        Ok(self
            .0
            .reader_year_counts_native(lang, zone)
            .await?
            .into_iter()
            .map(|y| YearCount {
                year: y.year,
                count: usize::try_from(y.count).unwrap_or(usize::MAX),
            })
            .collect())
    }

    // 1 query (0 for none).
    async fn index_presence(&self, langs: &[String]) -> Result<Vec<IndexPresence>> {
        Ok(self
            .0
            .reader_index_presence(langs)
            .await?
            .into_iter()
            .map(|p| IndexPresence {
                lang: p.lang,
                tags: p.tags,
                series: p.series,
                archive: p.archive,
                taken: p.taken,
            })
            .collect())
    }

    // 1 query.
    async fn post_exists(&self, lang: &str, slug: &str) -> Result<bool> {
        self.0.reader_post_exists(lang, slug).await
    }

    // 1 query.
    async fn langs_with_posts(&self, langs: &[String]) -> Result<Vec<String>> {
        self.0.reader_langs_with_posts(langs).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn the_stored_toc_is_read_and_a_bad_one_is_empty() {
        let toc = toc_from_json(
            r#"[{"level":2,"id":"a","text":"A"},{"level":3,"id":"b","text":"B \u0111"},{"x":1}]"#,
            "p",
        );
        assert_eq!(toc.len(), 2, "an entry without the fields is skipped");
        assert_eq!((toc[1].level, toc[1].id.as_str()), (3, "b"));
        assert!(toc_from_json("not json", "p").is_empty());
        assert!(toc_from_json("[]", "p").is_empty());
    }

    #[test]
    fn an_empty_site_has_defaults() {
        let s = parse_settings(&[]);
        assert_eq!(s.lang, "en");
        assert_eq!(s.languages, ["en"]);
        assert_eq!(s.per_page, 10);
        assert_eq!(s.title, "Untitled site");
        assert_eq!(s.description, "");
        assert!(s.origin.is_none());
    }

    /// Off (no row, "off", or anything but `"by_lang"`) lists the main language only and keeps
    /// the stored list; the same inputs as migration 0021's view (crates/cli/tests/listing).
    #[test]
    fn multilang_off_lists_the_main_language_only() {
        let with = |m: Option<&str>| {
            let mut r = vec![
                (SITE_LANG_KEY, "\"vi\""),
                (SITE_LANGUAGES_KEY, "[\"en\",\"vi\",\"fr\"]"),
            ];
            r.extend(m.map(|m| (MULTILANG_KEY, m)));
            parse_settings(&rows(&r))
        };
        let on = with(Some("\"by_lang\""));
        assert_eq!(on.languages, ["vi", "en", "fr"]);
        assert_eq!(on.multilang, Multilang::ByLang);
        for off in [
            None,
            Some("\"off\""),
            Some("\"BY_LANG\""),
            Some("by_lang"),
            Some("[\"by_lang\"]"),
        ] {
            let s = with(off);
            assert_eq!(s.languages, ["vi"], "{off:?}");
            assert_eq!((s.lang.as_str(), s.multilang), ("vi", Multilang::Off));
        }
        assert_eq!(parse_settings(&[]).multilang, Multilang::Off);
    }

    #[test]
    fn image_settings_accept_media_paths_and_https_only() {
        let one = |v: &str| parse_settings(&rows(&[(SITE_ICON_KEY, v)])).icon;
        assert_eq!(one("\"/media/1/a.png\""), Some("/media/1/a.png".to_owned()));
        assert_eq!(
            one("\"https://x.test/a.png\""),
            Some("https://x.test/a.png".to_owned())
        );
        for bad in [
            "\"\"",
            "\"http://x.test/a\"",
            "\"//x.test/a\"",
            "\"/media/../a\"",
            "\"/media/%2e%2e/admin/\"",
            "\"/media/%2E%2E/admin/\"",
            "\"/media/a b\"",
            "\"/media/a\\\"b\"",
            "7",
        ] {
            assert_eq!(one(bad), None, "{bad}");
        }
        assert!(parse_settings(&[]).image.is_none());
    }

    #[test]
    fn stored_values_are_read_and_bad_ones_fall_back() {
        let s = parse_settings(&rows(&[
            (SITE_TITLE_KEY, "\"Plum\""),
            (MULTILANG_KEY, "\"by_lang\""),
            (SITE_LANG_KEY, "\"vi\""),
            (SITE_LANGUAGES_KEY, "[\"en\", \"vi\", \"EN!\", \"en\"]"),
            (SITE_PER_PAGE_KEY, "500"),
        ]));
        assert_eq!(s.title, "Plum");
        assert_eq!(s.lang, "vi");
        assert_eq!(
            s.languages,
            ["vi", "en"],
            "default first, bad and repeats dropped"
        );
        assert_eq!(s.per_page, 50, "clamped");
        let s = parse_settings(&rows(&[
            (SITE_LANG_KEY, "\"NOT A LANG\""),
            (SITE_PER_PAGE_KEY, "\"ten\""),
            (SITE_TITLE_KEY, "\"  \""),
        ]));
        assert_eq!((s.lang.as_str(), s.per_page), ("en", 10));
        assert_eq!(s.title, "Untitled site");
        assert_eq!(
            parse_settings(&rows(&[(SITE_PER_PAGE_KEY, "0")])).per_page,
            1
        );
    }

    #[test]
    fn the_zone_is_utc_unless_a_known_name_is_stored() {
        assert_eq!(parse_settings(&[]).zone, Zone::UTC);
        let zone = |v: &str| parse_settings(&rows(&[(SITE_TIMEZONE_KEY, v)])).zone;
        assert_eq!(zone("\"Asia/Ho_Chi_Minh\"").name(), "Asia/Ho_Chi_Minh");
        assert_eq!(
            zone("\"Asia/Saigon\"").name(),
            "Asia/Ho_Chi_Minh",
            "an old row's alias"
        );
        // A bad row never breaks a page: it reads as UTC.
        for bad in ["\"Mars/Base\"", "7", "null", "\"\""] {
            assert_eq!(zone(bad), Zone::UTC, "{bad}");
        }
    }

    /// Anonymity mode runs the site on UTC even if a zone row survived.
    #[test]
    fn anonymity_mode_ignores_a_stored_zone() {
        let zone = (SITE_TIMEZONE_KEY, "\"Asia/Ho_Chi_Minh\"");
        let on = parse_settings(&rows(&[zone, ("anonymity", "true")]));
        assert!(on.anonymous);
        assert_eq!(on.zone, Zone::UTC);
        for off in ["false", "\"true\"", "1"] {
            let s = parse_settings(&rows(&[zone, ("anonymity", off)]));
            assert!(!s.anonymous, "{off}");
            assert_eq!(s.zone.name(), "Asia/Ho_Chi_Minh", "{off}");
        }
    }
}
