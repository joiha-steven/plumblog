//! D1-only cases (feature `contract-tests`), run by the `/__contract` route next to the shared
//! contract. They check the mechanics the shared suite cannot reach from outside: a guard
//! aborts its whole batch, and a save that read a row another request then changed writes
//! nothing and is retried on fresh data, a save from an older version of the same path
//! writes nothing, and a demotion prepared while another owner existed cannot leave none.

use plumblog_model::{PostId, Role, UserId};
use plumblog_store::{
    COUNT_CAP, CommentCounts, CommentStore, MAX_WEBHOOKS, MediaStore, NewPasskey, NewRevision,
    NewUser, NewWebhook, PasskeyStore, PostKind, PostStatus, PostStore, Proof, RedirectStore,
    SavePost, SettingsStore, SiteStore, TaxonomyStore, UserStore, WebhookStore,
};

use super::post_save::Old;
use super::{D1Store, Failure, SlugProbe, bound, guard, text};

pub const CASES: &[&str] = &[
    "d1_guard_aborts_whole_batch",
    "d1_stale_save_writes_nothing",
    "d1_stale_version_writes_nothing",
    "d1_slug_taken_while_off_writes_nothing",
    "d1_slug_settings_guards",
    "d1_slug_write_overtaken_by_a_switch",
    "d1_slug_guard_cause_is_asked_again",
    "d1_slug_guards_read_a_bounded_number_of_rows",
    "d1_last_owner_guard_in_batch",
    "d1_last_passkey_guard_in_batch",
    "d1_render_options_is_one_statement",
    "d1_comment_counts_read_a_bounded_number_of_rows",
    "d1_webhook_list_reads_one_delivery_per_webhook",
    "d1_upload_usage_reads_one_row",
    "d1_grouped_listings_read_a_bounded_number_of_rows",
];

/// `None` if `name` is not a D1-only case.
pub async fn run(name: &str, db: &D1Store) -> Option<Result<(), String>> {
    let out = match name {
        "d1_guard_aborts_whole_batch" => guard_aborts_whole_batch(db).await,
        "d1_stale_save_writes_nothing" => stale_save_writes_nothing(db).await,
        "d1_stale_version_writes_nothing" => stale_version_writes_nothing(db).await,
        "d1_slug_taken_while_off_writes_nothing" => slug_taken_while_off_writes_nothing(db).await,
        "d1_slug_settings_guards" => slug_settings_guards(db).await,
        "d1_slug_write_overtaken_by_a_switch" => slug_write_overtaken_by_a_switch(db).await,
        "d1_slug_guard_cause_is_asked_again" => slug_guard_cause_is_asked_again(db).await,
        "d1_slug_guards_read_a_bounded_number_of_rows" => slug_guard_rows_read(db).await,
        "d1_last_owner_guard_in_batch" => last_owner_guard_in_batch(db).await,
        "d1_last_passkey_guard_in_batch" => last_passkey_guard_in_batch(db).await,
        "d1_render_options_is_one_statement" => render_options_is_one_statement(db).await,
        "d1_comment_counts_read_a_bounded_number_of_rows" => comment_counts_bounded(db).await,
        "d1_webhook_list_reads_one_delivery_per_webhook" => webhook_list_bounded(db).await,
        "d1_upload_usage_reads_one_row" => upload_usage_one_row(db).await,
        "d1_grouped_listings_read_a_bounded_number_of_rows" => grouped_listings_bounded(db).await,
        _ => return None,
    };
    Some(out.map_err(|e| format!("{name}: {e}")))
}

fn check(what: &str, ok: bool) -> Result<(), String> {
    if ok { Ok(()) } else { Err(what.to_owned()) }
}

async fn guard_aborts_whole_batch(db: &D1Store) -> Result<(), String> {
    let put = db
        .stmt(
            "selftest_put",
            "INSERT INTO settings (key, value_json, updated_at) VALUES (?, '1', 0)",
            &[text("k")],
        )
        .map_err(|e| e.to_string())?;
    let never = guard(db, "selftest_guard", "0", &[]).map_err(|e| e.to_string())?;
    let out = db.batch_guarded("selftest", vec![put, never]).await;
    check(
        "a false guard is reported as Failure::Guard",
        matches!(out, Err(Failure::Guard)),
    )?;
    let left = db.get_setting("k").await.map_err(|e| e.to_string())?;
    check(
        "the statement before the guard was rolled back",
        left.is_none(),
    )?;
    let ok = guard(db, "selftest_guard", "1", &[]).map_err(|e| e.to_string())?;
    check(
        "a true guard lets the batch commit",
        db.batch_guarded("selftest", vec![ok]).await.is_ok(),
    )
}

fn live_post(author: UserId, slug: &str) -> SavePost {
    SavePost {
        id: None,
        expected_version: None,
        translation_group: None,
        kind: PostKind::Post,
        lang: "vi".to_owned(),
        slug: slug.to_owned(),
        status: PostStatus::Published,
        published_at: Some(1_000),
        author_id: author,
        title: slug.to_owned(),
        markdown: String::new(),
        html: String::new(),
        toc_json: "[]".to_owned(),
        excerpt: String::new(),
        excerpt_auto: Some(true),
        word_count: 0,
        reading_minutes: 0,
        pinned: false,
        comments_enabled: true,
        cover_media_id: None,
        series_id: None,
        series_position: None,
        word_goal: None,
        tag_ids: Vec::new(),
        media_ids: Vec::new(),
        search_text: String::new(),
        revision: None,
        client_id: None,
        now: 1_000,
    }
}

