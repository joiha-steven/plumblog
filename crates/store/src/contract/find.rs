//! Reader search and redirects. Vietnamese is escaped because source must be ASCII:
//! "\u{0110}\u{00E0} L\u{1EA1}t" is "Da Lat" with its marks, "\u{0111}\u{01B0}\u{1EDD}ng"
//! is "duong" (street) with a stroked d, "d\u{01B0}\u{1EDD}ng" the same with a plain d, and
//! "NG\u{01AF}\u{1EDC}I" is "NGUOI" (person) in capitals.

use plumblog_model::{ErrorCode, PostId};

use super::kit::{Check, Got, T0, eq, fails, ok, post, save, update, user};
use crate::{PostStatus, Store};

const TITLE: &str = "\u{0110}\u{00E0} L\u{1EA1}t";
const BODY: &str =
    "Con \u{0111}\u{01B0}\u{1EDD}ng NG\u{01AF}\u{1EDC}I d\u{01B0}\u{1EDD}ng tr\u{01B0}\u{1EDB}c";

async fn hits<S: Store>(db: &S, lang: &str, q: &str) -> Got<Vec<PostId>> {
    Ok(ok(&format!("search {q:?}"), db.search(lang, q, 100).await)?
        .iter()
        .map(|p| p.id)
        .collect())
}

pub async fn search_vietnamese<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let mut p = post(u, "vi", "da-lat", PostStatus::Published);
    p.title = TITLE.into();
    p.search_text = BODY.into();
    let id = save(db, p).await?;
    let one = vec![id];
    for q in [
        "duong",
        "da lat",
        "DA LAT",
        "nguoi",
        "\u{0110}\u{01B0}\u{1EDD}ng",
        "\u{0111}\u{00E0}",
        "NG\u{01AF}\u{1EDC}I",
        "lat duong",
    ] {
        eq!(
            &format!("search {q:?}"),
            hits(db, "vi", q).await?,
            one.clone(),
        )?;
    }
    eq!("prefix", hits(db, "vi", "ngu").await?, one.clone())?;
    eq!(
        "prefix of title word",
        hits(db, "vi", "la").await?,
        one.clone(),
    )?;
    eq!(
        "every word must match",
        hits(db, "vi", "da xyz").await?,
        Vec::new(),
    )?;
    eq!(
        "infix is not a prefix",
        hits(db, "vi", "uong").await?,
        Vec::new(),
    )?;
    eq!(
        "other lang: the vi-only post stands for its group",
        hits(db, "en", "duong").await?,
        one,
    )
}

pub async fn search_scope_and_order<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let mut ids = Vec::new();
    for (slug, at) in [("a", 100), ("b", 300), ("c", 300), ("d", 200)] {
        let mut p = post(u, "vi", slug, PostStatus::Published);
        p.published_at = Some(at);
        p.search_text = "common words".into();
        ids.push((at, save(db, p).await?));
    }
    for (slug, status) in [
        ("draft", PostStatus::Draft),
        ("sched", PostStatus::Scheduled),
    ] {
        let mut p = post(u, "vi", slug, status);
        p.search_text = "common words".into();
        save(db, p).await?;
    }
    let mut trashed = post(u, "vi", "trashed", PostStatus::Published);
    trashed.search_text = "common words".into();
    let t = save(db, trashed).await?;
    ok("trash_post", db.trash_post(t, T0).await)?;
    // A translation of `a`: vi lists `a` for that group, never the en row.
    let mut en = post(u, "en", "en", PostStatus::Published);
    en.search_text = "common words".into();
    en.translation_group = Some(ids[0].1);
    save(db, en).await?;

    ids.sort_unstable_by(|a, b| b.cmp(a));
    let want: Vec<PostId> = ids.iter().map(|x| x.1).collect();
    eq!(
        "only published, only vi, newest first (published_at, id)",
        hits(db, "vi", "common").await?,
        want.clone(),
    )?;
    let first2 = ok("search", db.search("vi", "common", 2).await)?;
    eq!(
        "limit",
        first2.iter().map(|p| p.id).collect::<Vec<_>>(),
        want[..2].to_vec(),
    )?;
    eq!(
        "limit 0",
        ok("search", db.search("vi", "common", 0).await)?.len(),
        0,
    )?;
    // The index follows saves: old words go, new words come.
    let (_, first) = ids[0];
    let got = ok("get_post", db.get_post(first).await)?;
    let mut p = post(u, "vi", &got.slug, PostStatus::Published);
    p.published_at = got.published_at;
    p.search_text = "fresh".into();
    save(db, update(db, first, p).await?).await?;
    eq!(
        "new text found",
        hits(db, "vi", "fresh").await?,
        vec![first]
    )?;
    eq!(
        "old text gone",
        hits(db, "vi", "common").await?,
        want[1..].to_vec(),
    )
}

