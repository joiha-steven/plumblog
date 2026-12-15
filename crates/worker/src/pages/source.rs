//! What reader pages read. Shaped as queries so a D1 implementation fetches only one page of
//! rows. The Worker serves `db::Db` (the store, `reader_db`); `SampleSource` serves the embedded sample
//! posts to unit tests of rendering and to nothing else.

use plumblog_markdown::Rendered;
use plumblog_model::zone::Zone;
use plumblog_model::{PostId, Result, SeriesId, TagId, UserId};
use plumblog_render::PostImage;
use plumblog_store::{Redirect, RedirectHit};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct StoredPost {
    /// 0 for the embedded samples.
    pub id: PostId,
    pub slug: String,
    pub title: String,
    pub lang: String,
    pub published_at: i64,
    pub pinned: bool,
    /// A static page (kind `page`): no comments, no neighbours.
    pub is_page: bool,
    /// The post's own comment switch; the site switch is read separately.
    pub comments_enabled: bool,
    pub excerpt: Option<String>,
    /// The post page only; sized for a social card (see `pages/cover.rs`).
    pub cover: Option<plumblog_render::Image>,
    pub body: Rendered,
    pub tags: Vec<Tag>,
    /// Other published language versions: `(lang, slug)`.
    pub translations: Vec<(String, String)>,
    /// The series it belongs to; read for the post page only.
    pub series: Option<PostSeries>,
    /// Who wrote it; read for the post page only (a static page names no author).
    pub author: Option<PostAuthor>,
}

/// A post's author as its byline shows it: the public fields only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostAuthor {
    pub slug: String,
    pub name: String,
}

/// An author page's subject.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthorInfo {
    pub id: UserId,
    pub slug: String,
    pub name: String,
}

/// A post's series as its page shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostSeries {
    pub slug: String,
    pub title: String,
    pub position: Option<i64>,
}

/// A series page's subject.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeriesInfo {
    pub id: SeriesId,
    pub slug: String,
    pub title: String,
    pub description: String,
}

/// A tag or series on its index page: with the published posts it has in the page's language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexEntry {
    pub slug: String,
    pub name: String,
    /// A series' description; empty for a tag.
    pub description: String,
    pub count: usize,
}

/// A year on the archive index, with its published posts (all languages).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct YearCount {
    pub year: i32,
    pub count: usize,
}

/// Which index pages have content for one language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexPresence {
    pub lang: String,
    pub tags: bool,
    pub series: bool,
    pub archive: bool,
    pub taken: plumblog_store::ReaderSlugsTaken,
}

impl IndexPresence {
    /// Whether `/<lang>/tag` lists tags: it has some, and no post is stored at the address of a
    /// non-default language (the default language's `/tag` is router-owned).
    #[must_use]
    pub fn tags_listed(&self, default_lang: &str) -> bool {
        self.tags && !(self.taken.tag && self.lang != default_lang)
    }

    /// Whether `/<lang>/archive` lists years: it has posts, and no post is stored at the
    /// address of a non-default language (the default language's `/archive` is router-owned).
    #[must_use]
    pub fn archive_listed(&self, default_lang: &str) -> bool {
        self.archive && !(self.taken.archive && self.lang != default_lang)
    }

    /// Whether `/<lang>/series` lists series: it has some, and no post is stored there.
    #[must_use]
    pub fn series_listed(&self) -> bool {
        self.series && !self.taken.series
    }
}

