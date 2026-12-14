//! The page-data builders of `Theme`: what each page kind hands its template.

use super::{
    Alternate, Arc, Body, Calendar, CommentItem, CommentItemData, Comments, CommentsData,
    DateStyle, EntryData, IndexData, Json, LangLabel, LanguageLink, LinkData, MissingKeys,
    NotFoundData, PageKind, Post, PostData, PostPage, PrimaryTagData, RelatedData, RenderMissing,
    RenderProblems, Report, SearchData, SectionLink, Site, Theme, ThemeError, Value, YearsData,
    archive_data, author_data, cut_words, home_data, keys, plain, ser, series_data,
    subscription_data, tag_data, toc_tree,
};

impl Theme {
    /// The language's own name from the `lang.<code>` locale key (read in `page_lang`'s
    /// catalog), else the code: a site may use a language the theme has no name for.
    pub(super) fn language_name(&self, page_lang: &str, code: &str) -> String {
        let key = format!("lang.{code}");
        let name =
            self.shared
                .catalogs
                .get(page_lang)
                .t_template(&key, &[], &MissingKeys::default());
        if name == key { code.to_owned() } else { name }
    }

    /// `page.languages`: every site language, each linking to this page's version in it, else
    /// that language's home; a post page lists only the languages the post has (no link in
    /// place of a missing translation). Empty when the site has one language or the page's own
    /// is not one of them.
    pub(super) fn language_links(
        &self,
        site: &Site,
        lang: &str,
        body: &Body<'_>,
        home_alternates: &[Alternate],
    ) -> Vec<LanguageLink> {
        if site.languages.len() < 2 || !site.languages.iter().any(|l| l.lang == lang) {
            return Vec::new();
        }
        let mut versions: Vec<Alternate> = Vec::new();
        let mut notice_langs: Vec<&str> = Vec::new();
        match body {
            Body::Post { post, .. } => {
                versions.push(Alternate {
                    lang: post.lang.clone(),
                    url: post.url.clone(),
                });
                versions.extend(post.translations.iter().cloned());
                versions.extend(post.notices.iter().cloned());
                notice_langs.extend(post.notices.iter().map(|n| n.lang.as_str()));
            }
            Body::Home { .. } | Body::Tag { .. } | Body::Series { .. } => {
                versions.extend(home_alternates.iter().cloned());
            }
            _ => {}
        }
        let only_versions = matches!(body, Body::Post { .. });
        site.languages
            .iter()
            .filter(|l| !only_versions || versions.iter().any(|a| a.lang == l.lang))
            .map(|l| LanguageLink {
                lang: l.lang.clone(),
                name: self.language_name(lang, &l.lang),
                url: versions
                    .iter()
                    .find(|a| a.lang == l.lang)
                    .map_or_else(|| l.home_url.clone(), |a| a.url.clone()),
                current: l.lang == lang,
                notice: notice_langs.contains(&l.lang.as_str()),
            })
            .collect()
    }