/// FTS syntax and punctuation are plain text: never an error, never a different meaning.
pub async fn search_hostile_input<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let mut p = post(u, "vi", "x", PostStatus::Published);
    p.title = "Near or far".into();
    p.search_text = "x marks the spot".into();
    let id = save(db, p).await?;
    for q in ["", "   ", "\"", "*", "!!!", "-", "\"\"*", "()", "^", ":"] {
        eq!(
            &format!("search {q:?}"),
            hits(db, "vi", q).await?,
            Vec::new(),
        )?;
    }
    for q in [
        "-x",
        "x*",
        "\"x",
        "NEAR(",
        "near(x",
        "OR",
        "x OR",
        "x AND spot",
        "x:spot",
    ] {
        hits(db, "vi", q).await?;
    }
    eq!("-x is the word x", hits(db, "vi", "-x").await?, vec![id])?;
    eq!(
        "OR is a word, not an operator",
        hits(db, "vi", "or").await?,
        vec![id],
    )?;
    eq!(
        "x OR nothing is still AND",
        hits(db, "vi", "x OR zzz").await?,
        Vec::new(),
    )?;
    eq!(
        "NEAR( is the word near",
        hits(db, "vi", "NEAR(").await?,
        vec![id],
    )
}

pub async fn redirects_round_trip<S: Store>(db: &S) -> Check {
    ok("put_redirect", db.put_redirect("/b", "/x", 10).await)?;
    ok("put_redirect", db.put_redirect("/a", "/x", 11).await)?;
    eq!(
        "find_redirect",
        ok("find_redirect", db.find_redirect("/a").await)?,
        Some("/x".into()),
    )?;
    eq!(
        "find_redirect unknown",
        ok("find_redirect", db.find_redirect("/zz").await)?,
        None,
    )?;
    let hit = |to: &str, refused| {
        Some(crate::RedirectHit {
            to: to.into(),
            refused,
        })
    };
    eq!(
        "find_redirect_hit: exact row, then the other spelling, none",
        (
            ok("hit", db.find_redirect_hit("/a", "en").await)?,
            ok("hit", db.find_redirect_hit("/en/b", "en").await)?,
            ok("hit", db.find_redirect_hit("/zz", "en").await)?,
        ),
        (hit("/x", false), hit("/x", false), None),
    )?;
    ok("upsert", db.put_redirect("/a", "/y", 12).await)?;
    let list = ok("list_redirects", db.list_redirects().await)?;
    eq!(
        "list by from_path, upserted",
        list.iter()
            .map(|r| (r.from_path.as_str(), r.to_path.as_str(), r.created_at))
            .collect::<Vec<_>>(),
        vec![("/a", "/y", 12), ("/b", "/x", 10)],
    )?;
    fails(
        "from == to",
        db.put_redirect("/q", "/q", 13).await,
        ErrorCode::InvalidInput,
    )?;
    ok("delete_redirect", db.delete_redirect("/a").await)?;
    eq!(
        "deleted",
        ok("find_redirect", db.find_redirect("/a").await)?,
        None,
    )?;
    ok("delete_redirect absent", db.delete_redirect("/a").await)?;
    eq!(
        "one left",
        ok("list_redirects", db.list_redirects().await)?.len(),
        1,
    )
}

/// No chains (`a -> b -> c` becomes `a -> c`) and no loops (`b -> a` drops `a -> b`).
pub async fn redirect_chains_and_loops<S: Store>(db: &S) -> Check {
    ok("put a->b", db.put_redirect("/a", "/b", 1).await)?;
    ok("put b->c", db.put_redirect("/b", "/c", 2).await)?;
    let pairs = |v: Vec<crate::Redirect>| {
        v.into_iter()
            .map(|r| (r.from_path, r.to_path))
            .collect::<Vec<_>>()
    };
    let p = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    eq!(
        "chain collapsed",
        pairs(ok("list_redirects", db.list_redirects().await)?),
        vec![p("/a", "/c"), p("/b", "/c")],
    )?;
    ok("put c->a", db.put_redirect("/c", "/a", 3).await)?;
    eq!(
        "loop removed",
        pairs(ok("list_redirects", db.list_redirects().await)?),
        vec![p("/b", "/a"), p("/c", "/a")],
    )
}

