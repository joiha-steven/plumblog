//! `ReaderStore`: what the public site reads. Published posts only, pinned first on the home
//! listing alone, OFFSET paging behind a count, years and tags of published posts.

use plumblog_model::zone::Zone;
use plumblog_model::{PostId, SeriesId, TagId, UserId};

use super::kit::{Check, Got, eq, ok, post, save, user};
use crate::{
    PostKind, PostStatus, READER_MAX_OFFSET, ReaderFilter, ReaderPage, ReaderTag, SavePost, Store,
    year_bounds, year_bounds_in,
};

/// A published post (kind `post`) in `lang` at `at`.
fn at(u: UserId, lang: &str, slug: &str, at: i64) -> SavePost {
    let mut p = post(u, lang, slug, PostStatus::Published);
    p.published_at = Some(at);
    p
}

async fn page<S: Store>(db: &S, f: ReaderFilter<'_>, offset: u32, limit: u32) -> Got<ReaderPage> {
    ok(
        &format!("reader_posts {f:?} offset {offset} limit {limit}"),
        db.reader_posts(f, offset, limit).await,
    )
}

/// `(total, ids)` of a listing page.
async fn ids<S: Store>(
    db: &S,
    f: ReaderFilter<'_>,
    offset: u32,
    limit: u32,
) -> Got<(u64, Vec<PostId>)> {
    let p = page(db, f, offset, limit).await?;
    Ok((p.total, p.rows.iter().map(|r| r.post.id).collect()))
}

fn slugs<'a>(links: impl IntoIterator<Item = &'a crate::ReaderLink>) -> Vec<String> {
    links
        .into_iter()
        .map(|l| format!("{}/{}", l.lang, l.slug))
        .collect()
}

/// Statuses and kinds that are never listed, and the order of each filter.
pub async fn reader_posts_published_only<S: Store>(db: &S) -> Check {
    super::kit::site_languages(db).await?;
    let u = user(db, "alice").await?;
    let pa = save(db, at(u, "vi", "a", 100)).await?;
    let pb = save(db, at(u, "vi", "b", 300)).await?;
    let pc = save(db, at(u, "vi", "c", 300)).await?;
    let mut pinned = at(u, "vi", "d", 200);
    pinned.pinned = true;
    let pd = save(db, pinned).await?;
    let px = save(db, at(u, "en", "x", 250)).await?;
    save(db, post(u, "vi", "draft", PostStatus::Draft)).await?;
    let mut sched = post(u, "vi", "sched", PostStatus::Scheduled);
    sched.published_at = Some(500);
    save(db, sched).await?;
    let mut pg = at(u, "vi", "about", 400);
    pg.kind = PostKind::Page;
    save(db, pg).await?;
    let gone = save(db, at(u, "vi", "gone", 600)).await?;
    ok("trash_post", db.trash_post(gone, 700).await)?;

    super::kit::one_language(db, "vi").await?;
    eq!(
        "Home vi: pinned first, then newest, id DESC on a tie; the en-only post stands for \
         its group",
        ids(db, ReaderFilter::Home("vi"), 0, 10).await?,
        (5, vec![pd, pc, pb, px, pa])
    )?;
    super::kit::one_language(db, "en").await?;
    eq!(
        "Home en: each group once, the vi-only ones by their vi post",
        ids(db, ReaderFilter::Home("en"), 0, 10).await?,
        (5, vec![pd, pc, pb, px, pa])
    )?;
    super::kit::back_to_by_lang(db).await?;
    eq!(
        "Lang vi: by date only, pinned not first",
        ids(db, ReaderFilter::Lang("vi"), 0, 10).await?,
        (4, vec![pc, pb, pd, pa])
    )?;
    eq!(
        "Lang en",
        ids(db, ReaderFilter::Lang("en"), 0, 10).await?,
        (1, vec![px])
    )?;
    eq!(
        "Lang with no posts",
        ids(db, ReaderFilter::Lang("fr"), 0, 10).await?,
        (0, vec![])
    )?;

    // A page is found by its URL but never listed; other statuses are not found.
    let about = ok("reader_post about", db.reader_post("vi", "about").await)?;
    eq!(
        "reader_post finds a published page",
        about.map(|p| (p.post.kind, p.post.slug)),
        Some((PostKind::Page, "about".to_owned()))
    )?;
    for slug in ["draft", "sched", "gone"] {
        let got = ok(
            &format!("reader_post {slug}"),
            db.reader_post("vi", slug).await,
        )?;
        eq!(&format!("reader_post {slug}"), got.is_none(), true)?;
    }
    eq!(
        "reader_post in the wrong language",
        ok("reader_post en/a", db.reader_post("en", "a").await)?.is_none(),
        true
    )?;
    let got = ok("reader_post vi/a", db.reader_post("vi", "a").await)?;
    eq!(
        "reader_post vi/a",
        got.map(|p| (p.post.id, p.post.html, p.tags)),
        Some((pa, "<h1>a</h1>".to_owned(), vec![]))
    )
}

/// A listing row carries its author, read with the row: a list prints a byline without a
/// query of its own, and each row names its own author.
pub async fn reader_rows_carry_their_author<S: Store>(db: &S) -> Check {
    super::kit::site_languages(db).await?;
    let a = user(db, "alice").await?;
    let b = user(db, "bob").await?;
    save(db, at(a, "vi", "by-a", 200)).await?;
    save(db, at(b, "vi", "by-b", 100)).await?;
    super::kit::one_language(db, "vi").await?;
    let got = page(db, ReaderFilter::Home("vi"), 0, 10).await?;
    let names: Vec<_> = got
        .rows
        .iter()
        .map(|r| {
            r.author
                .as_ref()
                .map(|x| (x.id, x.slug.clone(), x.display_name.clone()))
        })
        .collect();
    eq!(
        "Home rows name their authors, newest first",
        names,
        vec![
            Some((a, "alice".to_owned(), "alice".to_owned())),
            Some((b, "bob".to_owned(), "bob".to_owned())),
        ]
    )
}

