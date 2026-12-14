//! The sample blog `blog theme dev` serves and `blog theme check` renders every template
//! with: the same posts the Worker serves before storage (`crates/worker/sample`), embedded at
//! build time. The CLI may not depend on the Worker, so the small date helper is repeated.

use super::embed::{SAMPLE_FILES, SPECIMEN_FILES};
use plumblog_markdown::Options;
use plumblog_render::{
    Body, CommentItem, Comments, IndexItem, Link, PageInfo, Post, RelatedPost, Report, Site,
    SiteIndexes, Theme, ThemeError, YearItem,
};

pub const ORIGIN: &str = "http://127.0.0.1";

pub struct Sample {
    site: Site,
    /// Pinned first, then newest first; with the post's year.
    posts: Vec<(Post, i32)>,
    /// The specimen post in every language: served by address, in no list.
    specimens: Vec<Post>,
    /// A static page (`/about`): served by address and found by search, in no list.
    page: Post,
    per_page: usize,
    lang: String,
}

/// Header lines (`key: value`) up to the first blank line, then the Markdown body.
fn split(text: &str) -> (Vec<(&str, &str)>, &str) {
    let (head, body) = text.split_once("\n\n").unwrap_or((text, ""));
    let fields = head
        .lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect();
    (fields, body)
}

fn field<'a>(fields: &[(&'a str, &'a str)], name: &str) -> &'a str {
    fields
        .iter()
        .find(|(k, _)| *k == name)
        .map_or("", |(_, v)| v)
}

/// `YYYY-MM-DD` at noon UTC, as the Worker's sample does (Hinnant's days-from-civil).
fn unix_from_date(date: &str) -> (i64, i32) {
    let mut parts = date.split('-').map(|p| p.parse::<i64>().unwrap_or(1));
    let (y, m, d) = (
        parts.next().unwrap_or(1970),
        parts.next().unwrap_or(1),
        parts.next().unwrap_or(1),
    );
    let yy = if m <= 2 { y - 1 } else { y };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (
        (era * 146_097 + doe - 719_468) * 86_400 + 43_200,
        i32::try_from(y).unwrap_or(1970),
    )
}

/// One post from a sample file: header lines, a blank line, the Markdown. With `own_lang` the
/// header's `lang` wins over the site's (the specimen is in six languages; the sample posts
/// all show in the site's).
fn make_post(name: &str, text: &str, site_lang: &str, own_lang: bool) -> (Post, i32) {
    let (f, body) = split(text);
    let slug = name.trim_end_matches(".txt");
    let (at, year) = unix_from_date(field(&f, "date"));
    let excerpt = field(&f, "excerpt");
    let lang = Some(field(&f, "lang"))
        .filter(|l| own_lang && !l.is_empty())
        .unwrap_or(site_lang);
    let post = Post {
        url: format!("/{slug}"),
        title: field(&f, "title").to_owned(),
        lang: lang.to_owned(),
        published_at: at,
        pinned: field(&f, "pinned") == "yes",
        is_page: false,
        excerpt: (!excerpt.is_empty()).then(|| excerpt.to_owned()),
        body: plumblog_markdown::render(body, Options::default()),
        tags: field(&f, "tags")
            .split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(|t| Link {
                name: t.to_owned(),
                url: format!("/tag/{t}"),
            })
            .collect(),
        primary_tag: None,
        cover: None,
        thumb: None,
        media: std::collections::BTreeMap::default(),
        translations: Vec::new(),
        notices: Vec::new(),
        series: None,
        related: Vec::new(),
        author: None,
    };
    (post, year)
}