/// One URL, one row: trailing slash, percent-encoding case and the default language's
/// `/<lang>/<slug>` spelling all meet in the form the reader serves.
pub async fn redirect_paths_are_canonical<S: Store>(db: &S) -> Check {
    ok("put", db.put_redirect("/en/p", "/q/", 1).await)?;
    ok("put again", db.put_redirect("/p", "/r", 2).await)?;
    ok(
        "put raw",
        db.put_redirect("/b\u{e0}i/", "/c%c3%a0", 3).await,
    )?;
    ok(
        "put keeps the target",
        db.put_redirect("/s", "/vi/", 4).await,
    )?;
    ok(
        "put keeps a query",
        db.put_redirect("/t", "/search?q=a/", 5).await,
    )?;
    let rows = ok("list", db.list_redirects().await)?;
    eq!(
        "rows: from normalized, to only encoded",
        rows.iter()
            .map(|r| (r.from_path.as_str(), r.to_path.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("/b%C3%A0i", "/c%C3%A0"),
            ("/p", "/r"),
            ("/s", "/vi/"),
            ("/t", "/search?q=a/"),
        ],
    )?;
    fails(
        "same URL in both spellings",
        db.put_redirect("/en/z", "/z", 6).await,
        ErrorCode::InvalidInput,
    )?;
    ok(
        "delete by the other spelling",
        db.delete_redirect("/en/p").await,
    )?;
    eq!("deleted", ok("find", db.find_redirect("/p").await)?, None,)
}

/// Rows of a post's renames are keyed `/<lang>/<slug>` whatever the default language, so
/// changing `site_lang` later never changes what they mean; any language code the reader
/// accepts (digits included) is the default language everywhere.
pub async fn redirect_rows_survive_a_site_language_change<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let p = post(u, "en", "old", PostStatus::Published);
    let id = save(db, p.clone()).await?;
    let mut renamed = update(db, id, p).await?;
    renamed.slug = "new".into();
    save(db, renamed).await?;
    let hit = |to: &str| {
        Some(crate::RedirectHit {
            to: to.into(),
            refused: false,
        })
    };
    eq!(
        "stored with the language",
        ok("find", db.find_redirect("/en/old").await)?,
        Some("/en/new".into()),
    )?;
    ok("lang", db.put_setting("site_lang", "\"vi\"", 1).await)?;
    eq!(
        "old URL still reaches the en post under another default",
        (
            ok("hit", db.find_redirect_hit("/en/old", "vi").await)?,
            ok("hit", db.find_redirect_hit("/old", "vi").await)?,
        ),
        (hit("/en/new"), None),
    )?;
    // A language code with digits is a language everywhere (`es-419`).
    ok("lang", db.put_setting("site_lang", "\"es-419\"", 2).await)?;
    ok("owner row", db.put_redirect("/es-419/o", "/z", 3).await)?;
    ok("owner row", db.put_redirect("/o", "/y", 4).await)?;
    let rows = ok("list", db.list_redirects().await)?;
    eq!(
        "es-419 is the default: /o and /es-419/o are one row",
        rows.iter()
            .filter(|r| r.from_path.ends_with("/o"))
            .map(|r| (r.from_path.as_str(), r.to_path.as_str()))
            .collect::<Vec<_>>(),
        vec![("/o", "/y")],
    )?;
    let q = post(u, "es-419", "o", PostStatus::Published);
    save(db, q).await?;
    eq!(
        "a live es-419 post takes the root path",
        ok("find", db.find_redirect("/o").await)?,
        None,
    )?;
    // Values the reader rejects fall back to `en` here too, in Rust and in the SQL.
    for (i, bad) in [
        "\"ES\"",
        "\"e\"",
        "\"es-4\"",
        "\"abcd\"",
        "\"es--419\"",
        "\"es-419-\"",
        "\"es-123456789\"",
        "42",
    ]
    .into_iter()
    .enumerate()
    {
        let slug = format!("bad{i}");
        ok("lang", db.put_setting("site_lang", bad, 10).await)?;
        ok(
            "owner row",
            db.put_redirect(&format!("/{slug}"), "/z", 11).await,
        )?;
        save(db, post(u, "en", &slug, PostStatus::Published)).await?;
        eq!(
            &format!("site_lang {bad} falls back to en: the en post takes /{slug}"),
            ok("find", db.find_redirect(&format!("/{slug}")).await)?,
            None,
        )?;
    }
    Ok(())
}

