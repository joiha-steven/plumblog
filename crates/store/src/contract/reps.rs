//! The representatives of translation groups for one language, as a site in one language
//! (`multilang` off) reads them: the post standing at `/<slug>`, the redirect target of
//! `/<lang>/<slug>`, and the feed, sitemap and `Reps` listing, which list each group once.

use plumblog_model::PostId;
use plumblog_model::zone::Zone;

use super::kit::{Check, Got, eq, ok, post, save, user};
use crate::{PostKind, PostStatus, ReaderFilter, SavePost, Store};

fn at(
    author: plumblog_model::UserId,
    lang: &str,
    slug: &str,
    when: i64,
    group: Option<PostId>,
) -> SavePost {
    let mut p = post(author, lang, slug, PostStatus::Published);
    p.published_at = Some(when);
    p.translation_group = group;
    p
}

async fn rep<S: Store>(db: &S, slug: &str) -> Got<Option<String>> {
    let found = ok("reader_post_rep", db.reader_post_rep("en", slug).await)?;
    Ok(found.map(|r| format!("{}/{}", r.post.lang, r.post.slug)))
}

async fn link<S: Store>(db: &S, lang: &str, slug: &str) -> Got<Option<String>> {
    let found = ok(
        "reader_rep_link",
        db.reader_rep_link("en", lang, slug).await,
    )?;
    Ok(found.map(|l| format!("{}/{}", l.lang, l.slug)))
}

/// The ids the cases below check, in the order the feed lists them.
struct Groups {
    /// The representatives of the posts, newest first.
    newest: Vec<PostId>,
}

/// Groups, main language `en`:
/// - A `a` (en) with its translation `a-vi`; a separate vi post `a` (group F) shares the slug.
/// - B `b`: vi only, so it stands for itself.
/// - C `c` (vi, the first written) then `c-fr`: no en, so the vi original stands for it.
/// - D: a draft en post with a published `d-vi`: the draft is no version, `d-vi` stands.
/// - E: page `about` (en) with `about-vi`, and a vi-only page `solo-vi`.
async fn groups<S: Store>(db: &S) -> Got<Groups> {
    let author = user(db, "alice").await?;
    let first = save(db, at(author, "en", "a", 100, None)).await?;
    save(db, at(author, "vi", "a-vi", 150, Some(first))).await?;
    let lone = save(db, at(author, "vi", "a", 50, None)).await?;
    let orig = save(db, at(author, "vi", "b", 300, None)).await?;
    let early = save(db, at(author, "vi", "c", 200, None)).await?;
    save(db, at(author, "fr", "c-fr", 250, Some(early))).await?;
    let mut draft = at(author, "en", "d", 0, None);
    draft.status = PostStatus::Draft;
    draft.published_at = None;
    let draft = save(db, draft).await?;
    let stands = save(db, at(author, "vi", "d-vi", 350, Some(draft))).await?;
    let mut about = at(author, "en", "about", 400, None);
    about.kind = PostKind::Page;
    let about = save(db, about).await?;
    let mut about_vi = at(author, "vi", "about-vi", 410, Some(about));
    about_vi.kind = PostKind::Page;
    save(db, about_vi).await?;
    let mut solo = at(author, "vi", "solo-vi", 20, None);
    solo.kind = PostKind::Page;
    save(db, solo).await?;
    Ok(Groups {
        newest: vec![stands, orig, early, first, lone],
    })
}

/// `/<slug>` and the redirect target of `/<lang>/<slug>`.
pub async fn reader_representatives_for_one_language<S: Store>(db: &S) -> Check {
    groups(db).await?;
    let want = |s: &str| Some(s.to_owned());
    eq!(
        "/a: the main language wins",
        rep(db, "a").await?,
        want("en/a")
    )?;
    eq!(
        "a translation stands for nothing",
        rep(db, "a-vi").await?,
        None
    )?;
    eq!("an original", rep(db, "b").await?, want("vi/b"))?;
    eq!(
        "the first written of a group with no en",
        rep(db, "c").await?,
        want("vi/c")
    )?;
    eq!("a later translation of it", rep(db, "c-fr").await?, None)?;
    eq!("a draft is no version", rep(db, "d").await?, None)?;
    eq!(
        "so the translation stands",
        rep(db, "d-vi").await?,
        want("vi/d-vi")
    )?;
    eq!(
        "a page follows the rule",
        rep(db, "about").await?,
        want("en/about")
    )?;
    eq!("its translation does not", rep(db, "about-vi").await?, None)?;
    eq!(
        "a page of one language",
        rep(db, "solo-vi").await?,
        want("vi/solo-vi")
    )?;
    eq!("no such slug", rep(db, "nope").await?, None)?;
    let page = ok("reader_post_rep", db.reader_post_rep("en", "solo-vi").await)?;
    eq!(
        "the row is the full post",
        page.map(|r| (r.post.kind, r.author.map(|a| a.slug))),
        Some((PostKind::Page, Some("alice".to_owned())))
    )?;

    eq!(
        "link of a translation",
        link(db, "vi", "a-vi").await?,
        want("en/a")
    )?;
    eq!(
        "link of the main row",
        link(db, "en", "a").await?,
        want("en/a")
    )?;
    eq!(
        "link of a lone vi `a`",
        link(db, "vi", "a").await?,
        want("vi/a")
    )?;
    eq!(
        "link of a later translation",
        link(db, "fr", "c-fr").await?,
        want("vi/c")
    )?;
    eq!(
        "link of an original",
        link(db, "vi", "b").await?,
        want("vi/b")
    )?;
    eq!("link of a draft is none", link(db, "en", "d").await?, None)?;
    eq!(
        "link past a draft",
        link(db, "vi", "d-vi").await?,
        want("vi/d-vi")
    )?;
    eq!(
        "link of a page translation",
        link(db, "vi", "about-vi").await?,
        want("en/about")
    )?;
    eq!("link of nothing", link(db, "vi", "nope").await?, None)?;
    Ok(())
}