async fn owner(db: &D1Store, login: &str) -> Result<UserId, String> {
    db.create_user(NewUser {
        login: login.to_owned(),
        slug: login.to_owned(),
        display_name: login.to_owned(),
        bio: String::new(),
        role: Role::Owner,
        password_hash: None,
        created_at: 1_000,
    })
    .await
    .map_err(|e| e.to_string())
}

async fn stale_save_writes_nothing(db: &D1Store) -> Result<(), String> {
    let e = |e: plumblog_model::Error| e.to_string();
    let author = owner(db, "a").await?;
    let id: PostId = db.save_post(live_post(author, "now")).await.map_err(e)?;
    let v = db.content_version().await.map_err(e)?;
    // As if this request read the post before another request renamed it to /vi/now.
    let stale = Old {
        version: 1,
        status: PostStatus::Published,
        lang: "vi".to_owned(),
        slug: "before".to_owned(),
        kind: "post".to_owned(),
        group: id.0,
    };
    let mut next = live_post(author, "after");
    next.id = Some(id);
    next.expected_version = Some(1);
    let out = db.update_post(&next, id, &stale, &[], false).await;
    check(
        "a stale read fires the guard",
        matches!(out, Err(Failure::Guard)),
    )?;
    let post = db.get_post(id).await.map_err(e)?;
    check("the post is unchanged", post.slug == "now")?;
    check(
        "no redirect was written from the stale path",
        db.list_redirects().await.map_err(e)?.is_empty(),
    )?;
    check(
        "the version was not bumped",
        db.content_version().await.map_err(e)? == v,
    )?;
    // The public method re-reads and succeeds, redirecting from the path really there.
    db.save_post(next).await.map_err(e)?;
    check(
        "the retried save redirects from the real old path",
        db.find_redirect("/vi/now").await.map_err(e)?.as_deref() == Some("/vi/after"),
    )
}

/// Only the version tells the read apart from the row: status, lang and slug still match.
/// A refusal of `x` at slug, naming `holder`.
fn names_holder(x: &plumblog_model::Error, holder: PostId) -> bool {
    x.code == plumblog_model::ErrorCode::Conflict
        && x.field.as_deref() == Some("slug")
        && x.numbers.contains(&("post_id", holder.0))
}

/// Live posts at `slug`.
async fn live_at(db: &D1Store, slug: &str) -> Result<i64, String> {
    let e = |e: plumblog_model::Error| e.to_string();
    let s = db
        .stmt(
            "selftest_live_at",
            "SELECT COUNT(*) AS n FROM posts WHERE slug = ? AND status = 'published'",
            &[text(slug)],
        )
        .map_err(e)?;
    db.row(s)
        .await
        .map_err(e)?
        .ok_or("no count")?
        .int()
        .map_err(e)
}

/// Issue #304: the API checks a slug, then writes; two requests can both pass the check. These
/// calls skip the check (as the second of two racing requests does) and must still write
/// nothing while multilang is off: an insert, a publish, a router-owned slug and a restore.
async fn slug_taken_while_off_writes_nothing(db: &D1Store) -> Result<(), String> {
    use plumblog_model::ErrorCode;
    let e = |e: plumblog_model::Error| e.to_string();
    let author = owner(db, "a").await?;
    // Multilang is unset, so off.
    let held = db
        .save_post_queued(live_post(author, "dup"), &[])
        .await
        .map_err(e)?
        .id;
    let mut other = live_post(author, "dup");
    "en".clone_into(&mut other.lang);
    check(
        "an insert at a taken slug is a Conflict at slug naming the holder",
        db.save_post_queued(other.clone(), &[])
            .await
            .err()
            .is_some_and(|x| names_holder(&x, held)),
    )?;
    check("the insert wrote nothing", live_at(db, "dup").await? == 1)?;
    other.status = PostStatus::Draft;
    other.published_at = None;
    let draft = db.save_post_queued(other.clone(), &[]).await.map_err(e)?.id;
    check("a draft holds no address", live_at(db, "dup").await? == 1)?;
    other.id = Some(draft);
    other.expected_version = Some(1);
    other.status = PostStatus::Published;
    other.published_at = Some(1_000);
    check(
        "publishing at a taken slug is a Conflict naming the holder",
        db.save_post_queued(other, &[])
            .await
            .err()
            .is_some_and(|x| names_holder(&x, held)),
    )?;
    check("the publish wrote nothing", live_at(db, "dup").await? == 1)?;
    check(
        "the holder is untouched",
        db.get_post(held).await.map_err(e)?.version == 1,
    )?;
    check(
        "a live post at a router-owned slug is refused at slug",
        db.save_post_queued(live_post(author, "tag"), &[])
            .await
            .err()
            .is_some_and(|x| {
                x.code == ErrorCode::InvalidInput && x.field.as_deref() == Some("slug")
            }),
    )?;
    check(
        "nothing was written at /tag",
        live_at(db, "tag").await? == 0,
    )?;

    // A restore: with multilang on two groups share the slug, then one is trashed and the
    // site turned off, so restoring it takes the address again.
    db.put_setting("multilang", "\"by_lang\"", 1)
        .await
        .map_err(e)?;
    let mut fr = live_post(author, "dup");
    "fr".clone_into(&mut fr.lang);
    let second = db.save_post_queued(fr, &[]).await.map_err(e)?.id;
    check(
        "on, a second live post at the slug lands",
        live_at(db, "dup").await? == 2,
    )?;
    db.trash_post(second, 3).await.map_err(e)?;
    db.put_setting("multilang", "\"off\"", 4).await.map_err(e)?;
    let probe = SlugProbe {
        id: second.0,
        group: second.0,
        kind: "post",
        slug: "dup",
    };
    check(
        "restoring onto a taken slug is a Conflict naming the holder",
        db.restore_post_queued(second, 5, None, &[], Some(probe))
            .await
            .err()
            .is_some_and(|x| names_holder(&x, held)),
    )?;
    check(
        "the post stays in the trash",
        live_at(db, "dup").await? == 1,
    )
}