/// Rows older builds could have written (chains, cycles, both spellings) are followed up to
/// five hops, in one lookup, identically on every store.
pub async fn redirect_lookup_follows_chains<S: Store>(db: &S) -> Check {
    let hit = |to: &str, refused| {
        Some(crate::RedirectHit {
            to: to.into(),
            refused,
        })
    };
    let find = |p: &'static str| async move { ok("hit", db.find_redirect_hit(p, "en").await) };
    // A 2-step owner chain in the old form, and one that crosses spellings.
    ok("raw", db.put_redirect_raw("/a", "/b", 1).await)?;
    ok("raw", db.put_redirect_raw("/b", "/c", 1).await)?;
    ok("raw", db.put_redirect_raw("/x", "/y", 1).await)?;
    ok("raw", db.put_redirect_raw("/en/y", "/en/z", 1).await)?;
    eq!(
        "2-step chain answers the last target",
        (find("/a").await?, find("/b").await?, find("/c").await?),
        (hit("/c", false), hit("/c", false), None),
    )?;
    eq!(
        "a chain through the other spelling",
        find("/x").await?,
        hit("/en/z", false),
    )?;
    // 5 hops are followed, 6 are refused.
    for (i, (f, t)) in [
        ("/h1", "/h2"),
        ("/h2", "/h3"),
        ("/h3", "/h4"),
        ("/h4", "/h5"),
        ("/h5", "/h6"),
    ]
    .into_iter()
    .enumerate()
    {
        ok(
            "raw",
            db.put_redirect_raw(f, t, 2 + i64::try_from(i).unwrap_or(0))
                .await,
        )?;
    }
    eq!("5 hops", find("/h1").await?, hit("/h6", false))?;
    ok("raw", db.put_redirect_raw("/h6", "/h7", 9).await)?;
    eq!(
        "6 hops refused",
        find("/h1").await?.map(|h| h.refused),
        Some(true),
    )?;
    eq!(
        "5 hops from the second row still fine",
        find("/h2").await?,
        hit("/h7", false),
    )?;
    // Cycles, also through the other spelling.
    ok("raw", db.put_redirect_raw("/p", "/q", 1).await)?;
    ok("raw", db.put_redirect_raw("/q", "/p", 1).await)?;
    ok("raw", db.put_redirect_raw("/m", "/n", 1).await)?;
    ok("raw", db.put_redirect_raw("/en/n", "/en/m", 1).await)?;
    eq!(
        "cycles are refused",
        (
            find("/p").await?.map(|h| h.refused),
            find("/m").await?.map(|h| h.refused),
        ),
        (Some(true), Some(true)),
    )
}

/// Writing a row rewrites every row that pointed at its `from`, in either spelling.
pub async fn redirect_write_collapses_chains_across_spellings<S: Store>(db: &S) -> Check {
    ok("raw", db.put_redirect_raw("/a", "/b", 1).await)?;
    ok("raw", db.put_redirect_raw("/en/d", "/en/b", 1).await)?;
    ok("put", db.put_redirect("/en/b", "/en/c", 2).await)?;
    let rows = ok("list", db.list_redirects().await)?;
    eq!(
        "rows that pointed at /b now point at /en/c",
        rows.iter()
            .map(|r| (r.from_path.as_str(), r.to_path.as_str()))
            .collect::<Vec<_>>(),
        vec![("/a", "/en/c"), ("/en/b", "/en/c"), ("/en/d", "/en/c")],
    )
}

/// Owner row `/a -> /b`, then post `b` renamed to `a`, then trashed: the old URLs never
/// point at each other.
pub async fn redirect_owner_row_rename_trash_no_loop<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let p = post(u, "en", "b", PostStatus::Published);
    let id = save(db, p.clone()).await?;
    ok("owner row", db.put_redirect("/a", "/b", 1).await)?;
    let mut renamed = update(db, id, p).await?;
    renamed.slug = "a".into();
    save(db, renamed).await?;
    eq!(
        "the live path took over",
        (
            ok("find", db.find_redirect("/a").await)?,
            ok("find", db.find_redirect("/en/b").await)?,
        ),
        (None, Some("/en/a".into())),
    )?;
    ok("trash", db.trash_post(id, 5).await)?;
    eq!(
        "no row away from the trashed path",
        ok("find", db.find_redirect("/a").await)?,
        None,
    )
}

