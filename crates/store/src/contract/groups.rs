//! Reader lists by translation group: in a language, each group once, by its post in that
//! language, else by its original (smallest published id), which keeps its own language. Read
//! as a site in one language does (multilang off, that language the main one; `one_language`):
//! while `by_lang` D1 keeps no fallback row (migration 0028). The
//! filters (tag, series, author, search words) and the order are the representative's; feeds
//! (`ReaderFilter::Lang`) stay one language.

use plumblog_model::{PostId, SeriesId, TagId, UserId};

use super::kit::{Check, Got, T0, eq, fails, ok, post, save, update, user};
use crate::{PostKind, PostStatus, ReaderFilter, SavePost, Store};
use plumblog_model::ErrorCode;

/// `(total, ids)` of a listing page.
async fn ids<S: Store>(
    db: &S,
    f: ReaderFilter<'_>,
    offset: u32,
    limit: u32,
) -> Got<(u64, Vec<PostId>)> {
    let p = ok(
        &format!("reader_posts {f:?} offset {offset} limit {limit}"),
        db.reader_posts(f, offset, limit).await,
    )?;
    Ok((p.total, p.rows.iter().map(|r| r.post.id).collect()))
}

async fn found<S: Store>(db: &S, lang: &str, q: &str) -> Got<Vec<PostId>> {
    Ok(ok(
        &format!("search {lang} {q:?}"),
        db.search(lang, q, 100).await,
    )?
    .iter()
    .map(|p| p.id)
    .collect())
}

/// Groups, in creation order:
/// - G1 `v1`: vi only.
/// - G2 `e2`: en only, by bob.
/// - G3 `v3` then `e3` (pinned): vi first; `v3` has no tag and not the search word.
/// - G4 `v4` (draft, the first post of the group), then `e4`, then `f4`: no published vi, so
///   the next-earliest published, `e4`, stands for it in vi.
/// - A standalone en page `pg` (search only; listings never show pages).
pub async fn reader_lists_each_translation_group_once<S: Store>(db: &S) -> Check {
    super::kit::site_languages(db).await?;
    let alice = user(db, "alice").await?;
    let bob = user(db, "bob").await?;
    let tag = ok("ensure_tag", db.ensure_tag("t", "T").await)?;
    let series = ok(
        "create_series",
        db.create_series(crate::NewSeries {
            slug: "s".into(),
            title: "S".into(),
            description: String::new(),
        })
        .await,
    )?;
    let mk = |u: UserId, lang: &str, slug: &str, when: i64, pos: i64, group: Option<PostId>| {
        let mut p: SavePost = post(u, lang, slug, PostStatus::Published);
        p.published_at = Some(when);
        p.translation_group = group;
        p.tag_ids = vec![tag];
        p.series_id = Some(series);
        p.series_position = Some(pos);
        p.search_text = "kiwi".into();
        p
    };
    let v1 = save(db, mk(alice, "vi", "v1", 100, 1, None)).await?;
    let e2 = save(db, mk(bob, "en", "e2", 200, 2, None)).await?;
    let mut p = mk(alice, "vi", "v3", 300, 3, None);
    p.tag_ids = Vec::new();
    p.search_text = "plum".into();
    let v3 = save(db, p).await?;
    let mut p = mk(alice, "en", "e3", 350, 3, Some(v3));
    p.pinned = true;
    let e3 = save(db, p).await?;
    let mut p = mk(alice, "vi", "v4", 0, 0, None);
    p.status = PostStatus::Draft;
    p.published_at = None;
    let v4 = save(db, p).await?;
    let e4 = save(db, mk(alice, "en", "e4", 400, 4, Some(v4))).await?;
    let f4 = save(db, mk(alice, "fr", "f4", 450, 4, Some(v4))).await?;
    let mut p = mk(alice, "en", "pg", 500, 0, None);
    p.kind = PostKind::Page;
    let pg = save(db, p).await?;

    let g = Groups {
        v1,
        e2,
        v3,
        e3,
        e4,
        f4,
        pg,
        tag,
        series,
        alice,
        bob,
    };
    homes_and_feeds(db, &g).await?;
    taxa(db, &g).await?;
    super::kit::back_to_by_lang(db).await?;
    searches(db, &g).await
}