impl Sample {
    #[must_use]
    pub fn load() -> Self {
        let site_txt = SAMPLE_FILES
            .iter()
            .find(|(n, _)| *n == "site.txt")
            .map_or("", |(_, t)| *t);
        let (s, _) = split(site_txt);
        let lang = field(&s, "lang").to_owned();
        let mut posts: Vec<(Post, i32)> = SAMPLE_FILES
            .iter()
            .filter(|(n, _)| *n != "site.txt")
            .map(|(name, text)| make_post(name, text, &lang, false))
            .collect();
        let specimens = SPECIMEN_FILES
            .iter()
            .map(|(name, text)| make_post(name, text, &lang, true).0)
            .collect();
        posts.sort_by(|a, b| {
            b.0.pinned
                .cmp(&a.0.pinned)
                .then(b.0.published_at.cmp(&a.0.published_at))
        });
        let site = Site {
            title: field(&s, "title").to_owned(),
            description: field(&s, "description").to_owned(),
            default_lang: lang.clone(),
            home_url: "/".to_owned(),
            search_url: Some("/search".to_owned()),
            feed_url: "/feed.xml".to_owned(),
            rss_url: "/rss.xml".to_owned(),
            json_feed_url: "/feed.json".to_owned(),
            // `data:,` keeps the browser from asking for /favicon.ico.
            icon_url: "data:,".to_owned(),
            touch_icon_url: None,
            logo: None,
            logo_dark: None,
            image_url: None,
            author: None,
            footer: field(&s, "footer").to_owned(),
            zone: plumblog_render::Zone::UTC,
            day_only: false,
            this_year: None,
            nav: Vec::new(),
            sections: Vec::new(),
            // Filled per page with the theme's labels (`Route::render`).
            footer_nav: Vec::new(),
            // The footer links are shown, so the check renders them.
            indexes: SiteIndexes {
                tags_url: Some("/tag".to_owned()),
                series_url: Some("/series".to_owned()),
                archive_url: Some("/archive".to_owned()),
            },
            languages: Vec::new(),
            mark_languages: true,
        };
        let mut page = make_post("about.txt", include_str!("sample-page.txt"), &lang, false).0;
        page.is_page = true;
        Self {
            site,
            posts,
            specimens,
            page,
            per_page: field(&s, "per_page").parse().unwrap_or(5).max(1),
            lang,
        }
    }

    /// Paths `blog theme check` renders: every page kind, with and without comments.
    #[must_use]
    pub fn check_targets(&self) -> Vec<String> {
        let first = self.posts.first().map_or("/", |(p, _)| p.url.as_str());
        let year = self.posts.first().map_or(2025, |(_, y)| *y);
        let tag = self
            .posts
            .iter()
            .find_map(|(p, _)| p.tags.first())
            .map_or("life", |t| t.name.as_str());
        let mut v = vec!["/".to_owned(), "/page/2".to_owned(), first.to_owned()];
        v.push(format!("{first}?comments=off"));
        v.push(format!("/tag/{tag}"));
        v.push(format!("/archive/{year}"));
        v.extend(["/tag", "/series", "/archive"].map(str::to_owned));
        v.push("/search".to_owned());
        v.push("/search?q=post".to_owned());
        v.push(self.page.url.clone());
        v.push("/no-such-page".to_owned());
        v.push("/comments/subscription/confirm".to_owned());
        v
    }

    /// Which page `n` is of `total` posts, for the pager's "Page n of m".
    fn paging(&self, n: usize, total: usize) -> Option<plumblog_render::Paging> {
        Some(plumblog_render::Paging {
            number: u32::try_from(n).ok()?,
            count: u32::try_from(total.div_ceil(self.per_page.max(1)).max(1)).ok()?,
        })
    }

    fn slice(
        &self,
        all: &[&Post],
        n: usize,
        base: &str,
    ) -> (Vec<Post>, Option<String>, Option<String>) {
        let from = (n - 1) * self.per_page;
        let part: Vec<Post> = all
            .iter()
            .skip(from)
            .take(self.per_page)
            .map(|p| (*p).clone())
            .collect();
        let link = |m: usize| match (m, base) {
            (1, "") => "/".to_owned(),
            (1, _) => base.to_owned(),
            _ => format!("{base}/page/{m}"),
        };
        let older = (from + self.per_page < all.len()).then(|| link(n + 1));
        let newer = (n > 1).then(|| link(n - 1));
        (part, older, newer)
    }