/// Renaming a published post redirects the old path; renaming a draft does not.
pub async fn post_rename_redirects<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let p = post(u, "vi", "one", PostStatus::Published);
    let id = save(db, p.clone()).await?;
    let mut two = update(db, id, p.clone()).await?;
    two.slug = "two".into();
    save(db, two.clone()).await?;
    eq!(
        "old path redirects",
        ok("find_redirect", db.find_redirect("/vi/one").await)?,
        Some("/vi/two".into()),
    )?;
    let mut three = update(db, id, two.clone()).await?;
    three.slug = "three".into();
    save(db, three.clone()).await?;
    eq!(
        "chain collapsed on second rename",
        (
            ok("find_redirect", db.find_redirect("/vi/one").await)?,
            ok("find_redirect", db.find_redirect("/vi/two").await)?,
        ),
        (Some("/vi/three".into()), Some("/vi/three".into())),
    )?;
    let mut back = update(db, id, three).await?;
    back.slug = "one".into();
    save(db, back).await?;
    eq!(
        "renaming back frees the path",
        ok("find_redirect", db.find_redirect("/vi/one").await)?,
        None,
    )?;
    eq!(
        "others follow",
        ok("find_redirect", db.find_redirect("/vi/three").await)?,
        Some("/vi/one".into()),
    )?;
    let d = post(u, "vi", "draft-a", PostStatus::Draft);
    let did = save(db, d.clone()).await?;
    let mut moved = update(db, did, d).await?;
    moved.slug = "draft-b".into();
    save(db, moved).await?;
    eq!(
        "renaming a draft adds no redirect",
        ok("find_redirect", db.find_redirect("/vi/draft-a").await)?,
        None,
    )
}

/// A draft or scheduled post on a redirected path keeps the redirect; going live removes it.
pub async fn redirect_kept_until_live<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    ok(
        "put_redirect",
        db.put_redirect("/vi/old", "/vi/elsewhere", 1).await,
    )?;
    let d = post(u, "vi", "old", PostStatus::Draft);
    let id = save(db, d.clone()).await?;
    eq!(
        "draft keeps the redirect",
        ok("find_redirect", db.find_redirect("/vi/old").await)?,
        Some("/vi/elsewhere".into()),
    )?;
    save(
        db,
        update(db, id, post(u, "vi", "old", PostStatus::Published)).await?,
    )
    .await?;
    eq!(
        "published save removes it",
        ok("find_redirect", db.find_redirect("/vi/old").await)?,
        None,
    )?;

    ok(
        "put_redirect",
        db.put_redirect("/vi/later", "/vi/elsewhere", 1).await,
    )?;
    let mut sch = post(u, "vi", "later", PostStatus::Scheduled);
    sch.published_at = Some(5000);
    save(db, sch).await?;
    eq!(
        "scheduled keeps the redirect",
        ok("find_redirect", db.find_redirect("/vi/later").await)?,
        Some("/vi/elsewhere".into()),
    )?;
    ok("publish_due", db.publish_due(4999, 100).await)?;
    eq!(
        "not yet due keeps it",
        ok("find_redirect", db.find_redirect("/vi/later").await)?,
        Some("/vi/elsewhere".into()),
    )?;
    ok("publish_due", db.publish_due(5000, 100).await)?;
    eq!(
        "publish_due removes it",
        ok("find_redirect", db.find_redirect("/vi/later").await)?,
        None,
    )?;
    eq!(
        "no redirect left",
        ok("list_redirects", db.list_redirects().await)?.len(),
        0,
    )
}