/// Issue #304: a write of `multilang` or `site_lang` (a put or a delete) that leaves the site
/// off may not leave two live posts at a slug or one at a router-owned slug, and a write that
/// changes nothing is not checked.
async fn slug_settings_guards(db: &D1Store) -> Result<(), String> {
    use plumblog_model::ErrorCode;
    let e = |e: plumblog_model::Error| e.to_string();
    let clash = |r: Result<(), plumblog_model::Error>| {
        r.err()
            .is_some_and(|x| x.code == ErrorCode::MultilangSlugClash)
    };
    let author = owner(db, "a").await?;
    db.put_setting("multilang", "\"by_lang\"", 1)
        .await
        .map_err(e)?;
    let mut fr = live_post(author, "dup");
    "fr".clone_into(&mut fr.lang);
    db.save_post_queued(live_post(author, "dup"), &[])
        .await
        .map_err(e)?;
    let second = db.save_post_queued(fr, &[]).await.map_err(e)?.id;
    check(
        "turning off over a shared slug is refused",
        clash(db.put_setting("multilang", "\"off\"", 2).await),
    )?;
    check(
        "deleting multilang over a shared slug is refused",
        clash(db.delete_setting("multilang").await),
    )?;
    let mode = db.get_setting("multilang").await.map_err(e)?;
    check(
        "the refused writes left the setting",
        mode.as_deref() == Some("\"by_lang\""),
    )?;

    db.trash_post(second, 3).await.map_err(e)?;
    db.put_setting("multilang", "\"off\"", 4).await.map_err(e)?;
    // An old clash (made by a write that skips the check), then the same value saved again.
    db.restore_post_queued(second, 5, None, &[], None)
        .await
        .map_err(e)?;
    check(
        "the same value again is not checked",
        db.put_setting("multilang", "\"off\"", 6).await.is_ok(),
    )?;
    // An unset main language is the default: saving the default changes nothing.
    check(
        "the default over an unset site_lang is not checked",
        db.put_setting("site_lang", "\"en\"", 7).await.is_ok(),
    )?;
    check(
        "deleting a main language that is the default is not checked",
        db.delete_setting("site_lang").await.is_ok(),
    )?;
    check(
        "deleting a setting that is not stored is not checked",
        db.delete_setting("site_lang").await.is_ok(),
    )?;
    check(
        "a changed main language over a clash is refused",
        clash(db.put_setting("site_lang", "\"fr\"", 7).await),
    )?;
    check(
        "deleting multilang over a clash while off turns nothing",
        db.delete_setting("multilang").await.is_ok(),
    )?;

    // A router-owned slug is refused the same way.
    db.trash_post(second, 8).await.map_err(e)?;
    db.put_setting("multilang", "\"by_lang\"", 9)
        .await
        .map_err(e)?;
    db.save_post_queued(live_post(author, "tag"), &[])
        .await
        .map_err(e)?;
    check(
        "turning off over a router-owned slug is refused",
        clash(db.put_setting("multilang", "\"off\"", 10).await),
    )?;
    let mode = db.get_setting("multilang").await.map_err(e)?;
    check(
        "the refused switch left the setting",
        mode.as_deref() == Some("\"by_lang\""),
    )
}