    /// Renders `target` (`/path?query`) with `theme`; `lang` is the page language.
    /// Returns the HTTP status and the page. Unknown paths are the 404 page.
    pub fn render(
        &self,
        theme: &Theme,
        target: &str,
        lang: &str,
    ) -> (u16, Result<Report, ThemeError>) {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let at = Route {
            sample: self,
            theme,
            lang,
            path,
            query,
        };
        let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        let found = match segs.as_slice() {
            [] => at.home(1),
            ["page", n] => page_n(n).and_then(|n| at.home(n)),
            ["tag", tag, rest @ ..] => at.tag(tag, rest),
            ["tag"] => Some(at.tag_index()),
            // Vietnamese names, to check accents and long words in the index.
            ["vi", "tag"] => Some(Route { lang: "vi", ..at }.tag_index_vi()),
            ["series"] => Some(at.series_index()),
            ["archive"] => Some(at.archive_index()),
            ["archive", year, rest @ ..] => at.archive(year, rest),
            ["search"] => Some(at.search()),
            ["comments", "subscription", "confirm"] => Some(at.subscription()),
            [slug] => at.post(slug),
            _ => None,
        };
        found.map_or_else(|| at.not_found(), |r| (200, r))
    }

    #[must_use]
    pub fn lang(&self) -> &str {
        &self.lang
    }
}

fn sample_comments() -> Comments {
    let item = |id, author: &str, at, src: &str| CommentItem {
        id,
        author: author.to_owned(),
        owner: id == 3,
        created_at: at,
        html: plumblog_markdown::render_comment(src).html,
        edited: id == 2,
        reply_to: String::new(),
        replies: Vec::new(),
    };
    Comments {
        open: true,
        items: vec![
            item(
                1,
                "Linh",
                1_780_000_000,
                "A first comment with *emphasis* and a [link](https://example.com).",
            ),
            {
                let mut second = item(
                    2,
                    "A very long display name that keeps going to test wrapping",
                    1_780_100_000,
                    "A second one.\n\nWith two paragraphs.",
                );
                // One level of replies, one of them by the author and one to a reply.
                let mut by_author = item(3, "Plum", 1_780_200_000, "Thanks, both of you.");
                by_author.owner = true;
                let mut to_reply = item(4, "Linh", 1_780_300_000, "Same here.");
                "Plum".clone_into(&mut to_reply.reply_to);
                second.replies = vec![by_author, to_reply];
                second
            },
        ],
        count: 4,
        action_url: "/comment".to_owned(),
        turnstile_key: String::new(),
        subscribe: false,
        max_length: 2_000,
        name_max_length: 60,
        max_links: 2,
        more: false,
        page: 1,
        older_url: String::new(),
        newer_url: String::new(),
    }
}

fn page_n(s: &str) -> Option<usize> {
    s.parse::<usize>().ok().filter(|n| *n >= 1)
}

/// `/page/N` or nothing after a tag or year.
fn list_page(rest: &[&str]) -> Option<usize> {
    match rest {
        [] => Some(1),
        ["page", n] => page_n(n),
        _ => None,
    }
}

type Rendered = Result<Report, ThemeError>;

/// One request: the sample, the theme and the address, so each page kind is a small method.
struct Route<'a> {
    sample: &'a Sample,
    theme: &'a Theme,
    lang: &'a str,
    path: &'a str,
    query: &'a str,
}