/// A post restored to published takes its path back from a redirect; one restored to draft
/// leaves the redirect working.
pub async fn restore_removes_redirect<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let live = save(db, post(u, "vi", "live", PostStatus::Published)).await?;
    let draft = save(db, post(u, "vi", "draft", PostStatus::Draft)).await?;
    ok("trash_post", db.trash_post(live, T0 + 1).await)?;
    ok("trash_post", db.trash_post(draft, T0 + 1).await)?;
    ok(
        "put_redirect",
        db.put_redirect("/vi/live", "/vi/x", T0 + 2).await,
    )?;
    ok(
        "put_redirect",
        db.put_redirect("/vi/draft", "/vi/y", T0 + 2).await,
    )?;
    ok("restore_post", db.restore_post(draft, T0 + 3).await)?;
    eq!(
        "restore to draft keeps the redirect",
        ok("find_redirect", db.find_redirect("/vi/draft").await)?,
        Some("/vi/y".into()),
    )?;
    ok("restore_post", db.restore_post(live, T0 + 3).await)?;
    eq!(
        "restore to published removes it",
        ok("find_redirect", db.find_redirect("/vi/live").await)?,
        None,
    )?;
    eq!(
        "only the draft's redirect is left",
        ok("list_redirects", db.list_redirects().await)?.len(),
        1,
    )
}

async fn redirect_lines<S: Store>(db: &S) -> Got<Vec<String>> {
    Ok(ok("list_redirects", db.list_redirects().await)?
        .into_iter()
        .map(|r| format!("{} -> {}", r.from_path, r.to_path))
        .collect())
}

/// After mai -> mai-tran -> mai-t: every old author URL reaches the last page in one lookup.
async fn author_chain_hits<S: Store>(db: &S) -> Check {
    let hit = |to: &str| {
        Some(crate::RedirectHit {
            to: to.to_owned(),
            refused: false,
        })
    };
    eq!(
        "a -> b -> c: the root, default-prefixed and other-language URLs of the first slug all reach the last in one lookup",
        (
            ok("hit", db.find_redirect_hit("/author/mai", "en").await)?,
            ok("hit", db.find_redirect_hit("/en/author/mai", "en").await)?,
            ok("hit", db.find_redirect_hit("/author/mai-tran", "en").await)?,
            ok("hit", db.find_redirect_hit("/vi/author/mai", "en").await)?,
        ),
        (
            hit("/en/author/mai-t"),
            hit("/en/author/mai-t"),
            hit("/en/author/mai-t"),
            hit("/vi/author/mai-t"),
        ),
    )
}

/// After mai -> mai-tran -> mai-t -> mai: no row from mai, the others point at it, no loop.
async fn author_renamed_back<S: Store>(db: &S) -> Check {
    eq!(
        "renamed back (a -> b -> a): no row from a, the others point at a, no loop",
        (
            redirect_lines(db)
                .await?
                .iter()
                .filter(|l| l.contains("author/mai-tran") || l.contains("author/mai-t"))
                .cloned()
                .collect::<Vec<_>>(),
            ok("hit", db.find_redirect_hit("/author/mai", "en").await)?,
            ok("hit", db.find_redirect_hit("/author/mai-t", "en").await)?,
        ),
        (
            [
                "/en/author/mai-t -> /en/author/mai",
                "/en/author/mai-tran -> /en/author/mai",
                "/vi/author/mai-t -> /vi/author/mai",
                "/vi/author/mai-tran -> /vi/author/mai",
            ]
            .map(str::to_owned)
            .to_vec(),
            None,
            Some(crate::RedirectHit {
                to: "/en/author/mai".to_owned(),
                refused: false,
            }),
        ),
    )
}