/// The feed, the sitemap and the `Reps` listing list each group once.
pub async fn reader_lists_the_representatives<S: Store>(db: &S) -> Check {
    let found = groups(db).await?;
    let newest = found.newest;
    let feed = ok("reader_feed_reps", db.reader_feed_reps("en", 10).await)?;
    eq!(
        "feed lists each group once, posts only, newest first",
        feed.iter().map(|r| r.post.id).collect::<Vec<_>>(),
        newest
    )?;
    let one = ok("reader_feed_reps", db.reader_feed_reps("en", 2).await)?;
    eq!("feed limit", one.len(), 2)?;

    let page = ok(
        "reader_posts Reps",
        db.reader_posts(ReaderFilter::Reps("en"), 0, 10).await,
    )?;
    eq!(
        "Reps lists the same groups",
        page.rows.iter().map(|r| r.post.id).collect::<Vec<_>>(),
        newest
    )?;
    eq!("Reps total", page.total, 5)?;
    let tail = ok(
        "reader_posts Reps offset",
        db.reader_posts(ReaderFilter::Reps("en"), 3, 10).await,
    )?;
    eq!(
        "Reps pages",
        tail.rows.iter().map(|r| r.post.id).collect::<Vec<_>>(),
        newest[3..].to_vec()
    )?;

    let map = ok(
        "reader_sitemap_reps",
        db.reader_sitemap_reps("en", 50).await,
    )?;
    eq!(
        "sitemap keeps the representatives of posts and pages",
        map.iter()
            .map(|r| format!("{}/{}", r.lang, r.slug))
            .collect::<Vec<_>>(),
        [
            "en/about",
            "vi/d-vi",
            "vi/b",
            "vi/c",
            "en/a",
            "vi/a",
            "vi/solo-vi"
        ]
        .map(str::to_owned)
        .to_vec()
    )?;
    let two = ok(
        "reader_sitemap_reps limit",
        db.reader_sitemap_reps("en", 2).await,
    )?;
    eq!("sitemap limit", two.len(), 2)
}

/// 1 Jan of a year in ms (UTC) plus one second, so no case sits on the edge.
fn year_ms(year: i64) -> i64 {
    let days = (year - 1970) * 365 + (year - 1969) / 4 - (year - 1901) / 100 + (year - 1601) / 400;
    days * 86_400_000 + 1000
}