    /// Template kind, meta description and template data for one body.
    pub(super) fn body_data<'b>(
        &self,
        site: &Site,
        body: &Body<'b>,
        lang: &str,
    ) -> (PageKind, String, Value) {
        let zone = self.calendar(site);
        let entries = |posts: &[&'b Post]| self.entries(posts, lang, zone, &site.sections);
        match body {
            Body::Home {
                posts,
                older_url,
                newer_url,
                paging,
            } => home_data(
                site,
                entries(posts),
                (older_url.as_deref(), newer_url.as_deref()),
                *paging,
            ),
            Body::Post {
                post,
                prev,
                next,
                comments,
            } => self.post_data(post, *prev, *next, *comments, lang, (zone, &site.sections)),
            Body::Tag {
                tag,
                posts,
                older_url,
                newer_url,
                paging,
            } => tag_data(
                site,
                tag,
                entries(posts),
                (older_url.as_deref(), newer_url.as_deref()),
                *paging,
            ),
            Body::Author {
                author,
                posts,
                older_url,
                newer_url,
                paging,
            } => author_data(
                site,
                author,
                entries(posts),
                (older_url.as_deref(), newer_url.as_deref()),
                *paging,
            ),
            Body::Series {
                series,
                description,
                posts,
                prev_url,
                next_url,
                parts,
            } => series_data(
                site,
                series,
                description,
                entries(posts),
                prev_url.as_deref(),
                next_url.as_deref(),
                *parts,
            ),
            Body::Archive {
                year,
                posts,
                years,
                older_url,
                newer_url,
                paging,
            } => archive_data(
                site,
                *year,
                entries(posts),
                years,
                older_url.as_deref(),
                newer_url.as_deref(),
                *paging,
            ),
            Body::TagIndex { items } => plain(PageKind::TagIndex, site, IndexData { items }),
            Body::SeriesIndex { items } => plain(PageKind::SeriesIndex, site, IndexData { items }),
            Body::ArchiveIndex { years } => {
                plain(PageKind::ArchiveIndex, site, YearsData { years })
            }
            Body::NotFound { recent } => plain(
                PageKind::NotFound,
                site,
                NotFoundData {
                    posts: entries(recent),
                },
            ),
            Body::Search { query, posts, more } => plain(
                PageKind::Search,
                site,
                self.search_data(query, posts, *more, lang, zone),
            ),
            Body::Subscription { page } => subscription_data(site, page),
        }
    }

    /// The search page's template data.
    pub(super) fn search_data<'a>(
        &self,
        query: &'a str,
        posts: &[&'a Post],
        more: bool,
        lang: &str,
        zone: Calendar,
    ) -> SearchData<'a> {
        SearchData {
            query,
            // Found posts carry no tags, so no primary tag to match with the sections.
            results: self.entries(posts, lang, zone, &[]),
            more,
        }
    }

    /// The post page's template data and meta description.
    pub(super) fn post_data(
        &self,
        post: &Post,
        prev: Option<&Post>,
        next: Option<&Post>,
        comments: Option<&Comments>,
        chrome: &str,
        (zone, sections): (Calendar, &[SectionLink]),
    ) -> (PageKind, String, Value) {
        // The page's chrome language dates the post too: on a not-translated page the body is
        // the original's, but every string around it is the page's.
        let entry = self.entry_in(post, chrome, zone, sections);
        let description = entry.excerpt.clone();
        let html = super::data::untrusted(&crate::body::html(
            &post.body.html,
            &post.media,
            self.image_sizes(),
            post.cover.is_some(),
        ));
        let (toc, toc_entries) = toc_tree(&post.body.toc);
        let data = PostData {
            standfirst: post
                .excerpt
                .as_deref()
                .map(str::trim)
                .filter(|e| !e.is_empty()),
            entry,
            html: &html,
            has_code: post.body.has_code,
            has_math: post.body.has_math,
            has_embed: post.body.has_embed,
            toc,
            toc_entries,
            tags: &post.tags,
            series: post.series.as_ref(),
            author: post.author.as_ref(),
            prev: LinkData::of(prev),
            next: LinkData::of(next),
            related: post
                .related
                .iter()
                .map(|r| {
                    let date = zone.civil(r.published_at);
                    RelatedData {
                        title: &r.title,
                        url: &r.url,
                        lang: &r.lang,
                        date_iso: format!("{:04}-{:02}-{:02}", date.0, date.1, date.2),
                        date_display: self.date_display(chrome, date, zone),
                    }
                })
                .collect(),
        };
        let comments = comments.map(|c| self.comments(chrome, c, zone));
        (
            PageKind::Post,
            description,
            ser(PostPage {
                post: data,
                comments,
            }),
        )
    }

    /// Renders `kind`'s template with a fresh missing-key collector for this render only.
    pub(super) fn run(
        &self,
        kind: PageKind,
        ctx: Value,
        data: Value,
        results: &crate::PluginResults,
        embeds: bool,
    ) -> Result<Report, ThemeError> {
        let missing = Arc::new(RenderMissing::default());
        let problems = Arc::new(RenderProblems::default());
        let plugins: Vec<_> = self
            .look
            .plugins
            .iter()
            .filter(|p| embeds || !p.embed_pages)
            .collect();
        let ctx = minijinja::context! {
            ..minijinja::context! {
                __i18n_missing => Value::from_dyn_object(Arc::clone(&missing)),
                __render_problems => Value::from_dyn_object(Arc::clone(&problems)),
                __plugins => ser(&plugins),
                plugins => ser(results),
            },
            ..ctx,
            ..data
        };
        let html = self.shared.env.get_template(kind.template())?.render(ctx)?;
        let problems = std::mem::take(
            &mut *problems
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        Ok(Report {
            html: self.with_script_hosts(html, embeds),
            missing: missing.0.take(),
            problems,
        })
    }

    /// `html` with, at its very end, the hosts the enabled plugins declare, as a comment the
    /// Worker reads and removes before serving: the reader script policy lets scripts load
    /// from the first list and frames from the second (only the frame hosts whose toggle is
    /// on; `*` when a plugin holding the owner's code has some).
    fn with_script_hosts(&self, mut html: String, embeds: bool) -> String {
        let mut hosts: Vec<&str> = Vec::new();
        let mut frames: Vec<&str> = Vec::new();
        let mut any = false;
        for active in self
            .look
            .plugins
            .iter()
            .filter(|p| embeds || !p.embed_pages)
        {
            if let Some(info) = self.shared.plugins.iter().find(|i| i.name == active.name) {
                hosts.extend(info.hosts.iter().map(String::as_str));
                // Owner code frames what it likes, but only once there is some on the page.
                any |= info.frames_any && active.raw.values().any(|v| !v.trim().is_empty());
                frames.extend(crate::plugin::frames_on(&info.frames, &active.options));
            }
        }
        hosts.sort_unstable();
        hosts.dedup();
        frames.sort_unstable();
        frames.dedup();
        if !hosts.is_empty() || !frames.is_empty() || any {
            html.push_str(super::SCRIPT_HOSTS_MARK);
            html.push_str(&hosts.join(","));
            html.push('|');
            html.push_str(&if any {
                "*".to_owned()
            } else {
                frames.join(",")
            });
            html.push_str("-->");
        }
        html
    }

    /// The visible title of a tag or archive page, for its social and JSON-LD name.
    pub(super) fn list_title(&self, lang: &str, body: &Body<'_>) -> Option<String> {
        match body {
            Body::Tag { tag, .. } => {
                Some(self.text(lang, keys::TAG_TITLE, &[("name", tag.name.clone())]))
            }
            Body::Series { series, .. } => Some(series.name.clone()),
            Body::Author { author, .. } => Some(author.name.clone()),
            Body::Archive { year, .. } => {
                Some(self.text(lang, keys::ARCHIVE_TITLE, &[("year", year.to_string())]))
            }
            Body::TagIndex { .. } => Some(self.text(lang, keys::BROWSE_TAGS, &[])),
            Body::SeriesIndex { .. } => Some(self.text(lang, keys::BROWSE_SERIES, &[])),
            Body::ArchiveIndex { .. } => Some(self.text(lang, keys::BROWSE_ARCHIVE, &[])),
            _ => None,
        }
    }

    /// Rows dated in the page's language `lang`: a row in another language (an untranslated
    /// original) keeps its own words, but its date sits in the page's meta line.
    pub(super) fn entries<'a>(
        &self,
        posts: &[&'a Post],
        lang: &str,
        zone: Calendar,
        sections: &[SectionLink],
    ) -> Vec<EntryData<'a>> {
        posts
            .iter()
            .map(|p| self.entry_in(p, lang, zone, sections))
            .collect()
    }

    pub(super) fn date_display(&self, lang: &str, date: (i32, u32, u32), cal: Calendar) -> String {
        let style = DateStyle::of(self.look.values.get(crate::date::OPTION));
        crate::date::display(|k, a| self.text(lang, k, a), style, date, cal.hide_year)
    }

    pub(super) fn calendar(&self, site: &Site) -> Calendar {
        let on = self
            .look
            .values
            .get(crate::date::HIDE_YEAR)
            .and_then(Json::as_bool);
        let hide_year = site.this_year.filter(|_| on == Some(true));
        Calendar {
            zone: site.zone,
            hide_year,
        }
    }

    pub(super) fn comment_item<'a>(
        &self,
        lang: &str,
        i: &'a CommentItem,
        zone: Calendar,
    ) -> CommentItemData<'a> {
        let (year, month, day) = zone.civil(i.created_at);
        CommentItemData {
            id: i.id,
            author: &i.author,
            owner: i.owner,
            initial: crate::data::initial(&i.author),
            tone: crate::data::tone(&i.author),
            date_iso: format!("{year:04}-{month:02}-{day:02}"),
            date_display: self.date_display(lang, (year, month, day), zone),
            html: super::data::untrusted(&i.html),
            edited: i.edited,
            reply_to: &i.reply_to,
            replies: i
                .replies
                .iter()
                .map(|r| self.comment_item(lang, r, zone))
                .collect(),
        }
    }

    pub(super) fn comments<'a>(
        &self,
        lang: &str,
        c: &'a Comments,
        zone: Calendar,
    ) -> CommentsData<'a> {
        CommentsData {
            open: c.open,
            items: c
                .items
                .iter()
                .map(|i| self.comment_item(lang, i, zone))
                .collect(),
            count: c.count,
            action_url: &c.action_url,
            turnstile_key: &c.turnstile_key,
            subscribe: c.subscribe,
            max_length: c.max_length,
            name_max_length: c.name_max_length,
            max_links: c.max_links,
            more: c.more,
            page: c.page,
            older_url: &c.older_url,
            newer_url: &c.newer_url,
        }
    }

    /// One post row, its date written in `date_lang`.
    pub(super) fn entry_in<'a>(
        &self,
        post: &'a Post,
        date_lang: &str,
        zone: Calendar,
        sections: &[SectionLink],
    ) -> EntryData<'a> {
        let (year, month, day) = zone.civil(post.published_at);
        let excerpt_words = self
            .look
            .values
            .get("excerpt_words")
            .and_then(Json::as_u64)
            .map_or(55, |n| usize::try_from(n).unwrap_or(0));
        let excerpt = match &post.excerpt {
            Some(e) if !e.trim().is_empty() => e.trim().to_owned(),
            _ => cut_words(&post.body.excerpt, excerpt_words),
        };
        // Computed on save by the markdown crate; reading never counts words.
        let minutes = post.body.reading_minutes;
        let date_display = self.date_display(date_lang, (year, month, day), zone);
        EntryData {
            title: &post.title,
            url: &post.url,
            lang: &post.lang,
            pinned: post.pinned,
            is_page: post.is_page,
            excerpt,
            date_iso: format!("{year:04}-{month:02}-{day:02}"),
            date_display,
            year,
            reading_minutes: minutes,
            cover: post.cover.as_ref(),
            thumb: post.thumb.as_ref(),
            primary_tag: post
                .primary_tag
                .as_ref()
                .map(|t| PrimaryTagData::of(t, sections)),
            initial: crate::data::initial(&post.title),
            versions: self.lang_labels(post, date_lang),
            author: post.author.as_ref(),
        }
    }

    /// `post`'s versions for the labels, by language code; none when it has no translation.
    pub(super) fn lang_labels(&self, post: &Post, page_lang: &str) -> Vec<LangLabel> {
        if post.translations.is_empty() {
            return Vec::new();
        }
        let mut all = vec![(post.lang.as_str(), post.url.as_str(), true)];
        all.extend(
            post.translations
                .iter()
                .map(|t| (t.lang.as_str(), t.url.as_str(), false)),
        );
        all.sort_by_key(|v| v.0);
        all.into_iter()
            .map(|(lang, url, current)| LangLabel {
                lang: lang.to_owned(),
                name: self.language_name(page_lang, lang),
                url: url.to_owned(),
                current,
            })
            .collect()
    }
}
