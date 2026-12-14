//! Media, tags and series.

use plumblog_model::{ErrorCode, MediaId, PostId, SeriesId, TagId};

use super::kit::{
    Check, Got, T0, asc, eq, fails, media, ok, post, save, that, update, user, version, version_is,
};
use crate::{
    MAX_PAGE, MediaQuery, NewSeries, PostKind, PostOrder, PostQuery, PostStatus, Series, Store,
    Tag, TagCursor,
};

fn page(before: Option<(i64, MediaId)>, missing_alt_only: bool, limit: u32) -> MediaQuery {
    MediaQuery {
        before,
        missing_alt_only,
        unused_only: false,
        kinds: None,
        limit,
    }
}

/// `tags_page` by display name, `series_page` by slug (not insertion order): 101 rows over
/// two pages at the cap with the probe row intact, a cursor after a deleted row, a cursor past
/// the end, a limit of 0, and the by-id reads.
pub async fn taxonomy_paging<S: Store>(db: &S) -> Check {
    let (empty, next) = ok("tags_page empty", db.tags_page(None, 10).await)?;
    eq!("empty page", (empty.len(), next), (0, None))?;
    // Names run against slugs ("N 9" < "N 10": numbers by value), and insertion runs against
    // both.
    let mut slugs = Vec::new();
    for i in (0..101).rev() {
        let slug = format!("t{i:03}");
        ok(
            "ensure_tag",
            db.ensure_tag(&slug, &format!("N {}", 100 - i)).await,
        )?;
        ok(
            "create_series",
            db.create_series(NewSeries {
                slug: slug.clone(),
                title: format!("N {}", 100 - i),
                description: String::new(),
            })
            .await,
        )?;
        slugs.push(slug);
    }
    slugs.sort();
    let first = slugs[..100].to_vec();
    // "N 0" is t100, "N 100" is t000.
    let by_name: Vec<String> = slugs.iter().rev().cloned().collect();

    let (p1, next) = ok("tags_page 1", db.tags_page(None, MAX_PAGE).await)?;
    eq!(
        "tags page 1 is in name order",
        p1.iter().map(|t| t.slug.clone()).collect::<Vec<_>>(),
        by_name[..100].to_vec()
    )?;
    let Some(next) = next else {
        return Err("tags page 1 has no next cursor".into());
    };
    eq!("the cursor is the last row's id", next.id, p1[99].id)?;
    let (p2, more) = ok("tags_page 2", db.tags_page(Some(&next), MAX_PAGE).await)?;
    eq!("tags page 2", (p2.len(), more), (1, None))?;
    eq!("tags page 2 slug", p2[0].slug, by_name[100])?;
    let (_, from_first) = ok("tags_page 1 of 1", db.tags_page(None, 1).await)?;
    let (exact, more) = ok(
        "tags_page exact",
        db.tags_page(from_first.as_ref(), 100).await,
    )?;
    eq!(
        "a page that ends the list has no more",
        (exact.len(), more),
        (100, None)
    )?;
    // A cursor is a key value, not a row: deleting the last row of a page between two
    // requests must not stop the walk.
    ok("delete_tag", db.delete_tag(p1[99].id).await)?;
    let (after_gone, more) = ok(
        "tags_page after a deleted cursor",
        db.tags_page(Some(&next), MAX_PAGE).await,
    )?;
    eq!(
        "walk continues past a deleted cursor",
        (after_gone.iter().map(|t| t.id).collect::<Vec<_>>(), more),
        (vec![p2[0].id], None)
    )?;
    let past = TagCursor {
        sort_key: "~".into(),
        id: TagId(i64::MAX),
    };
    let (none, more) = ok("tags_page past", db.tags_page(Some(&past), 5).await)?;
    eq!("past the end", (none.len(), more), (0, None))?;
    let (zero, _) = ok("tags_page 0", db.tags_page(None, 0).await)?;
    eq!("limit 0 returns nothing", zero.len(), 0)?;

    let (s1, more) = ok("series_page 1", db.series_page(None, MAX_PAGE).await)?;
    eq!(
        "series page 1 slugs",
        s1.iter().map(|t| t.slug.clone()).collect::<Vec<_>>(),
        first
    )?;
    that("series page 1 has more", more)?;
    let (s2, more) = ok(
        "series_page 2",
        db.series_page(Some(&s1[99].slug), MAX_PAGE).await,
    )?;
    eq!("series page 2", (s2.len(), more), (1, false))?;

    eq!(
        "get_tag",
        ok("get_tag", db.get_tag(p2[0].id).await)?,
        p2[0].clone()
    )?;
    eq!(
        "get_series",
        ok("get_series", db.get_series(s2[0].id).await)?,
        s2[0].clone()
    )?;
    fails(
        "get_tag missing",
        db.get_tag(TagId(999_999)).await,
        ErrorCode::NotFound,
    )?;
    fails(
        "get_series missing",
        db.get_series(SeriesId(999_999)).await,
        ErrorCode::NotFound,
    )
}

