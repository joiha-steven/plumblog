//! The per-language tag and series counts of `/tag` and `/series`, and the footer flags, after
//! every kind of write (issue #207). D1 keeps them in counter tables updated by triggers; the
//! memory store recounts. Either way each answer must equal a recount from the tag's (series')
//! own `by_lang` listing in that language, which never reads a counter: listed when a post written
//! in the language has it (its page is no 404), with the number of such posts (the strict
//! listings of decision 2026-12-05-by-lang-strict have no fallback rows).

use plumblog_model::{PostId, SeriesId, TagId, UserId};

use super::kit::{Check, Got, T0, eq, ok, post, save, that, update, user};
use crate::{NewSeries, PostKind, PostStatus, ReaderFilter, SavePost, Store};

const LANGS: [&str; 2] = ["vi", "en"];

/// `lang slug count` of every tag (`t`) and series (`s`) with a listed post, as the index
/// pages answer them.
async fn shown<S: Store>(db: &S) -> Got<Vec<String>> {
    let mut out = Vec::new();
    for lang in LANGS {
        for c in ok("tag counts", db.reader_tag_counts(lang, 500).await)? {
            out.push(format!("{lang} t {} {} {}", c.slug, c.name, c.count));
        }
        for c in ok("series counts", db.reader_series_counts(lang, 500).await)? {
            out.push(format!("{lang} s {} {} {}", c.slug, c.name, c.count));
        }
    }
    out.sort();
    Ok(out)
}