/// A write built while the store held "off" and overtaken by a switch to `by_lang` is judged on
/// `by_lang` when it commits (the decision to check is made inside the batch, on what is stored
/// then). The statements are built first, the setting flipped under them, then they run: a
/// guard decided before the batch (a read of "off", so none added) would commit them.
async fn slug_write_overtaken_by_a_switch(db: &D1Store) -> Result<(), String> {
    let e = |e: plumblog_model::Error| e.to_string();
    let author = owner(db, "a").await?;
    let set = async |v: &str| -> Result<(), String> {
        let st = db
            .stmt(
                "selftest_set_mode",
                "UPDATE settings SET value_json = ? WHERE key = 'multilang'",
                &[text(v)],
            )
            .map_err(e)?;
        db.exec(st).await.map(drop).map_err(e)
    };
    db.put_setting("multilang", "\"by_lang\"", 1)
        .await
        .map_err(e)?;
    let mut fr = live_post(author, "dup");
    "fr".clone_into(&mut fr.lang);
    db.save_post_queued(live_post(author, "dup"), &[])
        .await
        .map_err(e)?;
    db.save_post_queued(fr, &[]).await.map_err(e)?;
    set("\"off\"").await?;
    let (built, _) = db.put_setting_stmts("multilang", "\"off\"", 2).map_err(e)?;
    set("\"by_lang\"").await?;
    let out = db.batch_guarded("selftest_overtaken", built).await;
    check(
        "a write overtaken by a switch to by_lang is refused by its guard",
        matches!(out, Err(Failure::Guard)),
    )?;
    let mode = db.get_setting("multilang").await.map_err(e)?;
    check(
        "the overtaken write changed nothing",
        mode.as_deref() == Some("\"by_lang\""),
    )
}

/// A guard that fired is explained by asking again: when its cause is gone (multilang went on
/// between the guard and the question, or the holder was trashed) an insert with no group gets
/// the retryable Conflict, never "translation group 0 does not exist"; while the cause stands
/// it is told as the API tells it.
async fn slug_guard_cause_is_asked_again(db: &D1Store) -> Result<(), String> {
    use plumblog_model::ErrorCode;
    let e = |e: plumblog_model::Error| e.to_string();
    let author = owner(db, "a").await?;
    let reserved = live_post(author, "tag");
    let off = db.insert_guard_fired(&reserved, true).await;
    check(
        "off: a router-owned slug is told as 400 at slug",
        off.code == ErrorCode::InvalidInput && off.field.as_deref() == Some("slug"),
    )?;
    db.put_setting("multilang", "\"by_lang\"", 1)
        .await
        .map_err(e)?;
    let gone = db.insert_guard_fired(&reserved, true).await;
    check(
        "the cause is gone: a retryable Conflict, not a missing group",
        gone.code == ErrorCode::Conflict && gone.field.is_none(),
    )
}

/// The guards' own reads, measured inside a batch (D1's `rows_read` of the statement): 60 posts
/// in three languages. A guard that skips (the site is on, or the write changes nothing) reads
/// the setting rows only; one that checks reads the slugs.
async fn slug_guard_rows_read(db: &D1Store) -> Result<(), String> {
    let e = |e: plumblog_model::Error| e.to_string();
    let author = owner(db, "a").await?;
    for i in 0..20 {
        for l in ["vi", "en", "fr"] {
            let mut p = live_post(author, &format!("bulk-{l}-{i}"));
            l.clone_into(&mut p.lang);
            db.save_post(p).await.map_err(e)?;
        }
    }
    let free = SlugProbe {
        id: 0,
        group: 0,
        kind: "post",
        slug: "free-slug",
    };
    let taken = SlugProbe {
        id: 0,
        group: 0,
        kind: "post",
        slug: "bulk-vi-7",
    };
    let (found, read) = db.post_slug_clash(taken).await.map_err(e)?;
    check(
        "the probe at a taken slug found its holder",
        found.is_some(),
    )?;
    check(
        &format!("the clash probe at a taken slug read {read} rows, more than {BOUND_SLUG_CLASH}"),
        read <= BOUND_SLUG_CLASH,
    )?;
    // (mode, what, the guard, what it reads at most)
    for (mode, other) in [("off", "by_lang"), ("by_lang", "off")] {
        db.put_setting("multilang", &format!("\"{mode}\""), 1)
            .await
            .map_err(e)?;
        let leaving = db
            .slugs_free_guard("multilang", Some(&format!("\"{other}\"")))
            .map_err(e)?;
        let renamed = db
            .slugs_free_guard("site_lang", Some("\"fr\""))
            .map_err(e)?;
        let (save, switch) = if mode == "off" {
            (BOUND_SAVE_OFF, BOUND_SKIP)
        } else {
            (BOUND_SKIP, BOUND_SETTINGS_SCAN)
        };
        for (name, stmt, most) in [
            ("save", Some(db.slug_free_guard(free).map_err(e)?), save),
            (
                "multilang",
                leaving,
                if mode == "by_lang" {
                    BOUND_SETTINGS_SCAN
                } else {
                    switch
                },
            ),
            (
                "site_lang",
                renamed,
                if mode == "off" {
                    BOUND_SETTINGS_SCAN
                } else {
                    BOUND_SKIP
                },
            ),
        ] {
            let stmt = stmt.ok_or("no guard")?;
            let results = db.batch_guarded("selftest_guard_rows", vec![stmt]).await;
            let results = results.map_err(|_| format!("the {name} guard fired on {mode}"))?;
            let read = D1Store::meta("selftest_guard_rows", &results[0])
                .map_err(e)?
                .rows_read
                .unwrap_or(0);
            check(
                &format!("the {name} guard read {read} rows on {mode}, more than {most}"),
                read <= most,
            )?;
        }
    }
    Ok(())
}