/// A user's slug change keeps their old author URLs working: one redirect per author page
/// that existed (each language with published posts, no root row), chains collapse, and
/// a draft-only author or an unchanged slug writes nothing.
pub async fn author_slug_change_redirects<S: Store>(db: &S) -> Check {
    let mai = user(db, "mai").await?;
    let bob = user(db, "bob").await?;
    let mut en = post(mai, "en", "a1", PostStatus::Published);
    en.published_at = Some(1);
    save(db, en).await?;
    let mut vi = post(mai, "vi", "a2", PostStatus::Published);
    vi.published_at = Some(1);
    save(db, vi).await?;
    save(db, post(bob, "en", "b1", PostStatus::Draft)).await?;
    let profile = |slug: &str, login: &str| crate::ProfileUpdate {
        login: login.to_owned(),
        slug: slug.to_owned(),
        display_name: "Mai".to_owned(),
        bio: String::new(),
    };
    ok(
        "same slug",
        db.update_profile(mai, profile("mai", "mai"), 5).await,
    )?;
    eq!(
        "an unchanged slug writes nothing",
        redirect_lines(db).await?.len(),
        0
    )?;
    ok(
        "rename",
        db.update_profile(mai, profile("mai-tran", "mai"), 6).await,
    )?;
    eq!(
        "old author URLs redirect per language with posts, the default language included, and no root row",
        redirect_lines(db).await?,
        [
            "/en/author/mai -> /en/author/mai-tran",
            "/vi/author/mai -> /vi/author/mai-tran",
        ]
        .map(str::to_owned)
        .to_vec()
    )?;
    ok(
        "rename again",
        db.update_profile(mai, profile("mai-t", "mai"), 7).await,
    )?;
    eq!(
        "no chains: the first rows follow the author",
        redirect_lines(db).await?,
        [
            "/en/author/mai -> /en/author/mai-t",
            "/en/author/mai-tran -> /en/author/mai-t",
            "/vi/author/mai -> /vi/author/mai-t",
            "/vi/author/mai-tran -> /vi/author/mai-t",
        ]
        .map(str::to_owned)
        .to_vec()
    )?;
    author_chain_hits(db).await?;
    ok(
        "back",
        db.update_profile(mai, profile("mai", "mai"), 8).await,
    )?;
    eq!(
        "going back to an old slug drops its rows (no loops)",
        redirect_lines(db)
            .await?
            .iter()
            .filter(|p| p.starts_with("/en/author/mai ") || p.starts_with("/vi/author/mai "))
            .count(),
        0
    )?;
    author_renamed_back(db).await?;
    ok(
        "draft-only author",
        db.update_profile(bob, profile("robert", "bob"), 9).await,
    )?;
    eq!(
        "an author with no published post gets no rows",
        redirect_lines(db)
            .await?
            .iter()
            .filter(|p| p.contains("robert"))
            .count(),
        0
    )?;
    eq!(
        "no root row is ever written",
        redirect_lines(db)
            .await?
            .iter()
            .filter(|p| p.starts_with("/author/"))
            .count(),
        0
    )
}

/// A post's rows and an author's rows share slugs under different prefixes (`/vi/x`,
/// `/vi/author/x`; `/en/x`, `/en/author/x`) and never touch each other: both go through
/// `put_redirect`, whose chain and loop removal compares whole paths.
pub async fn redirect_post_and_author_rows_are_independent<S: Store>(db: &S) -> Check {
    let x = user(db, "x").await?;
    let mut en = post(x, "en", "x", PostStatus::Published);
    en.published_at = Some(1);
    let en_id = save(db, en.clone()).await?;
    let mut vi = post(x, "vi", "x", PostStatus::Published);
    vi.published_at = Some(1);
    let vi_id = save(db, vi.clone()).await?;
    for (id, p) in [(en_id, en), (vi_id, vi)] {
        let mut renamed = update(db, id, p).await?;
        renamed.slug = "y".into();
        save(db, renamed).await?;
    }
    ok(
        "author renamed",
        db.update_profile(
            x,
            crate::ProfileUpdate {
                login: "x".into(),
                slug: "z".into(),
                display_name: "X".into(),
                bio: String::new(),
            },
            5,
        )
        .await,
    )?;
    eq!(
        "four rows, none rewritten by the other kind",
        redirect_lines(db).await?,
        [
            "/en/author/x -> /en/author/z",
            "/en/x -> /en/y",
            "/vi/author/x -> /vi/author/z",
            "/vi/x -> /vi/y",
        ]
        .map(str::to_owned)
        .to_vec(),
    )?;
    let to = |p: &'static str| async move {
        Ok::<_, String>(ok("hit", db.find_redirect_hit(p, "en").await)?.map(|h| (h.to, h.refused)))
    };
    eq!(
        "each URL reaches its own page",
        (
            to("/x").await?,
            to("/author/x").await?,
            to("/vi/x").await?,
            to("/vi/author/x").await?,
        ),
        (
            Some(("/en/y".to_owned(), false)),
            Some(("/en/author/z".to_owned(), false)),
            Some(("/vi/y".to_owned(), false)),
            Some(("/vi/author/z".to_owned(), false)),
        ),
    )
}

/// When both spellings of a URL have a row (an owner's `/x` and an old `/en/x`), the exact
/// spelling wins on every store.
pub async fn redirect_exact_spelling_wins<S: Store>(db: &S) -> Check {
    ok("raw", db.put_redirect_raw("/x", "/a", 1).await)?;
    ok("raw", db.put_redirect_raw("/en/x", "/b", 1).await)?;
    let to = |p: &'static str| async move {
        Ok::<_, String>(ok("hit", db.find_redirect_hit(p, "en").await)?.map(|h| h.to))
    };
    eq!(
        "the row of the requested spelling answers",
        (to("/x").await?, to("/en/x").await?),
        (Some("/a".to_owned()), Some("/b".to_owned())),
    )
}

