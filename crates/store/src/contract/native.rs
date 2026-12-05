//! The strict listings of `multilang` = `by_lang` (decision 2026-12-05-by-lang-strict): a page
//! in language X lists only posts written in X, whatever other languages the group has. Memory
//! store and D1 answer the same (`NativeHome`, `NativeTag`, `NativeSeries`, `NativeAuthor`,
//! `NativeYear`, `reader_year_counts_native`, `search_native`).

use plumblog_model::zone::Zone;
use plumblog_model::{PostId, SeriesId, TagId, UserId};

use super::kit::{Check, Got, eq, ok, post, save, site_languages, user};
use crate::{NewSeries, PostStatus, ReaderFilter, SavePost, Store};

const YEAR_MS: i64 = 365 * 86_400_000;
/// 2001-ish, 2003-ish, 2005-ish, 2010-ish in Unix ms (whole years from 1970).
fn year_ms(y: i64) -> i64 {
    (y - 1970) * YEAR_MS + 86_400_000 * 30
}

/// Groups, site languages en and vi, one tag `t`, one series `s`:
/// - `a` (en, 2001, series 1) with its vi translation `a-vi` (2005, series 1);
/// - `b`: vi only (2003); `c`: en only (2010); `d`: en only, pinned, no tag (2010, later).
///
/// All but `d` have the tag.
struct Site {
    author: UserId,
    tag: TagId,
    series: SeriesId,
    a: PostId,
    a_vi: PostId,
    b: PostId,
    c: PostId,
    d: PostId,
}

async fn site<S: Store>(db: &S) -> Got<Site> {
    site_languages(db).await?;
    let author = user(db, "alice").await?;
    let tag = ok("tag", db.ensure_tag("t", "T").await)?;
    let series = ok(
        "series",
        db.create_series(NewSeries {
            slug: "s".into(),
            title: "S".into(),
            description: String::new(),
        })
        .await,
    )?;
    let mk = |lang: &str, slug: &str, year: i64, group: Option<PostId>| {
        let mut p: SavePost = post(author, lang, slug, PostStatus::Published);
        p.published_at = Some(year_ms(year));
        p.translation_group = group;
        p.tag_ids = vec![tag];
        p.search_text = format!("walrus {slug}");
        p
    };
    let mut a = mk("en", "a", 2001, None);
    a.series_id = Some(series);
    a.series_position = Some(1);
    let a = save(db, a).await?;
    let mut a_vi = mk("vi", "a-vi", 2005, Some(a));
    a_vi.series_id = Some(series);
    a_vi.series_position = Some(1);
    let a_vi = save(db, a_vi).await?;
    let b = save(db, mk("vi", "b", 2003, None)).await?;
    let c = save(db, mk("en", "c", 2010, None)).await?;
    let mut d = mk("en", "d", 2010, None);
    d.published_at = Some(year_ms(2010) + 1000);
    d.pinned = true;
    d.tag_ids = Vec::new();
    let d = save(db, d).await?;
    Ok(Site {
        author,
        tag,
        series,
        a,
        a_vi,
        b,
        c,
        d,
    })
}

/// `(total, in_lang, ids)` of the first page of a listing.
async fn page<S: Store>(db: &S, f: ReaderFilter<'_>) -> Got<(u64, u64, Vec<PostId>)> {
    let p = ok("reader_posts", db.reader_posts(f, 0, 20).await)?;
    Ok((
        p.total,
        p.in_lang,
        p.rows.iter().map(|r| r.post.id).collect(),
    ))
}