/// Rows read with three languages and 60 posts. A clash probe at a taken slug: measured 15,
/// bound 20. The save guard on a free slug while off: 23 (it adds the router-owned list), bound
/// 30. A settings guard that checks looks at every live post once, about six rows each (364),
/// and only on the rare write that can change what off serves; one that skips reads 2. The
/// bounds leave room for a plan change.
const BOUND_SLUG_CLASH: u64 = 20;
const BOUND_SAVE_OFF: usize = 30;
const BOUND_SETTINGS_SCAN: usize = 500;
const BOUND_SKIP: usize = 4;

async fn stale_version_writes_nothing(db: &D1Store) -> Result<(), String> {
    let e = |e: plumblog_model::Error| e.to_string();
    let author = owner(db, "a").await?;
    let kept = db.ensure_tag("kept", "Kept").await.map_err(e)?;
    let lost = db.ensure_tag("lost", "Lost").await.map_err(e)?;
    let revision = Some(NewRevision {
        author_id: Some(author),
        created_at: 1_000,
    });
    let mut first = live_post(author, "same");
    first.tag_ids = vec![kept];
    first.revision = revision;
    let id = db.save_post(first.clone()).await.map_err(e)?;
    // Another request saves once more after this request read version 1.
    let mut second = first.clone();
    second.id = Some(id);
    second.expected_version = Some(1);
    "second".clone_into(&mut second.title);
    db.save_post(second).await.map_err(e)?;
    let v = db.content_version().await.map_err(e)?;
    let stale = Old {
        version: 1,
        status: PostStatus::Published,
        lang: "vi".to_owned(),
        slug: "same".to_owned(),
        kind: "post".to_owned(),
        group: id.0,
    };
    let mut next = first;
    next.id = Some(id);
    next.expected_version = Some(1);
    "stale".clone_into(&mut next.title);
    next.tag_ids = vec![lost];
    let out = db.update_post(&next, id, &stale, &[], false).await;
    check(
        "an older version fires the guard",
        matches!(out, Err(Failure::Guard)),
    )?;
    let post = db.get_post(id).await.map_err(e)?;
    check("the title is unchanged", post.title == "second")?;
    check("the version is unchanged", post.version == 2)?;
    check("the tags are unchanged", post.tag_ids == vec![kept])?;
    check(
        "no revision was added",
        db.list_revisions(id).await.map_err(e)?.len() == 2,
    )?;
    check(
        "the content version was not bumped",
        db.content_version().await.map_err(e)? == v,
    )
}

/// A's demotion is built while B is an owner; B is demoted before it runs.
async fn last_owner_guard_in_batch(db: &D1Store) -> Result<(), String> {
    let e = |e: plumblog_model::Error| e.to_string();
    let a = owner(db, "a").await?;
    let b = owner(db, "b").await?;
    let by = plumblog_store::Admin {
        id: a,
        proof: Proof::Unchecked,
    };
    let demote_a = db.demote_stmts(&by, a, Role::Writer, 2_000).map_err(e)?;
    db.set_role(&by, b, Role::Writer, 2_000).await.map_err(e)?;
    let out = db.batch_guarded("set_role", demote_a).await;
    check(
        "demoting the last owner fires the guard",
        matches!(out, Err(Failure::Guard)),
    )?;
    check(
        "A is still owner",
        db.get_user(a).await.map_err(e)?.role == Role::Owner,
    )?;
    check(
        "B was demoted",
        db.get_user(b).await.map_err(e)?.role == Role::Writer,
    )
}

/// Removing A was prepared while the passwordless user still had A and B; B goes first; A's
/// batch must then refuse, or the account is left with no way to sign in.
async fn last_passkey_guard_in_batch(db: &D1Store) -> Result<(), String> {
    let e = |e: plumblog_model::Error| e.to_string();
    let u = owner(db, "pk").await?;
    let key = |cred: &str| NewPasskey {
        user_id: u,
        credential_id: cred.to_owned(),
        public_key: "pk".to_owned(),
        sign_count: 0,
        name: cred.to_owned(),
        created_at: 1_000,
        proof: Proof::Unchecked,
    };
    let a = db.add_passkey(key("a")).await.map_err(e)?;
    let b = db.add_passkey(key("b")).await.map_err(e)?;
    let delete_a = db.delete_own_passkey_stmts(u, a).map_err(e)?;
    db.delete_own_passkey(u, b).await.map_err(e)?;
    let out = db.run_delete_own_passkey(a, delete_a).await;
    check(
        "removing the last passkey fires the guard",
        out.as_ref().err().map(|x| x.code) == Some(plumblog_model::ErrorCode::Conflict),
    )?;
    check(
        "A is still there",
        db.find_passkey("a").await.map_err(e)?.is_some(),
    )
}

