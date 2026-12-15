//! The editor preview: the page a draft would publish as (`/api/preview`).

use super::{
    Body, Draft, ExtSource, PageInfo, Pages, ReaderSource, StoredPost, configured, cover, err,
    public_origin, site, theme, to_render, year,
};
use crate::api::v1::post_body::media_ids;
use std::cell::{Cell, RefCell};

/// The editor's type sheet for the theme as this site configured it: a picked style that has its
/// own type (Book's serif) gives the writing column that type, as readers get it. Empty when the
/// theme failed to load or declares none; a failed options read falls back to the defaults.
pub async fn editor_type_css(ext: &impl ExtSource) -> String {
    let Ok(base) = theme() else {
        return String::new();
    };
    match configured(&base, ext).await {
        Ok((theme, _)) => theme.editor_css().to_owned(),
        Err(_) => base.editor_css().to_owned(),
    }
}

/// Marks the preview page, so the editor tells it from any other HTML its frame may get (a
/// proxy's error page): the frame cannot read the status code.
pub(super) const PREVIEW_MARK: &str = "<meta name=\"plumblog-preview\" content=\"1\">";

/// The page a draft would publish as, rendered with the site's theme and options: the admin
/// preview. Built through the post page's own conversion (`to_render`), so the excerpt, tags,
/// cover, series, author and date show as they will once published. Served at `/api/preview`
/// (`crate::api::preview`); test builds also serve it as `/__preview` (`crate::contract`) for
/// the admin mock, which has no session.
///
/// # Errors
/// A storage or template failure, as a detail for the log.
pub async fn preview(
    src: &impl ReaderSource,
    ext: &impl ExtSource,
    draft: Draft,
) -> std::result::Result<String, String> {
    let base = theme().map_err(|e| format!("theme: {e}"))?;
    let (theme, _) = configured(&base, ext).await?;
    // The admin frames the preview: plugin `html` options (owner code) stay out of it.
    let theme = theme.for_preview();
    // As a post page reads them: the footer's index links and the owner's menu, so the header
    // shows the same menu the published page will.
    let hint = (!draft.lang.is_empty()).then(|| draft.lang.clone());
    let (settings, footer) = src
        .settings_and_presence(hint.as_deref())
        .await
        .map_err(err)?;
    // Its own year read, as a reader request's version read makes one (`year::tag_at`): a
    // preview is never cached, so it needs no key, only the same dates as the reader.
    let year = year::tag_at(settings.this_year, year::now_ms());
    let failed = Cell::new(false);
    let origin = public_origin(&settings);
    let mut p = Pages {
        src,
        theme,
        site: site(&settings, &settings.lang, year),
        info: PageInfo {
            lang: settings.lang.clone(),
            canonical: format!("{origin}/"),
            origin: origin.to_owned(),
        },
        per: settings.per_page.max(1),
        settings: &settings,
        complete: Cell::new(true),
        theme_failed: &failed,
        footer: Some(footer),
        menu: RefCell::new(None),
        menu_read: Cell::new(false),
        sections: RefCell::new((String::new(), Vec::new())),
        all_presence: RefCell::new(None),
        results: RefCell::new(None),
    };
    p.site.touch_icon_url = p.touch_icon_url();
    // Source lines for the editor's scroll sync; the preview is the only page that carries them.
    let options = plumblog_markdown::Options {
        source_lines: true,
        ..plumblog_markdown::Options::default()
    };
    let mut body = plumblog_markdown::render(&draft.markdown, options);
    // As stored on save: a written excerpt replaces the automatic one, and the post page
    // shows it as written.
    let written = (!draft.excerpt.trim().is_empty()).then(|| draft.excerpt.clone());
    if let Some(e) = &written {
        body.excerpt.clone_from(e);
    }
    let stored = StoredPost {
        id: plumblog_model::PostId(0),
        lang: if draft.lang.is_empty() {
            settings.lang.clone()
        } else {
            draft.lang
        },
        slug: draft.slug,
        title: draft.title,
        published_at: draft.published_at,
        pinned: false,
        is_page: draft.is_page,
        comments_enabled: false,
        excerpt: written,
        cover: draft.cover.as_ref().map(cover::build),
        body,
        tags: draft.tags,
        translations: Vec::new(),
        series: draft.series,
        // A static page names no author, as `reader_db::from_full`.
        author: draft.author.filter(|_| !draft.is_page),
    };
    let mut post = to_render(&stored, &settings);
    // Sizes as on the published page: a picture that arrives late then moves nothing, so the
    // editor's scroll sync holds.
    let ids = media_ids(&stored.body.html);
    post.media = src.draft_media(&ids).await.map_err(err)?;
    // A draft has no comments yet; the preview shows the page as it publishes.
    p.render(&Body::Post {
        post: &post,
        prev: None,
        next: None,
        comments: None,
    })
    .map(|html| marked(&html))
}

/// The page with [`PREVIEW_MARK`] first in its `<head>`.
fn marked(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    match lower.find("<head>") {
        Some(i) => {
            let at = i + "<head>".len();
            format!("{}{PREVIEW_MARK}{}", &html[..at], &html[at..])
        }
        // A theme without a plain `<head>`: the editor then reports a failed preview, which
        // says the theme is broken rather than showing a page it cannot vouch for.
        None => html.to_owned(),
    }
}