/// OFFSET and LIMIT, the true total on every page, and nothing past the end or the cap.
pub async fn reader_posts_offset_and_count<S: Store>(db: &S) -> Check {
    super::kit::site_languages(db).await?;
    let u = user(db, "alice").await?;
    let mut all = Vec::new();
    for i in 0..5 {
        all.push(save(db, at(u, "vi", &format!("p{i}"), 100 * (i + 1))).await?);
    }
    all.reverse();
    eq!(
        "offset 0 limit 2",
        ids(db, ReaderFilter::Home("vi"), 0, 2).await?,
        (5, all[0..2].to_vec())
    )?;
    eq!(
        "offset 2 limit 2",
        ids(db, ReaderFilter::Home("vi"), 2, 2).await?,
        (5, all[2..4].to_vec())
    )?;
    eq!(
        "offset 4 limit 10: the last row",
        ids(db, ReaderFilter::Home("vi"), 4, 10).await?,
        (5, all[4..].to_vec())
    )?;
    eq!(
        "limit 0",
        ids(db, ReaderFilter::Home("vi"), 0, 0).await?,
        (5, vec![])
    )?;
    for offset in [5, 6, READER_MAX_OFFSET, u32::MAX] {
        eq!(
            &format!("offset {offset}: past the end, total kept"),
            ids(db, ReaderFilter::Home("vi"), offset, 10).await?,
            (5, vec![])
        )?;
    }
    eq!(
        "Lang offset past the end",
        ids(db, ReaderFilter::Lang("vi"), 5, 10).await?,
        (5, vec![])
    )
}

/// Vietnamese with d-stroke, and CJK: names are stored and returned byte for byte.
const VIET: &str = "Ti\u{1ebf}ng Vi\u{1ec7}t \u{111} \u{65e5}\u{672c}";

fn tag(slug: &str, name: &str) -> ReaderTag {
    ReaderTag {
        slug: slug.to_owned(),
        name: name.to_owned(),
    }
}

/// The tag filter and tag rows with awkward names in id order.
pub async fn reader_tags_and_tag_filter<S: Store>(db: &S) -> Check {
    super::kit::site_languages(db).await?;
    let u = user(db, "alice").await?;
    let comma = ok("ensure_tag comma", db.ensure_tag("comma", "a, b").await)?;
    let quote = ok(
        "ensure_tag quote",
        db.ensure_tag("quote", "say \"hi\" 'there' \\ ]").await,
    )?;
    let viet = ok("ensure_tag viet", db.ensure_tag("viet", VIET).await)?;
    let draft_only = ok(
        "ensure_tag draft",
        db.ensure_tag("draft", "Draft only").await,
    )?;
    let page_only = ok("ensure_tag page", db.ensure_tag("page", "Page only").await)?;
    ok("ensure_tag unused", db.ensure_tag("unused", "Unused").await)?;
    let tagged = |slug: &str, when: i64, tags: &[TagId]| {
        let mut p = at(u, "vi", slug, when);
        p.tag_ids = tags.to_vec();
        p
    };
    let mut pinned = tagged("p1", 100, &[viet, comma]);
    pinned.pinned = true;
    let p1 = save(db, pinned).await?;
    let p2 = save(db, tagged("p2", 300, &[comma])).await?;
    let p3 = save(db, tagged("p3", 200, &[quote, comma])).await?;
    let mut d = tagged("d", 400, &[comma, draft_only]);
    d.status = PostStatus::Draft;
    d.published_at = None;
    save(db, d).await?;
    let mut pg = tagged("pg", 500, &[page_only, comma]);
    pg.kind = PostKind::Page;
    save(db, pg).await?;

    eq!(
        "Tag comma: by date only, no draft, no page",
        ids(db, ReaderFilter::Tag(comma, "vi"), 0, 10).await?,
        (3, vec![p2, p3, p1])
    )?;
    eq!(
        "Tag comma offset 1",
        ids(db, ReaderFilter::Tag(comma, "vi"), 1, 1).await?,
        (3, vec![p3])
    )?;
    eq!(
        "Tag comma past the end",
        ids(db, ReaderFilter::Tag(comma, "vi"), 3, 10).await?,
        (3, vec![])
    )?;
    eq!(
        "Tag with only a draft",
        ids(db, ReaderFilter::Tag(draft_only, "vi"), 0, 10).await?,
        (0, vec![])
    )?;

    let home = page(db, ReaderFilter::Home("vi"), 0, 10).await?;
    let row_tags: Vec<(PostId, Vec<ReaderTag>)> =
        home.rows.into_iter().map(|r| (r.post.id, r.tags)).collect();
    eq!(
        "row tags in each post's order, names exact",
        row_tags,
        vec![
            (p1, vec![tag("viet", VIET), tag("comma", "a, b")]),
            (p2, vec![tag("comma", "a, b")]),
            (
                p3,
                vec![
                    tag("quote", "say \"hi\" 'there' \\ ]"),
                    tag("comma", "a, b"),
                ]
            ),
        ]
    )?;
    let post = ok("reader_post p3", db.reader_post("vi", "p3").await)?;
    eq!(
        "reader_post tags, in the post's order",
        post.map(|p| p.tags),
        Some(vec![
            tag("quote", "say \"hi\" 'there' \\ ]"),
            tag("comma", "a, b"),
        ])
    )
}