/// A reader page reads theme and plugin options in ONE statement, however many plugins are
/// bundled or enabled (every D1 call counts one subrequest, which the cron budget relies on).
async fn render_options_is_one_statement(db: &D1Store) -> Result<(), String> {
    let e = |e: plumblog_model::Error| e.to_string();
    for id in ["a", "b", "c"] {
        let state = plumblog_store::PluginState {
            id: id.to_owned(),
            enabled: true,
            disabled_reason: None,
            updated_at: 1,
        };
        db.put_plugin(state).await.map_err(e)?;
    }
    for names in [&[][..], &["a"][..], &["a", "b", "c", "d"][..]] {
        crate::subrequests::take();
        db.render_options("plum", names).await.map_err(e)?;
        let n = crate::subrequests::take();
        check(
            &format!(
                "render_options with {} bundled used {n} statements",
                names.len()
            ),
            n == 1,
        )?;
    }
    Ok(())
}

/// D1 bills rows read and the admin polls the counts: with far more comments than the cap in
/// every status, the poll must read about `COUNT_CAP` rows per status, never every comment.
async fn comment_counts_bounded(db: &D1Store) -> Result<(), String> {
    let e = |e: plumblog_model::Error| e.to_string();
    let author = owner(db, "a").await?;
    let post = db.save_post(live_post(author, "p")).await.map_err(e)?;
    let each = COUNT_CAP * 2;
    let seed = db
        .stmt(
            "selftest_seed_comments",
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?2) \
             INSERT INTO comments (post_id, author_name, body, status, created_at) \
             SELECT ?1, 'x', 'y', s.v, n.i FROM n, \
             (SELECT 'pending' v UNION ALL SELECT 'approved' UNION ALL SELECT 'spam' \
              UNION ALL SELECT 'trashed') s",
            &[bound(post.0), bound(each)],
        )
        .map_err(e)?;
    db.exec(seed).await.map_err(e)?;
    let counts = db.count_comments_by_status().await.map_err(e)?;
    check(
        "every status stops at the cap",
        counts
            == CommentCounts {
                pending: COUNT_CAP,
                approved: COUNT_CAP,
                spam: COUNT_CAP,
                trashed: COUNT_CAP,
            },
    )?;
    // The same statement the store runs, with its meta (the read path returns rows only).
    let q = db
        .stmt("selftest_count", &super::comments::count_sql(), &[])
        .map_err(e)?;
    let r = db.exec(q).await.map_err(e)?;
    let read = r
        .meta()
        .map_err(|x| x.to_string())?
        .and_then(|m| m.rows_read)
        .ok_or("D1 reported no rows_read")?;
    // Unbounded it would read 4 * each = 8000.
    check(
        &format!("counts read {read} rows; the bound is 4 * cap + 4"),
        i64::try_from(read).map_err(|x| x.to_string())? <= 4 * COUNT_CAP + 4,
    )
}

/// `GET /api/v1/media/usage` reads today's total by primary key: one row, however many days
/// the table keeps (it is never pruned).
async fn upload_usage_one_row(db: &D1Store) -> Result<(), String> {
    let e = |e: plumblog_model::Error| e.to_string();
    let seed = db
        .stmt(
            "selftest_seed_usage",
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000) \
             INSERT INTO upload_usage (day, bytes) SELECT i, i FROM n",
            &[],
        )
        .map_err(e)?;
    db.exec(seed).await.map_err(e)?;
    check(
        "the total of day 500",
        db.upload_bytes(500).await.map_err(e)? == 500,
    )?;
    // The statement the store runs, with its meta (the read path returns rows only).
    let q = db
        .stmt(
            "selftest_usage",
            "SELECT bytes FROM upload_usage WHERE day = ?",
            &[bound(500)],
        )
        .map_err(e)?;
    let r = db.exec(q).await.map_err(e)?;
    let read = r
        .meta()
        .map_err(|x| x.to_string())?
        .and_then(|m| m.rows_read)
        .ok_or("D1 reported no rows_read")?;
    check(&format!("usage read {read} rows, want 1"), read == 1)
}

/// The webhook list with last deliveries must not grow with the deliveries kept.
async fn webhook_list_bounded(db: &D1Store) -> Result<(), String> {
    let e = |e: plumblog_model::Error| e.to_string();
    let each: i64 = 500;
    for i in 0..MAX_WEBHOOKS {
        let w = NewWebhook {
            url: format!("https://{i}.example"),
            events: "post.published".to_owned(),
            secret: "v1:x:y".to_owned(),
            enabled: true,
            created_at: 1,
            comment_cursor: 0,
        };
        db.create_webhook(w).await.map_err(e)?;
    }
    let seed = db
        .stmt(
            "selftest_seed_deliveries",
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1) \
             INSERT INTO webhook_deliveries (webhook_id, msg_id, event, payload, attempts, \
             next_at_ms, created_at_ms) \
             SELECT w.id, 'm', 'post.published', '{}', 0, n.i, n.i FROM n, webhooks w",
            &[bound(each)],
        )
        .map_err(e)?;
    db.exec(seed).await.map_err(e)?;
    let all = db.list_webhooks_with_last_delivery().await.map_err(e)?;
    check(
        "every webhook has its newest delivery",
        all.len() == MAX_WEBHOOKS
            && all
                .iter()
                .all(|(_, d)| d.as_ref().is_some_and(|d| d.created_at_ms == each)),
    )?;
    // The same statement the store runs, with its meta (the read path returns rows only).
    let q = db
        .stmt("selftest_last", &super::webhooks::last_delivery_sql(), &[])
        .map_err(e)?;
    let r = db.exec(q).await.map_err(e)?;
    let read = r
        .meta()
        .map_err(|x| x.to_string())?
        .and_then(|m| m.rows_read)
        .ok_or("D1 reported no rows_read")?;
    // Unbounded it would read MAX_WEBHOOKS * each = 7500.
    let bound = 5 * MAX_WEBHOOKS;
    check(
        &format!("the list read {read} rows; the bound is 5 * webhooks = {bound}"),
        read <= bound,
    )
}