fn owned(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

/// Slugs of every tag, walking `tags_page` `per` rows at a time.
async fn walk_tags<S: Store>(db: &S, per: u32) -> Result<Vec<String>, String> {
    let mut seen = Vec::new();
    let mut cursor: Option<TagCursor> = None;
    loop {
        let (rows, next) = ok("tags_page walk", db.tags_page(cursor.as_ref(), per).await)?;
        seen.extend(rows.iter().map(|t| t.slug.clone()));
        match next {
            Some(n) => cursor = Some(n),
            None => return Ok(seen),
        }
        if seen.len() > 1000 {
            return Err("tags_page walk does not end".into());
        }
    }
}

/// `tags_page` orders by display name with Vietnamese letters and tones and numbers by value;
/// a rename moves a tag; rows an older Worker wrote (empty key) come first, by id, and a walk
/// through them pages like any other key.
pub async fn tags_by_name<S: Store>(db: &S) -> Check {
    // Slug, name; inserted in this order, which is not the name order.
    let rows = [
        ("zebra", "Zebra"),
        ("the-10", "Th\u{1ebb} 10"),
        ("da-lat", "\u{110}\u{e0} L\u{1ea1}t"),
        ("the-2", "Th\u{1ebb} 2"),
        ("dua", "D\u{1eeb}a"),
        ("an-vat", "\u{103}n v\u{1eb7}t"),
        ("the-1", "Th\u{1ebb} 1"),
        ("du-lich", "Du l\u{1ecb}ch"),
        ("am-thuc", "\u{1ea8}m th\u{1ef1}c"),
        ("the-100", "Th\u{1ebb} 100"),
        ("a", "a"),
        ("o-mai", "\u{d4} mai"),
        ("ostrich", "Ostrich"),
        ("ua", "\u{1af}a"),
        ("uong", "U\u{1ed1}ng"),
        ("emoji", "\u{1f35c} Ph\u{1edf}"),
    ];
    let mut ids = Vec::new();
    for (slug, name) in rows {
        ids.push(ok("ensure_tag", db.ensure_tag(slug, name).await)?);
    }
    let want = [
        "a", "an-vat", "am-thuc", "du-lich", "dua", "da-lat", "ostrich", "o-mai", "the-1", "the-2",
        "the-10", "the-100", "uong", "ua", "zebra", "emoji",
    ];
    eq!("name order", walk_tags(db, MAX_PAGE).await?, owned(&want))?;
    eq!(
        "name order, 3 per page",
        walk_tags(db, 3).await?,
        owned(&want)
    )?;

    // A rename moves the tag; the slug stays.
    let zebra = ok("get_tag", db.get_tag(ids[0]).await)?;
    ok(
        "update_tag rename",
        db.update_tag(
            &Tag {
                name: "\u{102}n chay".into(),
                ..zebra
            },
            T0,
        )
        .await,
    )?;
    let moved = [
        "a", "zebra", "an-vat", "am-thuc", "du-lich", "dua", "da-lat", "ostrich", "o-mai", "the-1",
        "the-2", "the-10", "the-100", "uong", "ua", "emoji",
    ];
    eq!(
        "a rename moves the tag",
        walk_tags(db, 4).await?,
        owned(&moved)
    )?;

    // Rows with no key yet (an older Worker wrote them) come first, by id.
    ok("raw key", db.put_tag_sort_key_raw(ids[11], "").await)?;
    ok("raw key", db.put_tag_sort_key_raw(ids[1], "").await)?;
    let mut legacy = vec!["the-10", "o-mai"];
    legacy.extend(moved.iter().filter(|s| !["the-10", "o-mai"].contains(s)));
    eq!(
        "empty keys first, by id",
        walk_tags(db, 1).await?,
        owned(&legacy)
    )?;
    let (first, next) = ok("tags_page 1", db.tags_page(None, 1).await)?;
    eq!("first row", first[0].slug.as_str(), "the-10")?;
    eq!(
        "a cursor on an empty key",
        next.map(|c| (c.sort_key, c.id)),
        Some((String::new(), ids[1]))
    )?;
    // Saving the tag again writes its key.
    let the10 = ok("get_tag", db.get_tag(ids[1]).await)?;
    ok("update_tag same name", db.update_tag(&the10, T0).await)?;
    let mut after = vec!["o-mai"];
    after.extend(moved.iter().filter(|s| **s != "o-mai"));
    eq!(
        "an update writes the key",
        walk_tags(db, 5).await?,
        owned(&after)
    )?;
    Ok(())
}

pub async fn media_round_trip<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let mut m = media("a.png", T0);
    m.uploaded_by = Some(u);
    m.alt = "A cat".into();
    let id = ok("create_media", db.create_media(m.clone()).await)?;
    let got = ok("get_media", db.get_media(id).await)?;
    eq!(
        "media fields",
        (
            got.r2_key.as_str(),
            got.mime.as_str(),
            got.bytes,
            got.width,
            got.height,
            got.alt.as_str(),
            got.variants_json.as_str(),
            got.uploaded_by,
            got.created_at,
        ),
        ("a.png", "image/png", 10, 4, 3, "A cat", "{}", Some(u), T0),
    )?;
    ok("set_media_alt", db.set_media_alt(id, "A dog").await)?;
    eq!(
        "alt after set",
        ok("get_media", db.get_media(id).await)?.alt,
        "A dog".to_owned(),
    )?;
    let missing = MediaId(id.0 + 1000);
    fails(
        "get_media missing",
        db.get_media(missing).await,
        ErrorCode::NotFound,
    )?;
    fails(
        "set_media_alt missing",
        db.set_media_alt(missing, "x").await,
        ErrorCode::NotFound,
    )?;
    fails(
        "delete_media missing",
        db.delete_media(missing).await,
        ErrorCode::NotFound,
    )?;
    fails(
        "create_media duplicate r2_key",
        db.create_media(media("a.png", T0)).await,
        ErrorCode::Conflict,
    )?;
    let mut bad = media("b.png", T0);
    bad.bytes = -1;
    fails(
        "negative bytes",
        db.create_media(bad).await,
        ErrorCode::InvalidInput,
    )?;
    let mut bad = media("c.png", T0);
    bad.width = 0;
    fails(
        "zero width",
        db.create_media(bad).await,
        ErrorCode::InvalidInput,
    )?;
    let mut bad = media("d.png", T0);
    bad.height = 0;
    fails(
        "zero height",
        db.create_media(bad).await,
        ErrorCode::InvalidInput,
    )?;
    let mut bad = media("e.png", T0);
    bad.uploaded_by = Some(plumblog_model::UserId(u.0 + 1000));
    fails(
        "missing uploader",
        db.create_media(bad).await,
        ErrorCode::InvalidInput,
    )?;
    let mut zero = media("f.png", T0);
    zero.bytes = 0;
    ok("zero bytes is allowed", db.create_media(zero).await)?;
    // The stripped mark is stored as given: off unless the server stripped the upload whole.
    eq!("stripped by default", got.stripped, false)?;
    let mut whole = media("s.png", T0);
    whole.stripped = true;
    let sid = ok("create stripped", db.create_media(whole).await)?;
    eq!(
        "stripped kept",
        ok("get_media", db.get_media(sid).await)?.stripped,
        true
    )?;
    ok("delete_media", db.delete_media(id).await)?;
    fails(
        "get deleted media",
        db.get_media(id).await,
        ErrorCode::NotFound,
    )
}

/// `replace_media_variants` is a compare and swap: two adds that read the same text cannot
/// both win, so the loser re-reads and keeps the winner's size; a swap bumps the version once
/// when a published post uses the item, else not at all, and a refused one never;
/// `delete_media` hands back the text as it was at the delete.
pub async fn media_variants_swap<S: Store>(db: &S) -> Check {
    let mut whole = media("v.png", T0);
    whole.stripped = true;
    let id = ok("create_media", db.create_media(whole).await)?;
    let read = ok("get_media", db.get_media(id).await)?.variants_json;
    let a = r#"[{"key":"a"}]"#;
    let b = r#"[{"key":"b"}]"#;
    let both = r#"[{"key":"a"},{"key":"b"}]"#;
    let v = version(db).await?;
    // Both requests read `read`; A swaps first.
    ok("swap a", db.replace_media_variants(id, &read, a).await)?;
    version_is(db, "a swap on unused media", v).await?;
    // Nothing says the new size was stripped whole, so the mark goes.
    eq!(
        "a swap clears stripped",
        ok("get_media", db.get_media(id).await)?.stripped,
        false
    )?;
    fails(
        "swap b from the stale read",
        db.replace_media_variants(id, &read, b).await,
        ErrorCode::Conflict,
    )?;
    version_is(db, "a refused swap", v).await?;
    // Only a published post puts the item's sizes on a reader page.
    let u = user(db, "vera").await?;
    let used = ok("create_media", db.create_media(media("u.png", T0)).await)?;
    let mut draft = post(u, "vi", "v-draft", PostStatus::Draft);
    draft.media_ids = vec![used];
    save(db, draft).await?;
    ok(
        "swap draft-used",
        db.replace_media_variants(used, &read, a).await,
    )?;
    version_is(db, "a swap on draft-only media", v).await?;
    let mut live = post(u, "vi", "v-live", PostStatus::Published);
    live.cover_media_id = Some(used);
    save(db, live).await?;
    let v = version(db).await?;
    ok(
        "swap published",
        db.replace_media_variants(used, a, both).await,
    )?;
    version_is(db, "a swap on published media", v + 1).await?;
    fails(
        "swap published from a stale read",
        db.replace_media_variants(used, a, b).await,
        ErrorCode::Conflict,
    )?;
    version_is(db, "a refused swap on published media", v + 1).await?;
    eq!(
        "the winner's size is kept",
        ok("get_media", db.get_media(id).await)?.variants_json,
        a.to_owned()
    )?;
    // B re-reads and appends.
    ok("swap b again", db.replace_media_variants(id, a, both).await)?;
    eq!(
        "both sizes",
        ok("get_media", db.get_media(id).await)?.variants_json,
        both.to_owned()
    )?;
    fails(
        "swap missing",
        db.replace_media_variants(MediaId(id.0 + 1000), "[]", a)
            .await,
        ErrorCode::NotFound,
    )?;
    eq!(
        "delete returns the stored variants",
        ok("delete_media", db.delete_media(id).await)?,
        both.to_owned()
    )
}

