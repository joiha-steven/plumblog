//! Routing a reader path to the page that answers it.

use super::db::ExtSource;
use super::routes::Route;
use super::search::SearchSource;
use super::source::{ReaderSource, Settings};
use super::{Outcome, Pages, err, public_origin, site, warn};
use super::{docs, readiness, routes};
use crate::mark;
use plumblog_render::{PageInfo, Theme};
use std::cell::{Cell, RefCell};

#[expect(clippy::too_many_lines, reason = "one match over every route")]
pub(super) async fn route(
    src: &impl ReaderSource,
    theme: Theme,
    ext: &impl ExtSource,
    search: &impl SearchSource,
    path: &str,
    query: &str,
    probe: &readiness::Probe,
) -> std::result::Result<Outcome, String> {
    let failed = &probe.failed;
    // The settings read also answers the footer links of the page's language.
    let parsed = routes::parse(path);
    let (settings, footer) = src
        .settings_and_presence(lang_hint(&parsed))
        .await
        .map_err(err)?;
    // A site in one language has one set of index pages, the site language's: a translation
    // read at `/<lang>/<slug>` links them too (audit S1), so its presence is read again for the
    // site language. One more query, on these pages only, on a cache miss.
    let footer = if settings.one_language() && footer.lang != settings.lang {
        src.index_presence(std::slice::from_ref(&settings.lang))
            .await
            .map_err(err)?
            .pop()
            .unwrap_or(footer)
    } else {
        footer
    };
    readiness::page_lang(path, &settings).clone_into(&mut probe.lang.borrow_mut());
    let origin = public_origin(&settings);
    let mut p = Pages {
        src,
        theme,
        site: site(&settings, &settings.lang, probe.year),
        info: PageInfo {
            lang: settings.lang.clone(),
            // Upper hex, as every link spells it: `%e6` and `%E6` are one page.
            canonical: format!("{origin}{}", plumblog_model::slug::encode_path(path)),
            origin: origin.to_owned(),
        },
        per: settings.per_page.max(1),
        settings: &settings,
        complete: Cell::new(true),
        theme_failed: failed,
        footer: Some(footer),
        menu: RefCell::new(None),
        menu_read: Cell::new(false),
        sections: RefCell::new((String::new(), Vec::new())),
        all_presence: RefCell::new(None),
        results: RefCell::new(None),
    };
    p.site.touch_icon_url = p.touch_icon_url();
    if settings.one_language()
        && let Some(outcome) = p.unprefixed(&parsed, path, query, ext).await?
    {
        return Ok(outcome);
    }
    let mut form_only = false;
    let page = match parsed {
        Route::Redirect(to) => return Ok(Outcome::Redirect(to)),
        Route::Home { page } => p.home(&settings.lang, page).await?,
        // The default language's home is the root, one URL.
        Route::LangFirstPage { lang } if lang == settings.lang => {
            return Ok(Outcome::Redirect(routes::home_page(1)));
        }
        Route::LangFirstPage { lang } if settings.languages.contains(&lang) => {
            return Ok(Outcome::Redirect(routes::lang_home(&lang, 1)));
        }
        Route::LangHome { lang, page } if lang == settings.lang => {
            return Ok(Outcome::Redirect(routes::home_page(page)));
        }
        Route::LangHome { lang, page } if settings.languages.contains(&lang) => {
            p.home(&lang, page).await?
        }
        // Not a site language: `/abc/` may still be a default-language post with a trailing
        // slash (the redirect it always had); anything else is a 404.
        Route::LangHome { lang, page: 1 } => {
            if src.post_exists(&settings.lang, &lang).await.map_err(err)? {
                return Ok(Outcome::Redirect(routes::post(&lang)));
            }
            None
        }
        // The default language lives at the root: its `/<lang>/` form has one URL, the root.
        Route::Post {
            lang: Some(l),
            slug,
        } if l == settings.lang => return p.root_or_stored(path, routes::post(&slug)).await,
        r @ (Route::Post { .. }
        | Route::CommentPage { .. }
        | Route::Tag { .. }
        | Route::Series { .. }
        | Route::Author { .. }
        | Route::TaxonFirstPage { .. }
        | Route::TaxonIndex { .. }) => match p.taxon_route(r, ext).await? {
            Step::Page(html) => html,
            Step::Redirect(to) => return Ok(Outcome::Redirect(to)),
            Step::Root(to) => return p.root_or_stored(path, to).await,
        },
        r @ (Route::Archive { .. }
        | Route::ArchiveFirstPage { .. }
        | Route::ArchiveIndex { .. }) => match p.archive_route(r, ext).await? {
            Step::Page(html) => html,
            Step::Redirect(to) => return Ok(Outcome::Redirect(to)),
            Step::Root(to) => return p.root_or_stored(path, to).await,
        },
        Route::Search { lang: None } => p.search(search, query, &settings.lang).await?,
        Route::Search { lang: Some(l) } if l == settings.lang => {
            return Ok(Outcome::Redirect(search_redirect(query)));
        }
        Route::Search { lang: Some(l) } if settings.languages.contains(&l) => {
            p.lang_search(search, ext, query, &l, &mut form_only)
                .await?
        }
        Route::Feed { lang, format } => return p.feed_outcome(path, lang.as_deref(), format).await,
        Route::Sitemap => return Ok(doc(docs::XML, p.sitemap(&settings).await?)),
        Route::Robots => return Ok(doc(docs::TEXT, docs::robots(origin))),
        Route::Llms => return Ok(doc(docs::TEXT, p.llms(&settings).await?)),
        Route::Icon => return Ok(doc(docs::SVG, mark::plum_icon(mark::SITE_PLATE, false))),
        Route::IconMaskable => {
            return Ok(doc(docs::SVG, mark::plum_icon(mark::SITE_PLATE, true)));
        }
        // Stale or never drawn: a 404 like any other, so nothing keeps it and the admin's next
        // upload shows at once.
        Route::IconPng(size) => {
            return Ok(match p.icon_png(size) {
                Some(hash) => doc(docs::PNG, hash),
                None => p.missing(path).await?,
            });
        }
        Route::Manifest => return Ok(doc(docs::MANIFEST, p.manifest())),
        Route::Favicon => return Ok(favicon(&settings)),
        // `/<seg>/search` where `seg` is no site language: an ordinary post path as before.
        Route::Search { lang: Some(l) } => p.post(&l, "search", ext).await?,
        // A language home past page 1 of an unlisted language, or nothing at all.
        Route::LangHome { .. } | Route::LangFirstPage { .. } | Route::NotFound => None,
    };
    let mut out = match page {
        Some(html) => doc(HTML, html),
        None => p.missing(path).await?,
    };
    if let Outcome::Page { cacheable, .. } = &mut out {
        *cacheable &= p.complete.get() && !form_only;
    }
    Ok(out)
}