/// Year bounds at exactly Jan 1 00:00:00.000 UTC, and the year list.
pub async fn reader_years_at_the_edges<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let (y24, y25) = year_bounds(2024).ok_or("year_bounds(2024)")?;
    let last23 = save(db, at(u, "vi", "last23", y24 - 1)).await?;
    let first24 = save(db, at(u, "vi", "first24", y24)).await?;
    let last24 = save(db, at(u, "vi", "last24", y25 - 1)).await?;
    let first25 = save(db, at(u, "en", "first25", y25)).await?;
    // Year 10000 is outside 1..=9999: no year, in every store (SQLite's strftime says NULL).
    save(
        db,
        at(
            u,
            "vi",
            "far-future",
            year_bounds(9999).ok_or("year_bounds(9999)")?.1,
        ),
    )
    .await?;
    let mut d = post(u, "vi", "draft", PostStatus::Draft);
    d.published_at = None;
    save(db, d).await?;
    let mut sched = post(u, "vi", "sched", PostStatus::Scheduled);
    sched.published_at = Some(year_bounds(2030).ok_or("year_bounds(2030)")?.0);
    save(db, sched).await?;
    let mut pg = at(
        u,
        "vi",
        "page",
        year_bounds(2010).ok_or("year_bounds(2010)")?.0,
    );
    pg.kind = PostKind::Page;
    save(db, pg).await?;

    eq!(
        "Year 2024: both edges inside",
        ids(db, ReaderFilter::Year(2024, Zone::UTC), 0, 10).await?,
        (2, vec![last24, first24])
    )?;
    eq!(
        "Year 2023",
        ids(db, ReaderFilter::Year(2023, Zone::UTC), 0, 10).await?,
        (1, vec![last23])
    )?;
    eq!(
        "Year 2025, every language",
        ids(db, ReaderFilter::Year(2025, Zone::UTC), 0, 10).await?,
        (1, vec![first25])
    )?;
    for y in [0, 2010, 2030, 10_000, i32::MIN] {
        eq!(
            &format!("Year {y}"),
            ids(db, ReaderFilter::Year(y, Zone::UTC), 0, 10).await?,
            (0, vec![])
        )?;
    }
    eq!(
        "reader_years: published posts only, newest first",
        ok("reader_years", db.reader_years(Zone::UTC).await)?,
        vec![2025, 2024, 2023]
    )
}

/// A year is the zone's: a post late on Dec 31 UTC is already next year in Ho Chi Minh City
/// (+7) and still this year in New York, in the year pages, the year list and the counts, and
/// the zone's New Year edges are exact (ms).
pub async fn reader_years_in_a_zone<S: Store>(db: &S) -> Check {
    let hcm = Zone::parse("Asia/Ho_Chi_Minh").ok_or("zone")?;
    let ny = Zone::parse("America/New_York").ok_or("zone")?;
    let u = user(db, "alice").await?;
    let (y25, _) = year_bounds(2025).ok_or("year_bounds(2025)")?;
    // 2024-12-31 20:00 UTC: 2025-01-01 03:00 in HCM, 15:00 on the 31st in New York.
    let late = save(db, at(u, "en", "late", y25 - 4 * 3_600_000)).await?;
    // 2025-01-01 03:00 UTC: 10:00 on the 1st in HCM, 22:00 on Dec 31 in New York.
    let early = save(db, at(u, "en", "early", y25 + 3 * 3_600_000)).await?;
    let (h25, h26) = year_bounds_in(2025, hcm).ok_or("bounds")?;
    eq!(
        "HCM year 2025 starts at 17:00 UTC the day before",
        h25,
        y25 - 7 * 3_600_000
    )?;
    eq!(
        "HCM 2025: both posts",
        ids(db, ReaderFilter::Year(2025, hcm), 0, 10).await?,
        (2, vec![early, late])
    )?;
    eq!(
        "HCM 2024: none",
        ids(db, ReaderFilter::Year(2024, hcm), 0, 10).await?,
        (0, vec![])
    )?;
    eq!(
        "New York 2024: both posts",
        ids(db, ReaderFilter::Year(2024, ny), 0, 10).await?,
        (2, vec![early, late])
    )?;
    eq!(
        "New York 2025: none",
        ids(db, ReaderFilter::Year(2025, ny), 0, 10).await?,
        (0, vec![])
    )?;
    eq!(
        "years in HCM",
        ok("reader_years", db.reader_years(hcm).await)?,
        vec![2025]
    )?;
    eq!(
        "years in New York",
        ok("reader_years", db.reader_years(ny).await)?,
        vec![2024]
    )?;
    eq!(
        "year counts in New York",
        ok("year counts", db.reader_year_counts(ny).await)?
            .iter()
            .map(|y| (y.year, y.count))
            .collect::<Vec<_>>(),
        vec![(2024, 2)]
    )?;
    // The exact edge: one ms before HCM's New Year is 2024, the edge itself 2025.
    let before = save(db, at(u, "en", "before", h25 - 1)).await?;
    let on = save(db, at(u, "en", "on", h25)).await?;
    eq!(
        "HCM edge",
        (
            ids(db, ReaderFilter::Year(2024, hcm), 0, 10).await?.1,
            ids(db, ReaderFilter::Year(2025, hcm), 0, 10).await?.1,
        ),
        (vec![before], vec![early, late, on])
    )?;
    eq!(
        "HCM 2026 starts where 2025 ends",
        h26,
        year_bounds_in(2026, hcm).ok_or("b")?.0
    )
}

/// The years the list covers are the zone's own 1..=9999: the last ms of year 9999 there counts
/// and the next ms is no year, for a zone ahead of UTC and one behind it.
pub async fn reader_years_range_ends_in_a_zone<S: Store>(db: &S) -> Check {
    let hcm = Zone::parse("Asia/Ho_Chi_Minh").ok_or("zone")?;
    let ny = Zone::parse("America/New_York").ok_or("zone")?;
    let u = user(db, "alice").await?;
    let end = |z| year_bounds_in(9999, z).map(|b| b.1).ok_or("bounds");
    for (slug, at_ms) in [
        ("h-in", end(hcm)? - 1),
        ("h-out", end(hcm)?),
        ("n-in", end(ny)? - 1),
        ("n-out", end(ny)?),
    ] {
        save(db, at(u, "en", slug, at_ms)).await?;
    }
    let counts =
        |y: Vec<crate::ReaderYearCount>| y.iter().map(|c| (c.year, c.count)).collect::<Vec<_>>();
    // Ahead of UTC: only the first post is still in 9999 (the second is January 1, 10000 there).
    eq!(
        "years in HCM",
        ok("reader_years", db.reader_years(hcm).await)?,
        vec![9999]
    )?;
    eq!(
        "counts in HCM",
        counts(ok("counts", db.reader_year_counts(hcm).await)?),
        vec![(9999, 1)]
    )?;
    // Behind UTC: the first three are in 9999, the last is January 1, 10000.
    eq!(
        "years in New York",
        ok("reader_years", db.reader_years(ny).await)?,
        vec![9999]
    )?;
    eq!(
        "counts in New York",
        counts(ok("counts", db.reader_year_counts(ny).await)?),
        vec![(9999, 3)]
    )
}