/// The same, recounted from each tag's and series' strict listing: shown when it has a post,
/// with its total.
async fn recount<S: Store>(db: &S) -> Got<Vec<String>> {
    let mut out = Vec::new();
    for lang in LANGS {
        for t in ok("list tags", db.list_tags().await)? {
            let f = ReaderFilter::NativeTag(t.id, lang);
            let page = ok("tag listing", db.reader_posts(f, 0, 1).await)?;
            if page.total > 0 {
                out.push(format!("{lang} t {} {} {}", t.slug, t.name, page.total));
            }
        }
        for s in ok("list series", db.list_series().await)? {
            let f = ReaderFilter::NativeSeries(s.id, lang);
            let page = ok("series listing", db.reader_posts(f, 0, 1).await)?;
            if page.total > 0 {
                out.push(format!("{lang} s {} {} {}", s.slug, s.title, page.total));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// After `step`: the index pages equal the recount and `want` (so a recount that is itself
/// wrong cannot pass), and the footer flags say whether each language has any.
async fn agree<S: Store>(db: &S, step: &str, want: &[&str]) -> Check {
    let got = shown(db).await?;
    eq!(
        &format!("{step}: counts equal a recount"),
        got.clone(),
        recount(db).await?
    )?;
    eq!(
        &format!("{step}: counts"),
        got.clone(),
        want.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>()
    )?;
    let langs = LANGS.map(str::to_owned);
    let flags = ok("presence", db.reader_index_presence(&langs).await)?
        .into_iter()
        .map(|p| (p.lang, p.tags, p.series))
        .collect::<Vec<_>>();
    let has = |lang: &str, kind: &str| {
        got.iter()
            .any(|l| l.starts_with(&format!("{lang} {kind} ")))
    };
    eq!(
        &format!("{step}: footer flags"),
        flags,
        LANGS
            .iter()
            .map(|l| ((*l).to_owned(), has(l, "t"), has(l, "s")))
            .collect::<Vec<_>>()
    )
}

struct Site {
    author: UserId,
    tag_a: TagId,
    tag_b: TagId,
    tag_c: TagId,
    series_s: SeriesId,
    series_r: SeriesId,
}

async fn site<S: Store>(db: &S) -> Got<Site> {
    super::kit::site_languages(db).await?;
    let author = user(db, "alice").await?;
    let tag = |slug: &'static str, name: &'static str| async move {
        ok(&format!("tag {slug}"), db.ensure_tag(slug, name).await)
    };
    let series = |slug: &'static str| async move {
        let new = NewSeries {
            slug: slug.into(),
            title: slug.to_uppercase(),
            description: String::new(),
        };
        ok(&format!("series {slug}"), db.create_series(new).await)
    };
    Ok(Site {
        author,
        tag_a: tag("a", "A").await?,
        tag_b: tag("b", "B").await?,
        tag_c: tag("c", "C").await?,
        series_s: series("s").await?,
        series_r: series("r").await?,
    })
}

fn draft(x: &Site, lang: &str, slug: &str, tags: Vec<TagId>, series: Option<SeriesId>) -> SavePost {
    let mut p = post(x.author, lang, slug, PostStatus::Draft);
    p.tag_ids = tags;
    p.series_id = series;
    p
}

/// `p` changed by `change`, saved over post `id` from its current version.
async fn edit<S: Store>(
    db: &S,
    id: PostId,
    mut p: SavePost,
    change: impl FnOnce(&mut SavePost),
) -> Got<SavePost> {
    change(&mut p);
    let p = update(db, id, p).await?;
    save(db, p.clone()).await?;
    Ok(p)
}

/// `p` with a new status (a date for scheduled and published), saved over post `id`.
async fn resave<S: Store>(
    db: &S,
    id: PostId,
    p: SavePost,
    status: PostStatus,
    at: Option<i64>,
) -> Got<SavePost> {
    edit(db, id, p, |p| {
        p.status = status;
        p.published_at = at;
    })
    .await
}

/// A published post in `vi` with tags a, b and series s.
async fn published_one<S: Store>(db: &S, x: &Site) -> Got<(PostId, SavePost)> {
    let mut one = draft(x, "vi", "one", vec![x.tag_a, x.tag_b], Some(x.series_s));
    one.status = PostStatus::Published;
    one.published_at = Some(T0);
    Ok((save(db, one.clone()).await?, one))
}

/// Status changes: create, publish, schedule and go live, unpublish, back to scheduled,
/// trash, restore, delete.
pub async fn reader_counts_follow_post_status<S: Store>(db: &S) -> Check {
    let x = site(db).await?;
    agree(db, "empty", &[]).await?;
    published_one(db, &x).await?;
    let one = ["vi s s S 1", "vi t a A 1", "vi t b B 1"];
    agree(db, "create published", &one).await?;

    // A draft counts nothing until published.
    let two = draft(&x, "vi", "two", vec![x.tag_a], Some(x.series_s));
    let two_id = save(db, two.clone()).await?;
    agree(db, "create draft", &one).await?;
    resave(db, two_id, two, PostStatus::Published, Some(T0)).await?;
    let both = ["vi s s S 2", "vi t a A 2", "vi t b B 1"];
    agree(db, "publish draft", &both).await?;

    // Scheduled, then live through the publishing run.
    let three = draft(&x, "en", "three", vec![x.tag_c], Some(x.series_r));
    let id = save(db, three.clone()).await?;
    let three = resave(db, id, three, PostStatus::Scheduled, Some(T0 + 10)).await?;
    agree(db, "scheduled", &both).await?;
    let due = ok("publish_due", db.publish_due(T0 + 10, 10).await)?;
    eq!("publish_due", due, vec![id])?;
    let live = [
        "en s r R 1",
        "en t c C 1",
        "vi s s S 2",
        "vi t a A 2",
        "vi t b B 1",
    ];
    agree(db, "scheduled goes live", &live).await?;

    // Unpublished to draft, and published back to scheduled.
    let three = resave(db, id, three, PostStatus::Draft, None).await?;
    agree(db, "unpublish", &both).await?;
    let three = resave(db, id, three, PostStatus::Published, Some(T0)).await?;
    agree(db, "republish", &live).await?;
    let three = resave(db, id, three, PostStatus::Scheduled, Some(T0 + 99)).await?;
    agree(db, "published to scheduled", &both).await?;
    resave(db, id, three, PostStatus::Published, Some(T0)).await?;
    agree(db, "published again", &live).await?;

    // Trash, restore, trash and delete.
    ok("trash", db.trash_post(id, T0 + 1).await)?;
    agree(db, "trash", &both).await?;
    ok("restore", db.restore_post(id, T0 + 2).await)?;
    agree(db, "restore", &live).await?;
    ok("trash", db.trash_post(id, T0 + 3).await)?;
    ok("delete", db.delete_post(id).await)?;
    agree(db, "delete", &both).await
}

/// Edits of a published post: retag (add, remove, replace), a save that changes nothing
/// counted, language, series (moved, removed) and kind.
pub async fn reader_counts_follow_post_edits<S: Store>(db: &S) -> Check {
    let x = site(db).await?;
    let (id, one) = published_one(db, &x).await?;
    let all = vec![x.tag_a, x.tag_b, x.tag_c];
    let one = edit(db, id, one, |p| p.tag_ids = all).await?;
    let added = ["vi s s S 1", "vi t a A 1", "vi t b B 1", "vi t c C 1"];
    agree(db, "add a tag", &added).await?;
    let one = edit(db, id, one, |p| p.tag_ids = vec![x.tag_a]).await?;
    agree(db, "remove tags", &["vi s s S 1", "vi t a A 1"]).await?;
    let one = edit(db, id, one, |p| p.tag_ids = vec![x.tag_b, x.tag_c]).await?;
    let replaced = ["vi s s S 1", "vi t b B 1", "vi t c C 1"];
    agree(db, "replace tags", &replaced).await?;
    let one = edit(db, id, one, |p| p.title = "Retitled".into()).await?;
    agree(db, "save without counted change", &replaced).await?;

    let one = edit(db, id, one, |p| p.lang = "en".into()).await?;
    agree(
        db,
        "change language",
        &["en s s S 1", "en t b B 1", "en t c C 1"],
    )
    .await?;
    let one = edit(db, id, one, |p| p.series_id = Some(x.series_r)).await?;
    let moved = ["en s r R 1", "en t b B 1", "en t c C 1"];
    agree(db, "change series", &moved).await?;
    let one = edit(db, id, one, |p| p.series_id = None).await?;
    agree(db, "leave series", &["en t b B 1", "en t c C 1"]).await?;
    let one = edit(db, id, one, |p| p.series_id = Some(x.series_r)).await?;
    let one = edit(db, id, one, |p| p.kind = PostKind::Page).await?;
    agree(db, "post becomes a page", &[]).await?;
    edit(db, id, one, |p| p.kind = PostKind::Post).await?;
    agree(db, "page becomes a post", &moved).await
}

/// Tag and series edits: a rename changes the name shown, not the counts; a delete takes the
/// tag (series) off every post and out of the counts.
pub async fn reader_counts_follow_taxonomy_writes<S: Store>(db: &S) -> Check {
    let x = site(db).await?;
    for (i, lang) in ["vi", "vi", "en"].into_iter().enumerate() {
        let mut p = draft(
            &x,
            lang,
            &format!("p{i}"),
            vec![x.tag_a, x.tag_b],
            Some(x.series_s),
        );
        p.status = PostStatus::Published;
        p.published_at = Some(T0);
        save(db, p).await?;
    }
    let start = [
        "en s s S 1",
        "en t a A 1",
        "en t b B 1",
        "vi s s S 2",
        "vi t a A 2",
        "vi t b B 2",
    ];
    // Each post is its own group, and the index counts the posts written in each language:
    // two vi posts and one en post.
    agree(db, "start", &start).await?;
    let mut a = ok("get tag", db.get_tag(x.tag_a).await)?;
    a.name = "Alpha".into();
    a.slug = "alpha".into();
    ok("rename tag", db.update_tag(&a, T0).await)?;
    let mut s = ok("get series", db.get_series(x.series_s).await)?;
    s.title = "Sigma".into();
    ok("rename series", db.update_series(&s, T0).await)?;
    let renamed = [
        "en s s Sigma 1",
        "en t alpha Alpha 1",
        "en t b B 1",
        "vi s s Sigma 2",
        "vi t alpha Alpha 2",
        "vi t b B 2",
    ];
    agree(db, "rename", &renamed).await?;
    ok("delete tag", db.delete_tag(x.tag_a).await)?;
    agree(
        db,
        "delete tag",
        &[
            "en s s Sigma 1",
            "en t b B 1",
            "vi s s Sigma 2",
            "vi t b B 2",
        ],
    )
    .await?;
    ok("delete series", db.delete_series(x.series_s).await)?;
    agree(db, "delete series", &["en t b B 1", "vi t b B 2"]).await?;
    // A new tag of the same slug starts from nothing.
    ok("tag a again", db.ensure_tag("a", "A").await)?;
    agree(db, "recreated tag", &["en t b B 1", "vi t b B 2"]).await
}

/// The footer flags are exact: a tag or series on one old post behind many newer posts
/// without one still shows (they used to look at the 50 newest posts only).
pub async fn reader_presence_is_exact<S: Store>(db: &S) -> Check {
    let x = site(db).await?;
    let mut old = draft(&x, "vi", "old", vec![x.tag_a], Some(x.series_s));
    old.status = PostStatus::Published;
    old.published_at = Some(1);
    save(db, old).await?;
    for i in 0..60_i64 {
        let mut p = post(x.author, "vi", &format!("n{i}"), PostStatus::Published);
        p.published_at = Some(100 + i);
        save(db, p).await?;
    }
    let mut en = post(x.author, "en", "en-untagged", PostStatus::Published);
    en.published_at = Some(5);
    save(db, en).await?;
    let langs = LANGS.map(str::to_owned);
    let flags = |v: Vec<crate::ReaderIndexPresence>| {
        v.into_iter()
            .map(|p| (p.lang, p.tags, p.series))
            .collect::<Vec<_>>()
    };
    eq!(
        "the old post's tag and series show; the other language has neither",
        flags(ok("presence", db.reader_index_presence(&langs).await)?),
        vec![
            ("vi".to_owned(), true, true),
            ("en".to_owned(), false, false)
        ]
    )?;
    let (_, vi) = ok("settings", db.reader_settings(Some("vi")).await)?;
    eq!(
        "the settings read agrees",
        (vi.tags, vi.series),
        (true, true)
    )?;
    agree(db, "presence", &["vi s s S 1", "vi t a A 1"]).await
}

/// A fixed linear congruential generator: the same sequence on every store and every run.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap_or(0) % n
    }
}

/// The index pages equal the recount after `step`; `(listed, fallbacks)`: whether a vi tag
/// page of `tags` lists posts of its own, and whether one lists fallbacks beside them (never
/// while `by_lang` since migration 0028).
async fn agrees_with_listings<S: Store>(db: &S, step: &str, tags: [TagId; 3]) -> Got<(bool, bool)> {
    let got = shown(db).await?;
    eq!(
        &format!("{step}: counts equal the listings"),
        got,
        recount(db).await?
    )?;
    let (mut listed, mut fallbacks) = (false, false);
    for t in tags {
        let page = ok(
            "tag listing",
            db.reader_posts(ReaderFilter::Tag(t, "vi"), 0, 1).await,
        )?;
        listed |= page.in_lang > 0;
        fallbacks |= page.total > page.in_lang;
    }
    Ok((listed, fallbacks))
}

/// After each write of a fixed-seed random sequence (posts in three site languages, some in
/// one translation group, published, unpublished, trashed, deleted, retagged, moved between
/// series and languages): for every tag, series and language, the index lists exactly the
/// taxa with a post written in that language, each with its listing's own total.
pub async fn reader_counts_follow_random_writes<S: Store>(db: &S) -> Check {
    let x = site(db).await?;
    let tags = [x.tag_a, x.tag_b, x.tag_c];
    let series = [None, Some(x.series_s), Some(x.series_r)];
    let langs = ["vi", "en", "fr"];
    let mut rng = Lcg(0x5eed);
    let mut next = |n: usize| rng.next(n);
    // (id, last saved input, group, live: not trashed or deleted).
    let mut posts: Vec<(PostId, SavePost, PostId, bool)> = Vec::new();
    let (mut listed, mut fallbacks) = (false, false);
    for step in 0..40 {
        let what = if posts.is_empty() { 0 } else { next(6) };
        let pick = if posts.is_empty() {
            0
        } else {
            next(posts.len())
        };
        let label = match what {
            // A new post, half of them a translation of an existing group.
            0 | 1 => {
                let lang = langs[next(langs.len())];
                let group = (what == 1 && !posts.is_empty())
                    .then(|| posts[pick].2)
                    .filter(|g| {
                        !posts
                            .iter()
                            .any(|(_, p, pg, live)| *live && pg == g && p.lang == lang)
                    });
                let mut p = draft(&x, lang, &format!("r{step}"), Vec::new(), series[next(3)]);
                p.tag_ids = tags.iter().copied().filter(|_| next(2) == 0).collect();
                p.translation_group = group;
                if next(3) > 0 {
                    p.status = PostStatus::Published;
                    p.published_at = Some(T0 + i64::from(step));
                }
                let id = save(db, p.clone()).await?;
                posts.push((id, p, group.unwrap_or(id), true));
                format!("create {lang} in group {group:?}")
            }
            _ if !posts[pick].3 => "skip a gone post".to_owned(),
            2 => {
                let (id, p, ..) = posts[pick].clone();
                let keep: Vec<TagId> = tags.iter().copied().filter(|_| next(2) == 0).collect();
                posts[pick].1 = edit(db, id, p, |p| p.tag_ids = keep).await?;
                "retag".to_owned()
            }
            3 => {
                let (id, p, ..) = posts[pick].clone();
                let (status, at) = if p.status == PostStatus::Published {
                    (PostStatus::Draft, None)
                } else {
                    (PostStatus::Published, Some(T0 + i64::from(step)))
                };
                posts[pick].1 = resave(db, id, p, status, at).await?;
                format!("to {status:?}")
            }
            4 => {
                let (id, p, group, _) = posts[pick].clone();
                let lang = langs[next(langs.len())];
                let taken = posts
                    .iter()
                    .any(|(o, q, g, live)| *live && *o != id && *g == group && q.lang == lang);
                let series_id = series[next(3)];
                posts[pick].1 = edit(db, id, p, |p| {
                    if !taken {
                        lang.clone_into(&mut p.lang);
                    }
                    p.series_id = series_id;
                })
                .await?;
                "language or series".to_owned()
            }
            _ => {
                let id = posts[pick].0;
                ok("trash", db.trash_post(id, T0 + i64::from(step)).await)?;
                if next(2) == 0 {
                    ok("delete", db.delete_post(id).await)?;
                }
                posts[pick].3 = false;
                "trash or delete".to_owned()
            }
        };
        let (l, f) = agrees_with_listings(db, &format!("step {step} ({label})"), tags).await?;
        listed |= l;
        fallbacks |= f;
    }
    // The sequence must reach a shown tag; before 0028 it also reached one listing fallbacks
    // beside its own posts (the case the native counts were about), which by_lang no longer
    // keeps at all.
    that("a vi tag page listed posts of its own", listed)?;
    that("no tag page listed a fallback while by_lang", !fallbacks)
}
