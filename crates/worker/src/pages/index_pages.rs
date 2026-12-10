//! Index pages, redirects and the 404 page.

use super::db::ExtSource;
use super::folders::followable;
use super::source::{Filter, ReaderSource};
use super::{
    Choice, HTML, INDEX_MAX, NOT_FOUND_SUGGESTIONS, Outcome, PageResult, Pages, Step, err, fold,
    lang_choice, taxon_alternates, warn,
};
use super::{newest, routes};
use plumblog_render::{Body, IndexItem, Post, YearItem};
use plumblog_store::{other_spelling, post_key};

impl<S: ReaderSource> Pages<'_, S> {
    /// `/tag`, `/series` and their `/<lang>` forms: the default language's page, the root
    /// form's redirect for the default language spelled out, a 404 for an unlisted language.
    /// A post stored under the same address before the index pages (`/series`, `/vi/tag`)
    /// is still served.
    pub(super) async fn index_route(
        &self,
        kind: routes::Taxon,
        lang: Option<String>,
        ext: &impl ExtSource,
    ) -> std::result::Result<Step, String> {
        let s = self.settings;
        let slug = routes::taxon_index_in(kind, "", "")
            .trim_start_matches('/')
            .to_owned();
        let serve = match lang_choice(s, lang.as_deref()) {
            Choice::Root => {
                return Ok(Step::Root(routes::taxon_index_in(kind, &s.lang, &s.lang)));
            }
            Choice::Serve(l) => l,
            // Served as a post path (or a 404) as before.
            Choice::Unlisted => {
                return Ok(Step::Page(match lang {
                    Some(l) => self.post(&l, &slug, ext).await?,
                    None => None,
                }));
            }
        };
        // `/tag` is router-owned, so no post can be there; the others may be. The settings read
        // already says whether one is (`footer`): the lookup is made only without that answer.
        let taken = self
            .footer
            .as_ref()
            .filter(|f| f.lang == serve)
            .map(|f| match kind {
                routes::Taxon::Tag => f.taken.tag,
                // Authors have no index page: the route never builds one.
                routes::Taxon::Series | routes::Taxon::Author => f.taken.series,
            });
        if (lang.is_some() || kind == routes::Taxon::Series)
            && taken.unwrap_or(true)
            && let Some(html) = self.post(&serve, &slug, ext).await?
        {
            return Ok(Step::Page(Some(html)));
        }
        Ok(Step::Page(self.taxon_index(kind, &serve).await?))
    }

    /// Every tag or series with published posts in `lang`, alphabetical (case-insensitive),
    /// each with its post count. Nothing to list is a 404, never an empty page.
    pub(super) async fn taxon_index(&self, kind: routes::Taxon, lang: &str) -> PageResult {
        if kind == routes::Taxon::Author {
            return Ok(None); // no author index exists; the arms below treat it as series
        }
        let default = &self.settings.lang;
        // One more than the cap, to know it was reached.
        let mut found = match kind {
            routes::Taxon::Tag => {
                self.src
                    .tag_index(lang, INDEX_MAX + 1, self.settings.one_language())
                    .await
            }
            routes::Taxon::Series | routes::Taxon::Author => {
                self.src
                    .series_index(lang, INDEX_MAX + 1, self.settings.one_language())
                    .await
            }
        }
        .map_err(err)?;
        if found.is_empty() {
            return Ok(None);
        }
        if found.len() > INDEX_MAX {
            // The store answers most used first, so what is cut is the rarest.
            warn(&format!(
                "index.cut kind={} lang={lang} shown={INDEX_MAX}",
                kind.segment_name()
            ));
            found.truncate(INDEX_MAX);
        }
        found.sort_by_cached_key(|e| {
            (
                fold(&e.name),
                e.name.to_lowercase(),
                e.name.clone(),
                e.slug.clone(),
            )
        });
        let items: Vec<IndexItem> = found
            .into_iter()
            .map(|e| IndexItem {
                url: match kind {
                    routes::Taxon::Tag => routes::tag_in(lang, default, &e.slug, 1),
                    routes::Taxon::Series | routes::Taxon::Author => {
                        routes::series_in(lang, default, &e.slug, 1)
                    }
                },
                name: e.name,
                description: e.description,
                count: e.count,
            })
            .collect();
        // hreflang needs the other languages' answers (a second read), a one-language site none.
        let with: Vec<String> = if self.settings.languages.len() < 2 {
            Vec::new()
        } else {
            self.all_presence()
                .await
                .into_iter()
                .filter(|r| match kind {
                    routes::Taxon::Tag => r.tags_listed(default),
                    routes::Taxon::Series | routes::Taxon::Author => r.series_listed(),
                })
                .map(|r| r.lang)
                .collect()
        };
        let alternates = taxon_alternates(default, lang, &with, |l| {
            routes::taxon_index_in(kind, l, default)
        });
        let body = match kind {
            routes::Taxon::Tag => Body::TagIndex { items: &items },
            routes::Taxon::Series | routes::Taxon::Author => Body::SeriesIndex { items: &items },
        };
        // The header menu is read here, by the pages that print it only.
        self.ensure_menu().await;
        self.render_in(lang, &body, &alternates).map(Some)
    }

    /// `/archive` and `/<lang>/archive`: the years with posts, newest first, each with its
    /// count. While `by_lang` the years and counts are `lang`'s own posts, and the page links
    /// the other languages' archives as hreflang like the tag index; off, there is one page.
    pub(super) async fn archive_index(&self, lang: &str) -> PageResult {
        let default = &self.settings.lang;
        let counts = if self.settings.one_language() {
            self.src
                .year_counts(self.settings.reps(), self.settings.zone)
                .await
        } else {
            self.src.year_counts_native(lang, self.settings.zone).await
        }
        .map_err(err)?;
        let years: Vec<YearItem> = counts
            .into_iter()
            .map(|y| YearItem {
                year: y.year,
                url: routes::archive_in(lang, default, y.year, 1),
                count: y.count,
            })
            .collect();
        if years.is_empty() {
            return Ok(None);
        }
        let with: Vec<String> = if self.settings.one_language() || self.settings.languages.len() < 2
        {
            Vec::new()
        } else {
            self.all_presence()
                .await
                .into_iter()
                .filter(|r| r.archive_listed(default))
                .map(|r| r.lang)
                .collect()
        };
        let alternates = taxon_alternates(default, lang, &with, |l| {
            routes::archive_index_in(l, default)
        });
        // The header menu is read here, by the pages that print it only.
        self.ensure_menu().await;
        self.render_in(lang, &Body::ArchiveIndex { years: &years }, &alternates)
            .map(Some)
    }

    /// `/<default lang>/...` has one URL, the root. A stored redirect from the prefixed URL (a
    /// renamed post or author) answers directly, so it is one hop, not two; else the root.
    pub(super) async fn root_or_stored(
        &self,
        path: &str,
        root: String,
    ) -> std::result::Result<Outcome, String> {
        Ok(match self.redirect(path).await? {
            Some(to) => Outcome::Stored(to),
            None => Outcome::Redirect(root),
        })
    }

    /// The site language `path` is under (`/vi/khong-co`), else the default: the language of
    /// the 404 page and of its suggestions.
    pub(super) fn path_lang(&self, path: &str) -> String {
        let first = path.trim_start_matches('/').split('/').next();
        match lang_choice(self.settings, first) {
            Choice::Serve(l) if first.is_some() => l,
            _ => self.settings.lang.clone(),
        }
    }

    /// Where a stored redirect sends `path`, for a path that has no page. One indexed read
    /// that also says whether the target has a row of its own. Automatic rows are stored as
    /// `/<lang>/<slug>`, owner rows as given; a root URL matches either spelling. A target
    /// with a row is a chain or a loop (rows from before chains were collapsed on write): it
    /// is never followed, the 404 stays. A target that is no site path, or is the request
    /// itself, is refused the same way.
    pub(super) async fn redirect(&self, path: &str) -> std::result::Result<Option<String>, String> {
        // Rows are stored encoded with upper hex (`plumblog_store::normalize_from`).
        let encoded = plumblog_model::slug::encode_path(path);
        let path = encoded.as_str();
        let default = &self.settings.lang;
        let mut found = self.src.redirect(path, default).await.map_err(err)?;
        let mut from = path.to_owned();
        // One language: a post renamed in another language left `/<lang>/<old>`, and its
        // address is now `/<old>`, so the root form looks under each stored language too.
        if found.is_none()
            && self.settings.one_language()
            && let Some((_, slug)) = post_key(default, path).filter(|(l, _)| l == default)
        {
            let slug = plumblog_model::slug::encode_path(&slug);
            for l in self
                .settings
                .stored_languages
                .iter()
                .filter(|l| *l != default)
            {
                let under = format!("/{l}/{slug}");
                found = self.src.redirect(&under, default).await.map_err(err)?;
                if found.is_some() {
                    from = under;
                    break;
                }
            }
        }
        let Some(hit) = found else {
            return Ok(None);
        };
        let path = from.as_str();
        let to = hit.to;
        if hit.refused {
            warn(&format!("redirect.loop from={path:?} last={to:?}"));
            return Ok(None);
        }
        if !followable(&to, path) {
            return Ok(None);
        }
        // One language: a target `/<lang>/<slug>` is that post's representative, at its root URL.
        if self.settings.one_language()
            && let Some((l, slug)) = post_key(default, &to).filter(|(l, _)| l != default)
            && let Some(rep) = self.src.rep_link(default, &l, &slug).await.map_err(err)?
            // A translation is its own page; only a group's own post is the root.
            && (rep.0.as_str(), rep.1.as_str()) == (l.as_str(), slug.as_str())
        {
            return Ok(Some(routes::post(&rep.1)));
        }
        // The default language's `/<lang>/...` has one URL, the root: skip the second hop.
        let root = other_spelling(default, &to);
        Ok(Some(
            if to.starts_with(&format!("/{default}/")) && root != to {
                root
            } else {
                to
            },
        ))
    }

    /// The 404 page in `lang`, suggesting that language's own newest posts (`by_lang`).
    pub(super) async fn not_found(&self, lang: &str) -> std::result::Result<String, String> {
        // The home order leads with pinned posts, but "recent" means newest by date: read a few
        // more, sort by date, keep the newest (holds while a site pins at most that many more).
        let mut recent = self
            .list(
                if self.settings.one_language() {
                    Filter::Home(&self.settings.lang)
                } else {
                    Filter::NativeHome(lang)
                },
                0,
                2 * NOT_FOUND_SUGGESTIONS,
            )
            .await
            .map_err(err)?;
        newest::newest_first(&mut recent.posts, |p| p.published_at);
        recent.posts.truncate(NOT_FOUND_SUGGESTIONS);
        let posts = self.render_posts(&recent.posts);
        let refs: Vec<&Post> = posts.iter().collect();
        self.render_in(lang, &Body::NotFound { recent: &refs }, &[])
    }

    pub(super) async fn not_found_page(
        &self,
        lang: String,
    ) -> std::result::Result<Outcome, String> {
        Ok(Outcome::Page {
            status: 404,
            content_type: HTML,
            body: self.not_found(&lang).await?,
            cacheable: true,
        })
    }
}