#[expect(
    clippy::too_many_lines,
    reason = "one case: every listing of one fixture"
)]
pub async fn reader_native_listings_hold_only_the_pages_language<S: Store>(db: &S) -> Check {
    let x = site(db).await?;
    // Home: pinned first, then newest; a group with no post in the language is absent.
    eq!(
        "home en",
        page(db, ReaderFilter::NativeHome("en")).await?,
        (3, 3, vec![x.d, x.c, x.a])
    )?;
    eq!(
        "home vi",
        page(db, ReaderFilter::NativeHome("vi")).await?,
        (2, 2, vec![x.a_vi, x.b])
    )?;
    eq!(
        "tag en",
        page(db, ReaderFilter::NativeTag(x.tag, "en")).await?,
        (2, 2, vec![x.c, x.a])
    )?;
    eq!(
        "tag vi",
        page(db, ReaderFilter::NativeTag(x.tag, "vi")).await?,
        (2, 2, vec![x.a_vi, x.b])
    )?;
    eq!(
        "series en and vi",
        (
            page(db, ReaderFilter::NativeSeries(x.series, "en")).await?,
            page(db, ReaderFilter::NativeSeries(x.series, "vi")).await?
        ),
        ((1, 1, vec![x.a]), (1, 1, vec![x.a_vi]))
    )?;
    eq!(
        "author en and vi",
        (
            page(db, ReaderFilter::NativeAuthor(x.author, "en")).await?,
            page(db, ReaderFilter::NativeAuthor(x.author, "vi")).await?
        ),
        ((3, 3, vec![x.d, x.c, x.a]), (2, 2, vec![x.a_vi, x.b]))
    )?;
    // A language with no post of its own: no entries, so a tag page there is a 404.
    eq!(
        "a language with no post",
        page(db, ReaderFilter::NativeTag(x.tag, "fr")).await?,
        (0, 0, vec![])
    )?;
    eq!(
        "year in one language",
        (
            page(db, ReaderFilter::NativeYear(2003, "vi", Zone::UTC)).await?,
            page(db, ReaderFilter::NativeYear(2003, "en", Zone::UTC)).await?,
            page(db, ReaderFilter::NativeYear(2005, "en", Zone::UTC)).await?
        ),
        ((1, 1, vec![x.b]), (0, 0, vec![]), (0, 0, vec![]))
    )?;
    let years = |v: Vec<crate::ReaderYearCount>| {
        v.into_iter().map(|y| (y.year, y.count)).collect::<Vec<_>>()
    };
    eq!(
        "year counts en",
        years(ok(
            "years",
            db.reader_year_counts_native("en", Zone::UTC).await
        )?),
        vec![(2010, 2), (2001, 1)]
    )?;
    eq!(
        "year counts vi",
        years(ok(
            "years",
            db.reader_year_counts_native("vi", Zone::UTC).await
        )?),
        vec![(2005, 1), (2003, 1)]
    )?;
    eq!(
        "years vi",
        ok("years", db.reader_years_native("vi", Zone::UTC).await)?,
        vec![2005, 2003]
    )?;
    // /tag and /series: the posts written in the language, most first.
    let count = |v: Vec<crate::ReaderTaxonCount>| {
        v.into_iter().map(|c| (c.slug, c.count)).collect::<Vec<_>>()
    };
    eq!(
        "tag counts",
        (
            count(ok("tags", db.reader_tag_counts("en", 10).await)?),
            count(ok("tags", db.reader_tag_counts("vi", 10).await)?)
        ),
        (vec![("t".to_owned(), 2)], vec![("t".to_owned(), 2)])
    )?;
    eq!(
        "series counts",
        count(ok("series", db.reader_series_counts("vi", 10).await)?),
        vec![("s".to_owned(), 1)]
    )?;
    // Search: no stand-in either.
    let hits = |v: Vec<crate::PostSummary>| v.into_iter().map(|p| p.id).collect::<Vec<_>>();
    eq!(
        "search en",
        hits(ok("search", db.search_native("en", "walrus", 20).await)?),
        vec![x.d, x.c, x.a]
    )?;
    eq!(
        "search vi",
        hits(ok("search", db.search_native("vi", "walrus", 20).await)?),
        vec![x.a_vi, x.b]
    )?;
    eq!(
        "search fr",
        hits(ok("search", db.search_native("fr", "walrus", 20).await)?),
        Vec::<PostId>::new()
    )
}