/// `sha256` is unique per uploader and found again by (uploader, sha256); NULL never matches
/// or collides, and another uploader's equal hash is their own item.
pub async fn media_sha256_per_uploader<S: Store>(db: &S) -> Check {
    let a = user(db, "alice").await?;
    let b = user(db, "bob").await?;
    let h = "ab".repeat(32);
    let with = |key: &str, u, hash: Option<&str>| {
        let mut m = media(key, T0);
        m.uploaded_by = Some(u);
        m.sha256 = hash.map(str::to_owned);
        m
    };
    eq!(
        "find before any upload",
        ok("find", db.find_media_by_sha256(a, &h, false).await)?,
        None,
    )?;
    // Rows without a hash (old rows, clients that send none) neither match nor collide.
    ok("no hash", db.create_media(with("n1.png", a, None)).await)?;
    ok(
        "no hash again",
        db.create_media(with("n2.png", a, None)).await,
    )?;
    eq!(
        "a NULL sha256 is not found",
        ok("find", db.find_media_by_sha256(a, &h, false).await)?,
        None,
    )?;
    let first = ok(
        "create a",
        db.create_media(with("a.png", a, Some(&h))).await,
    )?;
    let got = ok("find a", db.find_media_by_sha256(a, &h, false).await)?;
    eq!(
        "found a",
        got.as_ref().map(|m| (m.id, m.sha256.clone())),
        Some((first, Some(h.clone()))),
    )?;
    eq!(
        "get_media returns sha256",
        ok("get_media", db.get_media(first).await)?.sha256,
        Some(h.clone()),
    )?;
    match db.create_media(with("a2.png", a, Some(&h))).await {
        Err(e) if e.code == ErrorCode::Conflict && e.field.as_deref() == Some("sha256") => {}
        other => {
            return Err(format!(
                "duplicate sha256: expected Conflict on sha256, got {other:?}"
            ));
        }
    }
    // The duplicate r2_key stays a Conflict without the sha256 field.
    match db.create_media(with("a.png", b, None)).await {
        Err(e) if e.code == ErrorCode::Conflict && e.field.is_none() => {}
        other => {
            return Err(format!(
                "duplicate r2_key: expected Conflict, no field, got {other:?}"
            ));
        }
    }
    let theirs = ok(
        "create b",
        db.create_media(with("b.png", b, Some(&h))).await,
    )?;
    that("another uploader gets their own item", theirs != first)?;
    eq!(
        "find b",
        ok("find b", db.find_media_by_sha256(b, &h, false).await)?.map(|m| m.id),
        Some(theirs),
    )?;
    eq!(
        "find a still",
        ok("find a", db.find_media_by_sha256(a, &h, false).await)?.map(|m| m.id),
        Some(first),
    )?;
    eq!(
        "another hash",
        ok(
            "find",
            db.find_media_by_sha256(a, &"cd".repeat(32), false).await
        )?,
        None,
    )
}

