//! Home, post and translation pages.

use super::db::ExtSource;
use super::routes::Route;
use super::search::SearchSource;
use super::source::{Filter, ReaderSource};
use super::{HTML, Outcome, PageResult, Pages, doc, err, home_alternates, search_redirect, warn};
use super::{routes, source};
use plumblog_render::{Alternate, Body, Post, RelatedPost};

impl<S: ReaderSource> Pages<'_, S> {
    /// Page `n` of the home of `lang`: the default language's at `/`, another site
    /// language's at `/<lang>/`.
    pub(super) async fn home(&self, lang: &str, n: usize) -> PageResult {
        let Some(offset) = self.offset(n) else {
            return Ok(None);
        };
        let default = &self.settings.lang;
        let slice = self
            .list(
                if self.settings.one_language() {
                    Filter::Home(lang)
                } else {
                    Filter::NativeHome(lang)
                },
                offset,
                self.per,
            )
            .await
            .map_err(err)?;
        // Decided from the count: a page past the last one is a 404 (page 1 of an empty
        // site is the empty home).
        if n > 1 && offset >= slice.total {
            return Ok(None);
        }
        let posts = self.render_posts(&slice.posts);
        let refs: Vec<&Post> = posts.iter().collect();
        // Language versions of the home are linked from page 1 only: page 2 of one language
        // is not a translation of page 2 of another.
        let alternates = if n == 1 {
            self.home_alternates(lang).await
        } else {
            Vec::new()
        };
        let body = Body::Home {
            posts: &refs,
            older_url: (offset + slice.posts.len() < slice.total)
                .then(|| routes::home_in(lang, default, n + 1)),
            newer_url: (n > 1).then(|| routes::home_in(lang, default, n - 1)),
            paging: routes::paging(n, self.per, slice.total),
        };
        // The header menu is read here, by the pages that print it only.
        self.ensure_menu().await;
        self.render_in(lang, &body, &alternates).map(Some)
    }

    /// The hreflang set of page 1 of the home of `lang`: the site languages that have a
    /// post (one batched query when the site lists more than one language). A failed read
    /// leaves the head without alternates and the page uncached.
    pub(super) async fn home_alternates(&self, lang: &str) -> Vec<Alternate> {
        let others: Vec<String> = self
            .settings
            .languages
            .iter()
            .filter(|l| **l != self.settings.lang)
            .cloned()
            .collect();
        if others.is_empty() {
            return Vec::new();
        }
        match self.src.langs_with_posts(&others).await {
            Ok(with_posts) => home_alternates(self.settings, lang, &with_posts),
            Err(e) => {
                warn(&format!("home.alternates_failed lang={lang} detail={e}"));
                self.complete.set(false);
                Vec::new()
            }
        }
    }

    /// `/<lang>/search` in a listed language. A post stored with the slug `search` was served
    /// here before the search page took the address, and stays served when the request is no
    /// search (no `q`); the form, when there is no such post, is never cached (`form_only`).
    pub(super) async fn lang_search(
        &self,
        search: &impl SearchSource,
        ext: &impl ExtSource,
        query: &str,
        lang: &str,
        form_only: &mut bool,
    ) -> PageResult {
        if query.is_empty()
            && let Some(html) = self.post(lang, "search", ext).await?
        {
            return Ok(Some(html));
        }
        *form_only = query.is_empty();
        self.search(search, query, lang).await
    }

    pub(super) async fn post(&self, lang: &str, slug: &str, ext: &impl ExtSource) -> PageResult {
        self.post_at(lang, slug, ext, 1).await
    }

    /// The post with its `page`th page of comments (1: the post's own page).
    pub(super) async fn post_at(
        &self,
        lang: &str,
        slug: &str,
        ext: &impl ExtSource,
        page: usize,
    ) -> PageResult {
        let s = self.settings;
        // One language: the page is the group's representative, in the site's language chrome
        // (an original written elsewhere keeps the `lang` of its own text).
        if s.one_language() && lang == s.lang {
            // The group's other versions are read whatever `site_languages` holds: posts can
            // carry languages the setting does not list. A translation lives at
            // `/<lang>/<slug>`, linked as hreflang from here (1 indexed query, one row for a
            // post with no translation).
            let Some(n) = self.src.post_rep(lang, slug, true).await.map_err(err)? else {
                return Ok(None);
            };
            return self.post_page(n, lang, ext, None, page).await;
        }
        let Some(n) = self.src.post(lang, slug).await.map_err(err)? else {
            return Ok(None);
        };
        self.post_page(n, lang, ext, None, page).await
    }

    /// A feed, or the 404 of a language that has none.
    pub(super) async fn feed_outcome(
        &self,
        path: &str,
        lang: Option<&str>,
        format: routes::FeedFormat,
    ) -> std::result::Result<Outcome, String> {
        match self.feed(self.settings, lang, format).await? {
            Some(body) => Ok(doc(format.content_type(), body)),
            None => self.missing(path).await,
        }
    }

    /// [`ReaderSource::posts`] plus the language labels' versions: one more query, only on a site
    /// that stores more than one language.
    pub(super) async fn list(
        &self,
        filter: Filter<'_>,
        offset: usize,
        limit: usize,
    ) -> std::result::Result<source::Slice, plumblog_model::Error> {
        let mut slice = self.src.posts(filter, offset, limit).await?;
        if self.settings.stored_languages.len() > 1 {
            self.src.versions(&mut slice.posts).await?;
        }
        Ok(slice)
    }

    /// While off, `/<lang>/<slug>`: the group's own post goes to its one URL, the root; a
    /// translation is read here, in the site's chrome; anything else is a 404.
    pub(super) async fn translation(
        &self,
        main: &str,
        lang: &str,
        slug: &str,
        path: &str,
        ext: &impl ExtSource,
    ) -> std::result::Result<Outcome, String> {
        let Some(rep) = self.src.rep_link(main, lang, slug).await.map_err(err)? else {
            return self.missing(path).await;
        };
        if (rep.0.as_str(), rep.1.as_str()) == (lang, slug) {
            return Ok(Outcome::Redirect(routes::post(&rep.1)));
        }
        let Some(n) = self.src.post_away(main, lang, slug).await.map_err(err)? else {
            return self.missing(path).await;
        };
        match self.post_page(n, main, ext, Some(&rep), 1).await? {
            Some(html) => {
                let mut out = doc(HTML, html);
                if let Outcome::Page { cacheable, .. } = &mut out {
                    *cacheable &= self.complete.get();
                }
                Ok(out)
            }
            None => self.missing(path).await,
        }
    }

    /// While `multilang` is off, a request whose path names a language other than the site's:
    /// the same page without the prefix, computed from the path (no `redirects` row). A post
    /// goes to its group's representative, or is a 404 when there is none. `None` for a path
    /// that is not such a request.
    pub(super) async fn unprefixed(
        &self,
        route: &Route,
        path: &str,
        query: &str,
        ext: &impl ExtSource,
    ) -> std::result::Result<Option<Outcome>, String> {
        let main = self.settings.lang.as_str();
        // A word shaped like a language that the site never listed is not a prefix: the same
        // 404 as by_lang gives (a stored redirect may still answer), never a redirect home.
        let named = match route {
            Route::LangHome { lang, .. }
            | Route::LangFirstPage { lang }
            | Route::TaxonFirstPage { lang, .. }
            | Route::Tag {
                lang: Some(lang), ..
            }
            | Route::Series {
                lang: Some(lang), ..
            }
            | Route::Author {
                lang: Some(lang), ..
            }
            | Route::TaxonIndex {
                lang: Some(lang), ..
            }
            | Route::Search { lang: Some(lang) }
            | Route::Feed {
                lang: Some(lang), ..
            } => Some(lang.as_str()),
            _ => None,
        };
        let unlisted = named
            .is_some_and(|l| l != main && !self.settings.stored_languages.iter().any(|s| s == l));
        let to = match route {
            Route::LangHome { lang, page } if lang != main => {
                // `/abc/` may be a post `abc` with a trailing slash: the main language's, or
                // a representative written in another language.
                if *page == 1
                    && (self.src.post_exists(main, lang).await.map_err(err)?
                        || self
                            .src
                            .post_rep(main, lang, false)
                            .await
                            .map_err(err)?
                            .is_some())
                {
                    routes::post(lang)
                } else if unlisted {
                    // `/zz/` is `/zz` with a slash, as stored redirects spell it.
                    return self.missing(path.trim_end_matches('/')).await.map(Some);
                } else {
                    routes::home_page(*page)
                }
            }
            _ if unlisted => return self.missing(path).await.map(Some),
            Route::LangFirstPage { lang } if lang != main => routes::home_page(1),
            Route::Tag {
                lang: Some(l),
                slug,
                page,
            } if l != main => routes::tag_in(main, main, slug, *page),
            Route::Series {
                lang: Some(l),
                slug,
                page,
            } if l != main => routes::series_in(main, main, slug, *page),
            Route::Author {
                lang: Some(l),
                slug,
                page,
            } if l != main => routes::author_in(main, main, slug, *page),
            Route::TaxonFirstPage { kind, lang, slug } if lang != main => match kind {
                routes::Taxon::Tag => routes::tag_in(main, main, slug, 1),
                routes::Taxon::Series => routes::series_in(main, main, slug, 1),
                routes::Taxon::Author => routes::author_in(main, main, slug, 1),
            },
            Route::TaxonIndex {
                kind,
                lang: Some(l),
            } if l != main => routes::taxon_index_in(*kind, main, main),
            Route::Search { lang: Some(l) } if l != main => search_redirect(query),
            Route::Feed {
                lang: Some(l),
                format,
            } if l != main => routes::feed(None, *format),
            Route::Post {
                lang: Some(l),
                slug,
            } if l != main => {
                return self.translation(main, l, slug, path, ext).await.map(Some);
            }
            _ => return Ok(None),
        };
        Ok(Some(Outcome::Redirect(to)))
    }

    /// The post page of `n`, in `page_lang`'s chrome (the post's own language, except on a
    /// not-translated page).
    ///
    /// `away`: the group's representative `(lang, slug)` when this is a translation read at
    /// `/<lang>/<slug>` while off: its own URL, the representative linked at the root, and no
    /// comment form (comments live on the representative's page).
    pub(super) async fn post_page(
        &self,
        n: source::Neighbours,
        page_lang: &str,
        ext: &impl ExtSource,
        away: Option<&(String, String)>,
        page: usize,
    ) -> PageResult {
        let slug = n.post.slug.as_str();
        let mut post = self.to_render(&n.post);
        if let Some(rep) = away {
            post.url = routes::post_in(&n.post.lang, &self.settings.lang, slug);
            for t in &mut post.translations {
                if (t.lang.as_str(), t.url.as_str())
                    == (
                        rep.0.as_str(),
                        routes::post_in(&rep.0, &self.settings.lang, &rep.1).as_str(),
                    )
                {
                    t.url = routes::post(&rep.1);
                }
            }
        }
        post.media = n.media;
        self.relink_unlisted(&mut post, &n.post).await?;
        let older = n.older.as_ref().map(|p| self.to_render(p));
        let newer = n.newer.as_ref().map(|p| self.to_render(p));
        // Comments are for posts: a static page shows no form (the comment route refuses it),
        // so it reads none. A failed read shows the post without its comments rather than
        // failing the page; the page is then not cached (see `complete`).
        let comments = if n.post.is_page || away.is_some() {
            None
        } else {
            match ext.comments(&n.post, &self.settings.lang, page).await {
                // The form posts where the post is served: `/<slug>` while off.
                Ok(c) => c.map(|mut c| {
                    let post_url = self.settings.post_url(&n.post.lang, &n.post.slug);
                    if c.more {
                        c.older_url = routes::comments_page(&post_url, page + 1);
                    }
                    if page > 1 {
                        c.newer_url = routes::comments_page(&post_url, page - 1);
                    }
                    if self.settings.one_language() {
                        c.action_url = format!(
                            "{}/comments",
                            self.settings.post_url(&n.post.lang, &n.post.slug)
                        );
                    }
                    c
                }),
                // A page of comments past the reachable range is a 404, not a failed read.
                Err(_) if page > 1 => return Ok(None),
                Err(e) => {
                    warn(&format!("comments.read_failed slug={slug} detail={e}"));
                    self.complete.set(false);
                    None
                }
            }
        };
        // A page of older comments with none on it is no page.
        if page > 1 && comments.as_ref().is_none_or(|c| c.items.is_empty()) {
            return Ok(None);
        }
        post.related = n
            .related
            .iter()
            .map(|r| RelatedPost {
                title: r.title.clone(),
                url: self.settings.post_url(&r.lang, &r.slug),
                lang: r.lang.clone(),
                published_at: r.published_at,
            })
            .collect();
        self.ensure_results(Some(n.post.id.0)).await;
        // The header menu is read here, by the pages that print it only.
        self.ensure_menu().await;
        self.render_in(
            page_lang,
            &Body::Post {
                post: &post,
                prev: older.as_ref(),
                next: newer.as_ref(),
                comments: comments.as_ref(),
            },
            &[],
        )
        .map(Some)
    }
}
