//! Tag and series usage, merges and slug changes (their redirects), and the redirect pages.

use plumblog_model::{ErrorCode, PostId, SeriesId, TagId};

use super::kit::{Check, Got, T0, eq, fails, ok, post, save, that, user, version};
use crate::{NewSeries, PostKind, PostStatus, Series, Store, Tag};

async fn lines<S: Store>(db: &S) -> Got<Vec<String>> {
    Ok(ok("list_redirects", db.list_redirects().await)?
        .into_iter()
        .map(|r| format!("{} -> {}", r.from_path, r.to_path))
        .collect())
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

async fn hit<S: Store>(db: &S, path: &str) -> Got<Option<String>> {
    Ok(ok("find_redirect_hit", db.find_redirect_hit(path, "en").await)?.map(|h| h.to))
}

async fn tag<S: Store>(db: &S, slug: &str) -> Got<TagId> {
    ok("ensure_tag", db.ensure_tag(slug, slug).await)
}

async fn series<S: Store>(db: &S, slug: &str) -> Got<SeriesId> {
    ok(
        "create_series",
        db.create_series(NewSeries {
            slug: slug.to_owned(),
            title: slug.to_owned(),
            description: String::new(),
        })
        .await,
    )
}

async fn post_version<S: Store>(db: &S, id: PostId) -> Got<i64> {
    Ok(ok("get_post", db.get_post(id).await)?.version)
}

/// A merge refusal names `into`.
fn on_into<T: std::fmt::Debug>(what: &str, r: plumblog_model::Result<T>) -> Check {
    match r {
        Err(e) if e.code == ErrorCode::InvalidInput && e.field.as_deref() == Some("into") => Ok(()),
        other => Err(format!(
            "{what}: expected input.invalid on into, got {other:?}"
        )),
    }
}

/// Usage counts what the sidebar counts (kind post, not trashed), exactly, for any number.
pub async fn taxon_usage_counts<S: Store>(db: &S) -> Check {
    let u = user(db, "mai").await?;
    let (t, other) = (tag(db, "rust").await?, tag(db, "go").await?);
    let s = series(db, "guide").await?;
    let mut trashed = None;
    for (i, status) in [
        PostStatus::Published,
        PostStatus::Draft,
        PostStatus::Scheduled,
        PostStatus::Published,
    ]
    .into_iter()
    .enumerate()
    {
        let mut p = post(u, "en", &format!("p{i}"), status);
        p.tag_ids = vec![t];
        p.series_id = Some(s);
        trashed = Some(save(db, p).await?);
    }
    let mut page = post(u, "en", "about", PostStatus::Published);
    page.kind = PostKind::Page;
    page.tag_ids = vec![t];
    page.series_id = Some(s);
    save(db, page).await?;
    let mut elsewhere = post(u, "vi", "x", PostStatus::Published);
    elsewhere.tag_ids = vec![other];
    save(db, elsewhere).await?;
    let id = trashed.ok_or("no post")?;
    ok("trash_post", db.trash_post(id, T0).await)?;
    eq!(
        "tag: 3 of 4 posts left the trash, the page is not counted",
        ok("tag_usage", db.tag_usage(t).await)?,
        3
    )?;
    eq!(
        "series: the same rule",
        ok("series_usage", db.series_usage(s).await)?,
        3
    )?;
    eq!(
        "another tag",
        ok("tag_usage", db.tag_usage(other).await)?,
        1
    )?;
    let none = tag(db, "empty").await?;
    eq!("unused", ok("tag_usage", db.tag_usage(none).await)?, 0)?;
    fails(
        "unknown tag",
        db.tag_usage(TagId(none.0 + 100)).await,
        ErrorCode::NotFound,
    )?;
    fails(
        "unknown series",
        db.series_usage(SeriesId(s.0 + 100)).await,
        ErrorCode::NotFound,
    )
}

/// The admin lists carry the published listed posts of each tag and series (summed over
/// languages): drafts, scheduled, trashed posts and pages are not counted. `*_by_posts` is most
/// used first, ties by name (tags) or slug (series), paged by offset, and agrees with the
/// by-name pages.
pub async fn taxon_post_counts<S: Store>(db: &S) -> Check {
    let u = user(db, "mai").await?;
    // Names in order a < b < c < d < e; posts c 3 (two languages), b 2, d 2, a 1, e 0.
    let mut tags = Vec::new();
    for k in ["a", "b", "c", "d", "e"] {
        tags.push(tag(db, k).await?);
    }
    let mut ser = Vec::new();
    for k in ["s1", "s2", "s3"] {
        ser.push(series(db, k).await?);
    }
    let published = [
        ("en", vec![2, 1, 0], 1),
        ("vi", vec![2, 1, 3], 1),
        ("en", vec![2, 3], 2),
    ];
    for (i, (lang, ts, sr)) in published.into_iter().enumerate() {
        let mut p = post(u, lang, &format!("p{i}"), PostStatus::Published);
        p.tag_ids = ts.iter().map(|k| tags[*k]).collect();
        p.series_id = Some(ser[sr]);
        save(db, p).await?;
    }
    for (i, status) in [PostStatus::Draft, PostStatus::Scheduled]
        .into_iter()
        .enumerate()
    {
        let mut p = post(u, "en", &format!("hidden{i}"), status);
        p.tag_ids = vec![tags[4], tags[0]];
        p.series_id = Some(ser[0]);
        save(db, p).await?;
    }
    let mut page = post(u, "en", "about", PostStatus::Published);
    page.kind = PostKind::Page;
    page.tag_ids = vec![tags[4]];
    save(db, page).await?;
    let mut gone = post(u, "en", "gone", PostStatus::Published);
    gone.tag_ids = vec![tags[4]];
    let gone = save(db, gone).await?;
    ok("trash_post", db.trash_post(gone, T0).await)?;

    let tg = |v: &[(Tag, i64)]| -> Vec<(String, i64)> {
        v.iter().map(|(t, n)| (t.slug.clone(), *n)).collect()
    };
    let want = |v: &[(&str, i64)]| -> Vec<(String, i64)> {
        v.iter().map(|(k, n)| ((*k).to_owned(), *n)).collect()
    };
    let (by_name, next) = ok("tags_page_counted", db.tags_page_counted(None, 10).await)?;
    eq!(
        "tags by name with counts",
        tg(&by_name),
        want(&[("a", 1), ("b", 2), ("c", 3), ("d", 2), ("e", 0)])
    )?;
    eq!("no more", next.is_none(), true)?;
    let (page1, next) = ok("tags_page_counted 2", db.tags_page_counted(None, 2).await)?;
    let (page2, _) = ok(
        "tags_page_counted after",
        db.tags_page_counted(next.as_ref(), 2).await,
    )?;
    eq!(
        "counts survive paging",
        (tg(&page1), tg(&page2)),
        (want(&[("a", 1), ("b", 2)]), want(&[("c", 3), ("d", 2)]))
    )?;
    let (top, more) = ok("tags_by_posts", db.tags_by_posts(0, 10).await)?;
    eq!(
        "tags by posts, ties by name",
        tg(&top),
        want(&[("c", 3), ("b", 2), ("d", 2), ("a", 1), ("e", 0)])
    )?;
    eq!("tags by posts: all fit", more, false)?;
    let (mid, more) = ok("tags_by_posts mid", db.tags_by_posts(2, 2).await)?;
    eq!(
        "offset page",
        (tg(&mid), more),
        (want(&[("d", 2), ("a", 1)]), true)
    )?;
    let (end, more) = ok("tags_by_posts end", db.tags_by_posts(4, 2).await)?;
    eq!("last page", (tg(&end), more), (want(&[("e", 0)]), false))?;
    let (past, more) = ok("tags_by_posts past", db.tags_by_posts(50, 2).await)?;
    eq!("past the end", (past.len(), more), (0, false))?;
    series_counts(db).await
}

/// The series half of [`taxon_post_counts`]: s1 has 0 posts, s2 2, s3 1.
async fn series_counts<S: Store>(db: &S) -> Check {
    let sl = |v: &[(Series, i64)]| -> Vec<(String, i64)> {
        v.iter().map(|(t, n)| (t.slug.clone(), *n)).collect()
    };
    let want = |v: &[(&str, i64)]| -> Vec<(String, i64)> {
        v.iter().map(|(k, n)| ((*k).to_owned(), *n)).collect()
    };
    let (by_slug, more) = ok(
        "series_page_counted",
        db.series_page_counted(None, 10).await,
    )?;
    eq!(
        "series by slug with counts",
        (sl(&by_slug), more),
        (want(&[("s1", 0), ("s2", 2), ("s3", 1)]), false)
    )?;
    let (top, more) = ok("series_by_posts", db.series_by_posts(0, 2).await)?;
    eq!(
        "series by posts",
        (sl(&top), more),
        (want(&[("s2", 2), ("s3", 1)]), true)
    )?;
    let (rest, more) = ok("series_by_posts 2", db.series_by_posts(2, 2).await)?;
    eq!(
        "series offset",
        (sl(&rest), more),
        (want(&[("s1", 0)]), false)
    )
}

/// Past the sidebar's cap ([`crate::TAG_COUNT_CAP`]) usage still counts every post.
pub async fn tag_usage_is_not_capped<S: Store>(db: &S) -> Check {
    let mai = user(db, "mai").await?;
    let t = tag(db, "busy").await?;
    let want = crate::TAG_COUNT_CAP + 2;
    for i in 0..want {
        let mut p = post(mai, "en", &format!("b{i}"), PostStatus::Draft);
        p.tag_ids = vec![t];
        save(db, p).await?;
    }
    let (top, _) = ok("top_tags", db.top_tags().await)?;
    that(
        "the sidebar's count is capped",
        top.iter().any(|u| u.tag.id == t && u.capped),
    )?;
    eq!(
        "usage is exact",
        ok("tag_usage", db.tag_usage(t).await)?,
        want
    )
}

/// Every post of the source gets the target once, the source goes, versions and redirects follow.
pub async fn tag_merge_moves_links<S: Store>(db: &S) -> Check {
    let mai = user(db, "mai").await?;
    let (src, into, keep) = (
        tag(db, "js").await?,
        tag(db, "javascript").await?,
        tag(db, "web").await?,
    );
    let mut pa = post(mai, "en", "pa", PostStatus::Published);
    pa.tag_ids = vec![src, keep];
    let pa = save(db, pa).await?;
    let mut pb = post(mai, "en", "pb", PostStatus::Draft);
    pb.tag_ids = vec![src, into];
    let pb = save(db, pb).await?;
    let mut pc = post(mai, "en", "pc", PostStatus::Published);
    pc.tag_ids = vec![into];
    let pc = save(db, pc).await?;
    let mut pd = post(mai, "vi", "pd", PostStatus::Published);
    pd.tag_ids = vec![src];
    let pd = save(db, pd).await?;
    let mut pe = post(mai, "fr", "pe", PostStatus::Draft);
    pe.tag_ids = vec![src];
    save(db, pe).await?;
    let before = [
        post_version(db, pa).await?,
        post_version(db, pb).await?,
        post_version(db, pc).await?,
        post_version(db, pd).await?,
    ];
    on_into("into itself", db.merge_tags(src, src, 5).await)?;
    on_into(
        "into unknown",
        db.merge_tags(src, TagId(into.0 + 100), 5).await,
    )?;
    fails(
        "unknown source",
        db.merge_tags(TagId(into.0 + 100), into, 5).await,
        ErrorCode::NotFound,
    )?;
    let ver = version(db).await?;
    ok("merge_tags", db.merge_tags(src, into, 5).await)?;
    that("content version bumped", version(db).await? > ver)?;
    fails("source gone", db.get_tag(src).await, ErrorCode::NotFound)?;
    let tags = |id| async move { Ok::<_, String>(ok("get_post", db.get_post(id).await)?.tag_ids) };
    eq!(
        "links: moved, never twice, others kept",
        (
            tags(pa).await?,
            tags(pb).await?,
            tags(pc).await?,
            tags(pd).await?
        ),
        (vec![into, keep], vec![into], vec![into], vec![into])
    )?;
    eq!(
        "versions: the moved posts only",
        [
            post_version(db, pa).await?,
            post_version(db, pb).await?,
            post_version(db, pc).await?,
            post_version(db, pd).await?,
        ],
        [before[0] + 1, before[1] + 1, before[2], before[3] + 1]
    )?;
    eq!("usage moved", ok("tag_usage", db.tag_usage(into).await)?, 5)?;
    eq!(
        "a row per language with published posts of the source (no fr: draft only)",
        lines(db).await?,
        strs(&[
            "/en/tag/js -> /en/tag/javascript",
            "/vi/tag/js -> /vi/tag/javascript",
        ])
    )?;
    eq!(
        "the root URL reaches the target",
        hit(db, "/tag/js").await?,
        Some("/en/tag/javascript".to_owned())
    )?;
    // A merge with no published post moves links but writes no row and keeps the version.
    let lone = tag(db, "lone").await?;
    let mut pf = post(mai, "en", "pf", PostStatus::Draft);
    pf.tag_ids = vec![lone];
    let pf = save(db, pf).await?;
    let ver = version(db).await?;
    ok("merge draft-only", db.merge_tags(lone, keep, 6).await)?;
    eq!("no bump", version(db).await?, ver)?;
    eq!("moved", tags(pf).await?, vec![keep])?;
    eq!("no new rows", lines(db).await?.len(), 2)
}

/// Posts of the source join the end of the target in their reading order.
pub async fn series_merge_appends_in_order<S: Store>(db: &S) -> Check {
    let u = user(db, "mai").await?;
    let (src, into) = (series(db, "basics").await?, series(db, "guide").await?);
    let mut ids = Vec::new();
    for (slug, sid, pos, status) in [
        ("g1", into, Some(1), PostStatus::Published),
        ("g2", into, Some(4), PostStatus::Draft),
        ("s-late", src, Some(2), PostStatus::Published),
        ("s-early", src, Some(1), PostStatus::Published),
        ("s-none", src, None, PostStatus::Draft),
    ] {
        let mut p = post(u, "en", slug, status);
        p.series_id = Some(sid);
        p.series_position = pos;
        ids.push(save(db, p).await?);
    }
    let mut vi = post(u, "vi", "s-vi", PostStatus::Published);
    vi.series_id = Some(src);
    vi.series_position = Some(3);
    ids.push(save(db, vi).await?);
    let before: Vec<i64> = {
        let mut v = Vec::new();
        for id in &ids {
            v.push(post_version(db, *id).await?);
        }
        v
    };
    on_into("into itself", db.merge_series(src, src, 5).await)?;
    on_into(
        "into unknown",
        db.merge_series(src, SeriesId(into.0 + 100), 5).await,
    )?;
    fails(
        "unknown source",
        db.merge_series(SeriesId(into.0 + 100), into, 5).await,
        ErrorCode::NotFound,
    )?;
    let v = version(db).await?;
    ok("merge_series", db.merge_series(src, into, 5).await)?;
    that("content version bumped", version(db).await? > v)?;
    fails("source gone", db.get_series(src).await, ErrorCode::NotFound)?;
    let mut got = Vec::new();
    for id in &ids {
        let p = ok("get_post", db.get_post(*id).await)?;
        got.push((p.slug, p.series_id, p.series_position, p.version));
    }
    let want: Vec<_> = [
        ("g1", Some(1), 0),
        ("g2", Some(4), 0),
        ("s-late", Some(7), 1),
        ("s-early", Some(6), 1),
        ("s-none", Some(5), 1),
        ("s-vi", Some(8), 1),
    ]
    .iter()
    .zip(&before)
    .map(|((slug, pos, bump), v)| ((*slug).to_owned(), Some(into), *pos, v + bump))
    .collect();
    eq!(
        "after the target's last position (4), empty first, then by position",
        got,
        want
    )?;
    eq!(
        "rows per language with published posts",
        lines(db).await?,
        strs(&[
            "/en/series/basics -> /en/series/guide",
            "/vi/series/basics -> /vi/series/guide",
        ])
    )?;
    eq!(
        "the root URL reaches the target",
        hit(db, "/series/basics").await?,
        Some("/en/series/guide".to_owned())
    )
}

/// A new slug keeps the old pages working, like an author's.
pub async fn taxon_slug_change_redirects<S: Store>(db: &S) -> Check {
    let mai = user(db, "mai").await?;
    let t = tag(db, "rust").await?;
    let s = series(db, "guide").await?;
    let draft_tag = tag(db, "draft").await?;
    for (lang, slug) in [("en", "a"), ("vi", "b")] {
        let mut p = post(mai, lang, slug, PostStatus::Published);
        p.tag_ids = vec![t];
        p.series_id = Some(s);
        save(db, p).await?;
    }
    let mut dr = post(mai, "en", "c", PostStatus::Draft);
    dr.tag_ids = vec![draft_tag];
    save(db, dr).await?;
    let rename = |slug: &str| Tag {
        id: t,
        slug: slug.to_owned(),
        name: "Rust".to_owned(),
        section_order: None,
    };
    ok("same slug", db.update_tag(&rename("rust"), 5).await)?;
    eq!("no rows for an unchanged slug", lines(db).await?.len(), 0)?;
    ok("rename", db.update_tag(&rename("rust-lang"), 6).await)?;
    ok("rename again", db.update_tag(&rename("rs"), 7).await)?;
    let s_new = Series {
        id: s,
        slug: "handbook".to_owned(),
        title: "Guide".to_owned(),
        description: String::new(),
    };
    ok("series rename", db.update_series(&s_new, 8).await)?;
    ok(
        "draft-only tag",
        db.update_tag(
            &Tag {
                id: draft_tag,
                slug: "drafty".to_owned(),
                name: "dr".to_owned(),
                section_order: None,
            },
            9,
        )
        .await,
    )?;
    eq!(
        "rows per language with published posts, chains collapsed, none for a draft-only tag",
        lines(db).await?,
        strs(&[
            "/en/series/guide -> /en/series/handbook",
            "/en/tag/rust -> /en/tag/rs",
            "/en/tag/rust-lang -> /en/tag/rs",
            "/vi/series/guide -> /vi/series/handbook",
            "/vi/tag/rust -> /vi/tag/rs",
            "/vi/tag/rust-lang -> /vi/tag/rs",
        ])
    )?;
    eq!(
        "root URLs reach the new pages",
        (
            hit(db, "/tag/rust").await?,
            hit(db, "/en/tag/rust-lang").await?,
            hit(db, "/series/guide").await?,
        ),
        (
            Some("/en/tag/rs".to_owned()),
            Some("/en/tag/rs".to_owned()),
            Some("/en/series/handbook".to_owned()),
        )
    )?;
    ok("back", db.update_tag(&rename("rust"), 10).await)?;
    that(
        "going back to an old slug drops its rows (no loops)",
        !lines(db)
            .await?
            .iter()
            .any(|l| l.starts_with("/en/tag/rust ") || l.starts_with("/vi/tag/rust ")),
    )?;
    Ok(())
}

/// A refused rename (taken slug, unknown tag) writes no redirect.
pub async fn taxon_rename_refusals_write_nothing<S: Store>(db: &S) -> Check {
    let mai = user(db, "mai").await?;
    let t = tag(db, "rust").await?;
    let mut p = post(mai, "en", "a", PostStatus::Published);
    p.tag_ids = vec![t];
    save(db, p).await?;
    let rename = |slug: &str| Tag {
        id: t,
        slug: slug.to_owned(),
        name: "Rust".to_owned(),
        section_order: None,
    };
    let taken = tag(db, "taken").await?;
    let count = lines(db).await?.len();
    fails(
        "a taken slug",
        db.update_tag(
            &Tag {
                id: taken,
                slug: "rust".to_owned(),
                name: "x".to_owned(),
                section_order: None,
            },
            11,
        )
        .await,
        ErrorCode::Conflict,
    )?;
    fails(
        "a renamed tag's slug taken: nothing written",
        db.update_tag(&rename("taken"), 12).await,
        ErrorCode::Conflict,
    )?;
    eq!(
        "no rows from a refused rename",
        lines(db).await?.len(),
        count
    )?;
    fails(
        "unknown tag",
        db.update_tag(
            &Tag {
                id: TagId(taken.0 + 100),
                slug: "q".to_owned(),
                name: "q".to_owned(),
                section_order: None,
            },
            13,
        )
        .await,
        ErrorCode::NotFound,
    )
}

/// A rename that read a slug another rename has since replaced retries on a fresh read, so
/// both old slugs reach the new one.
pub async fn taxon_rename_with_a_stale_slug_retries<S: Store>(db: &S) -> Check {
    let u = user(db, "mai").await?;
    let t = tag(db, "a").await?;
    let s = series(db, "a").await?;
    let mut p = post(u, "en", "p", PostStatus::Published);
    p.tag_ids = vec![t];
    p.series_id = Some(s);
    save(db, p).await?;
    let tg = |slug: &str| Tag {
        id: t,
        slug: slug.to_owned(),
        name: "T".to_owned(),
        section_order: None,
    };
    let sr = |slug: &str| Series {
        id: s,
        slug: slug.to_owned(),
        title: "S".to_owned(),
        description: String::new(),
    };
    ok("tag a -> b", db.update_tag(&tg("b"), 5).await)?;
    ok("series a -> b", db.update_series(&sr("b"), 5).await)?;
    eq!(
        "tag: the guard fired once, then the read was fresh",
        ok("a -> c, stale", db.update_tag_stale(&tg("c"), 6, "a").await)?,
        2
    )?;
    eq!(
        "series: the same",
        ok(
            "a -> c, stale",
            db.update_series_stale(&sr("c"), 6, "a").await
        )?,
        2
    )?;
    eq!(
        "both old slugs reach c",
        lines(db).await?,
        strs(&[
            "/en/series/a -> /en/series/c",
            "/en/series/b -> /en/series/c",
            "/en/tag/a -> /en/tag/c",
            "/en/tag/b -> /en/tag/c",
        ])
    )?;
    eq!(
        "a fresh read costs one attempt",
        ok("c -> d", db.update_tag_stale(&tg("d"), 7, "c").await)?,
        1
    )
}

/// Redirect pages: keyset by `from_path`, every row once, `more` only before the last page.
pub async fn redirects_page_keyset<S: Store>(db: &S) -> Check {
    let paths = ["/a", "/b", "/c", "/d", "/e"];
    for (i, p) in paths.iter().enumerate() {
        ok(
            "put_redirect",
            db.put_redirect(p, &format!("/to{i}"), T0).await,
        )?;
    }
    let mut seen = Vec::new();
    let mut after: Option<String> = None;
    let mut mores = Vec::new();
    loop {
        let (rows, more) = ok(
            "redirects_page",
            db.redirects_page(after.as_deref(), 2).await,
        )?;
        mores.push(more);
        seen.extend(rows.iter().map(|r| r.from_path.clone()));
        if !more {
            break;
        }
        after = rows.last().map(|r| r.from_path.clone());
        if mores.len() > 5 {
            return Err("redirects_page never ended".to_owned());
        }
    }
    eq!("every row once, in order", seen, strs(&paths))?;
    eq!("more until the last page", mores, vec![true, true, false])?;
    let (rows, more) = ok("exact", db.redirects_page(Some("/c"), 2).await)?;
    eq!(
        "strictly after the cursor",
        (
            rows.iter()
                .map(|r| r.from_path.as_str())
                .collect::<Vec<_>>(),
            more
        ),
        (vec!["/d", "/e"], false)
    )?;
    let (rows, more) = ok("past the end", db.redirects_page(Some("/z"), 2).await)?;
    eq!("empty past the end", (rows.len(), more), (0, false))
}

/// An edit whose new `from` is the same row in another spelling (a trailing slash, an
/// encoding) keeps exactly that one row, pointing at the new target.
pub async fn redirect_replace_same_row<S: Store>(db: &S) -> Check {
    ok("put", db.put_redirect("/old", "/new", T0).await)?;
    ok(
        "edit",
        db.replace_redirect("/old", "/old/", "/newer", T0 + 1).await,
    )?;
    eq!(
        "slash: one row",
        lines(db).await?,
        strs(&["/old -> /newer"])
    )?;
    ok("put", db.put_redirect("/caf\u{e9}", "/x", T0).await)?;
    ok(
        "edit",
        db.replace_redirect("/caf%C3%A9", "/caf\u{e9}", "/y", T0 + 1)
            .await,
    )?;
    ok(
        "edit back",
        db.replace_redirect("/caf\u{e9}", "/caf%c3%a9/", "/z", T0 + 2)
            .await,
    )?;
    ok(
        "edit",
        db.replace_redirect("/old", "/en/old", "/w", T0 + 3).await,
    )?;
    eq!(
        "encoding and language prefix: one row each",
        lines(db).await?,
        strs(&["/caf%C3%A9 -> /z", "/en/old -> /w"])
    )?;
    eq!(
        "the reader follows",
        hit(db, "/old").await?,
        Some("/w".to_owned())
    )
}

/// An edit to another row moves it in one write (the version moves); a refused edit writes
/// nothing; a `replaces` without a row only writes the new one.
pub async fn redirect_replace_moves<S: Store>(db: &S) -> Check {
    ok("put", db.put_redirect("/a", "/t", T0).await)?;
    let v = version(db).await?;
    ok("edit", db.replace_redirect("/a", "/b", "/t", T0 + 1).await)?;
    eq!("moved", lines(db).await?, strs(&["/b -> /t"]))?;
    // Moved, however many statements D1's triggers counted (migration 0039).
    that("one write moves the version", version(db).await? > v)?;
    let u = user(db, "mai").await?;
    save(db, post(u, "en", "live", PostStatus::Published)).await?;
    let v = version(db).await?;
    fails(
        "edit onto a live post",
        db.replace_redirect("/b", "/live", "/t", T0 + 2).await,
        ErrorCode::RedirectFromLive,
    )?;
    eq!(
        "a refused edit keeps the row",
        lines(db).await?,
        strs(&["/b -> /t"])
    )?;
    eq!("and writes nothing", version(db).await?, v)?;
    ok(
        "stale",
        db.replace_redirect("/gone", "/c", "/t2", T0 + 3).await,
    )?;
    eq!(
        "a stale replaces still writes",
        lines(db).await?,
        strs(&["/b -> /t", "/c -> /t2"])
    )
}

/// Reversing a row: the loop walk that ignores the replaced row (either spelling) finds
/// nothing, and the edit leaves only the reversed row. Without ignoring it, the walk from the
/// new target comes back to the new `from`: still a loop.
pub async fn redirect_reversal<S: Store>(db: &S) -> Check {
    ok("put", db.put_redirect("/a", "/b", T0).await)?;
    let walk = |ignore: &'static str| async move {
        Ok::<_, String>(
            ok(
                "except",
                db.find_redirect_hit_except("/a", "en", ignore).await,
            )?
            .map(|h| h.to),
        )
    };
    eq!(
        "without replaces: a loop",
        hit(db, "/a").await?,
        Some("/b".to_owned())
    )?;
    eq!("ignoring the row", walk("/a").await?, None)?;
    eq!("ignoring its other spelling", walk("/en/a/").await?, None)?;
    eq!(
        "ignoring another row",
        walk("/z").await?,
        Some("/b".to_owned())
    )?;
    ok(
        "reverse",
        db.replace_redirect("/a", "/b", "/a", T0 + 1).await,
    )?;
    eq!("reversed", lines(db).await?, strs(&["/b -> /a"]))?;
    eq!(
        "the reader follows",
        hit(db, "/b").await?,
        Some("/a".to_owned())
    )
}