/// One item per (uploader, `sha256`, `stripped`): a copy stripped under anonymity mode may share
/// the hash of the item stored before it (bytes with nothing to strip), so a retry while the
/// mode is on finds the stripped copy, `stripped_only` never answers the other, and a second
/// copy of either is a `Conflict` on `sha256`.
pub async fn media_sha256_stripped_twin<S: Store>(db: &S) -> Check {
    let a = user(db, "alice").await?;
    let h = "ef".repeat(32);
    let with = |key: &str, stripped: bool| {
        let mut m = media(key, T0);
        m.uploaded_by = Some(a);
        m.sha256 = Some(h.clone());
        m.stripped = stripped;
        m
    };
    let off = ok("create off", db.create_media(with("off.png", false)).await)?;
    eq!(
        "stripped_only skips an unstripped item",
        ok("find", db.find_media_by_sha256(a, &h, true).await)?,
        None,
    )?;
    let on = ok(
        "create the stripped twin",
        db.create_media(with("on.png", true)).await,
    )?;
    eq!(
        "stripped_only finds the stripped twin",
        ok("find", db.find_media_by_sha256(a, &h, true).await)?.map(|m| m.id),
        Some(on),
    )?;
    eq!(
        "either: the stripped one first",
        ok("find", db.find_media_by_sha256(a, &h, false).await)?.map(|m| m.id),
        Some(on),
    )?;
    for (key, stripped) in [("off2.png", false), ("on2.png", true)] {
        match db.create_media(with(key, stripped)).await {
            Err(e) if e.code == ErrorCode::Conflict && e.field.as_deref() == Some("sha256") => {}
            other => {
                return Err(format!("{key}: expected Conflict on sha256, got {other:?}"));
            }
        }
    }
    // A size that clears the mark clears the hash too, so the twin never collides.
    let read = ok("get_media", db.get_media(on).await)?.variants_json;
    ok(
        "swap",
        db.replace_media_variants(on, &read, r#"[{"key":"s"}]"#)
            .await,
    )?;
    let got = ok("get_media", db.get_media(on).await)?;
    eq!(
        "unmarked, no hash",
        (got.stripped, got.sha256),
        (false, None),
    )?;
    eq!(
        "the item stored while off is found",
        ok("find", db.find_media_by_sha256(a, &h, false).await)?.map(|m| m.id),
        Some(off),
    )
}

/// Newest first with equal `created_at`; the cursor starts strictly after the last row.
pub async fn media_paging<S: Store>(db: &S) -> Check {
    let mut ids = Vec::new();
    for (i, at) in [100, 200, 200, 200, 300].into_iter().enumerate() {
        let mut m = media(&format!("m{i}.png"), at);
        if i % 2 == 0 {
            m.alt = "described".into();
        }
        ids.push((at, ok("create_media", db.create_media(m).await)?));
    }
    let mut want = ids.clone();
    want.sort_unstable_by(|a, b| b.cmp(a));
    let mut seen = Vec::new();
    let mut before = None;
    for _ in 0..5 {
        let rows = ok("list_media", db.list_media(page(before, false, 2)).await)?;
        that("page size <= 2", rows.len() <= 2)?;
        let Some(last) = rows.last() else { break };
        before = Some((last.created_at, last.id));
        seen.extend(rows.iter().map(|m| (m.created_at, m.id)));
    }
    eq!("media pages, newest first", seen, want.clone())?;
    let missing: Vec<MediaId> = ok("list_media", db.list_media(page(None, true, 10)).await)?
        .iter()
        .map(|m| m.id)
        .collect();
    let want_missing: Vec<MediaId> = want
        .iter()
        .filter(|(_, id)| {
            ids.iter()
                .position(|x| x.1 == *id)
                .is_some_and(|i| i % 2 == 1)
        })
        .map(|x| x.1)
        .collect();
    eq!("missing_alt_only", missing, want_missing)?;
    eq!(
        "limit 0",
        ok("list_media", db.list_media(page(None, false, 0)).await)?.len(),
        0,
    )?;
    // `media_by_ids`: the asked items in any order, unknown ids skipped, none for none.
    let asked = [ids[3].1, MediaId(9_999), ids[0].1];
    let mut got: Vec<MediaId> = ok("media_by_ids", db.media_by_ids(&asked).await)?
        .iter()
        .map(|m| m.id)
        .collect();
    got.sort();
    let mut want_ids = vec![ids[3].1, ids[0].1];
    want_ids.sort();
    eq!("media_by_ids", got, want_ids)?;
    eq!(
        "media_by_ids none",
        ok("media_by_ids", db.media_by_ids(&[]).await)?.len(),
        0,
    )
}

/// `list_media` with `kinds`: only those kinds, newest first, paging by the same keyset, and
/// combined with the other filters.
pub async fn media_kind_filter<S: Store>(db: &S) -> Check {
    use plumblog_model::media_types::KindSet;
    let mut ids = Vec::new();
    for (i, (mime, at)) in [
        ("image/png", 100),
        ("application/pdf", 200),
        ("video/mp4", 300),
        ("image/webp", 400),
        ("application/zip", 500),
    ]
    .into_iter()
    .enumerate()
    {
        let mut m = media(&format!("k{i}.bin"), at);
        mime.clone_into(&mut m.mime);
        ids.push(ok("create_media", db.create_media(m).await)?);
    }
    let of = |kinds: &str| MediaQuery {
        kinds: KindSet::parse(kinds),
        ..page(None, false, 10)
    };
    let list = |q| async move {
        Ok::<_, String>(
            ok("list_media", db.list_media(q).await)?
                .iter()
                .map(|m| m.id)
                .collect::<Vec<_>>(),
        )
    };
    eq!("pictures", list(of("picture")).await?, vec![ids[3], ids[0]])?;
    eq!(
        "files and videos",
        list(of("file,video")).await?,
        vec![ids[4], ids[2], ids[1]]
    )?;
    eq!("videos", list(of("video")).await?, vec![ids[2]])?;
    eq!("every kind", list(of("picture,file,video")).await?.len(), 5)?;
    let paged = MediaQuery {
        before: Some((500, ids[4])),
        limit: 1,
        ..of("file,video")
    };
    eq!("a keyset page of files", list(paged).await?, vec![ids[2]])?;
    let described = MediaQuery {
        missing_alt_only: true,
        ..of("picture")
    };
    eq!("combined with a filter", list(described).await?.len(), 2)?;
    that(
        "an unknown kind does not parse",
        KindSet::parse("pdf").is_none() && KindSet::parse("file,file").is_none(),
    )
}

fn unused(limit: u32) -> MediaQuery {
    MediaQuery {
        unused_only: true,
        kinds: None,
        ..page(None, false, limit)
    }
}

async fn usage<S: Store>(db: &S, id: MediaId) -> Got<Vec<PostId>> {
    ok("media_usage", db.media_usage(id).await)
}

/// Body media and covers both count as use; saves replace the body list; a save with
/// unknown media writes nothing; a permanently deleted post frees its media.
pub async fn media_usage_tracks_saves<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let m1 = ok("create_media", db.create_media(media("1.png", 100)).await)?;
    let m2 = ok("create_media", db.create_media(media("2.png", 200)).await)?;
    let m3 = ok("create_media", db.create_media(media("3.png", 300)).await)?;
    let m4 = ok("create_media", db.create_media(media("4.png", 400)).await)?;
    let mut first = post(u, "vi", "a", PostStatus::Draft);
    first.media_ids = vec![m2, m1, m1];
    let a_id = save(db, first.clone()).await?;
    let mut second = post(u, "vi", "b", PostStatus::Published);
    second.cover_media_id = Some(m1);
    second.media_ids = vec![m3, m1];
    let b_id = save(db, second).await?;
    eq!(
        "m1: body and cover, ascending, once",
        usage(db, m1).await?,
        asc(&[a_id, b_id])
    )?;
    eq!("m2: body", usage(db, m2).await?, vec![a_id])?;
    eq!("m3: body", usage(db, m3).await?, vec![b_id])?;
    eq!("m4: unused", usage(db, m4).await?, Vec::new())?;
    eq!(
        "unknown media",
        usage(db, MediaId(m4.0 + 1000)).await?,
        Vec::new()
    )?;
    let ids = |rows: Vec<crate::Media>| rows.iter().map(|m| m.id).collect::<Vec<_>>();
    eq!(
        "unused_only",
        ids(ok("list_media", db.list_media(unused(10)).await)?),
        vec![m4]
    )?;

    let mut edit = update(db, a_id, first).await?;
    edit.media_ids = vec![m2];
    save(db, edit.clone()).await?;
    eq!(
        "save replaces the body list",
        usage(db, m1).await?,
        vec![b_id]
    )?;

    // Unknown media: nothing written, on update and on insert.
    let before = ok("get_post", db.get_post(a_id).await)?;
    let v = version(db).await?;
    let mut bad = update(db, a_id, edit).await?;
    bad.title = "Changed".into();
    bad.media_ids = vec![m4, MediaId(m4.0 + 1000)];
    fails(
        "update with unknown media",
        db.save_post(bad).await,
        ErrorCode::InvalidInput,
    )?;
    eq!(
        "post unchanged",
        ok("get_post", db.get_post(a_id).await)?,
        before
    )?;
    eq!("m4 still unused", usage(db, m4).await?, Vec::new())?;
    let mut bad = post(u, "vi", "c", PostStatus::Published);
    bad.media_ids = vec![m4, MediaId(m4.0 + 1000)];
    fails(
        "insert with unknown media",
        db.save_post(bad).await,
        ErrorCode::InvalidInput,
    )?;
    eq!(
        "no post",
        ok("find_post", db.find_post("vi", "c").await)?,
        None
    )?;
    eq!(
        "m4 still unused after insert",
        usage(db, m4).await?,
        Vec::new()
    )?;
    version_is(db, "saves with unknown media", v).await?;

    ok("trash_post", db.trash_post(b_id, T0).await)?;
    eq!(
        "a trashed post still uses its media",
        usage(db, m3).await?,
        vec![b_id]
    )?;
    ok("delete_post", db.delete_post(b_id).await)?;
    eq!(
        "deleted post frees body media",
        usage(db, m3).await?,
        Vec::new()
    )?;
    eq!(
        "deleted post frees its cover",
        usage(db, m1).await?,
        Vec::new()
    )?;
    eq!(
        "unused_only, newest first",
        ids(ok("list_media", db.list_media(unused(10)).await)?),
        vec![m4, m3, m1],
    )
}

/// Media in use (body or cover, any status) cannot be deleted: `Conflict` listing the
/// posts, nothing deleted, no bump. Unused media deletes without a bump.
pub async fn media_in_use_cannot_be_deleted<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let body = ok("create_media", db.create_media(media("1.png", T0)).await)?;
    let cover = ok("create_media", db.create_media(media("2.png", T0)).await)?;
    let free = ok("create_media", db.create_media(media("3.png", T0)).await)?;
    let mut live = post(u, "vi", "live", PostStatus::Published);
    live.media_ids = vec![body];
    let live_id = save(db, live.clone()).await?;
    let mut gone = post(u, "vi", "gone", PostStatus::Draft);
    gone.media_ids = vec![body];
    let gone_id = save(db, gone).await?;
    ok("trash_post", db.trash_post(gone_id, T0).await)?;
    let mut d = post(u, "vi", "draft", PostStatus::Draft);
    d.cover_media_id = Some(cover);
    let d_id = save(db, d.clone()).await?;
    let v = version(db).await?;
    for (what, id, users) in [
        ("body media", body, asc(&[live_id, gone_id])),
        ("cover media", cover, vec![d_id]),
    ] {
        match db.delete_media(id).await {
            Err(e) if e.code == ErrorCode::Conflict => {
                for p in &users {
                    that(
                        &format!("{what}: detail {:?} lists post {}", e.detail, p.0),
                        e.detail.contains(&p.0.to_string()),
                    )?;
                }
            }
            other => return Err(format!("delete {what}: expected Conflict, got {other:?}")),
        }
        ok("media kept", db.get_media(id).await)?;
        eq!("usage kept", usage(db, id).await?, users)?;
    }
    eq!(
        "cover kept",
        ok("get_post", db.get_post(d_id).await)?.cover_media_id,
        Some(cover),
    )?;
    version_is(db, "refused deletes", v).await?;
    ok("delete unused media", db.delete_media(free).await)?;
    version_is(db, "delete unused media", v).await?;

    let mut e = update(db, live_id, live).await?;
    e.media_ids = Vec::new();
    save(db, e).await?;
    ok("delete_post", db.delete_post(gone_id).await)?;
    let mut e = update(db, d_id, d).await?;
    e.cover_media_id = None;
    save(db, e).await?;
    ok("delete freed body media", db.delete_media(body).await)?;
    ok("delete freed cover", db.delete_media(cover).await)?;
    fails(
        "delete deleted media",
        db.delete_media(cover).await,
        ErrorCode::NotFound,
    )
}

