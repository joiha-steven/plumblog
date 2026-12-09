//! Sections on reader pages (docs/decisions/2026-12-10-sections.md): the tags the owner flagged
//! as sections, as `site.sections`, and a post's first tag as `post.primary_tag`.

use plumblog_render::{PrimaryTag, SectionLink};

use super::source::{ReaderSource, Tag};
use super::{Pages, routes, warn};

/// `site.sections` for a page whose tag pages are `lang`'s: the owner's order, numbered from 1.
pub(super) fn links(tags: &[Tag], lang: &str, default_lang: &str) -> Vec<SectionLink> {
    tags.iter()
        .zip(1..)
        .map(|(t, order)| SectionLink {
            slug: t.slug.clone(),
            name: t.name.clone(),
            url: routes::tag_in(lang, default_lang, &t.slug, 1),
            order,
        })
        .collect()
}

/// A tag as a post's primary one, linked as its tags are.
pub(super) fn primary_tag(slug: &str, name: &str, lang: &str, default_lang: &str) -> PrimaryTag {
    PrimaryTag {
        slug: slug.to_owned(),
        name: name.to_owned(),
        url: routes::tag_in(lang, default_lang, slug, 1),
    }
}

/// The first of a post's tags (they come in the post's order).
pub(super) fn primary(tags: &[Tag], lang: &str, default_lang: &str) -> Option<PrimaryTag> {
    tags.first()
        .map(|t| primary_tag(&t.slug, &t.name, lang, default_lang))
}

/// The store's sections as the reader's tags, in the owner's order.
pub(super) async fn read(
    store: &impl plumblog_store::TaxonomyStore,
) -> plumblog_model::Result<Vec<Tag>> {
    Ok(store
        .list_sections()
        .await?
        .into_iter()
        .map(|t| Tag {
            id: t.id,
            slug: t.slug,
            name: t.name,
        })
        .collect())
}

impl<S: ReaderSource> Pages<'_, S> {
    /// Reads the sections: 1 small indexed query (`tags_section`, at most 12 rows), by the
    /// pages that print a menu (`ensure_menu`), so redirects, feeds and 404s pay nothing. A
    /// failed read is logged, leaves the list empty and keeps the page out of the cache.
    pub(super) async fn ensure_sections(&self) {
        match self.src.sections().await {
            Ok(found) => *self.sections.borrow_mut() = found,
            Err(e) => {
                warn(&format!("sections.read_failed detail={e}"));
                self.complete.set(false);
            }
        }
    }
}
