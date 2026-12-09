//! Sections on reader pages: the links of `site.sections`, a post's primary tag, and the
//! store read behind them, over the in-memory store. The template side is in
//! crates/render/tests/sections (and Writer stays byte-identical there).

use super::db::Db;
use super::sections::{links, primary};
use super::source::{ReaderSource, Tag};
use super::tests_support::run;
use plumblog_model::TagId;
use plumblog_store::TaxonomyStore;
use plumblog_store::memory::MemoryStore;

fn tag(id: i64, slug: &str) -> Tag {
    Tag {
        id: TagId(id),
        slug: slug.into(),
        name: slug.to_uppercase(),
    }
}

#[test]
fn sections_link_the_pages_of_the_pages_language_numbered_in_order() {
    let tags = [tag(2, "news"), tag(1, "rust")];
    let own = links(&tags, "en", "en");
    assert_eq!(
        own.iter()
            .map(|s| (s.order, s.slug.as_str(), s.name.as_str(), s.url.as_str()))
            .collect::<Vec<_>>(),
        [
            (1, "news", "NEWS", "/tag/news"),
            (2, "rust", "RUST", "/tag/rust")
        ]
    );
    let other = links(&tags, "vi", "en");
    assert_eq!(other[0].url, "/vi/tag/news");
    assert!(links(&[], "en", "en").is_empty());
}

#[test]
fn the_primary_tag_is_the_first_and_none_without_tags() {
    let tags = [tag(2, "news"), tag(1, "rust")];
    let p = primary(&tags, "vi", "en").unwrap();
    assert_eq!((p.slug.as_str(), p.url.as_str()), ("news", "/vi/tag/news"));
    assert_eq!(primary(&tags, "en", "en").unwrap().url, "/tag/news");
    assert!(primary(&[], "en", "en").is_none());
}

#[test]
fn the_reader_source_answers_the_sections_in_the_owners_order() {
    let db = MemoryStore::default();
    let a = run(db.ensure_tag("a", "A")).unwrap();
    let b = run(db.ensure_tag("b", "B")).unwrap();
    run(db.ensure_tag("c", "C")).unwrap();
    assert!(run(Db(&db).sections()).unwrap().is_empty());
    run(db.set_sections(&[b, a])).unwrap();
    let got = run(Db(&db).sections()).unwrap();
    assert_eq!(
        got.iter().map(|t| t.slug.as_str()).collect::<Vec<_>>(),
        ["b", "a"]
    );
}