/// Translations list published versions only.
pub async fn reader_translations_published_only<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let vi = save(db, at(u, "vi", "chao", 100)).await?;
    let in_group = |lang: &str, slug: &str, status: PostStatus| {
        let mut p = post(u, lang, slug, status);
        p.translation_group = Some(vi);
        p
    };
    save(db, in_group("fr", "salut", PostStatus::Published)).await?;
    save(db, in_group("en", "hello", PostStatus::Draft)).await?;
    save(db, in_group("de", "hallo", PostStatus::Scheduled)).await?;
    save(db, at(u, "en", "other", 100)).await?;
    let got = ok("reader_translations", db.reader_translations(vi).await)?;
    eq!(
        "published versions by lang",
        slugs(&got),
        vec!["fr/salut".to_owned(), "vi/chao".to_owned()]
    )?;
    eq!(
        "titles",
        got.iter().map(|l| l.title.as_str()).collect::<Vec<_>>(),
        vec!["Title salut", "Title chao"]
    )
}

/// The language labels' versions: each listed post gets its group's published versions
/// (itself included, by lang); a lone post gets itself, a draft sibling is left out, no ids
/// is no rows, and a post not itself published gets none though its group lives (#449).
pub async fn reader_versions_of_a_page_of_posts<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let vi = save(db, at(u, "vi", "chao", 100)).await?;
    let in_group = |lang: &str, slug: &str, status: PostStatus| {
        let mut p = post(u, lang, slug, status);
        p.translation_group = Some(vi);
        p
    };
    let fr = save(db, in_group("fr", "salut", PostStatus::Published)).await?;
    let draft = save(db, in_group("en", "hello", PostStatus::Draft)).await?;
    eq!(
        "a draft's live group is not its own",
        ok("reader_versions", db.reader_versions(&[draft]).await)?.len(),
        0
    )?;
    let lone = save(db, at(u, "en", "other", 100)).await?;
    eq!(
        "no ids",
        ok("reader_versions", db.reader_versions(&[]).await)?.len(),
        0
    )?;
    let got = ok("reader_versions", db.reader_versions(&[lone, fr]).await)?;
    let flat: Vec<(i64, String)> = got
        .iter()
        .map(|(id, l)| (id.0, format!("{}/{}", l.lang, l.slug)))
        .collect();
    let mut want = vec![
        (lone.0, "en/other".to_owned()),
        (fr.0, "fr/salut".to_owned()),
        (fr.0, "vi/chao".to_owned()),
    ];
    want.sort();
    eq!("versions by post, then lang", flat, want)
}

/// Neighbours follow date (then id) within one language; pinned, drafts and pages do not
/// count.
pub async fn reader_neighbours_by_date<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let first = save(db, at(u, "vi", "first", 100)).await?;
    let mut pin = at(u, "vi", "pin", 150);
    pin.pinned = true;
    save(db, pin).await?;
    let tie1 = save(db, at(u, "vi", "tie1", 200)).await?;
    let tie2 = save(db, at(u, "vi", "tie2", 200)).await?;
    let last = save(db, at(u, "vi", "last", 300)).await?;
    let en = save(db, at(u, "en", "only", 200)).await?;
    let mut d = post(u, "vi", "draft", PostStatus::Draft);
    d.published_at = None;
    let draft = save(db, d).await?;
    let mut pg = at(u, "vi", "page", 250);
    pg.kind = PostKind::Page;
    let page_id = save(db, pg).await?;

    let around = |id: PostId| async move {
        let n = ok("reader_neighbours", db.reader_neighbours(id).await)?;
        Ok::<_, String>((n.older.map(|l| l.slug), n.newer.map(|l| l.slug)))
    };
    let s = |v: &str| Some(v.to_owned());
    eq!("first", around(first).await?, (None, s("pin")))?;
    eq!("tie1", around(tie1).await?, (s("pin"), s("tie2")))?;
    eq!(
        "tie2: same date, lower id is older",
        around(tie2).await?,
        (s("tie1"), s("last"))
    )?;
    eq!(
        "last: the page is skipped",
        around(last).await?,
        (s("tie2"), None)
    )?;
    eq!("only post in its language", around(en).await?, (None, None))?;
    eq!("a draft", around(draft).await?, (None, None))?;
    eq!("a page", around(page_id).await?, (None, None))?;
    eq!("missing post", around(PostId(999_999)).await?, (None, None))
}