/// A site image setting counts as a use: not listed as unused, `Conflict` naming the setting.
pub async fn media_named_by_a_setting_cannot_be_deleted<S: Store>(db: &S) -> Check {
    let logo = ok("create_media", db.create_media(media("logo.png", T0)).await)?;
    let free = ok("create_media", db.create_media(media("free.png", T0)).await)?;
    let value = format!("\"/media/{}/logo.png\"", logo.0);
    ok("put_setting", db.put_setting("site_logo", &value, T0).await)?;
    let unused = MediaQuery {
        unused_only: true,
        missing_alt_only: false,
        kinds: None,
        before: None,
        limit: 10,
    };
    let left = ok("list_media", db.list_media(unused).await)?;
    eq!(
        "unused",
        left.iter().map(|m| m.id).collect::<Vec<_>>(),
        vec![free],
    )?;
    match db.delete_media(logo).await {
        Err(e) if e.code == ErrorCode::Conflict => that(
            &format!("detail {:?} names the setting", e.detail),
            e.detail.contains("site_logo"),
        )?,
        other => return Err(format!("delete logo: expected Conflict, got {other:?}")),
    }
    ok("media kept", db.get_media(logo).await)?;
    ok("delete_setting", db.delete_setting("site_logo").await)?;
    ok("delete freed logo", db.delete_media(logo).await)?;
    Ok(())
}

pub async fn tags_round_trip<S: Store>(db: &S) -> Check {
    let a = ok("ensure_tag", db.ensure_tag("rust", "Rust").await)?;
    let again = ok("ensure_tag existing", db.ensure_tag("rust", "Other").await)?;
    eq!("ensure_tag returns the existing id", again, a)?;
    let found = ok("find_tag", db.find_tag("rust").await)?;
    eq!(
        "existing tag keeps its name",
        found,
        Some(Tag {
            id: a,
            slug: "rust".into(),
            name: "Rust".into(),
            section_order: None,
        }),
    )?;
    eq!(
        "find_tag unknown",
        ok("find_tag", db.find_tag("go").await)?,
        None,
    )?;
    let b = ok("ensure_tag", db.ensure_tag("b", "Same").await)?;
    let c = ok("ensure_tag", db.ensure_tag("c", "Same").await)?;
    let z = ok("ensure_tag", db.ensure_tag("z", "Alpha").await)?;
    let order: Vec<TagId> = ok("list_tags", db.list_tags().await)?
        .iter()
        .map(|t| t.id)
        .collect();
    let mut want = vec![z, a];
    want.extend(asc(&[b, c]));
    eq!("list_tags by name, then id", order, want)?;
    ok(
        "update_tag",
        db.update_tag(
            &Tag {
                id: a,
                slug: "rust-lang".into(),
                name: "Rust lang".into(),
                section_order: None,
            },
            T0,
        )
        .await,
    )?;
    eq!(
        "renamed",
        ok("find_tag", db.find_tag("rust-lang").await)?.map(|t| t.name),
        Some("Rust lang".into()),
    )?;
    eq!(
        "old slug gone",
        ok("find_tag", db.find_tag("rust").await)?,
        None,
    )?;
    fails(
        "update_tag to taken slug",
        db.update_tag(
            &Tag {
                id: a,
                slug: "b".into(),
                name: "x".into(),
                section_order: None,
            },
            T0,
        )
        .await,
        ErrorCode::Conflict,
    )?;
    let missing = TagId(a.0.max(z.0) + 1000);
    fails(
        "update_tag missing",
        db.update_tag(
            &Tag {
                id: missing,
                slug: "q".into(),
                name: "q".into(),
                section_order: None,
            },
            T0,
        )
        .await,
        ErrorCode::NotFound,
    )?;
    fails(
        "delete_tag missing",
        db.delete_tag(missing).await,
        ErrorCode::NotFound,
    )?;
    ok("delete_tag", db.delete_tag(z).await)?;
    eq!("deleted tag", ok("find_tag", db.find_tag("z").await)?, None)
}

/// Tag updates and deletes bump only when a published post has the tag; delete unlinks.
pub async fn tag_links_and_versions<S: Store>(db: &S) -> Check {
    let author = user(db, "alice").await?;
    let t_draft = ok("ensure_tag", db.ensure_tag("d", "D").await)?;
    let t_live = ok("ensure_tag", db.ensure_tag("l", "L").await)?;
    let mut d = post(author, "vi", "draft", PostStatus::Draft);
    d.tag_ids = vec![t_live, t_draft, t_draft];
    let d = save(db, d).await?;
    let mut p = post(author, "vi", "live", PostStatus::Published);
    p.tag_ids = vec![t_live];
    let p = save(db, p).await?;
    eq!(
        "tag_ids in the writer's order, deduplicated",
        ok("get_post", db.get_post(d).await)?.tag_ids,
        vec![t_live, t_draft],
    )?;
    let (got, names) = ok(
        "get_post_with_tag_names",
        db.get_post_with_tag_names(d).await,
    )?;
    eq!(
        "tag names in tag_ids order",
        names,
        got.tag_ids
            .iter()
            .map(|t| if *t == t_draft { "D" } else { "L" }.to_owned())
            .collect::<Vec<_>>(),
    )?;
    // Any character a stored name holds comes back whole (a dump from elsewhere may hold
    // control characters the API refuses): a tag name never makes a post unreadable.
    let odd_name = "A\u{1e}B\u{1f}C \"q\" 'r'\nD";
    let t_odd = ok("ensure_tag", db.ensure_tag("odd", odd_name).await)?;
    let mut odd_post = post(author, "vi", "odd", PostStatus::Draft);
    odd_post.tag_ids = vec![t_odd];
    let odd_post = save(db, odd_post).await?;
    eq!(
        "odd tag name round-trips",
        ok(
            "get_post_with_tag_names",
            db.get_post_with_tag_names(odd_post).await
        )?
        .1,
        vec![odd_name.to_owned()],
    )?;
    let v = version(db).await?;
    let rename = |id, slug: &str| Tag {
        id,
        slug: slug.into(),
        name: slug.to_uppercase(),
        section_order: None,
    };
    ok(
        "update_tag (draft only)",
        db.update_tag(&rename(t_draft, "dd"), T0).await,
    )?;
    version_is(db, "update_tag on a draft-only tag", v).await?;
    ok(
        "update_tag (published)",
        db.update_tag(&rename(t_live, "ll"), T0).await,
    )?;
    version_is(db, "update_tag on a published post'db tag", v + 1).await?;
    ok("delete_tag (draft only)", db.delete_tag(t_draft).await)?;
    version_is(db, "delete_tag on a draft-only tag", v + 1).await?;
    eq!(
        "deleted tag unlinked",
        ok("get_post", db.get_post(d).await)?.tag_ids,
        vec![t_live],
    )?;
    eq!(
        "renamed tag's name, deleted tag's gone",
        ok(
            "get_post_with_tag_names",
            db.get_post_with_tag_names(d).await,
        )?
        .1,
        vec!["LL".to_owned()],
    )?;
    ok("delete_tag (published)", db.delete_tag(t_live).await)?;
    version_is(db, "delete_tag on a published post'db tag", v + 2).await?;
    eq!(
        "published post unlinked",
        ok("get_post", db.get_post(p).await)?.tag_ids,
        Vec::new(),
    )?;
    eq!(
        "no tags, no names",
        ok(
            "get_post_with_tag_names",
            db.get_post_with_tag_names(p).await,
        )?
        .1,
        Vec::<String>::new(),
    )?;
    let mut q = PostQuery::new(PostOrder::UpdatedDesc, 10);
    q.tag = Some(t_live);
    eq!(
        "no post lists under a deleted tag",
        ok("list_posts", db.list_posts(&q).await)?.len(),
        0,
    )
}

