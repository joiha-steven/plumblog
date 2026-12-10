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

/// The sections that have a published post in `lang` (as a tag's page does: one without would
/// be a 404), in the owner's order. Two small queries: the flagged tags (at most 12, on
/// `tags_section`) and their counter rows by primary key, the read the menu's tags use.
pub(super) async fn visible<S: ReaderSource>(
    src: &S,
    lang: &str,
    reps: bool,
) -> plumblog_model::Result<Vec<Tag>> {
    let all = src.sections().await?;
    if all.is_empty() {
        return Ok(all);
    }
    let ids: Vec<plumblog_model::TagId> = all.iter().map(|t| t.id).collect();
    src.menu_tags(lang, &ids, reps).await
}

impl<S: ReaderSource> Pages<'_, S> {
    /// Reads the sections that have posts in `lang`, by the pages that print a menu
    /// (`ensure_menu`), so redirects, feeds and 404s pay nothing. A failed read is logged,
    /// leaves the list empty and keeps the page out of the cache.
    pub(super) async fn ensure_sections(&self, lang: &str, reps: bool) {
        match visible(self.src, lang, reps).await {
            Ok(found) => *self.sections.borrow_mut() = (lang.to_owned(), found),
            Err(e) => {
                warn(&format!("sections.read_failed detail={e}"));
                self.complete.set(false);
            }
        }
    }
}