impl Route<'_> {
    fn param(&self, name: &str) -> Option<&str> {
        self.query
            .split('&')
            .find_map(|kv| kv.strip_prefix(name).and_then(|v| v.strip_prefix('=')))
    }

    fn render(&self, body: &Body<'_>) -> Rendered {
        let page = PageInfo {
            lang: self.lang.to_owned(),
            canonical: format!("{ORIGIN}{}", self.path),
            origin: ORIGIN.to_owned(),
        };
        // The default footer menu, labelled in the page's language as the Worker does.
        let mut site = self.sample.site.clone();
        let ix = &site.indexes;
        let label = |k| self.theme.text(self.lang, k, &[]);
        site.footer_nav = [
            (plumblog_render::BROWSE_TAGS, ix.tags_url.clone()),
            (plumblog_render::BROWSE_SERIES, ix.series_url.clone()),
            (plumblog_render::BROWSE_ARCHIVE, ix.archive_url.clone()),
            (plumblog_render::NAV_FEED, Some(site.feed_url.clone())),
        ]
        .into_iter()
        .filter_map(|(k, url)| {
            Some(plumblog_render::NavItem {
                label: label(k),
                url: url?,
                current: false,
                kind: "index",
                rel: "",
            })
        })
        .collect();
        self.theme.render_reporting(&site, &page, body)
    }

    fn all(&self) -> Vec<&Post> {
        self.sample.posts.iter().map(|(p, _)| p).collect()
    }

    fn home(&self, n: usize) -> Option<Rendered> {
        let all = self.all();
        if (n - 1) * self.sample.per_page >= all.len().max(1) {
            return None;
        }
        let (part, older_url, newer_url) = self.sample.slice(&all, n, "");
        let posts: Vec<&Post> = part.iter().collect();
        Some(self.render(&Body::Home {
            posts: &posts,
            older_url,
            newer_url,
            paging: self.sample.paging(n, all.len()),
        }))
    }

    fn tag(&self, tag: &str, rest: &[&str]) -> Option<Rendered> {
        let n = list_page(rest)?;
        let posts: Vec<&Post> = self
            .all()
            .into_iter()
            .filter(|p| p.tags.iter().any(|t| t.name == tag))
            .collect();
        if posts.is_empty() {
            return None;
        }
        let (part, older_url, newer_url) = self.sample.slice(&posts, n, &format!("/tag/{tag}"));
        let refs: Vec<&Post> = part.iter().collect();
        let link = Link {
            name: tag.to_owned(),
            url: format!("/tag/{tag}"),
        };
        Some(self.render(&Body::Tag {
            tag: &link,
            posts: &refs,
            older_url,
            newer_url,
            paging: self.sample.paging(n, posts.len()),
        }))
    }

    fn archive(&self, year: &str, rest: &[&str]) -> Option<Rendered> {
        let year = year.parse::<i32>().ok()?;
        let n = list_page(rest)?;
        let posts: Vec<&Post> = self
            .sample
            .posts
            .iter()
            .filter(|(_, y)| *y == year)
            .map(|(p, _)| p)
            .collect();
        if posts.is_empty() {
            return None;
        }
        let (part, older_url, newer_url) =
            self.sample.slice(&posts, n, &format!("/archive/{year}"));
        let refs: Vec<&Post> = part.iter().collect();
        let mut years: Vec<i32> = self.sample.posts.iter().map(|(_, y)| *y).collect();
        years.sort_unstable_by(|a, b| b.cmp(a));
        years.dedup();
        let years = years
            .into_iter()
            .map(|y| Link {
                name: y.to_string(),
                url: format!("/archive/{y}"),
            })
            .collect();
        Some(self.render(&Body::Archive {
            year,
            posts: &refs,
            years,
            older_url,
            newer_url,
            paging: self.sample.paging(n, posts.len()),
        }))
    }

    fn tag_index_vi(&self) -> Rendered {
        let item = |name: &str, slug: &str, count| IndexItem {
            name: name.to_owned(),
            url: format!("/vi/tag/{slug}"),
            description: String::new(),
            count,
        };
        let items = [
            item("\u{103}n u\u{1ED1}ng", "an-uong", 1),
            item("\u{110}\u{E0} L\u{1EA1}t", "da-lat", 12),
            item(
                "M\u{1ED9}t th\u{1EBB} c\u{F3} t\u{EA}n d\u{E0}i kh\u{E1}c th\u{1B0}\u{1EDD}ng \u{111}\u{1EC3} th\u{1EED} vi\u{1EC7}c xu\u{1ED1}ng d\u{F2}ng tr\u{EA}n m\u{E0}n h\u{EC}nh h\u{1EB9}p",
                "dai",
                3,
            ),
        ];
        self.render(&Body::TagIndex { items: &items })
    }

    fn tag_index(&self) -> Rendered {
        let mut items: Vec<IndexItem> = Vec::new();
        for t in self.all().into_iter().flat_map(|p| &p.tags) {
            match items.iter_mut().find(|i| i.name == t.name) {
                Some(i) => i.count += 1,
                None => items.push(IndexItem {
                    name: t.name.clone(),
                    url: t.url.clone(),
                    description: String::new(),
                    count: 1,
                }),
            }
        }
        self.render(&Body::TagIndex { items: &items })
    }

    /// The sample has no series: two made up, one with a description, one with a very long name.
    fn series_index(&self) -> Rendered {
        let items = vec![
            IndexItem {
                name: "A sample series".to_owned(),
                url: "/series/sample".to_owned(),
                description: "Posts that belong together.".to_owned(),
                count: 3,
            },
            IndexItem {
                name: "A series with a very long name that has to wrap on a narrow screen"
                    .to_owned(),
                url: "/series/long".to_owned(),
                description: String::new(),
                count: 1,
            },
        ];
        self.render(&Body::SeriesIndex { items: &items })
    }

    fn archive_index(&self) -> Rendered {
        let mut years: Vec<YearItem> = Vec::new();
        for (_, y) in &self.sample.posts {
            match years.iter_mut().find(|i| i.year == *y) {
                Some(i) => i.count += 1,
                None => years.push(YearItem {
                    year: *y,
                    url: format!("/archive/{y}"),
                    count: 1,
                }),
            }
        }
        years.sort_by_key(|y| std::cmp::Reverse(y.year));
        self.render(&Body::ArchiveIndex { years: &years })
    }

    fn search(&self) -> Rendered {
        let query = self.param("q").unwrap_or("").replace('+', " ");
        let needle = query.to_lowercase();
        let hits: Vec<&Post> = if needle.is_empty() {
            Vec::new()
        } else {
            self.all()
                .into_iter()
                .chain([&self.sample.page])
                .filter(|p| {
                    p.title.to_lowercase().contains(&needle)
                        || p.body.excerpt.to_lowercase().contains(&needle)
                })
                .collect()
        };
        self.render(&Body::Search {
            query: &query,
            posts: &hits,
            more: false,
        })
    }

    /// A specimen is shown alone, in its own language, with its translations as the language links.
    fn specimen(&self, slug: &str) -> Option<Rendered> {
        let post = self
            .sample
            .specimens
            .iter()
            .find(|p| p.url == format!("/{slug}"))?;
        let mut post = post.clone();
        post.translations = self
            .sample
            .specimens
            .iter()
            .filter(|p| p.url != post.url)
            .map(|p| plumblog_render::Alternate {
                lang: p.lang.clone(),
                url: p.url.clone(),
            })
            .collect();
        let at = Route {
            lang: &post.lang,
            ..*self
        };
        Some(at.render(&Body::Post {
            post: &post,
            prev: None,
            next: None,
            comments: None,
        }))
    }

    fn post(&self, slug: &str) -> Option<Rendered> {
        if let Some(r) = self.specimen(slug) {
            return Some(r);
        }
        let page = &self.sample.page;
        if page.url == format!("/{slug}") {
            return Some(self.render(&Body::Post {
                post: page,
                prev: None,
                next: None,
                comments: None,
            }));
        }
        let all = self.all();
        let i = all.iter().position(|p| p.url == format!("/{slug}"))?;
        let comments = (self.param("comments") != Some("off")).then(sample_comments);
        // The next posts stand in for related ones.
        let mut post = all[i].clone();
        post.related = all
            .iter()
            .filter(|p| p.url != post.url)
            .take(3)
            .map(|p| RelatedPost {
                title: p.title.clone(),
                url: p.url.clone(),
                lang: p.lang.clone(),
                published_at: p.published_at,
            })
            .collect();
        Some(self.render(&Body::Post {
            post: &post,
            prev: i.checked_sub(1).map(|j| all[j]),
            next: all.get(i + 1).copied(),
            comments: comments.as_ref(),
        }))
    }

    /// A reply subscription link that still works: the page with its one button, words from
    /// the core locale as the Worker gives them.
    fn subscription(&self) -> Rendered {
        let text = crate::text::Text::new(self.lang);
        let say = |k| text.t(k, &[]);
        let page = plumblog_render::SubscriptionPage {
            title: say(plumblog_i18n::key!("subscription.confirm_title")),
            text: say(plumblog_i18n::key!("subscription.confirm_text")),
            button: say(plumblog_i18n::key!("subscription.confirm_button")),
            action: format!("{}?t=1.ab", self.path),
        };
        self.render(&Body::Subscription { page: &page })
    }

    fn not_found(&self) -> (u16, Rendered) {
        let recent: Vec<&Post> = self.all().into_iter().take(3).collect();
        (404, self.render(&Body::NotFound { recent: &recent }))
    }
}
