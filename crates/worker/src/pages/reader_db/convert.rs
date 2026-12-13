//! Store rows -> the reader's page types.

use super::super::source::{
    IndexEntry, PostAuthor, PostSeries, SitemapPost, StoredPost, Tag, TaxonPage,
};
use super::super::stored_toc::toc_from_json;
use super::super::warn;
use crate::media;
use plumblog_markdown::Rendered;
use plumblog_model::{PostId, TagId};
use plumblog_render::{ImageVariant, PostImage};
use plumblog_store::{
    Media, PostKind, PostSummary, ReaderAuthor, ReaderCover, ReaderLink, ReaderPost, ReaderRelated,
    ReaderSitemapRow, ReaderTag, ReaderTaxonCount, ReaderTaxonPage,
};
use std::collections::BTreeMap;

/// An image setting: `/media/...` or an absolute https URL without markup-breaking
/// characters. Empty means unset; anything else is logged and ignored.
pub(super) fn image_url(key: &str, value: Option<String>) -> Option<String> {
    let v = value?;
    let v = v.trim();
    if v.is_empty() {
        return None;
    }
    let ok = plumblog_model::site_image::site_image_ok(v);
    if !ok {
        warn(&format!(
            "settings.bad_value key={key} value={v:?}: expected /media/... or an https URL"
        ));
        return None;
    }
    Some(v.to_owned())
}

/// The elements of a JSON array of strings, as JSON text each. Language codes hold no commas
/// or escapes, so splitting on commas is enough; anything odd fails the per-item check.
pub(super) fn array_items(value_json: &str) -> Vec<&str> {
    let inner = value_json
        .trim()
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'))
        .unwrap_or("");
    inner
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect()
}

pub(super) fn tags(tags: Vec<ReaderTag>) -> Vec<Tag> {
    tags.into_iter()
        .map(|t| Tag {
            id: TagId(0),
            slug: t.slug,
            name: t.name,
        })
        .collect()
}

/// A listing row; its body holds only what lists show (no HTML). The cover is built like the
/// post page's, so a list image has the same sizes and formats.
pub(super) fn from_summary(
    s: PostSummary,
    row_tags: Vec<ReaderTag>,
    cover: Option<&ReaderCover>,
    author: Option<ReaderAuthor>,
) -> StoredPost {
    StoredPost {
        id: s.id,
        slug: s.slug,
        title: s.title,
        lang: s.lang,
        // The store keeps milliseconds; pages use seconds.
        published_at: s.published_at.unwrap_or(s.created_at).div_euclid(1000),
        pinned: s.pinned,
        is_page: s.kind == PostKind::Page,
        comments_enabled: s.comments_enabled,
        // The store keeps one excerpt, written or automatic, so it is always the "stored"
        // one the theme cuts to `excerpt_words`.
        excerpt: None,
        cover: cover.map(super::super::cover::build),
        body: Rendered {
            excerpt: s.excerpt,
            reading_minutes: u32::try_from(s.reading_minutes).unwrap_or(0),
            ..Rendered::default()
        },
        tags: tags(row_tags),
        translations: Vec::new(),
        series: None,
        // Read with the row; a static page lists on no author page, so it names none.
        author: author
            .filter(|_| s.kind == PostKind::Post)
            .map(|a| PostAuthor {
                slug: a.slug,
                name: a.display_name,
            }),
    }
}

/// How the renderer opens an embed (`plumblog_markdown`, `div.embed`).
const EMBED_MARK: &str = "<div class=\"embed\"";

/// A post with its body. The asset flags are read off the HTML, which the renderer marks
/// (`div.code`, `<math>`, `div.embed`); only the post page uses them.
pub(super) fn from_full(r: ReaderPost) -> StoredPost {
    let p = r.post;
    // Only an excerpt the owner wrote goes to the theme as written (its standfirst); an
    // automatic or still-undecided one is the stored excerpt, as on lists.
    let written = (p.excerpt_auto == Some(false)).then(|| p.excerpt.clone());
    let body = Rendered {
        has_code: p.html.contains("<div class=\"code\""),
        has_math: p.html.contains("<math"),
        has_embed: p.html.contains(EMBED_MARK),
        reading_minutes: u32::try_from(p.reading_minutes).unwrap_or(0),
        excerpt: p.excerpt,
        toc: toc_from_json(&p.toc_json, &p.slug),
        html: p.html,
        ..Rendered::default()
    };
    StoredPost {
        id: p.id,
        slug: p.slug,
        title: p.title,
        lang: p.lang,
        published_at: p.published_at.unwrap_or(p.created_at).div_euclid(1000),
        pinned: p.pinned,
        is_page: p.kind == PostKind::Page,
        comments_enabled: p.comments_enabled,
        excerpt: written,
        body,
        cover: r.cover.as_ref().map(super::super::cover::build),
        tags: tags(r.tags),
        translations: Vec::new(),
        series: r.series.map(|s| PostSeries {
            slug: s.slug,
            title: s.title,
            position: p.series_position,
        }),
        // A static page lists on no author page, so it names no author.
        author: r
            .author
            .filter(|_| p.kind == PostKind::Post)
            .map(|a| PostAuthor {
                slug: a.slug,
                name: a.display_name,
            }),
    }
}