/// The archive, the neighbours and the related posts of a site in one language: a group counts
/// once, in the year of its representative, and a neighbour or related post is a representative
/// whatever its language. Main language `en`:
/// - `a` (en, 2001) with its vi translation `a-vi` (2005): 2005 has no post of its own;
/// - `b`: vi only (2003), which stands for itself; `c` (en, 2010).
///
/// All share one tag.
pub async fn reader_archive_neighbours_related_reps<S: Store>(db: &S) -> Check {
    let author = user(db, "alice").await?;
    let tag = ok("tag", db.ensure_tag("t", "T").await)?;
    let mk = |lang: &str, slug: &str, year: i64, group: Option<PostId>| {
        let mut p = at(author, lang, slug, year_ms(year), group);
        p.tag_ids = vec![tag];
        p
    };
    let a = save(db, mk("en", "a", 2001, None)).await?;
    save(db, mk("vi", "a-vi", 2005, Some(a))).await?;
    let b = save(db, mk("vi", "b", 2003, None)).await?;
    let c = save(db, mk("en", "c", 2010, None)).await?;

    eq!(
        "years: a translation's year is not one",
        ok(
            "reader_years_reps",
            db.reader_years_reps("en", Zone::UTC).await
        )?,
        vec![2010, 2003, 2001]
    )?;
    eq!(
        "years: every row counts without it",
        ok("reader_years", db.reader_years(Zone::UTC).await)?,
        vec![2010, 2005, 2003, 2001]
    )?;
    eq!(
        "year counts",
        ok(
            "reader_year_counts_reps",
            db.reader_year_counts_reps("en", Zone::UTC).await
        )?
        .into_iter()
        .map(|y| (y.year, y.count))
        .collect::<Vec<_>>(),
        vec![(2010, 1), (2003, 1), (2001, 1)]
    )?;
    let year = |y: i32| async move {
        let page = ok(
            "reader_posts YearReps",
            db.reader_posts(ReaderFilter::YearReps(y, "en", Zone::UTC), 0, 10)
                .await,
        )?;
        let ids: Vec<PostId> = page.rows.iter().map(|r| r.post.id).collect();
        Got::Ok((page.total, ids))
    };
    eq!("year of an original", year(2003).await?, (1, vec![b]))?;
    eq!("year of the main row", year(2001).await?, (1, vec![a]))?;
    eq!(
        "a translation's year is empty",
        year(2005).await?,
        (0, vec![])
    )?;

    let near = |n: crate::ReaderNeighbours| {
        (
            n.older.map(|l| format!("{}/{}", l.lang, l.slug)),
            n.newer.map(|l| format!("{}/{}", l.lang, l.slug)),
        )
    };
    let some = |s: &str| Some(s.to_owned());
    eq!(
        "neighbours of an original skip the translation",
        near(ok("neighbours", db.reader_neighbours_reps(b, "en").await)?),
        (some("en/a"), some("en/c"))
    )?;
    eq!(
        "an original is the older neighbour of a main post",
        near(ok("neighbours", db.reader_neighbours_reps(c, "en").await)?),
        (some("vi/b"), None)
    )?;
    eq!(
        "neighbours of the first",
        near(ok("neighbours", db.reader_neighbours_reps(a, "en").await)?),
        (None, some("vi/b"))
    )?;

    let rel = |v: Vec<crate::ReaderRelated>| {
        v.into_iter()
            .map(|r| format!("{}/{}", r.lang, r.slug))
            .collect::<Vec<_>>()
    };
    eq!(
        "related of a main post includes the original, not the translation",
        rel(ok("related", db.reader_related_reps(c, "en", 10).await)?),
        ["vi/b", "en/a"].map(str::to_owned).to_vec()
    )?;
    eq!(
        "related of an original",
        rel(ok("related", db.reader_related_reps(b, "en", 10).await)?),
        ["en/c", "en/a"].map(str::to_owned).to_vec()
    )
}

/// The tag, series and author pages of a site in one language: a taxon used only by an original
/// written in another language has a page, an index entry and a count; the per-language forms
/// keep leaving it out. Main language `en`: `a` (en) with a vi translation, and `b` (vi only).
pub async fn reader_taxa_of_representatives<S: Store>(db: &S) -> Check {
    let author = user(db, "alice").await?;
    let other = user(db, "bob").await?;
    let shared = ok("tag", db.ensure_tag("shared", "Shared").await)?;
    let solo = ok("tag", db.ensure_tag("solo", "Solo").await)?;
    let series = ok(
        "series",
        db.create_series(crate::NewSeries {
            slug: "solo-series".into(),
            title: "Solo series".into(),
            description: "Only b".into(),
        })
        .await,
    )?;
    let mut a = at(author, "en", "a", 100, None);
    a.tag_ids = vec![shared];
    let a = save(db, a).await?;
    let mut tr = at(other, "vi", "a-vi", 150, Some(a));
    tr.tag_ids = vec![shared, solo];
    save(db, tr).await?;
    let mut b = at(other, "vi", "b", 300, None);
    b.tag_ids = vec![solo];
    b.series_id = Some(series);
    save(db, b).await?;

    let slugs = |v: Vec<crate::ReaderTaxonPage>| {
        v.into_iter()
            .map(|p| format!("{}:{}", p.lang, p.slug))
            .collect::<Vec<_>>()
    };
    eq!(
        "tag pages: every tag the listing has an entry for",
        slugs(ok("tag pages", db.reader_tag_pages_reps("en").await)?),
        ["en:shared", "en:solo"].map(str::to_owned).to_vec()
    )?;
    eq!(
        "series pages",
        slugs(ok("series pages", db.reader_series_pages_reps("en").await)?),
        vec!["en:solo-series".to_owned()]
    )?;
    eq!(
        "author pages: a translation's author alone has none",
        slugs(ok("author pages", db.reader_author_pages_reps("en").await)?),
        ["en:alice", "en:bob"].map(str::to_owned).to_vec()
    )?;
    let en = [String::from("en")];
    eq!(
        "the per-language form leaves the solo tag out",
        slugs(ok("tag pages", db.reader_tag_pages(&en).await)?),
        vec!["en:shared".to_owned()]
    )?;
    let counts = |v: Vec<crate::ReaderTaxonCount>| {
        v.into_iter().map(|c| (c.slug, c.count)).collect::<Vec<_>>()
    };
    eq!(
        "tag counts: the entries of the listing",
        counts(ok("counts", db.reader_tag_counts_reps("en", 10).await)?),
        vec![("shared".to_owned(), 1), ("solo".to_owned(), 1)]
    )?;
    eq!(
        "series counts",
        counts(ok("counts", db.reader_series_counts_reps("en", 10).await)?),
        vec![("solo-series".to_owned(), 1)]
    )
}