/// The rows [`reader_lists_each_translation_group_once`] saved.
#[derive(Clone, Copy)]
struct Groups {
    v1: PostId,
    e2: PostId,
    v3: PostId,
    e3: PostId,
    e4: PostId,
    f4: PostId,
    pg: PostId,
    tag: TagId,
    series: SeriesId,
    alice: UserId,
    bob: UserId,
}

async fn homes_and_feeds<S: Store>(db: &S, g: &Groups) -> Check {
    let Groups {
        v1,
        e2,
        v3,
        e3,
        e4,
        f4,
        ..
    } = *g;
    // Home: pinned of the representative only (e3 is pinned, v3 stands for G3 in vi).
    super::kit::one_language(db, "vi").await?;
    eq!(
        "Home vi",
        ids(db, ReaderFilter::Home("vi"), 0, 10).await?,
        (4, vec![e4, v3, e2, v1])
    )?;
    super::kit::one_language(db, "en").await?;
    eq!(
        "Home en: its pinned post first",
        ids(db, ReaderFilter::Home("en"), 0, 10).await?,
        (4, vec![e3, e4, e2, v1])
    )?;
    super::kit::one_language(db, "fr").await?;
    eq!(
        "Home fr: G3's original is v3 (first written)",
        ids(db, ReaderFilter::Home("fr"), 0, 10).await?,
        (4, vec![f4, v3, e2, v1])
    )?;
    super::kit::one_language(db, "vi").await?;
    eq!(
        "Home vi offset across fallback rows",
        ids(db, ReaderFilter::Home("vi"), 1, 2).await?,
        (4, vec![v3, e2])
    )?;
    eq!(
        "Home vi past the end: the count only",
        ids(db, ReaderFilter::Home("vi"), 4, 10).await?,
        (4, vec![])
    )?;

    // Feeds stay one language.
    eq!(
        "Lang vi",
        ids(db, ReaderFilter::Lang("vi"), 0, 10).await?,
        (2, vec![v3, v1])
    )?;
    eq!(
        "Lang en",
        ids(db, ReaderFilter::Lang("en"), 0, 10).await?,
        (3, vec![e4, e3, e2])
    )?;

    Ok(())
}

async fn taxa<S: Store>(db: &S, g: &Groups) -> Check {
    let Groups {
        v1,
        e2,
        v3,
        e3,
        e4,
        f4,
        tag,
        series,
        alice,
        bob,
        ..
    } = *g;
    // Tag: the representative must carry it (v3 does not, so G3 is not on the vi page).
    super::kit::one_language(db, "vi").await?;
    eq!(
        "Tag vi",
        ids(db, ReaderFilter::Tag(tag, "vi"), 0, 10).await?,
        (3, vec![e4, e2, v1])
    )?;
    super::kit::one_language(db, "en").await?;
    eq!(
        "Tag en: by date, pinned not first",
        ids(db, ReaderFilter::Tag(tag, "en"), 0, 10).await?,
        (4, vec![e4, e3, e2, v1])
    )?;
    super::kit::one_language(db, "fr").await?;
    eq!(
        "Tag fr",
        ids(db, ReaderFilter::Tag(tag, "fr"), 0, 10).await?,
        (3, vec![f4, e2, v1])
    )?;
    super::kit::one_language(db, "vi").await?;
    eq!(
        "Tag vi offset 1",
        ids(db, ReaderFilter::Tag(tag, "vi"), 1, 1).await?,
        (3, vec![e2])
    )?;

    // Series: reading order of the representatives.
    eq!(
        "Series vi",
        ids(db, ReaderFilter::Series(series, "vi"), 0, 10).await?,
        (4, vec![v1, e2, v3, e4])
    )?;
    super::kit::one_language(db, "fr").await?;
    eq!(
        "Series fr",
        ids(db, ReaderFilter::Series(series, "fr"), 0, 10).await?,
        (4, vec![v1, e2, v3, f4])
    )?;
    super::kit::one_language(db, "en").await?;
    eq!(
        "Series en offset 2",
        ids(db, ReaderFilter::Series(series, "en"), 2, 10).await?,
        (4, vec![e3, e4])
    )?;

    // Author: the representative's author.
    super::kit::one_language(db, "vi").await?;
    eq!(
        "Author alice vi",
        ids(db, ReaderFilter::Author(alice, "vi"), 0, 10).await?,
        (3, vec![e4, v3, v1])
    )?;
    super::kit::one_language(db, "en").await?;
    eq!(
        "Author alice en",
        ids(db, ReaderFilter::Author(alice, "en"), 1, 1).await?,
        (3, vec![e3])
    )?;
    super::kit::one_language(db, "vi").await?;
    eq!(
        "Author bob vi",
        ids(db, ReaderFilter::Author(bob, "vi"), 0, 10).await?,
        (1, vec![e2])
    )?;

    Ok(())
}