/// A tag or series page that exists in one language (sitemap).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaxonPage {
    pub slug: String,
    pub name: String,
    pub lang: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    /// 0 for the embedded samples.
    pub id: TagId,
    pub slug: String,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub title: String,
    pub description: String,
    pub footer: String,
    pub lang: String,
    /// Whether `lang` was stored (and valid) rather than the default; the admin's sign-in
    /// pages trust it over the browser's language only then.
    pub lang_set: bool,
    pub per_page: usize,
    /// The site time zone (`site_timezone`); UTC while none is stored. Which calendar day a
    /// reader sees and where the archive's years begin; never shown to readers itself.
    pub zone: plumblog_model::zone::Zone,
    /// Anonymity mode (`api::ANONYMITY_SETTING`): the zone is UTC whatever is stored, and
    /// feeds, the sitemap and JSON-LD state the UTC day only.
    pub anonymous: bool,
    /// The daily job's `this_year` (`plumblog_model::zone::settled_year`); `None` while unset,
    /// null (around New Year) or not a year.
    pub this_year: Option<i32>,
    /// The Cloudflare plan the site is tuned for (`plumblog_model::plan`); free while unset.
    pub plan: plumblog_model::plan::Plan,
    /// Languages the site offers, the default first: `/<lang>/` is a home only for these.
    /// Only `lang` while `multilang` is off.
    pub languages: Vec<String>,
    /// The `site_languages` setting as stored, the default first, whatever `multilang` says: the
    /// languages a `/<lang>/...` address may name while the site is in one language.
    pub stored_languages: Vec<String>,
    /// The `multilang` setting (`api::MULTILANG_SETTING`); a missing or bad value is off.
    pub multilang: plumblog_model::api::Multilang,
    /// Public origin (`https://example.com`) for canonical URLs, feeds and the sitemap.
    /// Production must set it: otherwise the request's Host header decides public URLs.
    pub origin: Option<String>,
    /// The owner's site icon (`/media/...` or an absolute https URL); `None`: the plumblog mark.
    pub icon: Option<String>,
    /// Default social card image for pages without a cover, same URL forms as `icon`.
    pub image: Option<String>,
    /// The inputs hash each uploaded PNG icon was drawn from, in `ICON_PNG_SIZES` order; a size
    /// is served and linked only while its hash is the current one (`docs::icon_inputs_hash`).
    pub icon_png: [Option<String>; 3],
    /// The header logo and its dark variant (`plumblog_model::logo`), as `site.logo` and
    /// `site.logo_dark`; a variant without a logo is `None`.
    pub logo: [Option<plumblog_render::Logo>; 2],
    /// The main menu in the owner's order (`api::SITE_MENU_SETTING`, else the deprecated
    /// `site_menu_tags`); empty for no menu or a bad value.
    pub menu: Vec<super::menu::MenuItem>,
    /// The footer menu in the owner's order (`api::SITE_FOOTER_MENU_SETTING`, else
    /// `menu::default_footer`); empty for no footer menu or a bad value.
    pub footer_menu: Vec<super::menu::MenuItem>,
}

impl Settings {
    /// Whether the site is in one language (`multilang` off): every post a reader sees stands
    /// at `/<slug>`, whatever language it is written in.
    #[must_use]
    pub fn one_language(&self) -> bool {
        self.multilang == plumblog_model::api::Multilang::Off
    }

    /// The site language while it is the only one (`multilang` off): the language whose
    /// representatives every listing shows. `None` otherwise.
    #[must_use]
    pub fn reps(&self) -> Option<&str> {
        self.one_language().then_some(self.lang.as_str())
    }