/// Feed rows (one language, bodies) and sitemap rows (every published post and page).
pub async fn reader_feed_and_sitemap<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let pa = save(db, at(u, "en", "a", 100)).await?;
    let pb = save(db, at(u, "en", "b", 300)).await?;
    let pc = save(db, at(u, "vi", "c", 200)).await?;
    let mut pg = at(u, "en", "about", 400);
    pg.kind = PostKind::Page;
    let pd = save(db, pg).await?;
    save(db, post(u, "en", "draft", PostStatus::Draft)).await?;
    let mut sched = post(u, "en", "sched", PostStatus::Scheduled);
    sched.published_at = Some(500);
    save(db, sched).await?;
    let gone = save(db, at(u, "en", "gone", 600)).await?;
    ok("trash_post", db.trash_post(gone, 700).await)?;

    let feed = |lang: &'static str, n: u32| async move {
        let rows = ok("reader_feed", db.reader_feed(lang, n).await)?;
        Ok::<_, String>(rows.iter().map(|r| r.post.id).collect::<Vec<_>>())
    };
    eq!(
        "feed en: posts only, newest first",
        feed("en", 10).await?,
        vec![pb, pa]
    )?;
    eq!("feed en limit 1", feed("en", 1).await?, vec![pb])?;
    eq!("feed vi", feed("vi", 10).await?, vec![pc])?;
    eq!(
        "feed with no posts",
        feed("fr", 10).await?,
        Vec::<PostId>::new()
    )?;

    let map = ok("reader_sitemap", db.reader_sitemap(10).await)?;
    eq!(
        "sitemap: posts and pages, newest first",
        map.iter()
            .map(|r| format!("{}/{}", r.lang, r.slug))
            .collect::<Vec<_>>(),
        ["en/about", "en/b", "vi/c", "en/a"]
            .map(str::to_owned)
            .to_vec()
    )?;
    eq!(
        "sitemap rows carry the translation group",
        map.iter().map(|r| r.translation_group).collect::<Vec<_>>(),
        vec![pd, pb, pc, pa]
    )?;
    let two = ok("reader_sitemap limit", db.reader_sitemap(2).await)?;
    eq!("sitemap limit", two.len(), 2)
}

/// The tag filter is per language: another language's posts are not listed, and it has its
/// own page.
pub async fn reader_tag_filter_per_language<S: Store>(db: &S) -> Check {
    super::kit::site_languages(db).await?;
    let author = user(db, "alice").await?;
    let tag = ok("ensure_tag", db.ensure_tag("comma", "a, b").await)?;
    let tagged = |lang: &str, slug: &str, when: i64| {
        let mut p = at(author, lang, slug, when);
        p.tag_ids = vec![tag];
        p
    };
    let vi = save(db, tagged("vi", "v1", 100)).await?;
    let en = save(db, tagged("en", "e1", 250)).await?;
    super::kit::one_language(db, "vi").await?;
    eq!(
        "tag in vi: the en-only post stands for its group",
        ids(db, ReaderFilter::Tag(tag, "vi"), 0, 10).await?,
        (2, vec![en, vi])
    )?;
    super::kit::one_language(db, "en").await?;
    eq!(
        "tag in en: the vi-only post stands for its group",
        ids(db, ReaderFilter::Tag(tag, "en"), 0, 10).await?,
        (2, vec![en, vi])
    )?;
    // The page itself is a 404 there (`reader_tag_langs`); the listing is still each group's
    // original.
    super::kit::one_language(db, "fr").await?;
    eq!(
        "tag in a language without posts",
        ids(db, ReaderFilter::Tag(tag, "fr"), 0, 10).await?,
        (2, vec![en, vi])
    )
}

/// Series filter: one language, reading order, published posts of kind `post` only; the
/// per-language tag and series page lists the sitemap and hreflang use.
pub async fn reader_series_filter_and_pages<S: Store>(db: &S) -> Check {
    super::kit::site_languages(db).await?;
    let author = user(db, "alice").await?;
    let mk = |slug: &str, title: &str| crate::NewSeries {
        slug: slug.into(),
        title: title.into(),
        description: String::new(),
    };
    let s1 = ok("create_series s1", db.create_series(mk("s1", "Beta")).await)?;
    let s2 = ok(
        "create_series s2",
        db.create_series(mk("s2", "Alpha")).await,
    )?;
    let s3 = ok(
        "create_series s3",
        db.create_series(mk("s3", "Empty")).await,
    )?;
    let tag = ok("ensure_tag", db.ensure_tag("t", "T").await)?;
    let in_series = |lang: &str, slug: &str, when: i64, series, pos: Option<i64>| {
        let mut p = at(author, lang, slug, when);
        p.series_id = Some(series);
        p.series_position = pos;
        p.tag_ids = vec![tag];
        p
    };
    // Reading order is the position, not the date; equal positions fall back to the date.
    let pa = save(db, in_series("vi", "a", 300, s1, Some(2))).await?;
    let pb = save(db, in_series("vi", "b", 100, s1, Some(1))).await?;
    let pc = save(db, in_series("vi", "c", 200, s1, Some(2))).await?;
    let pd = save(db, in_series("vi", "d", 400, s1, None)).await?;
    let pe = save(db, in_series("en", "e", 100, s1, Some(1))).await?;
    save(db, in_series("vi", "x", 100, s2, Some(1))).await?;
    let mut draft = in_series("vi", "draft", 0, s1, Some(0));
    draft.status = PostStatus::Draft;
    draft.published_at = None;
    save(db, draft).await?;
    let mut pg = in_series("vi", "pg", 500, s1, Some(0));
    pg.kind = PostKind::Page;
    save(db, pg).await?;

    super::kit::one_language(db, "vi").await?;
    eq!(
        "Series s1 in vi: position, then date, then id; no draft, no page; the en-only post \
         stands for its group",
        ids(db, ReaderFilter::Series(s1, "vi"), 0, 10).await?,
        (5, vec![pd, pb, pe, pc, pa])
    )?;
    eq!(
        "Series s1 offset 1 limit 2",
        ids(db, ReaderFilter::Series(s1, "vi"), 1, 2).await?,
        (5, vec![pb, pe])
    )?;
    super::kit::one_language(db, "en").await?;
    eq!(
        "Series s1 in en: the vi-only posts stand for their groups",
        ids(db, ReaderFilter::Series(s1, "en"), 0, 10).await?,
        (5, vec![pd, pb, pe, pc, pa])
    )?;
    super::kit::one_language(db, "vi").await?;
    eq!(
        "Series s3 has no posts",
        ids(db, ReaderFilter::Series(s3, "vi"), 0, 10).await?,
        (0, vec![])
    )?;
    super::kit::back_to_by_lang(db).await?;

    series_pages_and_langs(db, s1, s2, tag).await?;
    let post = ok("reader_post d", db.reader_post("vi", "d").await)?;
    eq!(
        "reader_post names its series",
        post.and_then(|p| p.series).map(|x| (x.slug, x.title)),
        Some(("s1".to_owned(), "Beta".to_owned()))
    )
}