/// An owner cannot redirect away from the path of a published post, in either spelling; a
/// draft's path or another language's is free.
pub async fn redirect_from_a_live_post_is_refused<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    save(db, post(u, "en", "live", PostStatus::Published)).await?;
    save(db, post(u, "vi", "song", PostStatus::Published)).await?;
    save(db, post(u, "en", "draft", PostStatus::Draft)).await?;
    for from in ["/live", "/en/live", "/live/", "/vi/song"] {
        fails(
            &format!("redirect from {from}"),
            db.put_redirect(from, "/z", 1).await,
            ErrorCode::RedirectFromLive,
        )?;
    }
    for from in ["/draft", "/vi/live", "/song", "/author/live"] {
        ok(
            &format!("redirect from {from}"),
            db.put_redirect(from, "/z", 2).await,
        )?;
    }
    eq!(
        "refused rows were not written",
        ok("list", db.list_redirects().await)?.len(),
        4,
    )
}

/// Rows into a trashed post stay (a restore brings the page back); deleting the post for good
/// removes them, whichever spelling they point at.
pub async fn redirect_rows_follow_a_posts_trash_and_delete<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let p = post(u, "en", "a", PostStatus::Published);
    let id = save(db, p.clone()).await?;
    let mut moved = update(db, id, p).await?;
    moved.slug = "b".into();
    save(db, moved).await?;
    ok("owner row", db.put_redirect("/old", "/b", 3).await)?;
    let rows = |label: &'static str| async move {
        Ok::<_, String>(
            ok(label, db.list_redirects().await)?
                .into_iter()
                .map(|r| r.from_path)
                .collect::<Vec<_>>(),
        )
    };
    eq!(
        "rows to /b",
        rows("list").await?,
        vec!["/en/a".to_owned(), "/old".to_owned()]
    )?;
    ok("trash", db.trash_post(id, 4).await)?;
    eq!("kept while trashed", rows("list").await?.len(), 2)?;
    ok("restore", db.restore_post(id, 5).await)?;
    eq!("kept after a restore", rows("list").await?.len(), 2)?;
    ok("trash", db.trash_post(id, 6).await)?;
    ok("delete", db.delete_post(id).await)?;
    eq!("gone with the post", rows("list").await?.len(), 0)
}

/// A rename that read the slug before another rename landed (a -> b, then a -> c written as if
/// it still saw `a`): its guard changes nothing, the slug is read again (`b`), and the rows end
/// as a -> c and b -> c, so no old author URL is a 404.
pub async fn author_rename_with_a_stale_slug_retries<S: Store>(db: &S) -> Check {
    let mai = user(db, "mai").await?;
    let mut en = post(mai, "en", "m1", PostStatus::Published);
    en.published_at = Some(1);
    save(db, en).await?;
    let profile = |slug: &str| crate::ProfileUpdate {
        login: "mai".to_owned(),
        slug: slug.to_owned(),
        display_name: "Mai".to_owned(),
        bio: String::new(),
    };
    ok("a -> b", db.update_profile(mai, profile("b"), 5).await)?;
    // `mai` is what the losing rename read; the slug is `b` now.
    let attempts = ok(
        "a -> c, stale",
        db.update_profile_stale(mai, profile("c"), 6, "mai").await,
    )?;
    eq!("the guard fired once, then the read was fresh", attempts, 2)?;
    eq!(
        "rows: both old slugs reach c",
        redirect_lines(db).await?,
        [
            "/en/author/b -> /en/author/c",
            "/en/author/mai -> /en/author/c",
        ]
        .map(str::to_owned)
        .to_vec(),
    )?;
    let to = |p: &'static str| async move {
        Ok::<_, String>(ok("hit", db.find_redirect_hit(p, "en").await)?.map(|h| (h.to, h.refused)))
    };
    eq!(
        "/author/b is not a 404",
        (to("/author/b").await?, to("/author/mai").await?),
        (
            Some(("/en/author/c".to_owned(), false)),
            Some(("/en/author/c".to_owned(), false)),
        ),
    )?;
    eq!(
        "a fresh read costs one attempt",
        ok(
            "c -> d",
            db.update_profile_stale(mai, profile("d"), 7, "c").await
        )?,
        1,
    )
}
