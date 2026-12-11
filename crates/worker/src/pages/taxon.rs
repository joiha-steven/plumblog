//! Tag, series, author and archive pages.

use super::db::ExtSource;
use super::routes;
use super::routes::Route;
use super::source::{Filter, ReaderSource, StoredPost};
use super::{Choice, PageResult, Pages, Step, err, lang_choice, taxon_alternates, warn};
use plumblog_render::{Alternate, Body, Link, Post};

impl<S: ReaderSource> Pages<'_, S> {
    /// Tag and series routes: the page of a listed language, the root form's redirect for the
    /// default language, a 404 for any other prefix.
    pub(super) async fn taxon_route(
        &self,
        route: Route,
        ext: &impl ExtSource,
    ) -> std::result::Result<Step, String> {
        let s = self.settings;
        let (kind, lang, slug, page, first) = match route {
            Route::Tag { lang, slug, page } => (routes::Taxon::Tag, lang, slug, page, false),
            Route::Series { lang, slug, page } => (routes::Taxon::Series, lang, slug, page, false),
            Route::Author { lang, slug, page } => (routes::Taxon::Author, lang, slug, page, false),
            Route::TaxonFirstPage { kind, lang, slug } => (kind, Some(lang), slug, 1, true),
            Route::TaxonIndex { kind, lang } => return self.index_route(kind, lang, ext).await,
            // A post path (the default language's own `/<lang>/` form is handled by the router).
            Route::Post { lang, slug } => {
                let l = lang.as_deref().unwrap_or(&s.lang);
                return Ok(Step::Page(self.post(l, &slug, ext).await?));
            }
            Route::CommentPage { lang, slug, page } => {
                let l = lang.as_deref().unwrap_or(&s.lang);
                // One language: only the root form exists. `/<main>/<slug>/comments/N` is the
                // root's own URL; page 1 is the post.
                if s.one_language() && l != s.lang {
                    return Ok(Step::Page(None));
                }
                if lang.is_some() && l == s.lang {
                    return Ok(Step::Root(routes::comments_page(
                        &routes::post(&slug),
                        page,
                    )));
                }
                if page == 1 {
                    return Ok(Step::Redirect(routes::post_in(l, &s.lang, &slug)));
                }
                return Ok(Step::Page(self.post_at(l, &slug, ext, page).await?));
            }
            _ => return Ok(Step::Page(None)),
        };
        let url = |l: &str, n| match kind {
            routes::Taxon::Tag => routes::tag_in(l, &s.lang, &slug, n),
            routes::Taxon::Series => routes::series_in(l, &s.lang, &slug, n),
            routes::Taxon::Author => routes::author_in(l, &s.lang, &slug, n),
        };
        Ok(match lang_choice(s, lang.as_deref()) {
            // `/<lang>/.../page/1` is the page without it.
            Choice::Serve(l) if first => Step::Redirect(url(&l, 1)),
            Choice::Serve(l) => Step::Page(match kind {
                routes::Taxon::Tag => self.tag(&l, &slug, page).await?,
                routes::Taxon::Series => self.series(&l, &slug, page).await?,
                routes::Taxon::Author => self.author(&l, &slug, page).await?,
            }),
            Choice::Root => Step::Root(url(&s.lang, page)),
            Choice::Unlisted => Step::Page(None),
        })
    }

    /// A post in a language the site does not list is still served at `/<lang>/<slug>`, but
    /// that language has no tag or series pages (they would be 404s). Its tags and series
    /// link to the default language's pages when those have posts, else show as plain text
    /// (an empty `url`; the theme prints no link).
    pub(super) async fn relink_unlisted(
        &self,
        post: &mut Post,
        stored: &StoredPost,
    ) -> std::result::Result<(), String> {
        let s = self.settings;
        // One language: the post is a representative, so its taxon pages (the site
        // language's, linked by `to_render`) list it; nothing to check.
        if s.one_language() || s.languages.contains(&stored.lang) {
            return Ok(());
        }
        let root = std::slice::from_ref(&s.lang);
        for (link, t) in post.tags.iter_mut().zip(&stored.tags) {
            let found = match self.src.tag(&t.slug).await.map_err(err)? {
                Some(tag) => !self
                    .src
                    .tag_langs(&tag, root)
                    .await
                    .map_err(err)?
                    .is_empty(),
                None => false,
            };
            link.url = if found {
                routes::tag_in(&s.lang, &s.lang, &t.slug, 1)
            } else {
                String::new()
            };
        }
        // No author query for this rare case: the byline names the author without a link.
        if let Some(a) = post.author.as_mut() {
            a.url = String::new();
        }
        if let (Some(r), Some(sp)) = (post.series.as_mut(), stored.series.as_ref()) {
            let found = match self.src.series(&sp.slug).await.map_err(err)? {
                Some(x) => !self
                    .src
                    .series_langs(&x, root)
                    .await
                    .map_err(err)?
                    .is_empty(),
                None => false,
            };
            r.url = if found {
                routes::series_in(&s.lang, &s.lang, &sp.slug, 1)
            } else {
                String::new()
            };
        }
        Ok(())
    }

    /// Page `n` of the tag `slug` in `lang`: each translation group once (its `lang` post,
    /// else its original). A tag with no post in `lang` is a 404, not a page of fallbacks.
    pub(super) async fn tag(&self, lang: &str, slug: &str, n: usize) -> PageResult {
        let Some(offset) = self.offset(n) else {
            return Ok(None);
        };
        let Some(tag) = self.src.tag(slug).await.map_err(err)? else {
            return Ok(None);
        };
        let slice = self
            .list(
                if self.settings.one_language() {
                    Filter::Tag(&tag, lang)
                } else {
                    Filter::NativeTag(&tag, lang)
                },
                offset,
                self.per,
            )
            .await
            .map_err(err)?;
        // A page of fallback rows only (no post of `lang` matches) is a 404, as before.
        if slice.posts.is_empty() || (slice.in_lang == 0 && !self.settings.one_language()) {
            return Ok(None);
        }
        let posts = self.render_posts(&slice.posts);
        let refs: Vec<&Post> = posts.iter().collect();
        let default = &self.settings.lang;
        let link = Link {
            name: tag.name.clone(),
            url: routes::tag_in(lang, default, &tag.slug, 1),
        };
        let alternates = if n == 1 {
            let with = self
                .src
                .tag_langs(&tag, &self.settings.languages)
                .await
                .map_err(|e| self.alternates_failed("tag", lang, &e));
            self.taxon_alternates(lang, with, |l| routes::tag_in(l, default, &tag.slug, 1))
        } else {
            Vec::new()
        };
        // The header menu is read here, by the pages that print it only.
        self.ensure_menu().await;
        self.render_in(
            lang,
            &Body::Tag {
                tag: &link,
                posts: &refs,
                older_url: (offset + slice.posts.len() < slice.total)
                    .then(|| routes::tag_in(lang, default, slug, n + 1)),
                newer_url: (n > 1).then(|| routes::tag_in(lang, default, slug, n - 1)),
                paging: routes::paging(n, self.per, slice.total),
            },
            &alternates,
        )
        .map(Some)
    }

    /// The archive pages: a year (paged) or the list of years. While `multilang` is off there is
    /// one archive at the root; `by_lang` has one per site language (`/<lang>/archive`), each
    /// of its own posts, a 404 when it has none. A language the site does not list, and the
    /// default language's prefixed form, behave as for the tag index.
    pub(super) async fn archive_route(
        &self,
        r: Route,
        ext: &impl ExtSource,
    ) -> std::result::Result<Step, String> {
        let s = self.settings;
        let (lang, year, page, first) = match r {
            Route::Archive { lang, year, page } => (lang, Some(year), page, false),
            Route::ArchiveFirstPage { lang, year } => (lang, Some(year), 1, true),
            Route::ArchiveIndex { lang } => (lang, None, 1, false),
            _ => return Ok(Step::Page(None)),
        };
        let url = |l: &str| match year {
            Some(y) => routes::archive_in(l, &s.lang, y, page),
            None => routes::archive_index_in(l, &s.lang),
        };
        let serve = match lang_choice(s, lang.as_deref()) {
            Choice::Root if first => {
                return Ok(Step::Root(routes::archive_in(
                    &s.lang,
                    &s.lang,
                    year.unwrap_or(0),
                    1,
                )));
            }
            Choice::Root => return Ok(Step::Root(url(&s.lang))),
            Choice::Serve(l) if first => {
                return Ok(Step::Redirect(routes::archive_in(
                    &l,
                    &s.lang,
                    year.unwrap_or(0),
                    1,
                )));
            }
            Choice::Serve(l) => l,
            // Not a site language: `/<seg>/archive` is a post path as before; deeper paths 404.
            Choice::Unlisted => {
                return Ok(Step::Page(match (lang, year) {
                    (Some(l), None) => self.post(&l, "archive", ext).await?,
                    _ => None,
                }));
            }
        };
        // A post stored at `/<lang>/archive` before the archive was per language is still
        // served there.
        if year.is_none()
            && lang.is_some()
            && let Some(html) = self.post(&serve, "archive", ext).await?
        {
            return Ok(Step::Page(Some(html)));
        }
        Ok(Step::Page(match year {
            Some(y) => self.archive(&serve, y, page).await?,
            None => self.archive_index(&serve).await?,
        }))
    }

    /// Page `n` of the author page `slug` in `lang`: the author's published posts, each
    /// translation group once (its `lang` post, else its original), newest first. An author
    /// with none in `lang` (or no such author) is a 404, not a page of fallbacks. A disabled
    /// author's page works: their posts stay published. Only the display name and slug are
    /// ever read.
    pub(super) async fn author(&self, lang: &str, slug: &str, n: usize) -> PageResult {
        let Some(offset) = self.offset(n) else {
            return Ok(None);
        };
        let Some(author) = self.src.author(slug).await.map_err(err)? else {
            return Ok(None);
        };
        let slice = self
            .list(
                if self.settings.one_language() {
                    Filter::Author(&author, lang)
                } else {
                    Filter::NativeAuthor(&author, lang)
                },
                offset,
                self.per,
            )
            .await
            .map_err(err)?;
        // A page of fallback rows only (no post of `lang` matches) is a 404, as before.
        if slice.posts.is_empty() || (slice.in_lang == 0 && !self.settings.one_language()) {
            return Ok(None);
        }
        let posts = self.render_posts(&slice.posts);
        let refs: Vec<&Post> = posts.iter().collect();
        let default = &self.settings.lang;
        let link = Link {
            name: author.name.clone(),
            url: routes::author_in(lang, default, &author.slug, 1),
        };
        let alternates = if n == 1 {
            let with = self
                .src
                .author_langs(&author, &self.settings.languages)
                .await
                .map_err(|e| self.alternates_failed("author", lang, &e));
            self.taxon_alternates(lang, with, |l| {
                routes::author_in(l, default, &author.slug, 1)
            })
        } else {
            Vec::new()
        };
        // The header menu is read here, by the pages that print it only.
        self.ensure_menu().await;
        self.render_in(
            lang,
            &Body::Author {
                author: &link,
                posts: &refs,
                older_url: (offset + slice.posts.len() < slice.total)
                    .then(|| routes::author_in(lang, default, slug, n + 1)),
                newer_url: (n > 1).then(|| routes::author_in(lang, default, slug, n - 1)),
                paging: routes::paging(n, self.per, slice.total),
            },
            &alternates,
        )
        .map(Some)
    }

    /// Page `n` of the series `slug` in `lang`, in reading order; like [`Pages::tag`], none in
    /// `lang` is a 404.
    pub(super) async fn series(&self, lang: &str, slug: &str, n: usize) -> PageResult {
        let Some(offset) = self.offset(n) else {
            return Ok(None);
        };
        let Some(series) = self.src.series(slug).await.map_err(err)? else {
            return Ok(None);
        };
        let slice = self
            .list(
                if self.settings.one_language() {
                    Filter::Series(&series, lang)
                } else {
                    Filter::NativeSeries(&series, lang)
                },
                offset,
                self.per,
            )
            .await
            .map_err(err)?;
        // A page of fallback rows only (no post of `lang` matches) is a 404, as before.
        if slice.posts.is_empty() || (slice.in_lang == 0 && !self.settings.one_language()) {
            return Ok(None);
        }
        let posts = self.render_posts(&slice.posts);
        let refs: Vec<&Post> = posts.iter().collect();
        let default = &self.settings.lang;
        let link = Link {
            name: series.title.clone(),
            url: routes::series_in(lang, default, &series.slug, 1),
        };
        let alternates = if n == 1 {
            let with = self
                .src
                .series_langs(&series, &self.settings.languages)
                .await
                .map_err(|e| self.alternates_failed("series", lang, &e));
            self.taxon_alternates(lang, with, |l| {
                routes::series_in(l, default, &series.slug, 1)
            })
        } else {
            Vec::new()
        };
        // The header menu is read here, by the pages that print it only.
        self.ensure_menu().await;
        self.render_in(
            lang,
            &Body::Series {
                series: &link,
                description: &series.description,
                posts: &refs,
                prev_url: (n > 1).then(|| routes::series_in(lang, default, slug, n - 1)),
                next_url: (offset + slice.posts.len() < slice.total)
                    .then(|| routes::series_in(lang, default, slug, n + 1)),
                parts: Some(slice.total),
            },
            &alternates,
        )
        .map(Some)
    }

    /// Logs a failed language lookup and leaves the page uncached, without alternates.
    pub(super) fn alternates_failed(&self, what: &str, lang: &str, e: &impl std::fmt::Display) {
        warn(&format!("{what}.alternates_failed lang={lang} detail={e}"));
        self.complete.set(false);
    }

    /// The hreflang set of page 1 of a tag or series page: the site languages that have posts
    /// in it (`with`, from one query); empty on a failed read.
    pub(super) fn taxon_alternates(
        &self,
        lang: &str,
        with: std::result::Result<Vec<String>, ()>,
        url: impl Fn(&str) -> String,
    ) -> Vec<Alternate> {
        with.map_or_else(
            |()| Vec::new(),
            |with| taxon_alternates(&self.settings.lang, lang, &with, url),
        )
    }

    pub(super) async fn archive(&self, lang: &str, year: i32, n: usize) -> PageResult {
        let Some(offset) = self.offset(n) else {
            return Ok(None);
        };
        // Paged like home: storage work per request stays bounded however busy a year was.
        let filter = if self.settings.one_language() {
            Filter::YearReps(year, &self.settings.lang, self.settings.zone)
        } else {
            Filter::NativeYear(year, lang, self.settings.zone)
        };
        let slice = self.list(filter, offset, self.per).await.map_err(err)?;
        if slice.posts.is_empty() {
            return Ok(None);
        }
        let posts = self.render_posts(&slice.posts);
        let refs: Vec<&Post> = posts.iter().collect();
        let default = &self.settings.lang;
        let years = self
            .archive_years(lang)
            .await?
            .into_iter()
            .map(|y| Link {
                name: y.to_string(),
                url: routes::archive_in(lang, default, y, 1),
            })
            .collect();
        // The header menu is read here, by the pages that print it only.
        self.ensure_menu().await;
        self.render_in(
            lang,
            &Body::Archive {
                year,
                posts: &refs,
                years,
                older_url: (offset + slice.posts.len() < slice.total)
                    .then(|| routes::archive_in(lang, default, year, n + 1)),
                newer_url: (n > 1).then(|| routes::archive_in(lang, default, year, n - 1)),
                paging: routes::paging(n, self.per, slice.total),
            },
            &[],
        )
        .map(Some)
    }

    /// The years the archive of `lang` lists, newest first: its own posts' while `by_lang`, the
    /// representatives' while off.
    pub(super) async fn archive_years(&self, lang: &str) -> std::result::Result<Vec<i32>, String> {
        if self.settings.one_language() {
            self.src
                .years(self.settings.reps(), self.settings.zone)
                .await
                .map_err(err)
        } else {
            Ok(self
                .src
                .year_counts_native(lang, self.settings.zone)
                .await
                .map_err(err)?
                .into_iter()
                .map(|y| y.year)
                .collect())
        }
    }
}