/// Most rows a tag or series index lists: the most used ones, then alphabetical. A busier site
/// cuts the rarest (logged as `index.cut`): the page stays readable and the read bounded.
pub(super) const INDEX_MAX: usize = 500;

/// The alphabetical key of an index entry: lowercase, with Vietnamese accents folded so
/// accented vowels sort as their base letter and d-stroke as d (a-breve beside a, etc.). Combining marks (decomposed text) are
/// dropped. A full collation is not worth a new crate; ties fall back to the plain name.
pub(super) fn fold(name: &str) -> String {
    // Vietnamese vowels with marks, as escapes (source files stay ASCII).
    const VOWELS: [(char, &str); 6] = [
        (
            'a',
            "\u{E0}\u{E1}\u{1EA3}\u{E3}\u{1EA1}\u{103}\u{1EB1}\u{1EAF}\u{1EB3}\u{1EB5}\u{1EB7}\u{E2}\u{1EA7}\u{1EA5}\u{1EA9}\u{1EAB}\u{1EAD}",
        ),
        (
            'e',
            "\u{E8}\u{E9}\u{1EBB}\u{1EBD}\u{1EB9}\u{EA}\u{1EC1}\u{1EBF}\u{1EC3}\u{1EC5}\u{1EC7}",
        ),
        ('i', "\u{EC}\u{ED}\u{1EC9}\u{129}\u{1ECB}"),
        (
            'o',
            "\u{F2}\u{F3}\u{1ECF}\u{F5}\u{1ECD}\u{F4}\u{1ED3}\u{1ED1}\u{1ED5}\u{1ED7}\u{1ED9}\u{1A1}\u{1EDD}\u{1EDB}\u{1EDF}\u{1EE1}\u{1EE3}",
        ),
        (
            'u',
            "\u{F9}\u{FA}\u{1EE7}\u{169}\u{1EE5}\u{1B0}\u{1EEB}\u{1EE9}\u{1EED}\u{1EEF}\u{1EF1}",
        ),
        ('y', "\u{1EF3}\u{FD}\u{1EF7}\u{1EF9}\u{1EF5}"),
    ];
    name.chars()
        .flat_map(char::to_lowercase)
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| {
            if c == '\u{111}' {
                return 'd';
            }
            VOWELS
                .iter()
                .find(|(_, set)| set.contains(c))
                .map_or(c, |(base, _)| *base)
        })
        .collect()
}

