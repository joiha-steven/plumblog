//! Site and post data handed to the theme.

use super::source::{Settings, StoredPost};
use super::{routes, sections, year};
use plumblog_render::{Alternate, Link, Post, Site, SiteIndexes};

/// The hreflang set of page 1 of the home of `lang` (site-relative), the same in a page head
/// and in the sitemap: the default language's home and every other site language's that has
/// a post (`with_posts`), this page first, then `x-default` = `/`. Empty when no other home
/// exists, or when this page is an empty language's own (nothing points to an empty home).
pub(super) fn home_alternates(s: &Settings, lang: &str, with_posts: &[String]) -> Vec<Alternate> {
    let homes: Vec<&str> = std::iter::once(s.lang.as_str())
        .chain(with_posts.iter().map(String::as_str))
        .collect();
    if homes.len() < 2 || !homes.contains(&lang) {
        return Vec::new();
    }
    let alt = |l: &str| Alternate {
        lang: l.to_owned(),
        url: routes::home_in(l, &s.lang, 1),
    };
    let mut all = vec![alt(lang)];
    all.extend(homes.iter().filter(|l| **l != lang).map(|l| alt(l)));
    all.push(Alternate {
        lang: "x-default".to_owned(),
        url: routes::home_page(1),
    });
    all
}

/// The hreflang set of a tag or series page (site-relative): its versions in the languages
/// that have posts (`with`, listed order), this page first, then `x-default` = the default
/// language's when it has posts. Empty when only one language has the page.
pub(super) fn taxon_alternates(
    default: &str,
    lang: &str,
    with: &[String],
    url: impl Fn(&str) -> String,
) -> Vec<Alternate> {
    if with.len() < 2 || !with.iter().any(|l| l == lang) {
        return Vec::new();
    }
    let alt = |l: &str| Alternate {
        lang: l.to_owned(),
        url: url(l),
    };
    let mut all = vec![alt(lang)];
    all.extend(with.iter().filter(|l| *l != lang).map(|l| alt(l)));
    if with.iter().any(|l| l == default) {
        all.push(Alternate {
            lang: "x-default".to_owned(),
            url: url(default),
        });
    }
    all
}

/// Site facts for a page in `lang`: its feed links are that language's feeds.
/// `year`: the request's [`year::tag_at`], fixed where its version was read; `this_year` is
/// used only under [`year::LIVE`], so the render and the page key agree.
pub(super) fn site(s: &Settings, lang: &str, year: &str) -> Site {
    let feed_lang = (lang != s.lang).then_some(lang);
    Site {
        title: s.title.clone(),
        description: s.description.clone(),
        default_lang: s.lang.clone(),
        home_url: "/".to_owned(),
        search_url: Some(routes::search_in(lang, &s.lang)),
        feed_url: routes::feed(feed_lang, routes::FeedFormat::Atom),
        rss_url: routes::feed(feed_lang, routes::FeedFormat::Rss),
        json_feed_url: routes::feed(feed_lang, routes::FeedFormat::Json),
        image_url: s.image.clone(),
        author: None,
        icon_url: s.icon.clone().unwrap_or_else(|| routes::ICON.to_owned()),
        // Needs the theme's colors: `route` sets it.
        touch_icon_url: None,
        logo: s.logo[0].clone(),
        logo_dark: s.logo[1].clone(),
        footer: s.footer.clone(),
        zone: s.zone,
        day_only: s.anonymous,
        // Never a stale year, even when clearing it failed (pages::due).
        this_year: s.this_year.filter(|_| year == year::LIVE),
        nav: Vec::new(),
        sections: Vec::new(),
        footer_nav: Vec::new(),
        indexes: SiteIndexes::default(),
        languages: if s.languages.len() < 2 {
            Vec::new()
        } else {
            s.languages
                .iter()
                .map(|l| plumblog_render::SiteLanguage {
                    lang: l.clone(),
                    home_url: routes::home_in(l, &s.lang, 1),
                })
                .collect()
        },
        mark_languages: !s.one_language(),
    }
}

pub(super) fn to_render(p: &StoredPost, settings: &Settings) -> Post {
    let default_lang = settings.lang.as_str();
    // One language: every taxon page is the site language's, which lists this post.
    let taxon_lang = if settings.one_language() {
        default_lang
    } else {
        p.lang.as_str()
    };
    Post {
        url: settings.post_url(&p.lang, &p.slug),
        title: p.title.clone(),
        lang: p.lang.clone(),
        published_at: p.published_at,
        pinned: p.pinned,
        is_page: p.is_page,
        excerpt: p.excerpt.clone(),
        body: p.body.clone(),
        tags: p
            .tags
            .iter()
            .map(|t| Link {
                name: t.name.clone(),
                url: routes::tag_in(taxon_lang, default_lang, &t.slug, 1),
            })
            .collect(),
        primary_tag: sections::primary(&p.tags, taxon_lang, default_lang),
        cover: p.cover.clone(),
        thumb: None,
        media: std::collections::BTreeMap::default(),
        // Filled by the post page, which knows the site's languages.
        notices: Vec::new(),
        translations: p
            .translations
            .iter()
            .map(|(lang, slug)| plumblog_render::Alternate {
                lang: lang.clone(),
                url: routes::post_in(lang, default_lang, slug),
            })
            .collect(),
        related: Vec::new(),
        series: p.series.as_ref().map(|s| plumblog_render::SeriesRef {
            name: s.title.clone(),
            url: routes::series_in(taxon_lang, default_lang, &s.slug, 1),
            position: s.position,
        }),
        // The author page of the post's own language has this post, so it exists: except in an
        // unlisted language, which has no author pages (`relink_unlisted` clears the link).
        author: p.author.as_ref().map(|a| plumblog_render::AuthorRef {
            name: a.name.clone(),
            url: routes::author_in(taxon_lang, default_lang, &a.slug, 1),
        }),
    }
}