    /// The URL of a post written in `lang`: at the root while the site is in one language, else
    /// the default language's at the root and any other under `/<lang>/`.
    #[must_use]
    pub fn post_url(&self, lang: &str, slug: &str) -> String {
        if self.one_language() {
            super::routes::post(slug)
        } else {
            super::routes::post_in(lang, &self.lang, slug)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter<'a> {
    /// One language, pinned first, then by date: the home page.
    Home(&'a str),
    /// One language's posts with the tag, newest first.
    Tag(&'a Tag, &'a str),
    /// One language's posts of the series in reading order.
    Series(&'a SeriesInfo, &'a str),
    /// One language's posts by an author, newest first.
    Author(&'a AuthorInfo, &'a str),
    /// One language, newest first (feeds).
    Lang(&'a str),
    /// Each translation group once, by its representative for the language (its own post, else
    /// the group's original), newest first: what feeds and `llms.txt` list while `multilang`
    /// is off.
    Reps(&'a str),
    /// [`Filter::Year`] keeping each group's representative for the language: the archive while
    /// `multilang` is off.
    YearReps(i32, &'a str, Zone),
    /// The `by_lang` forms of `Home`, `Tag`, `Series`, `Author` and `Year`: only posts written
    /// in the language, none standing in for a missing translation.
    NativeHome(&'a str),
    NativeTag(&'a Tag, &'a str),
    NativeSeries(&'a SeriesInfo, &'a str),
    NativeAuthor(&'a AuthorInfo, &'a str),
    NativeYear(i32, &'a str, Zone),
}

/// One page of posts and how many the filter matches in all.
pub struct Slice {
    pub posts: Vec<StoredPost>,
    pub total: usize,
    /// As `plumblog_store::ReaderPage::in_lang`: 0 makes a tag, series or author page a 404.
    pub in_lang: usize,
}

/// One sitemap URL: a published post or page.
pub struct SitemapPost {
    pub id: i64,
    pub lang: String,
    pub slug: String,
    /// Unix seconds.
    pub updated_at: i64,
    /// Posts sharing it are translations of each other.
    pub group: i64,
    /// A static page, not a post: it makes no language home.
    pub is_page: bool,
}

/// A post with its chronological neighbours.
pub struct Neighbours {
    pub post: StoredPost,
    pub older: Option<StoredPost>,
    pub newer: Option<StoredPost>,
    /// The media items the post body uses, by id.
    pub media: BTreeMap<i64, PostImage>,
    /// Up to [`RELATED_POSTS`] posts sharing a tag, best first (title, slug, date only).
    pub related: Vec<StoredPost>,
}

/// Most related posts a post page shows.
pub const RELATED_POSTS: usize = 3;

// Workers are single-threaded, so futures need not be `Send` (see auth::Crypto).
#[allow(async_fn_in_trait)]
/// The content version comes from the store (`db::ExtSource`), not from here.
pub trait ReaderSource {
    async fn settings(&self) -> Result<Settings>;
    /// The media with these ids as a body's images are sized with them, for a draft the store
    /// holds no `post_media` rows of (the editor's preview). Unknown ids are left out.
    async fn draft_media(&self, _ids: &[i64]) -> Result<BTreeMap<i64, PostImage>> {
        Ok(BTreeMap::new())
    }
    /// [`ReaderSource::settings`] and the index presence of `lang` (`None`: the default
    /// language) in the same read, so the footer links cost no query. The default impl reads
    /// twice; the store implementation is 1 query.
    async fn settings_and_presence(&self, lang: Option<&str>) -> Result<(Settings, IndexPresence)> {
        let settings = self.settings().await?;
        let lang = lang.unwrap_or(&settings.lang).to_owned();
        let found = self
            .index_presence(std::slice::from_ref(&lang))
            .await?
            .into_iter()
            .next();
        let presence = found.unwrap_or(IndexPresence {
            lang,
            tags: false,
            series: false,
            archive: false,
            taken: plumblog_store::ReaderSlugsTaken::default(),
        });
        Ok((settings, presence))
    }
    /// Unix seconds the site last changed (its newest setting write), for a feed with no
    /// posts; `None` when it has no settings at all. 1 query.
    async fn settings_updated(&self) -> Result<Option<i64>>;
    /// Published posts, pinned first, then newest first.
    async fn posts(&self, filter: Filter<'_>, offset: usize, limit: usize) -> Result<Slice>;
    /// The published post at `/<lang>/<slug>` with its neighbours and translations.
    async fn post(&self, lang: &str, slug: &str) -> Result<Option<Neighbours>>;
    /// The post or page at `/<slug>` while `multilang` is off (see
    /// `ReaderStore::reader_post_rep`); neighbours and related posts are the representatives
    /// for `main`. `versions`: its group's other published versions are read too (1 query).
    /// 1 query when there is none.
    async fn post_rep(&self, main: &str, slug: &str, versions: bool) -> Result<Option<Neighbours>>;
    /// The published post at `/<lang>/<slug>` read as a translation while `multilang` is off:
    /// as [`ReaderSource::post_rep`] with the versions, neighbours and related posts the
    /// representatives for `main` (the URLs the site serves). 1 query when there is none.
    async fn post_away(&self, main: &str, lang: &str, slug: &str) -> Result<Option<Neighbours>>;
    /// The `(lang, slug)` of the representative of the group of the post at `/<lang>/<slug>`,
    /// while `multilang` is off. 1 query.
    async fn rep_link(
        &self,
        main: &str,
        lang: &str,
        slug: &str,
    ) -> Result<Option<(String, String)>>;
    /// Sets `translations` of listed `posts` to the other published versions of their groups, for
    /// the language labels. 1 query (none for no posts).
    async fn versions(&self, posts: &mut [StoredPost]) -> Result<()>;
    /// [`ReaderSource::feed`] for the representatives for `main`. 1 query.
    async fn feed_reps(&self, main: &str, limit: usize) -> Result<Vec<StoredPost>>;
    /// The newest `limit` posts in one language, with bodies (feeds).
    async fn feed(&self, lang: &str, limit: usize) -> Result<Vec<StoredPost>>;
    /// Newest `limit` published posts and pages, for the sitemap.
    async fn sitemap_posts(&self, limit: usize) -> Result<Vec<SitemapPost>>;
    async fn tag(&self, slug: &str) -> Result<Option<Tag>>;
    /// The tags among `ids` whose page in `lang` exists (a deleted or empty tag is left out),
    /// in the order of `ids`: the main menu. `reps`: a site in one language. 1 query; asked
    /// only while the menu is set. The default has none, for sources without a store.
    async fn menu_tags(&self, _lang: &str, _ids: &[TagId], _reps: bool) -> Result<Vec<Tag>> {
        Ok(Vec::new())
    }
    /// The sections (tags the owner flagged as sections), in the owner's order. 1 query on a
    /// small partial index; asked by the pages that print a menu. The default has none, for
    /// sources without a store.
    async fn sections(&self) -> Result<Vec<Tag>> {
        Ok(Vec::new())
    }
    /// Every published version of each of `ids`' translation groups, as `(asked id, version)`:
    /// the main menu's pages. 1 query; asked only while the menu has pages. The default has
    /// none, for sources without a store.
    async fn menu_pages(&self, _ids: &[PostId]) -> Result<Vec<(PostId, super::menu::PageLink)>> {
        Ok(Vec::new())
    }
    async fn series(&self, slug: &str) -> Result<Option<SeriesInfo>>;
    /// The author with page slug `slug`. 1 query.
    async fn author(&self, slug: &str) -> Result<Option<AuthorInfo>>;
    /// Every (tag, language) among `langs` with a published post: the tag pages that exist
    /// (sitemap), by tag name. 1 query. `reps` is the site language while `multilang` is off:
    /// `langs` is then ignored and every tag the language's listing has an entry for counts,
    /// whatever the language of the entry (the same goes for series and authors).
    async fn tag_pages(&self, langs: &[String], reps: Option<&str>) -> Result<Vec<TaxonPage>>;
    /// As [`ReaderSource::tag_pages`] for series (`name` is the title). 1 query.
    async fn series_pages(&self, langs: &[String], reps: Option<&str>) -> Result<Vec<TaxonPage>>;
    /// Which of `langs` have a published post with the tag, in order. 1 query.
    async fn tag_langs(&self, tag: &Tag, langs: &[String]) -> Result<Vec<String>>;
    /// Which of `langs` have a published post in the series, in order. 1 query.
    async fn series_langs(&self, series: &SeriesInfo, langs: &[String]) -> Result<Vec<String>>;
    /// Every (author, language) among `langs` with a published post: the author pages that
    /// exist (sitemap), by slug; `name` is the display name. 1 query.
    async fn author_pages(&self, langs: &[String], reps: Option<&str>) -> Result<Vec<TaxonPage>>;
    /// Which of `langs` have a published post by the author, in order. 1 query.
    async fn author_langs(&self, author: &AuthorInfo, langs: &[String]) -> Result<Vec<String>>;
    /// Years (as `zone` counts them) that have posts, newest first. `reps` is the site language
    /// while `multilang` is off: only posts that represent their group count.
    async fn years(&self, reps: Option<&str>, zone: Zone) -> Result<Vec<i32>>;
    /// The `limit` most used tags with a published post in `lang`, with their counts. 1 query.
    /// `reps` (a site in one language): every tag the listing has an entry for, as above.
    async fn tag_index(&self, lang: &str, limit: usize, reps: bool) -> Result<Vec<IndexEntry>>;
    /// As [`ReaderSource::tag_index`] for series. 1 query.
    async fn series_index(&self, lang: &str, limit: usize, reps: bool) -> Result<Vec<IndexEntry>>;
    /// Years that have posts, newest first, with their counts; `reps` as for
    /// [`ReaderSource::years`]. 1 query.
    async fn year_counts(&self, reps: Option<&str>, zone: Zone) -> Result<Vec<YearCount>>;
    /// Years (as `zone` counts them) with a post written in `lang`, newest first, with their
    /// counts: the `by_lang` archive of one language. 1 query.
    async fn year_counts_native(&self, lang: &str, zone: Zone) -> Result<Vec<YearCount>>;
    /// Which index pages have content, for each of `langs` in order. 1 query.
    async fn index_presence(&self, langs: &[String]) -> Result<Vec<IndexPresence>>;
    /// Whether a published post or page is at `/<lang>/<slug>`. 1 query.
    async fn post_exists(&self, lang: &str, slug: &str) -> Result<bool>;
    /// Which of `langs` have a published post, in order. 1 query (0 for none).
    async fn langs_with_posts(&self, langs: &[String]) -> Result<Vec<String>>;
    /// The stored redirect of `path` or of its other spelling under `default_lang`. 1 query;
    /// asked only for a path that would otherwise be a 404.
    async fn redirect(&self, path: &str, default_lang: &str) -> Result<Option<RedirectHit>>;
    /// What `plugins`' server parts stored under `keys`. Default: nothing (fixtures, samples).
    async fn plugin_results(
        &self,
        _plugins: &[&str],
        _keys: &[&str],
    ) -> Result<Vec<plumblog_store::PluginResultRow>> {
        Ok(Vec::new())
    }
    /// The folder rule of the first of `folders` (deepest first) that has one, its
    /// `from_path` the folder. 1 query; asked only after [`Self::redirect`] missed. None
    /// where a source keeps no rules (the CLI's sample site).
    async fn folder_redirect(&self, folders: &[&str]) -> Result<Option<Redirect>> {
        let _ = folders;
        Ok(None)
    }
}

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));