/// The language a route names in its path, whose footer flags the settings read also returns
/// (`None`: the default language).
pub(super) fn lang_hint(r: &Route) -> Option<&str> {
    match r {
        Route::Post { lang, .. }
        | Route::CommentPage { lang, .. }
        | Route::Tag { lang, .. }
        | Route::Series { lang, .. }
        | Route::Feed { lang, .. }
        | Route::Search { lang }
        | Route::TaxonIndex { lang, .. } => lang.as_deref(),
        Route::LangHome { lang, .. }
        | Route::LangFirstPage { lang }
        | Route::TaxonFirstPage { lang, .. } => Some(lang),
        _ => None,
    }
}

/// What a tag, series or not-translated post route comes to.
pub(super) enum Step {
    Page(Option<String>),
    Redirect(String),
    /// The default language's prefixed URL, whose one URL is the root.
    Root(String),
}

/// How a tag or series route's language prefix resolves.
pub(super) enum Choice {
    /// List this language's posts.
    Serve(String),
    /// The default language: its pages are at the root, so the prefixed URL redirects there.
    Root,
    /// Not a site language: a 404, as `/xx/tag/x` always was.
    Unlisted,
}

pub(super) fn lang_choice(s: &Settings, lang: Option<&str>) -> Choice {
    match lang {
        None => Choice::Serve(s.lang.clone()),
        Some(l) if l == s.lang => Choice::Root,
        Some(l) if s.languages.iter().any(|x| x == l) => Choice::Serve(l.to_owned()),
        Some(_) => Choice::Unlisted,
    }
}

pub(super) const HTML: &str = "text/html; charset=utf-8";

/// `/favicon.ico`: the owner's icon wherever it is (services that fetch only this file must see
/// it), else the mark. An https value that is no URL (`https://[`) passes the setting's rule but
/// cannot be a `Location`: the mark answers, and it is logged.
pub(super) fn favicon(settings: &Settings) -> Outcome {
    let mark = || Outcome::TempRedirect(routes::ICON.to_owned());
    match settings.icon.as_deref() {
        Some(path) if path.starts_with('/') => Outcome::TempRedirect(path.to_owned()),
        Some(url) => match worker::Url::parse(url) {
            Ok(url) => Outcome::ExternalRedirect(url.into()),
            Err(e) => {
                warn(&format!("settings.bad_value key=site_icon detail={e}"));
                mark()
            }
        },
        None => mark(),
    }
}

/// `/search` with the query kept, for the default language's `/<lang>/search`.
pub(super) fn search_redirect(query: &str) -> String {
    if query.is_empty() {
        return routes::SEARCH.to_owned();
    }
    let mut u = worker::Url::parse("http://host/").expect("constant URL");
    u.query_pairs_mut().append_pair("q", query);
    format!("{}?{}", routes::SEARCH, u.query().unwrap_or_default())
}

pub(super) fn doc(content_type: &'static str, body: String) -> Outcome {
    Outcome::Page {
        status: 200,
        content_type,
        body,
        cacheable: true,
    }
}