/// A rows-read case: label, (sql, params), bound.
type RowsCase<'a> = (&'a str, (String, Vec<worker::wasm_bindgen::JsValue>), u64);

/// Reader listings that show each translation group once, on 1,000 published posts (400 vi+en
/// groups, 100 vi-only, 100 en-only; every post tagged, by one author, 30% in one series, half with a cover,
/// all found by one search word; site languages en and vi): D1's own `rows_read` of each
/// statement `reader_posts`, search and the `/tag` and `/series` indexes run, against a bound
/// just above the measured value (ARCHITECTURE, rows read).
#[expect(
    clippy::too_many_lines,
    reason = "one list of every page's statement and bound"
)]
async fn grouped_listings_bounded(db: &D1Store) -> Result<(), String> {
    use super::reader_sql as sql;
    use plumblog_store::ReaderFilter;
    use worker::wasm_bindgen::JsValue;
    let e = |e: plumblog_model::Error| e.to_string();
    let author = owner(db, "a").await?;
    seed_bilingual(db, author).await?;
    let (en, vi, a, one) = (text("en"), text("vi"), bound(author.0), bound(1));
    let page = |offset: i64| [bound(10), bound(offset)];
    let rows = |f| sql::grouped(f).map(|g| g.rows).ok_or("grouped");
    let home = rows(ReaderFilter::Home("en"))?;
    let tag = rows(ReaderFilter::Tag(plumblog_model::TagId(1), "en"))?;
    let series = rows(ReaderFilter::Series(plumblog_model::SeriesId(1), "en"))?;
    let by = rows(ReaderFilter::Author(author, "en"))?;
    let count = |kind: &str, lang: &JsValue, key: &JsValue| {
        (
            sql::GROUPED_COUNT.to_owned(),
            vec![text(kind), lang.clone(), key.clone()],
        )
    };
    let with = |head: &[&JsValue], tail: &[JsValue]| {
        head.iter()
            .map(|v| (*v).clone())
            .chain(tail.iter().cloned())
            .collect::<Vec<_>>()
    };
    let mut search = vec![text("\"common\"*")];
    search.extend(std::iter::repeat_n(en.clone(), sql::SEARCH_LANG_BINDS));
    search.push(bound(21));
    let zero = bound(0);
    // The strict by_lang pages (migration 0025's indexes): the same bounds as above, since a
    // page still reads one counter row and its own rows.
    let native = |f| sql::grouped(f).map(|g| g.rows).ok_or("grouped");
    let n_home = native(ReaderFilter::NativeHome("en"))?;
    let n_tag = native(ReaderFilter::NativeTag(plumblog_model::TagId(1), "en"))?;
    let n_count = |kind: &str, lang: &JsValue, key: &JsValue| {
        (
            sql::NATIVE_COUNT.to_owned(),
            vec![text(kind), lang.clone(), key.clone()],
        )
    };
    let search_native = vec![text("\"common\"*"), en.clone(), bound(21)];
    let cases: Vec<RowsCase> = vec![
        (
            "native home count",
            n_count("home", &en, &zero),
            BOUND_COUNT,
        ),
        (
            "native home p1 rows",
            (n_home, with(&[&en], &page(0))),
            BOUND_HOME_P1,
        ),
        ("native tag count", n_count("tag", &en, &one), BOUND_COUNT),
        (
            "native tag p1 rows",
            (n_tag, with(&[&en, &one], &page(0))),
            BOUND_TAG,
        ),
        (
            "native search",
            (sql::search_native(), search_native),
            BOUND_SEARCH,
        ),
        ("home count", count("home", &en, &zero), BOUND_COUNT),
        (
            "home p1 rows",
            (home.clone(), with(&[&en], &page(0))),
            BOUND_HOME_P1,
        ),
        (
            "home p5 rows",
            (home.clone(), with(&[&en], &page(40))),
            BOUND_HOME_P5,
        ),
        ("vi home count", count("home", &vi, &zero), BOUND_COUNT),
        (
            "vi home p1 rows",
            (home, with(&[&vi], &page(0))),
            BOUND_HOME_P1,
        ),
        ("tag count", count("tag", &en, &one), BOUND_COUNT),
        (
            "tag p1 rows",
            (tag, with(&[&en, &one], &page(0))),
            BOUND_TAG,
        ),
        ("series count", count("series", &en, &one), BOUND_COUNT),
        (
            "series p1 rows",
            (series, with(&[&en, &one], &page(0))),
            BOUND_SERIES,
        ),
        ("author count", count("author", &en, &a), BOUND_COUNT),
        (
            "author p1 rows",
            (by, with(&[&en, &a], &page(0))),
            BOUND_AUTHOR,
        ),
        ("search", (sql::search(), search), BOUND_SEARCH),
        // The language labels of a list page: the published versions of its 10 posts.
        (
            "versions of a page",
            (sql::versions(10), (1..=10).map(bound).collect()),
            BOUND_VERSIONS,
        ),
        (
            "tag index",
            (sql::tag_counts(), vec![en.clone(), bound(500)]),
            BOUND_INDEX,
        ),
        (
            "series index",
            (sql::series_counts(), vec![en.clone(), bound(500)]),
            BOUND_INDEX,
        ),
    ];
    let mut report = Vec::new();
    let mut over = false;
    for (name, (q, params), most) in cases {
        let st = db.stmt("selftest_grouped", &q, &params).map_err(e)?;
        let r = db.exec(st).await.map_err(e)?;
        let read = r
            .meta()
            .map_err(|x| x.to_string())?
            .and_then(|m| m.rows_read)
            .ok_or("D1 reported no rows_read")?;
        let read = u64::try_from(read).map_err(|x| x.to_string())?;
        over |= read > most;
        report.push(format!("{name} {read} (bound {most})"));
    }
    check(&format!("rows read: {}", report.join(", ")), !over)
}