/// The sitemap's and hreflang's per-language page lists, over the posts the series test saved.
async fn series_pages_and_langs<S: Store>(db: &S, s1: SeriesId, s2: SeriesId, tag: TagId) -> Check {
    let langs = ["vi".to_owned(), "en".to_owned(), "fr".to_owned()];
    let pages = |v: Vec<crate::ReaderTaxonPage>| {
        v.into_iter()
            .map(|p| format!("{}:{}:{}", p.slug, p.name, p.lang))
            .collect::<Vec<_>>()
    };
    eq!(
        "series pages: by title then language order, only with posts",
        pages(ok("series pages", db.reader_series_pages(&langs).await)?),
        ["s2:Alpha:vi", "s1:Beta:vi", "s1:Beta:en"]
            .map(str::to_owned)
            .to_vec()
    )?;
    eq!(
        "tag pages per language",
        pages(ok("tag pages", db.reader_tag_pages(&langs).await)?),
        ["t:T:vi", "t:T:en"].map(str::to_owned).to_vec()
    )?;
    eq!(
        "no languages, no pages",
        db.reader_series_pages(&[]).await.map(|v| v.len()).ok(),
        Some(0)
    )?;
    eq!(
        "series langs, in the order given",
        ok("series langs", db.reader_series_langs(s1, &langs).await)?,
        vec!["vi".to_owned(), "en".to_owned()]
    )?;
    eq!(
        "series langs of s2",
        ok("series langs", db.reader_series_langs(s2, &langs).await)?,
        vec!["vi".to_owned()]
    )?;
    eq!(
        "tag langs",
        ok("tag langs", db.reader_tag_langs(tag, &langs).await)?,
        vec!["vi".to_owned(), "en".to_owned()]
    )?;
    Ok(())
}

/// Index pages (counts per language, years, presence) and related posts (shared tags).
pub async fn reader_indexes_and_related<S: Store>(db: &S) -> Check {
    super::kit::site_languages(db).await?;
    let u = user(db, "alice").await?;
    let t1 = ok(
        "tag t1",
        db.ensure_tag("t1", "\u{110}\u{E0} L\u{1EA1}t").await,
    )?;
    let t2 = ok("tag t2", db.ensure_tag("t2", "\u{103}n u\u{1ED1}ng").await)?;
    let t3 = ok("tag t3", db.ensure_tag("t3", "Unused").await)?;
    let sr = ok(
        "series",
        db.create_series(crate::NewSeries {
            slug: "s".into(),
            title: "S".into(),
            description: "About s".into(),
        })
        .await,
    )?;
    let mk = |lang: &str, slug: &str, when: i64, tags: Vec<TagId>| {
        let mut p = at(u, lang, slug, when);
        p.tag_ids = tags;
        p
    };
    let me = save(db, mk("vi", "me", 1000, vec![t1, t2])).await?;
    save(db, mk("vi", "both", 500, vec![t1, t2])).await?;
    save(db, mk("vi", "newer-one", 900, vec![t1])).await?;
    save(db, mk("vi", "older-one", 100, vec![t2])).await?;
    let mut in_series = mk("vi", "in-series", 50, vec![t1]);
    in_series.series_id = Some(sr);
    save(db, in_series).await?;
    save(db, mk("en", "en-one", 800, vec![t1])).await?;
    let none = save(db, mk("vi", "none", 700, vec![])).await?;
    let mut draft = mk("vi", "draft", 0, vec![t1]);
    draft.status = PostStatus::Draft;
    draft.published_at = None;
    save(db, draft).await?;
    let mut pg = mk("vi", "pg", 600, vec![t1]);
    pg.kind = PostKind::Page;
    save(db, pg).await?;
    // A translation shares the group (and, here, the tags) of `me`.
    let group =
        ok("reader_post", db.reader_post("vi", "me").await)?.map(|p| p.post.translation_group);
    let mut tr = mk("en", "me-en", 1100, vec![t1, t2]);
    tr.translation_group = group;
    save(db, tr).await?;

    let rel = |v: Vec<crate::ReaderRelated>| v.into_iter().map(|r| r.slug).collect::<Vec<_>>();
    eq!(
        "related: most shared tags, then newest; no self, other language, draft, page",
        rel(ok("related", db.reader_related(me, 10).await)?),
        ["both", "newer-one", "older-one", "in-series"]
            .map(str::to_owned)
            .to_vec()
    )?;
    eq!(
        "related limit",
        rel(ok("related", db.reader_related(me, 2).await)?),
        ["both", "newer-one"].map(str::to_owned).to_vec()
    )?;
    eq!(
        "related of a post without tags",
        rel(ok("related", db.reader_related(none, 10).await)?),
        Vec::<String>::new()
    )?;

    index_counts(db, u).await?;
    menu_tags(db, [t1, t2, t3]).await
}