async fn searches<S: Store>(db: &S, g: &Groups) -> Check {
    let Groups {
        v1,
        e2,
        v3,
        e3,
        e4,
        pg,
        ..
    } = *g;
    // Search: posts and pages, the representative must match.
    eq!(
        "search vi: v3 stands for G3 and does not match",
        found(db, "vi", "kiwi").await?,
        vec![pg, e4, e2, v1]
    )?;
    eq!(
        "search en",
        found(db, "en", "kiwi").await?,
        vec![pg, e4, e3, e2, v1]
    )?;
    eq!(
        "search en for v3's word: G3 is e3 in en",
        found(db, "en", "plum").await?,
        vec![]
    )?;
    eq!(
        "search fr for v3's word: v3 is G3's original",
        found(db, "fr", "plum").await?,
        vec![v3]
    )?;

    // Each row keeps its own language, so a fallback links to its own URL.
    super::kit::one_language(db, "vi").await?;
    let page = ok(
        "reader_posts Home vi",
        db.reader_posts(ReaderFilter::Home("vi"), 0, 10).await,
    )?;
    eq!(
        "languages of the rows",
        page.rows
            .iter()
            .map(|r| r.post.lang.as_str())
            .collect::<Vec<_>>(),
        vec!["en", "vi", "en", "vi"]
    )
}

/// The kind group: published en, draft vi, scheduled fr and trashed de, in that order.
async fn kind_group<S: Store>(db: &S, alice: UserId) -> Got<[PostId; 4]> {
    let en = save(db, post(alice, "en", "trip", PostStatus::Published)).await?;
    let mut ids = [en; 4];
    for (i, (lang, slug, status)) in [
        ("vi", "chuyen", PostStatus::Draft),
        ("fr", "voyage", PostStatus::Scheduled),
        ("de", "reise", PostStatus::Published),
    ]
    .into_iter()
    .enumerate()
    {
        let mut p = post(alice, lang, slug, status);
        p.translation_group = Some(en);
        ids[i + 1] = save(db, p).await?;
    }
    ok("trash_post de", db.trash_post(ids[3], T0 + 1).await)?;
    Ok(ids)
}

/// Kind, status and version of each post.
async fn states<S: Store>(db: &S, ids: &[PostId]) -> Got<Vec<(PostKind, PostStatus, i64)>> {
    let mut out = Vec::new();
    for id in ids {
        let p = ok(&format!("get_post {}", id.0), db.get_post(*id).await)?;
        out.push((p.kind, p.status, p.version));
    }
    Ok(out)
}