/// A neighbour: pages show only its title and link.
pub(super) fn from_link(l: ReaderLink) -> StoredPost {
    StoredPost {
        id: PostId(0),
        slug: l.slug,
        title: l.title,
        lang: l.lang,
        published_at: 0,
        pinned: false,
        is_page: false,
        comments_enabled: false,
        excerpt: None,
        cover: None,
        body: Rendered::default(),
        tags: Vec::new(),
        translations: Vec::new(),
        series: None,
        author: None,
    }
}

pub(super) fn entries(rows: Vec<ReaderTaxonCount>) -> Vec<IndexEntry> {
    rows.into_iter()
        .map(|r| IndexEntry {
            slug: r.slug,
            name: r.name,
            description: r.description,
            count: usize::try_from(r.count).unwrap_or(usize::MAX),
        })
        .collect()
}

/// A related post: pages show its title, link and date.
pub(super) fn from_related(r: ReaderRelated) -> StoredPost {
    StoredPost {
        published_at: r.published_at.div_euclid(1000),
        ..from_link(ReaderLink {
            lang: r.lang,
            slug: r.slug,
            title: r.title,
        })
    }
}

pub(super) fn pages(rows: Vec<ReaderTaxonPage>) -> Vec<TaxonPage> {
    rows.into_iter()
        .map(|r| TaxonPage {
            slug: r.slug,
            name: r.name,
            lang: r.lang,
        })
        .collect()
}

/// The media a body uses as the renderer wants them. Unreadable `variants_json` is logged and
/// the image is still sized, just without sources; a row with no usable size is left out.
pub(super) fn post_images(rows: Vec<Media>) -> BTreeMap<i64, PostImage> {
    rows.into_iter()
        .filter_map(|m| {
            use plumblog_model::media_types::{Kind, kind_of};
            match kind_of(&m.mime) {
                // A video is drawn as `<video>`: its row holds 1 x 1, which no one may read as a size.
                Kind::Video => {
                    return Some((
                        m.id.0,
                        PostImage {
                            name: media::last_segment(&m.r2_key).to_owned(),
                            width: 0,
                            height: 0,
                            variants: Vec::new(),
                            video: true,
                        },
                    ));
                }
                // A file is only ever linked; it holds 1 x 1 too: never an image to size or wrap in <picture>.
                Kind::File => return None,
                Kind::Picture => {}
            }
            let (width, height) = (u32::try_from(m.width).ok()?, u32::try_from(m.height).ok()?);
            let variants = match media::variants(&m.variants_json) {
                Ok(v) => v
                    .into_iter()
                    .filter_map(|v| {
                        Some(ImageVariant {
                            name: media::last_segment(&v.key).to_owned(),
                            mime: v.mime,
                            width: u32::try_from(v.width).ok()?,
                        })
                    })
                    .collect(),
                Err(why) => {
                    warn(&format!(
                        "reader.media_variants_bad id={} detail={why}",
                        m.id.0
                    ));
                    Vec::new()
                }
            };
            let image = PostImage {
                name: media::last_segment(&m.r2_key).to_owned(),
                width,
                height,
                variants,
                video: false,
            };
            Some((m.id.0, image))
        })
        .collect()
}

pub(super) fn sitemap_posts(rows: Vec<ReaderSitemapRow>) -> Vec<SitemapPost> {
    rows.into_iter()
        .map(|r| SitemapPost {
            id: r.id.0,
            lang: r.lang,
            slug: r.slug,
            updated_at: r.updated_at.div_euclid(1000),
            group: r.translation_group.0,
            is_page: r.is_page,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    // `from_full` reads `has_embed` off stored HTML, so what the renderer writes must match it:
    // otherwise embeds silently turn back into plain links.
    #[test]
    fn a_rendered_embed_is_what_has_embed_looks_for() {
        let html = plumblog_markdown::render(
            "https://youtu.be/dQw4w9WgXcQ",
            plumblog_markdown::Options::default(),
        )
        .html;
        assert!(html.contains(super::EMBED_MARK), "{html}");
    }
}