/// The main menu's tags over the posts of the case above: only tags whose page in the language
/// exists, each with its id, a missing id absent.
async fn menu_tags<S: Store>(db: &S, [t1, t2, t3]: [TagId; 3]) -> Check {
    let names = |v: Vec<(TagId, crate::ReaderTag)>| {
        let mut v: Vec<_> = v.into_iter().map(|(id, t)| (id.0, t.slug)).collect();
        v.sort();
        v
    };
    let want = |ids: &[(TagId, &str)]| {
        let mut v: Vec<_> = ids.iter().map(|(id, s)| (id.0, (*s).to_owned())).collect();
        v.sort();
        v
    };
    let ids = [t3, TagId(9_999), t2, t1];
    eq!(
        "menu tags in vi: unused and missing tags absent",
        names(ok(
            "menu tags",
            db.reader_menu_tags("vi", &ids, false).await
        )?),
        want(&[(t1, "t1"), (t2, "t2")])
    )?;
    eq!(
        "menu tags in vi for a site in one language",
        names(ok(
            "menu tags",
            db.reader_menu_tags("vi", &ids, true).await
        )?),
        want(&[(t1, "t1"), (t2, "t2")])
    )?;
    eq!(
        "menu tags in a language with no post",
        names(ok(
            "menu tags",
            db.reader_menu_tags("fr", &ids, false).await
        )?),
        Vec::<(i64, String)>::new()
    )?;
    eq!(
        "menu tags of no ids",
        ok("menu tags", db.reader_menu_tags("vi", &[], false).await)?.len(),
        0
    )
}

/// The per-language counts, years and presence over the posts of the case above.
async fn index_counts<S: Store>(db: &S, u: UserId) -> Check {
    let counts = |v: Vec<crate::ReaderTaxonCount>| {
        let mut v: Vec<_> = v
            .into_iter()
            .map(|c| format!("{}:{}:{}:{}", c.slug, c.name, c.description, c.count))
            .collect();
        v.sort();
        v
    };
    eq!(
        "tag counts in vi: the posts written in vi (the strict by_lang tag page), unused tags \
         absent",
        counts(ok("tag counts", db.reader_tag_counts("vi", 100).await)?),
        [
            "t1:\u{110}\u{E0} L\u{1EA1}t::4",
            "t2:\u{103}n u\u{1ED1}ng::3"
        ]
        .map(str::to_owned)
        .to_vec()
    )?;
    eq!(
        "tag counts in en: me-en and en-one only",
        counts(ok("tag counts", db.reader_tag_counts("en", 100).await)?),
        [
            "t1:\u{110}\u{E0} L\u{1EA1}t::2",
            "t2:\u{103}n u\u{1ED1}ng::1"
        ]
        .map(str::to_owned)
        .to_vec()
    )?;
    eq!(
        "series counts",
        counts(ok(
            "series counts",
            db.reader_series_counts("vi", 100).await
        )?),
        vec!["s:S:About s:1".to_owned()]
    )?;
    eq!(
        "series counts in a language without a post of its own (in-series is only a fallback)",
        ok("series counts", db.reader_series_counts("en", 100).await)?.len(),
        0
    )?;
    let years = ok("year counts", db.reader_year_counts(Zone::UTC).await)?;
    eq!(
        "year counts: all languages, published posts only",
        years.iter().map(|y| (y.year, y.count)).collect::<Vec<_>>(),
        vec![(1970, 8)]
    )?;
    let langs = ["vi".to_owned(), "en".to_owned(), "fr".to_owned()];
    let pres = ok("presence", db.reader_index_presence(&langs).await)?;
    eq!(
        "presence per language, in order",
        pres.iter()
            .map(|p| (p.lang.as_str(), p.tags, p.series, p.archive))
            .collect::<Vec<_>>(),
        vec![
            ("vi", true, true, true),
            ("en", true, false, true),
            ("fr", false, false, false)
        ]
    )?;
    eq!(
        "presence of no languages",
        ok("presence", db.reader_index_presence(&[]).await)?.len(),
        0
    )?;
    // A post stored at an index address shadows it; a draft does not.
    save(db, at(u, "fr", "tag", 5)).await?;
    save(db, at(u, "fr", "archive", 5)).await?;
    let mut draft = at(u, "fr", "series", 5);
    draft.status = PostStatus::Draft;
    draft.published_at = None;
    save(db, draft).await?;
    let fr = ok("presence", db.reader_index_presence(&langs).await)?;
    eq!(
        "slug taken per language",
        fr.iter()
            .map(|p| (p.taken.tag, p.taken.series, p.taken.archive))
            .collect::<Vec<_>>(),
        vec![
            (false, false, false),
            (false, false, false),
            (true, false, true)
        ]
    )?;
    let (_, with) = ok("settings", db.reader_settings(Some("fr")).await)?;
    eq!(
        "settings and presence of fr (multilang unset, so off: one archive for the whole site)",
        (with.lang.as_str(), with.tags, with.archive, with.taken.tag),
        ("fr", false, true, true)
    )?;
    let (_, default) = ok("settings", db.reader_settings(None).await)?;
    eq!(
        "no language: the default one (en without site_lang)",
        default.lang.as_str(),
        "en"
    )
}

/// Related posts are bounded: a tag on many posts offers only its `RELATED_PER_TAG` last
/// created ones, however new a dated older post is, and a post looks at its first
/// `RELATED_TAGS` tags only.
pub async fn reader_related_is_bounded<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let busy = ok("tag", db.ensure_tag("busy", "Busy").await)?;
    let tagged = |slug: &str, when: i64| {
        let mut p = at(u, "vi", slug, when);
        p.tag_ids = vec![busy];
        p
    };
    // The first created is the newest by date, but falls out of the last-created window.
    save(db, tagged("old", 9_000_000)).await?;
    let mut me = PostId(0);
    for i in 0..i64::try_from(crate::RELATED_PER_TAG + 10).unwrap() {
        me = save(db, tagged(&format!("p{i}"), 1_000 + i)).await?;
    }
    let got = ok("related", db.reader_related(me, 100).await)?;
    eq!(
        "the window is the last created posts, minus the post itself",
        got.len(),
        crate::RELATED_PER_TAG - 1
    )?;
    eq!(
        "the dated-new but long-created post is not a candidate",
        got.iter().any(|r| r.slug == "old"),
        false
    )?;
    eq!(
        "newest first within the window",
        got.first().map(|r| r.slug.as_str()),
        Some("p48")
    )?;

    // Six tags: only the first five (by id) count.
    let tags: Vec<_> = {
        let mut v = Vec::new();
        for n in 0..=crate::RELATED_TAGS {
            v.push(ok(
                "tag",
                db.ensure_tag(&format!("t{n}"), &format!("T{n}")).await,
            )?);
        }
        v
    };
    let mut six = at(u, "en", "six", 10);
    six.tag_ids.clone_from(&tags);
    let six = save(db, six).await?;
    let mut last = at(u, "en", "last-tag-only", 20);
    last.tag_ids = vec![tags[crate::RELATED_TAGS]];
    save(db, last).await?;
    let mut first = at(u, "en", "first-tag", 30);
    first.tag_ids = vec![tags[0]];
    save(db, first).await?;
    eq!(
        "a post's sixth tag is not looked at",
        ok("related", db.reader_related(six, 10).await)?
            .into_iter()
            .map(|r| r.slug)
            .collect::<Vec<_>>(),
        vec!["first-tag".to_owned()]
    )
}