/// A post's kind belongs to its whole translation group (#911): a save that changes it on one
/// version changes every other, whatever its status, bumps their versions and moves the content
/// version (the cache key). A group of one changes alone, and other groups never do.
pub async fn a_kind_change_takes_the_whole_group<S: Store>(db: &S) -> Check {
    super::kit::site_languages(db).await?;
    let alice = user(db, "alice").await?;
    let ids = kind_group(db, alice).await?;
    let alone = save(db, post(alice, "en", "alone", PostStatus::Published)).await?;
    let mut want = states(db, &ids).await?;
    let mut cached = super::kit::version(db).await?;
    for kind in [PostKind::Page, PostKind::Post] {
        let mut p = post(alice, "en", "trip", PostStatus::Published);
        p.kind = kind;
        save(db, update(db, ids[0], p).await?).await?;
        for w in &mut want {
            *w = (kind, w.1, w.2 + 1);
        }
        eq!("the group after the change", states(db, &ids).await?, want)?;
        cached += 1;
        super::kit::version_is(db, "a kind change", cached).await?;
        let (_, home) = self::ids(db, ReaderFilter::Home("en"), 0, 10).await?;
        eq!(
            "the home lists it only as a post",
            home.contains(&ids[0]),
            kind == PostKind::Post
        )?;
    }
    // Edited on its draft: readers see the published version move, so the cache key does too.
    for kind in [PostKind::Page, PostKind::Post] {
        let mut p = post(alice, "vi", "chuyen", PostStatus::Draft);
        p.kind = kind;
        save(db, update(db, ids[1], p).await?).await?;
        for w in &mut want {
            *w = (kind, w.1, w.2 + 1);
        }
        cached += 1;
        super::kit::version_is(db, "a kind change made on the draft", cached).await?;
    }
    let mut p = post(alice, "en", "alone", PostStatus::Published);
    p.kind = PostKind::Page;
    save(db, update(db, alone, p).await?).await?;
    eq!(
        "a post with no translations",
        states(db, &[alone]).await?,
        vec![(PostKind::Page, PostStatus::Published, 2)]
    )?;
    eq!("the other group", states(db, &ids).await?, want)
}

/// A refused kind change (a taken address, or a version its group's change made stale) leaves
/// every version of the group as it was (#911).
pub async fn a_refused_kind_change_changes_nothing<S: Store>(db: &S) -> Check {
    super::kit::site_languages(db).await?;
    let alice = user(db, "alice").await?;
    let ids = kind_group(db, alice).await?;
    save(db, post(alice, "en", "taken", PostStatus::Published)).await?;
    let mut stale = update(db, ids[1], post(alice, "vi", "chuyen", PostStatus::Draft)).await?;
    "From an old editor".clone_into(&mut stale.title);

    let before = states(db, &ids).await?;
    let cached = super::kit::version(db).await?;
    let mut p = post(alice, "en", "taken", PostStatus::Published);
    p.kind = PostKind::Page;
    let p = update(db, ids[0], p).await?;
    fails("a taken slug", db.save_post(p).await, ErrorCode::Conflict)?;
    eq!("after a taken slug", states(db, &ids).await?, before)?;
    super::kit::version_is(db, "a refused kind change", cached).await?;

    let mut p = post(alice, "en", "trip", PostStatus::Published);
    p.kind = PostKind::Page;
    save(db, update(db, ids[0], p).await?).await?;
    let before = states(db, &ids).await?;
    fails(
        "a sibling's save from before the change",
        db.save_post(stale).await,
        ErrorCode::Conflict,
    )?;
    eq!("after a stale save", states(db, &ids).await?, before)
}

/// A translation saved with a kind its group no longer has (the group changed after the caller
/// read it) is refused, so a racing create cannot leave a group half page, half post (#911).
pub async fn a_translation_with_a_stale_kind_is_refused<S: Store>(db: &S) -> Check {
    super::kit::site_languages(db).await?;
    let alice = user(db, "alice").await?;
    let en = save(db, post(alice, "en", "trip", PostStatus::Published)).await?;
    let mut page = post(alice, "en", "trip", PostStatus::Published);
    page.kind = PostKind::Page;
    save(db, update(db, en, page).await?).await?;
    let mut vi = post(alice, "vi", "chuyen", PostStatus::Draft);
    vi.translation_group = Some(en);
    fails(
        "a post-kind translation of a page group",
        db.save_post(vi).await,
        ErrorCode::Conflict,
    )
}
