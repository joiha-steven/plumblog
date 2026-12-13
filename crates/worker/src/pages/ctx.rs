//! Menus, indexes and the theme call shared by every page method.

use super::source::{IndexPresence, ReaderSource, StoredPost};
use super::{Pages, err, site, to_render, warn};
use super::{menu, routes, sections, year};
use plumblog_render::{Alternate, Body, NavItem, PageInfo, Post, Site, SiteIndexes};
use plumblog_store::READER_MAX_OFFSET;

impl<S: ReaderSource> Pages<'_, S> {
    /// [`ReaderSource::index_presence`] for every site language, read once. A failed read is
    /// logged, links no other language and keeps the page out of the cache.
    pub(super) async fn all_presence(&self) -> Vec<IndexPresence> {
        if let Some(found) = self.all_presence.borrow().as_ref() {
            return found.clone();
        }
        let found = match self.src.index_presence(&self.settings.languages).await {
            Ok(found) => found,
            Err(e) => {
                warn(&format!("index.presence_failed detail={e}"));
                self.complete.set(false);
                Vec::new()
            }
        };
        *self.all_presence.borrow_mut() = Some(found.clone());
        found
    }

    /// Reads the main and footer menus for the language the settings read answered the index
    /// presence for (the site language while in one language, where every address is
    /// unprefixed). Only while a menu is set: a query for their tags and one for their pages,
    /// each only when they have some (the default footer menu has neither). A failed read is
    /// logged, leaves both menus out and keeps the page out of the cache.
    pub(super) async fn ensure_menu(&self) {
        self.ensure_results(None).await;
        if self.menu_read.replace(true) {
            return;
        }
        let s = self.settings;
        let reps = s.one_language();
        let lang = match &self.footer {
            Some(f) if !reps => f.lang.as_str(),
            _ => s.lang.as_str(),
        };
        self.ensure_sections(lang, reps).await;
        let (Some(_), false) = (&self.footer, s.menu.is_empty() && s.footer_menu.is_empty()) else {
            return;
        };
        match menu::read(
            self.src,
            &self.settings.menu,
            &self.settings.footer_menu,
            lang,
            &self.settings.lang,
            reps,
        )
        .await
        {
            Ok(read) => *self.menu.borrow_mut() = Some(read),
            Err(e) => {
                warn(&format!("menu.read_failed detail={e}"));
                self.complete.set(false);
            }
        }
    }

    /// The main and footer menus of a page in `lang`, its own tag or post page marked current,
    /// linking the pages of `menu_lang` and labelled in `lang`. A page that did not read the
    /// menus (a 404, search, a preview) or renders in another language still gets the footer
    /// items that need no store read: index pages and links.
    pub(super) fn navs(
        &self,
        (lang, menu_lang): (&str, &str),
        body: &Body<'_>,
        site: &Site,
    ) -> (Vec<NavItem>, Vec<NavItem>) {
        let read = self.menu.borrow();
        let read = read.as_ref().filter(|r| r.lang == menu_lang);
        let unread;
        let (main, footer) = if let Some(r) = read {
            (r.main.as_slice(), r.footer.as_slice())
        } else {
            unread = menu::unread(&self.settings.footer_menu);
            (&[][..], unread.as_slice())
        };
        let here = match body {
            Body::Tag { tag, .. } => Some(tag.url.as_str()),
            Body::Post { post, .. } => Some(post.url.as_str()),
            _ => None,
        };
        let label = |i| menu::index_label(&self.theme, lang, i);
        let links = menu::IndexLinks {
            indexes: &site.indexes,
            feed_url: &site.feed_url,
            label: &label,
        };
        let nav =
            |entries: &[menu::Entry]| menu::nav(entries, menu_lang, self.settings, here, &links);
        (nav(main), nav(footer))
    }

    /// The footer's links to the index pages of `lang` that have something to list. An
    /// unlisted language has none (its index pages are 404s).
    pub(super) fn indexes(&self, lang: &str) -> SiteIndexes {
        let default = &self.settings.lang;
        let Some(row) = self
            .footer
            .as_ref()
            .filter(|r| r.lang == lang && self.settings.languages.iter().any(|l| l == lang))
        else {
            return SiteIndexes::default();
        };
        SiteIndexes {
            tags_url: row
                .tags_listed(default)
                .then(|| routes::taxon_index_in(routes::Taxon::Tag, lang, default)),
            series_url: row
                .series_listed()
                .then(|| routes::taxon_index_in(routes::Taxon::Series, lang, default)),
            archive_url: row
                .archive_listed(default)
                .then(|| routes::archive_index_in(lang, default)),
        }
    }

    /// Renders and logs locale keys the theme asked for but no locale has. Worker logs, not
    /// the system log: this happens while serving a page view, and the system log never
    /// writes per view (docs/ARCHITECTURE.md, System log).
    pub(super) fn render(&self, body: &Body<'_>) -> std::result::Result<String, String> {
        let lang = match body {
            Body::Post { post, .. } => post.lang.as_str(),
            _ => self.info.lang.as_str(),
        };
        self.render_in(lang, body, &[])
    }

    /// [`Pages::render`] in `lang`: the page's `lang`/`dir`, UI text and feed links follow it.
    pub(super) fn render_in(
        &self,
        lang: &str,
        body: &Body<'_>,
        alternates: &[Alternate],
    ) -> std::result::Result<String, String> {
        // A site in one language has one set of index pages and one menu: a translation shown
        // in its own language (`/zh-hant/<slug>`) links them too, labelled in its language.
        let menu_lang = if self.settings.one_language() {
            self.settings.lang.as_str()
        } else {
            lang
        };
        let indexes = self.indexes(menu_lang);
        let other = (lang != self.info.lang).then(|| {
            let year = if self.site.this_year.is_some() {
                year::LIVE
            } else {
                ""
            };
            let mut site = site(self.settings, lang, year);
            site.touch_icon_url.clone_from(&self.site.touch_icon_url);
            // A language's home is its own: the site name links there, and so does the
            // Blog in the page's structured data.
            if matches!(body, Body::Home { .. }) {
                site.home_url = routes::lang_home(lang, 1);
            }
            (
                site,
                PageInfo {
                    lang: lang.to_owned(),
                    ..self.info.clone()
                },
            )
        });
        let (mut site, info) = other.unwrap_or_else(|| (self.site.clone(), self.info.clone()));
        site.indexes = indexes;
        {
            let read = self.sections.borrow();
            // Only the language they were read for: another's tag pages may not exist.
            if read.0 == menu_lang {
                site.sections = sections::links(&read.1, menu_lang, &self.settings.lang);
            }
        }
        (site.nav, site.footer_nav) = self.navs((lang, menu_lang), body, &site);
        // The original shown under another language's address (the not-translated page) names
        // the original as its canonical.
        let info = match body {
            Body::Post { post, .. } if post.lang != lang => PageInfo {
                canonical: format!("{}{}", info.origin, post.url),
                ..info
            },
            // A page of older comments is the post with other comments: the post is its canonical.
            Body::Post {
                post,
                comments: Some(c),
                ..
            } if c.page > 1 => PageInfo {
                canonical: format!("{}{}", info.origin, post.url),
                ..info
            },
            _ => info,
        };
        let report = self
            .theme
            .render_with_results(
                &site,
                &info,
                body,
                alternates,
                &self.results.borrow().clone().unwrap_or_default(),
            )
            .map_err(|e| {
                self.theme_failed.set(true);
                err(e)
            })?;
        for (lang, key) in report.missing {
            warn(&format!("i18n.missing_key lang={lang} key={key}"));
        }
        for p in report.problems {
            warn(&p);
        }
        Ok(report.html)
    }

    /// Where page `n` of a listing starts, or `None` when that is past the offset cap: such a
    /// page is a 404 before any query runs.
    pub(super) fn offset(&self, n: usize) -> Option<usize> {
        let offset = (n - 1).checked_mul(self.per)?;
        (offset < READER_MAX_OFFSET as usize).then_some(offset)
    }

    pub(super) fn render_posts(&self, posts: &[StoredPost]) -> Vec<Post> {
        posts.iter().map(|p| self.to_render(p)).collect()
    }

    /// A stored post as the theme shows it: URLs follow the language rule (the default
    /// language at the root), and the hreflang alternates are its translations.
    pub(super) fn to_render(&self, p: &StoredPost) -> Post {
        to_render(p, self.settings)
    }
}