fn series(slug: &str, title: &str) -> NewSeries {
    NewSeries {
        slug: slug.into(),
        title: title.into(),
        description: format!("about {slug}"),
    }
}

pub async fn series_round_trip<S: Store>(db: &S) -> Check {
    let a = ok("create_series", db.create_series(series("a", "Same")).await)?;
    let b = ok("create_series", db.create_series(series("b", "Same")).await)?;
    let c = ok(
        "create_series",
        db.create_series(series("c", "Alpha")).await,
    )?;
    fails(
        "create_series duplicate slug",
        db.create_series(series("a", "x")).await,
        ErrorCode::Conflict,
    )?;
    let order: Vec<SeriesId> = ok("list_series", db.list_series().await)?
        .iter()
        .map(|x| x.id)
        .collect();
    let mut want = vec![c];
    want.extend(asc(&[a, b]));
    eq!("list_series by title, then id", order, want)?;
    let found = ok("find_series", db.find_series("a").await)?;
    eq!(
        "find_series",
        found,
        Some(Series {
            id: a,
            slug: "a".into(),
            title: "Same".into(),
            description: "about a".into(),
        }),
    )?;
    eq!(
        "find_series unknown",
        ok("find_series", db.find_series("q").await)?,
        None,
    )?;
    let changed = Series {
        id: a,
        slug: "a2".into(),
        title: "New".into(),
        description: "d".into(),
    };
    ok("update_series", db.update_series(&changed, T0).await)?;
    eq!(
        "updated series",
        ok("find_series", db.find_series("a2").await)?,
        Some(changed),
    )?;
    fails(
        "update_series to taken slug",
        db.update_series(
            &Series {
                id: a,
                slug: "b".into(),
                title: "t".into(),
                description: String::new(),
            },
            T0,
        )
        .await,
        ErrorCode::Conflict,
    )?;
    let missing = SeriesId(a.0.max(b.0).max(c.0) + 1000);
    fails(
        "update_series missing",
        db.update_series(
            &Series {
                id: missing,
                slug: "zz".into(),
                title: "t".into(),
                description: String::new(),
            },
            T0,
        )
        .await,
        ErrorCode::NotFound,
    )?;
    fails(
        "delete_series missing",
        db.delete_series(missing).await,
        ErrorCode::NotFound,
    )?;
    ok("delete_series", db.delete_series(c).await)?;
    eq!(
        "deleted series",
        ok("find_series", db.find_series("c").await)?,
        None,
    )
}

/// Series updates and deletes bump only when a published post is in it; delete clears
/// `series_id` and `series_position`.
pub async fn series_links_and_versions<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let sd = ok("create_series", db.create_series(series("d", "D")).await)?;
    let sl = ok("create_series", db.create_series(series("l", "L")).await)?;
    let mut d = post(u, "vi", "draft", PostStatus::Draft);
    d.series_id = Some(sd);
    d.series_position = Some(1);
    let d = save(db, d).await?;
    let mut p = post(u, "vi", "live", PostStatus::Published);
    p.series_id = Some(sl);
    p.series_position = Some(2);
    let p = save(db, p.clone()).await?;
    let v = version(db).await?;
    let edit = |id, slug: &str| Series {
        id,
        slug: slug.into(),
        title: slug.into(),
        description: String::new(),
    };
    ok(
        "update_series (draft only)",
        db.update_series(&edit(sd, "d2"), T0).await,
    )?;
    version_is(db, "update_series with only drafts", v).await?;
    ok(
        "update_series (published)",
        db.update_series(&edit(sl, "l2"), T0).await,
    )?;
    version_is(db, "update_series with a published post", v + 1).await?;
    ok("delete_series (draft only)", db.delete_series(sd).await)?;
    version_is(db, "delete_series with only drafts", v + 1).await?;
    let got = ok("get_post", db.get_post(d).await)?;
    eq!(
        "draft leaves the series",
        (got.series_id, got.series_position),
        (None, None),
    )?;
    ok("delete_series (published)", db.delete_series(sl).await)?;
    version_is(db, "delete_series with a published post", v + 2).await?;
    let got = ok("get_post", db.get_post(p).await)?;
    eq!(
        "published post leaves the series",
        (got.series_id, got.series_position),
        (None, None),
    )?;
    let empty = ok("list_series", db.list_series().await)?;
    eq!("no series left", empty.len(), 0)?;
    // Saving with a deleted series is a missing reference.
    let mut again = post(u, "vi", "live", PostStatus::Published);
    again.series_id = Some(sl);
    fails(
        "save_post with deleted series",
        db.save_post(update(db, p, again).await?).await,
        ErrorCode::InvalidInput,
    )?;
    Ok(())
}

/// A word goal round-trips through a save; setting only the goal moves the post's version but
/// not its `updated_at` or the content version, and a stale version is `Conflict`.
pub async fn word_goal_round_trip<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let mut p = post(u, "vi", "goal", PostStatus::Published);
    p.word_goal = Some(1000);
    let id = save(db, p).await?;
    let before = ok("get_post", db.get_post(id).await)?;
    eq!("goal saved with the post", before.word_goal, Some(1000))?;
    let v = version(db).await?;
    ok(
        "set_word_goal",
        db.set_word_goal(id, before.version, Some(250)).await,
    )?;
    let after = ok("get_post", db.get_post(id).await)?;
    eq!(
        "goal, version and updated_at after set_word_goal",
        (after.word_goal, after.version, after.updated_at),
        (Some(250), before.version + 1, before.updated_at),
    )?;
    version_is(db, "set_word_goal on a published post", v).await?;
    fails(
        "set_word_goal from a stale version",
        db.set_word_goal(id, before.version, None).await,
        ErrorCode::Conflict,
    )?;
    ok(
        "set_word_goal to none",
        db.set_word_goal(id, after.version, None).await,
    )?;
    eq!(
        "goal cleared",
        ok("get_post", db.get_post(id).await)?.word_goal,
        None,
    )?;
    fails(
        "set_word_goal on a missing post",
        db.set_word_goal(PostId(id.0 + 999), 1, Some(5)).await,
        ErrorCode::PostNotFound,
    )?;
    // A trashed post takes no edit, a goal included (as save_post).
    ok("trash_post", db.trash_post(id, T0).await)?;
    let trashed = ok("get_post", db.get_post(id).await)?;
    fails(
        "set_word_goal on a trashed post",
        db.set_word_goal(id, trashed.version, Some(5)).await,
        ErrorCode::InvalidInput,
    )?;
    let still = ok("get_post", db.get_post(id).await)?;
    eq!(
        "a trashed post's goal and version",
        (still.word_goal, still.version),
        (None, trashed.version),
    )
}