/// The author filter is per language and per author; the author lookup returns the public
/// fields only, and the post and sitemap rows name their author.
pub async fn reader_author_filter_and_lookup<S: Store>(db: &S) -> Check {
    super::kit::site_languages(db).await?;
    let alice = user(db, "alice").await?;
    let bob = user(db, "bob").await?;
    let a1 = save(db, at(alice, "en", "a1", 100)).await?;
    let a2 = save(db, at(alice, "en", "a2", 300)).await?;
    let a3 = save(db, at(alice, "vi", "a3", 200)).await?;
    let b1 = save(db, at(bob, "en", "b1", 250)).await?;
    save(db, post(alice, "en", "draft", PostStatus::Draft)).await?;
    let mut pg = at(alice, "en", "about", 400);
    pg.kind = PostKind::Page;
    save(db, pg).await?;
    let gone = save(db, at(alice, "en", "gone", 500)).await?;
    ok("trash_post", db.trash_post(gone, 600).await)?;

    super::kit::one_language(db, "en").await?;
    eq!(
        "alice in en: her published posts only, newest first; the vi-only one stands for \
         its group",
        ids(db, ReaderFilter::Author(alice, "en"), 0, 10).await?,
        (3, vec![a2, a3, a1])
    )?;
    super::kit::one_language(db, "vi").await?;
    eq!(
        "alice in vi",
        ids(db, ReaderFilter::Author(alice, "vi"), 0, 10).await?,
        (3, vec![a2, a3, a1])
    )?;
    super::kit::one_language(db, "en").await?;
    eq!(
        "paging",
        ids(db, ReaderFilter::Author(alice, "en"), 1, 1).await?,
        (3, vec![a3])
    )?;
    eq!(
        "past the end: the count only",
        ids(db, ReaderFilter::Author(alice, "en"), 3, 10).await?,
        (3, vec![])
    )?;
    // The page itself is a 404 there (`reader_author_langs`).
    super::kit::one_language(db, "vi").await?;
    eq!(
        "bob in vi: his en post stands for its group",
        ids(db, ReaderFilter::Author(bob, "vi"), 0, 10).await?,
        (1, vec![b1])
    )?;
    super::kit::back_to_by_lang(db).await?;

    let found = ok("reader_author", db.reader_author("alice").await)?;
    eq!(
        "author lookup: id, slug and display name",
        found.map(|a| (a.id, a.slug, a.display_name)),
        Some((alice, "alice".to_owned(), "alice".to_owned()))
    )?;
    eq!(
        "unknown author",
        ok("reader_author", db.reader_author("nobody").await)?.is_none(),
        true
    )?;
    let langs = ["vi".to_owned(), "en".to_owned(), "fr".to_owned()];
    eq!(
        "author langs, in the order given",
        ok("author langs", db.reader_author_langs(alice, &langs).await)?,
        vec!["vi".to_owned(), "en".to_owned()]
    )?;
    eq!(
        "author langs of bob",
        ok("author langs", db.reader_author_langs(bob, &langs).await)?,
        vec!["en".to_owned()]
    )?;
    eq!(
        "no languages",
        ok("author langs", db.reader_author_langs(bob, &[]).await)?.len(),
        0
    )?;

    let post = ok("reader_post", db.reader_post("en", "a1").await)?;
    eq!(
        "the post page row names its author",
        post.and_then(|p| p.author)
            .map(|a| (a.slug, a.display_name)),
        Some(("alice".to_owned(), "alice".to_owned()))
    )?;
    Ok(())
}

/// Author pages (sitemap) come from their own read, not from the newest-posts window: an
/// author whose only post is older than the window still has a page.
pub async fn reader_author_pages_ignore_the_sitemap_window<S: Store>(db: &S) -> Check {
    let alice = user(db, "alice").await?;
    let bob = user(db, "bob").await?;
    let carol = user(db, "carol").await?;
    user(db, "dave").await?;
    save(db, at(alice, "en", "a1", 100)).await?;
    save(db, at(alice, "vi", "a2", 300)).await?;
    save(db, at(bob, "en", "b1", 250)).await?;
    save(db, post(bob, "fr", "draft", PostStatus::Draft)).await?;
    save(db, at(carol, "vi", "old", 1)).await?;
    let window = ok("reader_sitemap", db.reader_sitemap(3).await)?;
    eq!(
        "a small sitemap window leaves the oldest post out",
        window.iter().any(|r| r.slug == "old"),
        false
    )?;
    let langs = ["en".to_owned(), "vi".to_owned(), "fr".to_owned()];
    eq!(
        "author pages: by slug then language order, only with published posts, however old",
        ok("author pages", db.reader_author_pages(&langs).await)?
            .into_iter()
            .map(|p| format!("{}:{}:{}", p.slug, p.name, p.lang))
            .collect::<Vec<_>>(),
        [
            "alice:alice:en",
            "alice:alice:vi",
            "bob:bob:en",
            "carol:carol:vi"
        ]
        .map(str::to_owned)
        .to_vec()
    )?;
    eq!(
        "no languages, no author pages",
        ok("author pages", db.reader_author_pages(&[]).await)?.len(),
        0
    )
}
