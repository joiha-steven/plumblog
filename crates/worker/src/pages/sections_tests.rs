//! Sections on reader pages: the links of `site.sections`, a post's primary tag, and the
//! store read behind them, over the in-memory store. The template side is in
//! crates/render/tests/sections (and Writer stays byte-identical there).

use super::db::Db;
use super::sections::{links, primary, visible};
use super::seed;
use super::source::{ReaderSource, Tag};
use super::taxon_tests::{Add, T0, add, post};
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

/// The sections a reader's language gets: every flagged tag with a published post there, and
/// none that would be a 404 (flagged before any post, another language's only, trashed only).
#[test]
fn a_section_without_a_post_in_the_language_is_left_out_of_the_menu() {
    use plumblog_store::{NewUser, PostStatus, PostStore, SettingsStore, UserStore};
    let db = MemoryStore::default();
    run(seed::sample_settings(&db)).unwrap();
    run(db.create_user(NewUser {
        login: "author".into(),
        slug: "author".into(),
        display_name: "Author".into(),
        bio: String::new(),
        role: plumblog_model::Role::Owner,
        password_hash: None,
        created_at: 0,
    }))
    .unwrap();
    let ids: Vec<TagId> = ["empty", "vi-only", "trashed", "both", "plain"]
        .iter()
        .map(|s| run(db.ensure_tag(s, s)).unwrap())
        .collect();
    let [empty, vi_only, trashed, both, plain] = ids[..] else {
        unreachable!()
    };
    let with = |lang: &str, slug: &str, tags: &[TagId], status| Add {
        tags: tags.to_vec(),
        status,
        ..post(lang, slug, T0)
    };
    add(
        &db,
        with("vi", "v1", &[vi_only, both], PostStatus::Published),
    );
    add(&db, with("en", "e1", &[both, plain], PostStatus::Published));
    let gone = add(&db, with("en", "e2", &[trashed], PostStatus::Published));
    run(db.trash_post(gone, T0 + 1)).unwrap();
    run(db.set_sections(&[empty, vi_only, trashed, both])).unwrap();
    let slugs = |lang: &str| -> Vec<String> {
        run(visible(&Db(&db), lang, false))
            .unwrap()
            .into_iter()
            .map(|t| t.slug)
            .collect()
    };
    assert_eq!(
        slugs("en"),
        ["both"],
        "empty, vi-only and trashed-only are not linked"
    );
    assert_eq!(
        slugs("vi"),
        ["vi-only", "both"],
        "the owner's order, only what vi has"
    );
    assert!(slugs("fr").is_empty());
    // One language: a tag used by an original written elsewhere has a page here too.
    run(db.put_setting("multilang", "\"off\"", 9)).unwrap();
    let all = run(visible(&Db(&db), "en", true)).unwrap();
    assert_eq!(
        all.iter().map(|t| t.slug.as_str()).collect::<Vec<_>>(),
        ["vi-only", "both"]
    );
}