/// Deleting a series changes its posts' rows, so their version moves: an editor holding the
/// old version gets `Conflict` instead of silently writing the deleted series back.
pub async fn series_delete_stales_editors<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let s = ok("create_series", db.create_series(series("s", "S")).await)?;
    let other = ok("create_series", db.create_series(series("o", "O")).await)?;
    let mut p = post(u, "vi", "in", PostStatus::Draft);
    p.series_id = Some(s);
    p.series_position = Some(1);
    let id = save(db, p.clone()).await?;
    let mut q = post(u, "vi", "out", PostStatus::Draft);
    q.series_id = Some(other);
    let out = save(db, q).await?;
    // The editor opened the post before the delete.
    let stale = update(db, id, p).await?;
    let before = ok("get_post", db.get_post(id).await)?.version;
    let out_before = ok("get_post", db.get_post(out).await)?.version;
    ok("delete_series", db.delete_series(s).await)?;
    eq!(
        "post leaving the series gets a new version",
        ok("get_post", db.get_post(id).await)?.version,
        before + 1,
    )?;
    eq!(
        "post in another series keeps its version",
        ok("get_post", db.get_post(out).await)?.version,
        out_before,
    )?;
    fails(
        "stale save after the series was deleted",
        db.save_post(stale).await,
        ErrorCode::Conflict,
    )
}

/// Deleting a tag changes its posts, so their version moves: an editor holding the old
/// version gets `Conflict` instead of a confusing missing-tag error.
pub async fn tag_delete_stales_editors<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let t = ok("ensure_tag", db.ensure_tag("t", "T").await)?;
    let other = ok("ensure_tag", db.ensure_tag("o", "O").await)?;
    let mut p = post(u, "vi", "in", PostStatus::Draft);
    p.tag_ids = vec![t, other];
    let id = save(db, p.clone()).await?;
    let mut q = post(u, "vi", "out", PostStatus::Draft);
    q.tag_ids = vec![other];
    let out = save(db, q).await?;
    let stale = update(db, id, p).await?;
    let before = ok("get_post", db.get_post(id).await)?.version;
    let out_before = ok("get_post", db.get_post(out).await)?.version;
    ok("delete_tag", db.delete_tag(t).await)?;
    eq!(
        "post losing the tag gets a new version",
        ok("get_post", db.get_post(id).await)?.version,
        before + 1,
    )?;
    eq!(
        "post without the tag keeps its version",
        ok("get_post", db.get_post(out).await)?.version,
        out_before,
    )?;
    fails(
        "stale save after the tag was deleted",
        db.save_post(stale).await,
        ErrorCode::Conflict,
    )
}

/// `public_media`: only media a `published` post or page uses (body or cover) comes back;
/// drafts, scheduled, trashed, unused and unknown all give `None`, and trashing or
/// unpublishing takes it away again.
pub async fn public_media_follows_live_posts<S: Store>(db: &S) -> Check {
    let alice = user(db, "alice").await?;
    let mut ids = Vec::new();
    for i in 0..8 {
        let key = format!("p{i}.png");
        ids.push(ok("create_media", db.create_media(media(&key, i)).await)?);
    }
    let [body, cover, page, draft, scheduled, trashed, unused, later] = ids[..] else {
        return Err("eight media".into());
    };
    let public = |id: MediaId| async move {
        ok("public_media", db.public_media(id).await).map(|m| m.map(|m| m.id))
    };
    let mut live = post(alice, "en", "live", PostStatus::Published);
    live.media_ids = vec![body];
    live.cover_media_id = Some(cover);
    let live_id = save(db, live.clone()).await?;
    let mut about = post(alice, "en", "about", PostStatus::Published);
    about.kind = PostKind::Page;
    about.media_ids = vec![page];
    save(db, about).await?;
    let mut drafted = post(alice, "en", "draft", PostStatus::Draft);
    drafted.media_ids = vec![draft, later];
    save(db, drafted).await?;
    let mut soon = post(alice, "en", "soon", PostStatus::Scheduled);
    soon.cover_media_id = Some(scheduled);
    save(db, soon).await?;
    let mut gone = post(alice, "en", "gone", PostStatus::Published);
    gone.media_ids = vec![trashed];
    let t_id = save(db, gone).await?;
    ok("trash_post", db.trash_post(t_id, T0 + 1).await)?;

    let row = ok("public_media body", db.public_media(body).await)?;
    let want = ok("get_media", db.get_media(body).await)?;
    eq!("body image: the whole row", row, Some(want))?;
    eq!("cover", public(cover).await?, Some(cover))?;
    eq!("published page", public(page).await?, Some(page))?;
    for (what, id) in [
        ("draft only", draft),
        ("scheduled only", scheduled),
        ("trashed only", trashed),
        ("unused", unused),
        ("unknown", MediaId(later.0 + 1000)),
    ] {
        eq!(what, public(id).await?, None)?;
    }

    // Also used by a live post: public; that post unpublished: not any more.
    let mut edit = update(db, live_id, live).await?;
    edit.media_ids = vec![body, later];
    save(db, edit.clone()).await?;
    eq!(
        "draft media now also live",
        public(later).await?,
        Some(later)
    )?;
    let mut off = update(db, live_id, edit).await?;
    off.status = PostStatus::Draft;
    off.published_at = None;
    save(db, off).await?;
    eq!("unpublished: body", public(body).await?, None)?;
    eq!("unpublished: cover", public(cover).await?, None)?;
    eq!("unpublished: shared", public(later).await?, None)?;

    // The site's own pictures are public for as long as the setting names them.
    for key in ["site_icon", "site_image", "site_logo", "site_logo_dark"] {
        let value = format!("\"/media/{}/a.svg\"", unused.0);
        ok("put_setting", db.put_setting(key, &value, T0).await)?;
        eq!(key, public(unused).await?, Some(unused))?;
        ok("delete_setting", db.delete_setting(key).await)?;
        eq!("unset again", public(unused).await?, None)?;
    }
    let bare = format!("\"/media/{}\"", unused.0);
    ok("put_setting", db.put_setting("site_logo", &bare, T0).await)?;
    eq!("no file name", public(unused).await?, Some(unused))?;
    ok("put_setting", db.put_setting("site_title", &bare, T0).await)?;
    ok("delete_setting", db.delete_setting("site_logo").await)?;
    eq!("another setting's text", public(unused).await?, None)
}

/// `reader_post_media`: the rows of the media a post body uses, by id; the cover and other
/// posts' media are not in it, and a post with none gets an empty list.
pub async fn reader_post_media_lists_body_media<S: Store>(db: &S) -> Check {
    let alice = user(db, "alice").await?;
    let mut ids = Vec::new();
    for i in 0..4 {
        let key = format!("r{i}.png");
        ids.push(ok("create_media", db.create_media(media(&key, i)).await)?);
    }
    let [a, b, cover, other] = ids[..] else {
        return Err("four media".into());
    };
    let mut p = post(alice, "en", "with-images", PostStatus::Published);
    p.media_ids = vec![b, a];
    p.cover_media_id = Some(cover);
    let pid = save(db, p).await?;
    let mut o = post(alice, "en", "other", PostStatus::Published);
    o.media_ids = vec![other];
    let oid = save(db, o).await?;
    let bare = save(db, post(alice, "en", "bare", PostStatus::Published)).await?;

    let rows = ok("reader_post_media", db.reader_post_media(pid).await)?;
    let got: Vec<MediaId> = rows.iter().map(|m| m.id).collect();
    eq!("body media only, by id", got, vec![a, b])?;
    let want = ok("get_media", db.get_media(a).await)?;
    eq!("the whole row", rows.first(), Some(&want))?;
    let rows = ok("reader_post_media other", db.reader_post_media(oid).await)?;
    eq!("another post's", rows.len(), 1)?;
    let none = ok("reader_post_media bare", db.reader_post_media(bare).await)?;
    eq!("no media", none.len(), 0)
}