// Measured 2026-12-01 on local D1 (wrangler dev): each count 1; rows of home page 1 70, page
// 5 110, `/vi/` 70, tag 70, series 70, author 70; search 3,372; `/tag` and `/series` index 3
// each. Before (one language, ARCHITECTURE): home 571 and 611 for count + rows, tag 4,560,
// series 391, author 571, search 2,668, indexes 3.
// With each row's author (a `users` primary-key read, one row a row; measured by CI on D1):
// home page 1 85, page 5 125, `/vi/` 86, tag 85, series 83, author 85.
const BOUND_COUNT: u64 = 2;
const BOUND_HOME_P1: u64 = 90;
const BOUND_HOME_P5: u64 = 130;
const BOUND_TAG: u64 = 90;
const BOUND_SERIES: u64 = 87;
const BOUND_AUTHOR: u64 = 90;
const BOUND_SEARCH: u64 = 3_500;
const BOUND_INDEX: u64 = 4;
const BOUND_VERSIONS: u64 = 60;

/// The site of [`grouped_listings_bounded`].
async fn seed_bilingual(db: &D1Store, author: UserId) -> Result<(), String> {
    for (name, seed, params) in [
        // Listed languages: `site_lang` (unset: en) and vi (migration 0019 lists only these).
        (
            "languages",
            "INSERT INTO settings (key, value_json, updated_at) \
             VALUES ('site_languages', '[\"vi\"]', 0)",
            vec![],
        ),
        // ...listed on their own only while multilang is by_lang (migration 0021).
        (
            "multilang",
            "INSERT INTO settings (key, value_json, updated_at) VALUES ('multilang', '\"by_lang\"', 0) \
             ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json",
            vec![],
        ),
        (
            "tag",
            "INSERT INTO tags (id, slug, name) VALUES (1, 't', 'T')",
            vec![],
        ),
        (
            "series",
            "INSERT INTO series (id, slug, title) VALUES (1, 'r', 'R')",
            vec![],
        ),
        // Every odd post has a cover: listings read it by the `media` primary key.
        (
            "covers",
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 500) \
             INSERT INTO media (id, r2_key, mime, bytes, width, height, created_at) \
             SELECT i, 'media/' || i || '/c.jpg', 'image/jpeg', 1, 1200, 800, 0 FROM n",
            vec![],
        ),
        (
            "posts",
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1000) \
             INSERT INTO posts (id, kind, translation_group, lang, slug, status, published_at, \
               author_id, title, markdown, html, created_at, updated_at, pinned, series_id, \
               series_position, cover_media_id) \
             SELECT i, 'post', CASE WHEN i <= 800 THEN (i + 1) / 2 * 2 - 1 ELSE i END, \
               CASE WHEN i > 900 THEN 'en' WHEN i > 800 THEN 'vi' \
                 WHEN (i % 2 = 1) = (((i + 1) / 2) % 2 = 0) THEN 'en' ELSE 'vi' END, \
               's' || i, 'published', (i * 37 % 1000) * 1000 + i, ?, 't', 'm', 'h', i, i, \
               i % 97 = 0, CASE WHEN i % 10 < 3 THEN 1 END, i, \
               CASE WHEN i % 2 = 1 THEN (i + 1) / 2 END FROM n",
            vec![bound(author.0)],
        ),
        (
            "post_tags",
            "INSERT INTO post_tags (post_id, tag_id, position) SELECT id, 1, 1 FROM posts",
            vec![],
        ),
        (
            "fts",
            "INSERT INTO posts_fts (rowid, title, body) SELECT id, 'walrus', 'common' FROM posts",
            vec![],
        ),
    ] {
        let st = db
            .stmt("selftest_seed", seed, &params)
            .map_err(|x| format!("{name}: {x}"))?;
        db.exec(st).await.map_err(|x| format!("{name}: {x}"))?;
    }
    Ok(())
}