/// The daily upload counter: the first reserve creates the day, later ones add up, a reserve
/// that would pass the cap changes nothing (also on a new day, and exactly at the cap it
/// fits), days are independent, and a release subtracts but never below 0. Two uploads at
/// once are safe because each reserve is one statement; this case pins its arithmetic.
pub async fn upload_usage_reserve_and_release<S: Store>(db: &S) -> Check {
    const DAY: i64 = 20_000;
    eq!(
        "unused day",
        ok("upload_bytes", db.upload_bytes(DAY).await)?,
        0
    )?;
    that(
        "first reserve",
        ok("reserve", db.reserve_upload_bytes(DAY, 600, 1000).await)?,
    )?;
    that(
        "second reserve",
        ok("reserve", db.reserve_upload_bytes(DAY, 300, 1000).await)?,
    )?;
    eq!(
        "accumulated",
        ok("upload_bytes", db.upload_bytes(DAY).await)?,
        900
    )?;
    that(
        "over the cap is refused",
        !ok("reserve", db.reserve_upload_bytes(DAY, 101, 1000).await)?,
    )?;
    eq!(
        "refusal kept the row",
        ok("upload_bytes", db.upload_bytes(DAY).await)?,
        900
    )?;
    that(
        "exactly the cap fits",
        ok("reserve", db.reserve_upload_bytes(DAY, 100, 1000).await)?,
    )?;
    eq!(
        "at the cap",
        ok("upload_bytes", db.upload_bytes(DAY).await)?,
        1000
    )?;
    eq!(
        "next day starts at 0",
        ok("upload_bytes", db.upload_bytes(DAY + 1).await)?,
        0
    )?;
    that(
        "a first reserve over the cap is refused",
        !ok(
            "reserve",
            db.reserve_upload_bytes(DAY + 1, 1001, 1000).await,
        )?,
    )?;
    eq!(
        "refused first reserve wrote nothing",
        ok("upload_bytes", db.upload_bytes(DAY + 1).await)?,
        0
    )?;
    that(
        "the next day has its own cap",
        ok(
            "reserve",
            db.reserve_upload_bytes(DAY + 1, 1000, 1000).await,
        )?,
    )?;
    fails(
        "negative reserve",
        db.reserve_upload_bytes(DAY, -1, 1000).await,
        ErrorCode::InvalidInput,
    )?;
    ok("release", db.release_upload_bytes(DAY, 400).await)?;
    eq!(
        "released",
        ok("upload_bytes", db.upload_bytes(DAY).await)?,
        600
    )?;
    that(
        "released bytes can be used again",
        ok("reserve", db.reserve_upload_bytes(DAY, 400, 1000).await)?,
    )?;
    ok("release", db.release_upload_bytes(DAY, 5000).await)?;
    eq!(
        "release stops at 0",
        ok("upload_bytes", db.upload_bytes(DAY).await)?,
        0
    )?;
    ok(
        "release unknown day",
        db.release_upload_bytes(DAY + 9, 10).await,
    )?;
    eq!(
        "release made no row",
        ok("upload_bytes", db.upload_bytes(DAY + 9).await)?,
        0
    )?;
    eq!(
        "other day untouched",
        ok("upload_bytes", db.upload_bytes(DAY + 1).await)?,
        1000
    )?;
    Ok(())
}

/// `top_tags`: nothing on an empty store; unused tags only set `more`; posts of kind post
/// that are not trashed count, ordered by count then name; at most `TOP_TAGS` answered.
pub async fn top_tags_counts<S: Store>(db: &S) -> Check {
    let names = async || {
        let (used, more) = ok("top_tags", db.top_tags().await)?;
        let got: Vec<(String, i64, bool)> = used
            .into_iter()
            .map(|u| (u.tag.name, u.posts, u.capped))
            .collect();
        Ok::<_, String>((got, more))
    };
    eq!("empty store", names().await?, (vec![], false))?;
    let alice = user(db, "alice").await?;
    let tag = async |slug: &str| {
        ok(
            "ensure_tag",
            db.ensure_tag(slug, &slug.to_uppercase()).await,
        )
    };
    let (ta, tb, tc, td) = (
        tag("a").await?,
        tag("b").await?,
        tag("c").await?,
        tag("d").await?,
    );
    eq!("unused tags", names().await?, (vec![], true))?;

    let mut seq = 0;
    let mut tagged = async |tags: Vec<TagId>, kind: PostKind, status: PostStatus| {
        seq += 1;
        let mut new = post(alice, "en", &format!("p{seq}"), status);
        new.kind = kind;
        new.tag_ids = tags;
        save(db, new).await
    };
    tagged(vec![ta, tb], PostKind::Post, PostStatus::Draft).await?;
    tagged(vec![ta], PostKind::Post, PostStatus::Published).await?;
    tagged(vec![ta, td], PostKind::Post, PostStatus::Scheduled).await?;
    let gone = tagged(vec![tb], PostKind::Post, PostStatus::Published).await?;
    tagged(vec![tc], PostKind::Page, PostStatus::Published).await?;
    ok("trash_post", db.trash_post(gone, T0 + 1).await)?;
    let row = |name: &str, n: i64| (name.to_owned(), n, false);
    eq!(
        "counted, ordered, pages and trash left out",
        names().await?,
        (vec![row("A", 3), row("B", 1), row("D", 1)], true)
    )?;

    let mut extra = Vec::new();
    for i in 0..8 {
        extra.push(tag(&format!("x{i}")).await?);
    }
    tagged(extra, PostKind::Post, PostStatus::Draft).await?;
    let (got, more) = names().await?;
    eq!(
        "capped at TOP_TAGS",
        (got.len(), more),
        (crate::TOP_TAGS, true)
    )?;
    eq!("most used first", got[0].clone(), row("A", 3))
}

/// `top_tags` ties: equal hits pick the lower tag ids as candidates, equal counts sort by name
/// (then id), in every store. Names run against ids so the two rules give different answers.
pub async fn top_tags_ties<S: Store>(db: &S) -> Check {
    let alice = user(db, "alice").await?;
    let mut ids = Vec::new();
    for i in 1..=14 {
        let id = ok(
            "ensure_tag",
            db.ensure_tag(&format!("t{i:02}"), &format!("N{:02}", 15 - i))
                .await,
        )?;
        ids.push(id);
    }
    let mut p = post(alice, "en", "all-tags", PostStatus::Draft);
    p.tag_ids = ids;
    save(db, p).await?;
    let (used, more) = ok("top_tags", db.top_tags().await)?;
    let names: Vec<String> = used.iter().map(|u| u.tag.name.clone()).collect();
    // Candidates: the 12 lowest ids (names N14..N03); answered: the first 8 of those by name.
    let want: Vec<String> = (3..=10).map(|n| format!("N{n:02}")).collect();
    eq!("ties", (names, more), (want, true))
}

/// `tags_by_ids`: the asked tags in any order, unknown ids skipped, none for none, at most
/// `TAGS_BY_IDS_MAX` read.
pub async fn tags_by_ids<S: Store>(db: &S) -> Check {
    let a = ok("ensure a", db.ensure_tag("a", "A").await)?;
    let b = ok("ensure b", db.ensure_tag("b", "B").await)?;
    let mut got: Vec<TagId> = ok("tags_by_ids", db.tags_by_ids(&[b, TagId(999_999), a]).await)?
        .iter()
        .map(|t| t.id)
        .collect();
    got.sort_by_key(|t| t.0);
    let mut want = vec![a, b];
    want.sort_by_key(|t| t.0);
    eq!("tags_by_ids", got, want)?;
    eq!(
        "tags_by_ids none",
        ok("tags_by_ids", db.tags_by_ids(&[]).await)?.len(),
        0
    )?;
    // Past the cap the rest is ignored: `b` beyond it is not read.
    let mut long = vec![a; crate::TAGS_BY_IDS_MAX];
    long.push(b);
    let past = ok("tags_by_ids long", db.tags_by_ids(&long).await)?;
    eq!("tags_by_ids cap", past.iter().any(|t| t.id == b), false)?;
    Ok(())
}
