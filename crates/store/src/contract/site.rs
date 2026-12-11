//! Comments, settings, extension options, plugins, webhooks and the system log.

use plumblog_model::{CommentId, ErrorCode, PostId, RequestId};
use plumblog_syslog::{Event, EventKind, Severity};

use super::kit::{
    Check, Got, T0, desc, eq, event, fails, ok, post, save, that, user, version, version_is,
};
use super::posts::comment;
use crate::{
    CommentRefs, CommentStatus, CommenterStatus, Counted, DayCap, LogQuery, NewComment,
    NewCommenter, NewWebhook, OptionOwner, PluginState, PostStatus, Store, Webhook, WriteSlot,
};
use plumblog_model::api::IntSetting;

fn at(mut c: NewComment, created_at: i64) -> NewComment {
    c.created_at = created_at;
    c
}

pub async fn comments_round_trip<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let p = save(db, post(u, "vi", "p", PostStatus::Published)).await?;
    // A draft: the queue still lists its comments, with the status saying so.
    let q = save(db, post(u, "vi", "q", PostStatus::Draft)).await?;
    let c1 = ok(
        "add_comment",
        db.add_comment(at(comment(p, None, CommentStatus::Pending), 200))
            .await,
    )?;
    let c2 = ok(
        "add_comment",
        db.add_comment(at(comment(p, None, CommentStatus::Pending), 100))
            .await,
    )?;
    let c3 = ok(
        "add_comment",
        db.add_comment(at(comment(p, Some(c1), CommentStatus::Pending), 100))
            .await,
    )?;
    ok(
        "add_comment",
        db.add_comment(at(comment(p, None, CommentStatus::Spam), 50))
            .await,
    )?;
    let other = ok(
        "add_comment",
        db.add_comment(comment(q, None, CommentStatus::Pending))
            .await,
    )?;

    let ids = |v: Vec<crate::Comment>| v.iter().map(|c| c.id).collect::<Vec<_>>();
    let mut want = super::kit::asc(&[c2, c3]);
    want.push(c1);
    eq!(
        "list_comments oldest first (created_at, id), one post, one status",
        ids(ok(
            "list_comments",
            db.list_comments(p, CommentStatus::Pending).await,
        )?),
        want,
    )?;
    let reply = ok(
        "list_comments",
        db.list_comments(p, CommentStatus::Pending).await,
    )?
    .into_iter()
    .find(|c| c.id == c3)
    .ok_or("reply missing")?;
    eq!(
        "reply fields",
        (
            reply.post_id,
            reply.parent_id,
            reply.author_name.as_str(),
            reply.body.as_str(),
        ),
        (p, Some(c1), "Reader", "Nice"),
    )?;

    comment_errors(db, p, q, other).await?;
    ok(
        "set_comment_status",
        db.set_comment_status(c2, CommentStatus::Spam).await,
    )?;
    eq!(
        "status changed",
        ids(ok(
            "list_comments",
            db.list_comments(p, CommentStatus::Spam).await,
        )?)
        .contains(&c2),
        true,
    )?;

    comment_queue(db, (p, q), [c1, c3, other]).await
}

/// The moderation queue across posts, paged by (`created_at`, id), each row with its post;
/// and the counts per status. Pending: `c1` (200), `c3` (100) on `p`, `other` (T0) on `q`.
async fn comment_queue<S: Store>(
    db: &S,
    (p, q): (PostId, PostId),
    [c1, c3, other]: [CommentId; 3],
) -> Check {
    let mut all = Vec::new();
    let mut after = None;
    let mut mores = Vec::new();
    for _ in 0..10 {
        let (page, more) = ok(
            "list_comments_by_status",
            db.list_comments_by_status(CommentStatus::Pending, after, 1)
                .await,
        )?;
        let Some(last) = page.last() else { break };
        mores.push(more);
        after = Some((last.comment.created_at, last.comment.id));
        all.push((last.comment.created_at, last.comment.id));
        let (want_post, want_status) = if last.comment.id == other {
            (q, PostStatus::Draft)
        } else {
            (p, PostStatus::Published)
        };
        eq!("queue post status", last.post_status, want_status)?;
        let stored = ok("get_post", db.get_post(want_post).await)?;
        eq!(
            "queue row carries its post",
            (
                last.comment.post_id,
                last.post_lang.as_str(),
                last.post_slug.as_str(),
                last.post_title.as_str(),
                last.post_status,
            ),
            (
                want_post,
                stored.lang.as_str(),
                stored.slug.as_str(),
                stored.title.as_str(),
                stored.status,
            ),
        )?;
    }
    let mut want = vec![(100, c3), (200, c1), (T0, other)];
    want.sort_unstable();
    eq!("queue pages", all, want)?;
    eq!("queue more flags", mores, vec![true, true, false])?;
    let (whole, more) = ok(
        "list_comments_by_status",
        db.list_comments_by_status(CommentStatus::Pending, None, 3)
            .await,
    )?;
    eq!("queue exact page", (whole.len(), more), (3, false))?;
    eq!(
        "queue limit 0",
        ok(
            "list_comments_by_status",
            db.list_comments_by_status(CommentStatus::Pending, None, 0)
                .await,
        )?
        .0
        .len(),
        0,
    )?;
    eq!(
        "count_comments_by_status",
        ok(
            "count_comments_by_status",
            db.count_comments_by_status().await,
        )?,
        crate::CommentCounts {
            pending: 3,
            approved: 0,
            spam: 2,
            trashed: 0,
        },
    )
}

/// Missing post or parent, a parent on another post, and unknown ids.
async fn comment_errors<S: Store>(db: &S, p: PostId, q: PostId, other: CommentId) -> Check {
    let missing_post = PostId(p.0.max(q.0) + 1000);
    fails(
        "add_comment missing post",
        db.add_comment(comment(missing_post, None, CommentStatus::Pending))
            .await,
        ErrorCode::InvalidInput,
    )?;
    let missing = CommentId(other.0 + 1000);
    fails(
        "add_comment missing parent",
        db.add_comment(comment(p, Some(missing), CommentStatus::Pending))
            .await,
        ErrorCode::InvalidInput,
    )?;
    fails(
        "add_comment parent on another post",
        db.add_comment(comment(p, Some(other), CommentStatus::Pending))
            .await,
        ErrorCode::InvalidInput,
    )?;
    fails(
        "set_comment_status missing",
        db.set_comment_status(missing, CommentStatus::Approved)
            .await,
        ErrorCode::NotFound,
    )?;
    fails(
        "delete_comment missing",
        db.delete_comment(missing).await,
        ErrorCode::NotFound,
    )
}

/// Replies at any depth go with their parent; other comments stay.
pub async fn comment_delete_cascades<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let p = save(db, post(u, "vi", "p", PostStatus::Draft)).await?;
    let root = ok(
        "add_comment",
        db.add_comment(comment(p, None, CommentStatus::Pending))
            .await,
    )?;
    let r1 = ok(
        "add_comment",
        db.add_comment(comment(p, Some(root), CommentStatus::Pending))
            .await,
    )?;
    ok(
        "add_comment",
        db.add_comment(comment(p, Some(r1), CommentStatus::Spam))
            .await,
    )?;
    let keep = ok(
        "add_comment",
        db.add_comment(comment(p, None, CommentStatus::Pending))
            .await,
    )?;
    ok("delete_comment", db.delete_comment(root).await)?;
    let mut left = Vec::new();
    for st in CommentStatus::ALL {
        left.extend(
            ok("list_comments", db.list_comments(p, *st).await)?
                .iter()
                .map(|c| c.id),
        );
    }
    eq!("only the unrelated comment is left", left, vec![keep])?;
    fails(
        "deleted reply",
        db.delete_comment(r1).await,
        ErrorCode::NotFound,
    )
}

/// Bumps when the old or new status is approved, and only then.
/// Trusted browsers, reply links and edits (migration 0041): rows round-trip, a taken key hash
/// and links to another post are refused, trust only moves `new` to `trusted`, and an edit of an
/// approved comment moves the content version.
pub async fn commenters_and_links<S: Store>(db: &S) -> Check {
    let owner = user(db, "alice").await?;
    let first = save(db, post(owner, "vi", "p", PostStatus::Published)).await?;
    let second = save(db, post(owner, "vi", "q", PostStatus::Published)).await?;
    let new = |hash: &str| NewCommenter {
        key_hash: hash.to_owned(),
        name: "Ann".into(),
        created_at: T0,
    };
    let ann = ok("add_commenter", db.add_commenter(new("aa")).await)?;
    eq!("a new browser is new", ann.status, CommenterStatus::New)?;
    fails(
        "taken key hash",
        db.add_commenter(new("aa")).await,
        ErrorCode::InvalidInput,
    )?;
    let got = ok("by hash", db.commenter_by_key_hash("aa").await)?;
    eq!("found by hash", got, Some(ann.clone()))?;
    eq!(
        "unknown hash",
        ok("by hash", db.commenter_by_key_hash("zz").await)?,
        None
    )?;
    ok("trust", db.trust_commenter_if_new(ann.id).await)?;
    eq!(
        "new becomes trusted",
        ok("by hash", db.commenter_by_key_hash("aa").await)?.map(|b| b.status),
        Some(CommenterStatus::Trusted)
    )?;
    ok(
        "block",
        db.set_commenter_status(ann.id, CommenterStatus::Blocked)
            .await,
    )?;
    ok("trust again", db.trust_commenter_if_new(ann.id).await)?;
    eq!(
        "blocked stays blocked",
        ok("by hash", db.commenter_by_key_hash("aa").await)?.map(|b| b.status),
        Some(CommenterStatus::Blocked)
    )?;
    fails(
        "unknown commenter",
        db.set_commenter_status(crate::CommenterId(9_999), CommenterStatus::New)
            .await,
        ErrorCode::NotFound,
    )?;

    let root = ok(
        "add root",
        db.add_comment(comment(first, None, CommentStatus::Approved))
            .await,
    )?;
    let mut reply = comment(first, Some(root), CommentStatus::Approved);
    reply.links = CommentRefs {
        commenter_id: Some(ann.id),
        author_user_id: Some(owner),
        reply_to_id: Some(root),
    };
    let rid = ok("add reply", db.add_comment(reply.clone()).await)?;
    let back = ok("get reply", db.get_comment(rid).await)?;
    eq!("links round-trip", back.links, reply.links)?;
    eq!("not edited yet", back.edited_at, None)?;
    let mut other = comment(second, None, CommentStatus::Pending);
    other.links.reply_to_id = Some(root);
    fails(
        "reply target on another post",
        db.add_comment(other).await,
        ErrorCode::InvalidInput,
    )?;
    let mut ghost = comment(first, None, CommentStatus::Pending);
    ghost.links.commenter_id = Some(crate::CommenterId(9_999));
    fails(
        "missing commenter",
        db.add_comment(ghost).await,
        ErrorCode::InvalidInput,
    )?;

    let v = version(db).await?;
    ok(
        "edit",
        db.edit_comment(rid, "new text", "<p>new text</p>", 777)
            .await,
    )?;
    let edited = ok("get reply", db.get_comment(rid).await)?;
    eq!(
        "edit stored",
        (
            edited.body.as_str(),
            edited.body_html.as_deref(),
            edited.edited_at
        ),
        ("new text", Some("<p>new text</p>"), Some(777))
    )?;
    eq!("status kept", edited.status, CommentStatus::Approved)?;
    version_is(db, "edit of an approved comment", v + 1).await?;
    fails(
        "edit of a missing comment",
        db.edit_comment(CommentId(9_999), "x", "x", 1).await,
        ErrorCode::NotFound,
    )
}

pub async fn comment_versions<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let p = save(db, post(u, "vi", "p", PostStatus::Published)).await?;
    let mut v = version(db).await?;
    let pending = ok(
        "add_comment",
        db.add_comment(comment(p, None, CommentStatus::Pending))
            .await,
    )?;
    version_is(db, "add pending comment", v).await?;
    let approved = ok(
        "add_comment",
        db.add_comment(comment(p, None, CommentStatus::Approved))
            .await,
    )?;
    v += 1;
    version_is(db, "add approved comment", v).await?;
    ok(
        "set_comment_status",
        db.set_comment_status(pending, CommentStatus::Spam).await,
    )?;
    version_is(db, "pending -> spam", v).await?;
    ok(
        "set_comment_status",
        db.set_comment_status(pending, CommentStatus::Approved)
            .await,
    )?;
    v += 1;
    version_is(db, "spam -> approved", v).await?;
    ok(
        "set_comment_status",
        db.set_comment_status(pending, CommentStatus::Trashed).await,
    )?;
    v += 1;
    version_is(db, "approved -> trashed", v).await?;
    ok("delete_comment", db.delete_comment(pending).await)?;
    version_is(db, "delete a trashed comment", v).await?;
    let reply = ok(
        "add_comment",
        db.add_comment(comment(p, Some(approved), CommentStatus::Pending))
            .await,
    )?;
    version_is(db, "add pending reply", v).await?;
    ok("delete_comment", db.delete_comment(reply).await)?;
    version_is(db, "delete a pending reply", v).await?;
    let pend_root = ok(
        "add_comment",
        db.add_comment(comment(p, None, CommentStatus::Pending))
            .await,
    )?;
    ok(
        "add_comment",
        db.add_comment(comment(p, Some(pend_root), CommentStatus::Approved))
            .await,
    )?;
    v += 1;
    ok("delete_comment", db.delete_comment(pend_root).await)?;
    v += 1;
    version_is(db, "delete a pending comment with an approved reply", v).await?;
    ok("delete_comment", db.delete_comment(approved).await)?;
    version_is(db, "delete an approved comment", v + 1).await
}

pub async fn settings_round_trip<S: Store>(db: &S) -> Check {
    let mut v = version(db).await?;
    eq!(
        "settings_updated_at without settings",
        ok("settings_updated_at", db.settings_updated_at().await)?,
        None
    )?;
    ok("put_setting", db.put_setting("title", "\"Blog\"", T0).await)?;
    ok("put_setting", db.put_setting("lang", "\"vi\"", T0).await)?;
    v += 2;
    version_is(db, "put_setting twice", v).await?;
    ok(
        "put_setting upsert",
        db.put_setting("title", "\"New\"", T0 + 1).await,
    )?;
    v += 1;
    version_is(db, "put_setting upsert", v).await?;
    eq!(
        "settings_updated_at: the newest write",
        ok("settings_updated_at", db.settings_updated_at().await)?,
        Some(T0 + 1)
    )?;
    eq!(
        "all_settings by key",
        ok("all_settings", db.all_settings().await)?,
        vec![
            ("lang".to_owned(), "\"vi\"".to_owned()),
            ("title".to_owned(), "\"New\"".to_owned()),
        ],
    )?;
    eq!(
        "get_setting",
        ok("get_setting", db.get_setting("title").await)?,
        Some("\"New\"".into()),
    )?;
    eq!(
        "get_setting absent",
        ok("get_setting", db.get_setting("x").await)?,
        None,
    )?;
    ok("delete_setting", db.delete_setting("lang").await)?;
    v += 1;
    version_is(db, "delete_setting present", v).await?;
    ok("delete_setting absent", db.delete_setting("lang").await)?;
    version_is(db, "delete_setting absent", v).await?;
    eq!(
        "deleted",
        ok("get_setting", db.get_setting("lang").await)?,
        None,
    )
}

pub async fn options_round_trip<S: Store>(db: &S) -> Check {
    let mut v = version(db).await?;
    ok(
        "put_option",
        db.put_option(OptionOwner::Theme, "plum", "b", "2", T0)
            .await,
    )?;
    ok(
        "put_option",
        db.put_option(OptionOwner::Theme, "plum", "a", "1", T0)
            .await,
    )?;
    ok(
        "put_option",
        db.put_option(OptionOwner::Plugin, "plum", "a", "9", T0)
            .await,
    )?;
    ok(
        "put_option",
        db.put_option(OptionOwner::Theme, "other", "a", "5", T0)
            .await,
    )?;
    ok(
        "put_option upsert",
        db.put_option(OptionOwner::Theme, "plum", "b", "3", T0)
            .await,
    )?;
    v += 5;
    version_is(db, "put_option x5", v).await?;
    let kv = |k: &str, x: &str| (k.to_owned(), x.to_owned());
    eq!(
        "options by key, per owner kind and id",
        ok("options", db.options(OptionOwner::Theme, "plum").await)?,
        vec![kv("a", "1"), kv("b", "3")],
    )?;
    eq!(
        "plugin with the same id is separate",
        ok("options", db.options(OptionOwner::Plugin, "plum").await)?,
        vec![kv("a", "9")],
    )?;
    eq!(
        "delete_options count",
        ok(
            "delete_options",
            db.delete_options(OptionOwner::Theme, "plum").await,
        )?,
        2,
    )?;
    v += 1;
    version_is(db, "delete_options with rows", v).await?;
    eq!(
        "delete_options none",
        ok(
            "delete_options",
            db.delete_options(OptionOwner::Theme, "plum").await,
        )?,
        0,
    )?;
    version_is(db, "delete_options without rows", v).await?;
    eq!(
        "others kept",
        (
            ok("options", db.options(OptionOwner::Plugin, "plum").await)?.len(),
            ok("options", db.options(OptionOwner::Theme, "other").await)?.len(),
        ),
        (1, 1),
    )
}

pub async fn plugins_round_trip<S: Store>(db: &S) -> Check {
    let v = version(db).await?;
    let p = |id: &str, enabled, reason: Option<&str>, at| PluginState {
        id: id.into(),
        enabled,
        disabled_reason: reason.map(Into::into),
        updated_at: at,
    };
    ok("put_plugin", db.put_plugin(p("zeta", true, None, 1)).await)?;
    ok("put_plugin", db.put_plugin(p("alpha", true, None, 1)).await)?;
    ok(
        "put_plugin upsert",
        db.put_plugin(p("zeta", false, Some("crashed"), 2)).await,
    )?;
    version_is(db, "put_plugin x3", v + 3).await?;
    eq!(
        "list_plugins by id",
        ok("list_plugins", db.list_plugins().await)?,
        vec![
            p("alpha", true, None, 1),
            p("zeta", false, Some("crashed"), 2),
        ],
    )
}

/// What a reader page reads: the theme's options and, for the enabled plugins among the
/// bundled names, each plugin's own options. Sorted before comparing, so the row order of an
/// implementation does not matter but a lost "enabled" marker or a leaked row does.
pub async fn render_options_per_plugin<S: Store>(db: &S) -> Check {
    let kv = |k: &str, x: &str| (k.to_owned(), x.to_owned());
    let plugin = |id: &str, enabled| PluginState {
        id: id.into(),
        enabled,
        disabled_reason: None,
        updated_at: 1,
    };
    let read = |bundled: &'static [&'static str]| async move {
        let (mut theme_options, mut plugins) =
            ok("render_options", db.render_options("plum", bundled).await)?;
        theme_options.sort();
        plugins.sort();
        for (_, options) in &mut plugins {
            options.sort();
        }
        Ok::<_, String>((theme_options, plugins))
    };
    for (owner, id, key, value) in [
        (OptionOwner::Theme, "plum", "b", "2"),
        (OptionOwner::Theme, "plum", "a", "1"),
        (OptionOwner::Theme, "other", "z", "9"),
    ] {
        ok("put_option", db.put_option(owner, id, key, value, T0).await)?;
    }
    eq!(
        "no plugins: the theme's options only",
        read(&["alpha", "beta"]).await?,
        (vec![kv("a", "1"), kv("b", "2")], vec![]),
    )?;
    eq!(
        "nothing bundled: the theme's options only",
        read(&[]).await?,
        (vec![kv("a", "1"), kv("b", "2")], vec![]),
    )?;
    // A disabled plugin is not listed, its options not returned.
    ok("put_plugin", db.put_plugin(plugin("alpha", false)).await)?;
    ok(
        "put_option",
        db.put_option(OptionOwner::Plugin, "alpha", "x", "1", T0)
            .await,
    )?;
    eq!(
        "a disabled plugin is left out",
        read(&["alpha", "beta"]).await?.1,
        vec![],
    )?;
    // Enabled with no stored options: still listed.
    ok("put_plugin", db.put_plugin(plugin("beta", true)).await)?;
    eq!(
        "an enabled plugin without options is listed",
        read(&["alpha", "beta"]).await?.1,
        vec![("beta".to_owned(), vec![])],
    )?;
    // Several enabled plugins: each gets only its own options. `gamma` is enabled with
    // options but not bundled, so it is not read.
    ok("put_plugin", db.put_plugin(plugin("alpha", true)).await)?;
    ok("put_plugin", db.put_plugin(plugin("gamma", true)).await)?;
    for (id, key, value) in [("beta", "y", "2"), ("alpha", "w", "3"), ("gamma", "g", "4")] {
        ok(
            "put_option",
            db.put_option(OptionOwner::Plugin, id, key, value, T0).await,
        )?;
    }
    eq!(
        "each enabled bundled plugin gets only its own options",
        read(&["alpha", "beta"]).await?,
        (
            vec![kv("a", "1"), kv("b", "2")],
            vec![
                ("alpha".to_owned(), vec![kv("w", "3"), kv("x", "1")]),
                ("beta".to_owned(), vec![kv("y", "2")]),
            ],
        ),
    )?;
    eq!(
        "nothing bundled: no plugin, even enabled ones with options",
        read(&[]).await?.1,
        vec![],
    )
}

pub async fn webhooks_round_trip<S: Store>(db: &S) -> Check {
    let nw = |url: &str| NewWebhook {
        url: url.into(),
        events: "content.changed".into(),
        secret: "s3cret".into(),
        enabled: true,
        created_at: T0,
        comment_cursor: 0,
    };
    let a = ok(
        "create_webhook",
        db.create_webhook(nw("https://a.example")).await,
    )?;
    let b = ok(
        "create_webhook",
        db.create_webhook(nw("https://b.example")).await,
    )?;
    let list = ok("list_webhooks", db.list_webhooks().await)?;
    eq!(
        "list_webhooks by id",
        list.iter().map(|w| w.id).collect::<Vec<_>>(),
        super::kit::asc(&[a, b]),
    )?;
    let changed = Webhook {
        id: a,
        url: "https://c.example".into(),
        events: "a,b".into(),
        secret: "new".into(),
        enabled: false,
        created_at: T0 + 50,
        comment_cursor: 0,
    };
    ok("update_webhook", db.update_webhook(&changed).await)?;
    let got = ok("list_webhooks", db.list_webhooks().await)?
        .into_iter()
        .find(|w| w.id == a)
        .ok_or("webhook missing")?;
    eq!(
        "update_webhook writes all but created_at",
        got,
        Webhook {
            created_at: T0,
            ..changed.clone()
        },
    )?;
    let missing = a.max(b) + 1000;
    fails(
        "update_webhook missing",
        db.update_webhook(&Webhook {
            id: missing,
            ..changed
        })
        .await,
        ErrorCode::NotFound,
    )?;
    ok("delete_webhook", db.delete_webhook(a).await)?;
    fails(
        "delete_webhook again",
        db.delete_webhook(a).await,
        ErrorCode::NotFound,
    )?;
    eq!(
        "one left",
        ok("list_webhooks", db.list_webhooks().await)?.len(),
        1,
    )?;
    for i in 1..crate::MAX_WEBHOOKS {
        ok(
            "create_webhook up to the cap",
            db.create_webhook(nw(&format!("https://{i}.example"))).await,
        )?;
    }
    fails(
        "create_webhook over the cap",
        db.create_webhook(nw("https://over.example")).await,
        ErrorCode::WebhookLimit,
    )?;
    ok("delete_webhook", db.delete_webhook(b).await)?;
    ok(
        "create_webhook after a delete",
        db.create_webhook(nw("https://again.example")).await,
    )?;
    eq!(
        "at the cap",
        ok("list_webhooks", db.list_webhooks().await)?.len(),
        crate::MAX_WEBHOOKS,
    )
}

/// Rotation (#210): one write of the secret alone, the row as written back, `NotFound`.
pub async fn webhook_secret_set<S: Store>(db: &S) -> Check {
    let a = ok(
        "create_webhook",
        db.create_webhook(NewWebhook {
            url: "https://a.example/in".into(),
            events: "post.published".into(),
            secret: "old-sealed".into(),
            enabled: false,
            created_at: T0,
            comment_cursor: 0,
        })
        .await,
    )?;
    let before = ok("list_webhooks", db.list_webhooks().await)?
        .into_iter()
        .find(|w| w.id == a)
        .ok_or("webhook missing")?;
    let got = ok(
        "set_webhook_secret",
        db.set_webhook_secret(a, "new-sealed").await,
    )?;
    let want = Webhook {
        secret: "new-sealed".into(),
        ..before
    };
    eq!("set_webhook_secret returns the row", got, want.clone())?;
    let stored = ok("list_webhooks", db.list_webhooks().await)?
        .into_iter()
        .find(|w| w.id == a)
        .ok_or("webhook missing")?;
    eq!("only the secret changed", stored, want)?;
    fails(
        "set_webhook_secret missing",
        db.set_webhook_secret(a + 1000, "x").await,
        ErrorCode::NotFound,
    )?;
    eq!(
        "a missing id adds no row",
        ok("list_webhooks", db.list_webhooks().await)?.len(),
        1,
    )
}

fn log_query() -> LogQuery<'static> {
    LogQuery {
        limit: 100,
        ..LogQuery::default()
    }
}

async fn log_ids<S: Store>(db: &S, q: LogQuery<'_>) -> Got<Vec<i64>> {
    Ok(ok("query_log", db.query_log(q).await)?
        .iter()
        .map(|e| e.id)
        .collect())
}

pub async fn log_query_and_cursor<S: Store>(db: &S) -> Check {
    let a = user(db, "alice").await?;
    let missing = plumblog_model::UserId(a.0 + 1000);
    fails(
        "append with missing actor",
        db.append(event(1, EventKind::SignIn, Some(missing))?).await,
        ErrorCode::InvalidInput,
    )?;
    // Appended out of time order: ids do not follow at_ms.
    let mut rows = Vec::new();
    for (t, kind, actor) in [
        (300, EventKind::SignIn, Some(a)),
        (100, EventKind::Deploy, None),
        (300, EventKind::Deploy, None),
        (200, EventKind::SignIn, Some(a)),
        (300, EventKind::SignIn, None),
    ] {
        let mut e = event(t, kind, actor)?;
        if kind == EventKind::Deploy {
            e = e.error(ErrorCode::Storage);
        }
        let id = ok("append", db.append(e.clone()).await)?;
        rows.push(((t, id), e));
    }
    let entries = ok("query_log", db.query_log(log_query()).await)?;
    let first = rows.first().ok_or("no rows")?;
    let stored = entries
        .iter()
        .find(|x| x.id == first.0.1)
        .ok_or("first entry missing")?;
    eq!("event round trip", &stored.event, &first.1)?;
    let newest: Vec<(u64, i64)> = desc(&rows.iter().map(|r| r.0).collect::<Vec<_>>());
    let pick = |f: &dyn Fn(&(u64, i64)) -> bool| -> Vec<i64> {
        newest.iter().filter(|x| f(x)).map(|x| x.1).collect()
    };
    eq!(
        "newest first (at_ms, id)",
        log_ids(db, log_query()).await?,
        pick(&|_| true),
    )?;

    let kind_of = |id: i64| rows.iter().find(|r| r.0.1 == id).map(|r| r.1.kind());
    let actor_of = |id: i64| {
        rows.iter()
            .find(|r| r.0.1 == id)
            .and_then(|r| r.1.actor_id())
    };
    let mut q = log_query();
    q.kind = Some(EventKind::SignIn);
    eq!(
        "kind filter",
        log_ids(db, q).await?,
        pick(&|x| kind_of(x.1) == Some(EventKind::SignIn)),
    )?;
    let mut q = log_query();
    q.actor = Some(a);
    eq!(
        "actor filter",
        log_ids(db, q).await?,
        pick(&|x| actor_of(x.1) == Some(a)),
    )?;
    let mut q = log_query();
    q.from_ms = Some(200);
    q.to_ms = Some(300);
    eq!(
        "from inclusive, to exclusive",
        log_ids(db, q).await?,
        pick(&|x| x.0 == 200),
    )?;

    let mut paged = Vec::new();
    let mut q = log_query();
    q.limit = 2;
    for _ in 0..10 {
        let page = ok("query_log", db.query_log(q).await)?;
        let Some(last) = page.last() else { break };
        q.before = Some((last.event.at_ms(), last.id));
        paged.extend(page.iter().map(|e| e.id));
    }
    eq!("cursor pages", paged, pick(&|_| true))?;
    let mut q = log_query();
    q.limit = 0;
    eq!("limit 0", log_ids(db, q).await?, Vec::new())
}

type Seeded = (
    plumblog_model::UserId,
    plumblog_model::UserId,
    Vec<(&'static str, u64, i64)>,
);

/// Seven entries over two users. Ids do not follow `at_ms`; three rows share 200, three 300.
async fn seed_filter_log<S: Store>(db: &S) -> Got<Seeded> {
    let a = user(db, "alice").await?;
    let b = user(db, "bob").await?;
    let rid = |s: &str| RequestId::parse(s).ok_or("request id rejected");
    // (name, event): ids do not follow at_ms; three rows share at_ms 200, three share 300.
    let spec: Vec<(&str, Event)> = vec![
        (
            "in",
            Event::new(EventKind::SignIn, rid("req-in")?, 100)
                .actor(Some(a))
                .subject("ann"),
        ),
        (
            "fail",
            Event::new(EventKind::SignInFailed, rid("req-fail")?, 200).subject("100%_done"),
        ),
        (
            "err",
            Event::new(EventKind::Error, rid("req-err")?, 200)
                .error(ErrorCode::Storage)
                .subject("Disk FULL"),
        ),
        (
            "conf",
            Event::new(EventKind::ContentChanged, rid("req-conf")?, 300)
                .actor(Some(b))
                .error(ErrorCode::Conflict)
                .subject("post")
                .field("note", "Hello World"),
        ),
        (
            "dep",
            Event::new(EventKind::Deploy, rid("req-dep")?, 200).subject("100x done"),
        ),
        (
            "us",
            Event::new(EventKind::SignIn, rid("req-us")?, 300).subject("a_c"),
        ),
        (
            "abc",
            Event::new(EventKind::SignIn, rid("req-abc")?, 300)
                .actor(Some(a))
                .subject(r"a\c abc"),
        ),
    ];
    let mut ids = Vec::new();
    for (name, e) in &spec {
        let at = e.at_ms();
        ids.push((*name, at, ok("append", db.append(e.clone()).await)?));
    }
    Ok((a, b, ids))
}

/// `ids` rows as ids, newest first, of the named entries.
fn want(ids: &[(&str, u64, i64)], names: &[&str]) -> Vec<i64> {
    let mut v: Vec<(u64, i64)> = ids
        .iter()
        .filter(|r| names.contains(&r.0))
        .map(|r| (r.1, r.2))
        .collect();
    v.sort_unstable_by(|x, y| y.cmp(x));
    v.into_iter().map(|r| r.1).collect()
}

const ALL_NAMES: [&str; 7] = ["in", "fail", "err", "conf", "dep", "us", "abc"];

/// Every filter of `query_log` alone, and text search.
pub async fn log_filters<S: Store>(db: &S) -> Check {
    let (_, b, ids) = seed_filter_log(db).await?;
    let want = |names: &[&str]| want(&ids, names);
    let base = LogQuery {
        limit: 100,
        ..LogQuery::default()
    };

    let mut q = base;
    q.min_severity = Some(Severity::Info);
    eq!("info is no filter", log_ids(db, q).await?, want(&ALL_NAMES))?;
    q.min_severity = Some(Severity::Warning);
    // fail: kind warns; err: kind is an error; conf: the error code raises it.
    eq!(
        "level warning",
        log_ids(db, q).await?,
        want(&["fail", "err", "conf"])
    )?;
    q.min_severity = Some(Severity::Error);
    eq!("level error", log_ids(db, q).await?, want(&["err"]))?;
    q = base;
    q.error_code = Some(ErrorCode::Conflict);
    eq!("error code", log_ids(db, q).await?, want(&["conf"]))?;
    q = base;
    q.actor = Some(b);
    eq!("actor", log_ids(db, q).await?, want(&["conf"]))?;
    q = base;
    q.text = Some("req-fail");
    eq!("text: request id", log_ids(db, q).await?, want(&["fail"]))?;
    q.text = Some("req-fai");
    eq!(
        "text: request id is exact",
        log_ids(db, q).await?,
        Vec::new()
    )?;
    q.text = Some("disk full");
    eq!(
        "text: subject, any case",
        log_ids(db, q).await?,
        want(&["err"])
    )?;
    q.text = Some("hello wor");
    eq!("text: field value", log_ids(db, q).await?, want(&["conf"]))?;
    q.text = Some("note");
    eq!("text: field key", log_ids(db, q).await?, want(&["conf"]))?;
    q.text = Some("100%");
    eq!("text: % is literal", log_ids(db, q).await?, want(&["fail"]))?;
    q.text = Some("a_c");
    eq!("text: _ is literal", log_ids(db, q).await?, want(&["us"]))?;
    q.text = Some(r"a\c");
    eq!(
        "text: backslash is literal",
        log_ids(db, q).await?,
        want(&["abc"])
    )?;
    q.text = Some("nothing like this");
    eq!("text: no match", log_ids(db, q).await?, Vec::new())?;

    Ok(())
}

/// Filters together, and pages that end inside a run of equal `at_ms`.
pub async fn log_filters_combined_and_paged<S: Store>(db: &S) -> Check {
    let (a, _, ids) = seed_filter_log(db).await?;
    let want = |names: &[&str]| want(&ids, names);
    let base = LogQuery {
        limit: 100,
        ..LogQuery::default()
    };
    let mut q;
    q = base;
    q.min_severity = Some(Severity::Warning);
    q.from_ms = Some(200);
    q.to_ms = Some(300);
    eq!(
        "level and range",
        log_ids(db, q).await?,
        want(&["fail", "err"])
    )?;
    q.kind = Some(EventKind::Error);
    q.error_code = Some(ErrorCode::Storage);
    q.text = Some("disk");
    eq!(
        "kind, level, code, range, text",
        log_ids(db, q).await?,
        want(&["err"])
    )?;
    q.actor = Some(a);
    eq!(
        "one more filter excludes it",
        log_ids(db, q).await?,
        Vec::new()
    )?;
    q = base;
    q.kind = Some(EventKind::SignIn);
    q.actor = Some(a);
    eq!(
        "kind and actor",
        log_ids(db, q).await?,
        want(&["in", "abc"])
    )?;

    // Pages of 2 across the equal-at_ms runs: each row once, in order.
    for filter in [None, Some(Severity::Warning)] {
        let mut q = LogQuery {
            limit: 2,
            min_severity: filter,
            ..LogQuery::default()
        };
        let mut seen = Vec::new();
        for _ in 0..10 {
            let page = ok("query_log", db.query_log(q).await)?;
            let Some(last) = page.last() else { break };
            q.before = Some((last.event.at_ms(), last.id));
            seen.extend(page.iter().map(|e| e.id));
        }
        let all = if filter.is_some() {
            want(&["fail", "err", "conf"])
        } else {
            want(&["in", "fail", "err", "conf", "dep", "us", "abc"])
        };
        eq!("paging over equal at_ms", seen, all)?;
    }

    // The actor's name rides along; a system event has none.
    let page = ok("query_log", db.query_log(base).await)?;
    let name_of = |n: &str| {
        let id = ids.iter().find(|r| r.0 == n).map(|r| r.2);
        page.iter()
            .find(|e| Some(e.id) == id)
            .map(|e| e.actor_name.clone())
    };
    eq!("actor name", name_of("conf"), Some(Some("bob".to_owned())))?;
    eq!("system event has no name", name_of("dep"), Some(None))
}

/// A caller's minute is claimed once: the first claim is `true`, later ones in that minute
/// `false`; another key or the next minute is its own; claims older than the minute before
/// the newest are gone, so the same old minute can be claimed again.
pub async fn log_claim_once_a_minute<S: Store>(db: &S) -> Check {
    let claim = |k: &'static str, m: i64| db.claim_log_minute(k, m);
    that(
        "first claim",
        ok("claim", claim("write:token:1", 100).await)?,
    )?;
    eq!(
        "same minute again",
        ok("claim", claim("write:token:1", 100).await)?,
        false
    )?;
    that(
        "another caller",
        ok("claim", claim("write:user:2", 100).await)?,
    )?;
    that(
        "next minute",
        ok("claim", claim("write:token:1", 101).await)?,
    )?;
    eq!(
        "the minute before is kept",
        ok("claim", claim("write:token:1", 100).await)?,
        false
    )?;
    that(
        "a later claim",
        ok("claim", claim("write:user:2", 102).await)?,
    )?;
    that(
        "minute 100 was swept with the claim at 102",
        ok("claim", claim("write:token:1", 100).await)?,
    )
}

/// One write counted in minute `m` (limit `limit`), day 5, not capped by the day.
fn slot(key: &str, m: i64, limit: u32) -> WriteSlot<'_> {
    WriteSlot {
        key,
        minute: m,
        minute_limit: limit,
        day: 5,
        day_cap: DayCap::None,
        reserve: 0,
    }
}

/// A caller's writes are counted up to the limit in its minute, then refused; a refusal leaves
/// the count as it was (seen through a higher limit); each key and each later minute counts on
/// its own; an earlier minute (a clock behind) counts in the stored one; limit 0 refuses.
pub async fn rate_count_per_minute<S: Store>(db: &S) -> Check {
    let count = |k: &'static str, m: i64, limit: u32| async move {
        ok("count_write", db.count_write(&slot(k, m, limit)).await)
    };
    let (yes, minute) = (Counted::Allowed, Counted::Minute);
    for i in 1..=3 {
        eq!(
            &format!("write {i} of 3"),
            count("write:token:1", 100, 3).await?,
            yes
        )?;
    }
    for i in 0..2 {
        eq!(
            &format!("refusal {i}"),
            count("write:token:1", 100, 3).await?,
            minute
        )?;
    }
    eq!(
        "refusals added nothing: a limit of 4 allows one more",
        count("write:token:1", 100, 4).await?,
        yes
    )?;
    eq!(
        "then 4 is full",
        count("write:token:1", 100, 4).await?,
        minute
    )?;
    eq!("another key", count("write:user:2", 100, 3).await?, yes)?;
    eq!(
        "an earlier minute counts in the full one",
        count("write:token:1", 99, 4).await?,
        minute
    )?;
    for i in 1..=3 {
        eq!(
            &format!("next minute, write {i}"),
            count("write:token:1", 101, 3).await?,
            yes
        )?;
    }
    eq!(
        "next minute full",
        count("write:token:1", 101, 3).await?,
        minute
    )?;
    eq!(
        "the other key still has room",
        count("write:user:2", 100, 3).await?,
        yes
    )?;
    eq!(
        "limit 0 refuses",
        count("write:user:3", 100, 0).await?,
        minute
    )?;
    eq!(
        "and counted nothing",
        count("write:user:3", 100, 1).await?,
        yes
    )
}

/// The day cap setting of [`rate_count_daily_rows`]: default 10, range 0 to 100.
const DAILY_ROWS: IntSetting = IntSetting {
    key: "write_daily_rows",
    min: 0,
    max: 100,
    default: 10,
};

/// The day's rows: refused when the write's reservation (1 row here) would pass the cap the
/// setting names (its default while unset or out of range), the minute still checked first; a
/// refusal adds nothing; `add_day_rows` adds only on the stored day; a later day restarts at
/// 0, an earlier one counts in the stored day; an uncapped caller is never refused by the day.
pub async fn rate_count_daily_rows<S: Store>(db: &S) -> Check {
    const SETTING: IntSetting = DAILY_ROWS;
    let at = |key: &'static str, day: i64, cap: DayCap| WriteSlot {
        key,
        minute: day * 1440,
        minute_limit: 1000,
        day,
        day_cap: cap,
        reserve: 1,
    };
    let capped = DayCap::Setting(SETTING);
    let count = |s: WriteSlot<'static>| async move { ok("count_write", db.count_write(&s).await) };
    let add = |k: &'static str, day: i64, rows: i64| async move {
        ok("add_day_rows", db.add_day_rows(k, day, rows).await)
    };
    let (yes, day) = (Counted::Allowed, Counted::Day);
    let k = "write:token:7";
    eq!(
        "first write reserves 1",
        count(at(k, 5, capped)).await?,
        yes
    )?;
    add(k, 5, 8).await?;
    eq!(
        "9 + 1 fits the default 10",
        count(at(k, 5, capped)).await?,
        yes
    )?;
    eq!("10 of 10: refused", count(at(k, 5, capped)).await?, day)?;
    eq!("again refused", count(at(k, 5, capped)).await?, day)?;
    eq!("uncapped passes", count(at(k, 5, DayCap::None)).await?, yes)?;
    eq!(
        "uncapped at a full minute: the minute, never the day",
        ok(
            "count_write",
            db.count_write(&WriteSlot {
                minute_limit: 1,
                ..at(k, 5, DayCap::None)
            })
            .await
        )?,
        Counted::Minute
    )?;
    ok("put_setting", db.put_setting(SETTING.key, "11", T0).await)?;
    eq!(
        "a cap of 11 allows one: the refusals and the uncapped write added nothing",
        count(at(k, 5, capped)).await?,
        yes
    )?;
    eq!("11 of 11", count(at(k, 5, capped)).await?, day)?;
    eq!(
        "an earlier day counts in the full one",
        count(at(k, 4, capped)).await?,
        day
    )?;
    add(k, 4, 50).await?;
    eq!(
        "the next day starts at 0",
        count(at(k, 6, capped)).await?,
        yes
    )?;
    add(k, 5, 50).await?;
    eq!(
        "rows for the day before are not added",
        count(at(k, 6, capped)).await?,
        yes
    )?;
    ok("put_setting", db.put_setting(SETTING.key, "0", T0).await)?;
    eq!("cap 0 refuses", count(at(k, 6, capped)).await?, day)?;
    eq!(
        "cap 0 refuses a new key too",
        count(at("write:token:8", 6, capped)).await?,
        day
    )?;
    ok("put_setting", db.put_setting(SETTING.key, "1000", T0).await)?;
    eq!(
        "out of range: the default 10, 0 rows so far",
        count(at("write:token:8", 6, capped)).await?,
        yes
    )?;
    add("write:token:8", 6, 9).await?;
    eq!(
        "and refused at it",
        count(at("write:token:8", 6, capped)).await?,
        day
    )?;
    ok(
        "put_setting",
        db.put_setting(SETTING.key, "\"5\"", T0).await,
    )?;
    eq!(
        "not an integer: the default too",
        count(at("write:token:8", 6, capped)).await?,
        day
    )
}

/// A capped write reserves its estimate up front: refused once fewer rows than that are left,
/// so writes counted together cannot all pass just under the cap; a refusal and an uncapped
/// write reserve nothing; `add_day_rows` trades the reservation for the real rows (a negative
/// amount) and never takes the day below 0.
pub async fn rate_count_reserve<S: Store>(db: &S) -> Check {
    const SETTING: IntSetting = IntSetting {
        key: "write_daily_rows",
        min: 0,
        max: 1000,
        default: 100,
    };
    let at = |key: &'static str, cap: DayCap| WriteSlot {
        key,
        minute: 9 * 1440,
        minute_limit: 1000,
        day: 9,
        day_cap: cap,
        reserve: 40,
    };
    let capped = DayCap::Setting(SETTING);
    let count = |s: WriteSlot<'static>| async move { ok("count_write", db.count_write(&s).await) };
    let add = |k: &'static str, rows: i64| async move {
        ok("add_day_rows", db.add_day_rows(k, 9, rows).await)
    };
    let (yes, day) = (Counted::Allowed, Counted::Day);
    let k = "write:user:9";
    eq!("0 + 40 fits 100", count(at(k, capped)).await?, yes)?;
    eq!("40 + 40 fits 100", count(at(k, capped)).await?, yes)?;
    eq!(
        "80 + 40 would pass 100: refused while both are in flight",
        count(at(k, capped)).await?,
        day
    )?;
    eq!(
        "uncapped: reserves nothing",
        count(at(k, DayCap::None)).await?,
        yes
    )?;
    // The first write wrote 10 rows: 30 of its 40 come back.
    add(k, 10 - 40).await?;
    eq!("50 + 40 fits 100", count(at(k, capped)).await?, yes)?;
    eq!("90 + 40 does not", count(at(k, capped)).await?, day)?;
    // A refund larger than the day holds (its row reset meanwhile) stops at 0.
    add(k, -1000).await?;
    eq!(
        "floored at 0: 0 + 40 fits",
        count(at(k, capped)).await?,
        yes
    )?;
    add(k, 20).await?;
    eq!("60 + 40 fits exactly", count(at(k, capped)).await?, yes)?;
    eq!("100 + 40 does not", count(at(k, capped)).await?, day)?;
    eq!(
        "a cap under one reservation refuses a new key",
        count(at(
            "write:user:10",
            DayCap::Setting(IntSetting {
                default: 39,
                ..SETTING
            })
        ))
        .await?,
        day
    )
}

pub async fn log_prune<S: Store>(db: &S) -> Check {
    let mut ids = Vec::new();
    for t in [10, 20, 30, 30, 40, 50] {
        ids.push((
            t,
            ok(
                "append",
                db.append(event(t, EventKind::Deploy, None)?).await,
            )?,
        ));
    }
    // Bounded: one row per call, oldest first; the next call continues.
    eq!(
        "limit 1 deletes one",
        ok("prune_log", db.prune_log(30, 100, 1).await)?,
        1,
    )?;
    let after_one = log_ids(db, log_query()).await?;
    eq!(
        "the oldest went first",
        after_one.contains(&ids[0].1),
        false
    )?;
    eq!("the next stays", after_one.contains(&ids[1].1), true)?;
    eq!(
        "prune by age (at_ms < 30) continues",
        ok("prune_log", db.prune_log(30, 100, 100).await)?,
        1,
    )?;
    eq!(
        "prune by count keeps the newest 2",
        ok("prune_log", db.prune_log(0, 2, 100).await)?,
        2,
    )?;
    let newest = desc(&ids);
    eq!(
        "left",
        log_ids(db, log_query()).await?,
        newest[..2].iter().map(|x| x.1).collect::<Vec<_>>(),
    )?;
    eq!(
        "nothing to prune",
        ok("prune_log", db.prune_log(0, 2, 100).await)?,
        0,
    )?;
    eq!(
        "keep 0 empties",
        ok("prune_log", db.prune_log(0, 0, 100).await)?,
        2,
    )
}

/// Subject and fields survive storage byte for byte (newlines, tabs, backslashes), and what
/// redaction removed before the write is still gone after the read.
pub async fn log_detail_redacted<S: Store>(db: &S) -> Check {
    let r = plumblog_syslog::REDACTED;
    let e = event(1, EventKind::SettingsChanged, None)?
        .subject("line1\nline2\ttab \\n")
        .field("from", "a\\b")
        .field("setupCode", "K7QX-29PL")
        .field("x-forwarded-for", "203.0.113.9, 198.51.100.7")
        .field(
            "note",
            "reach me at reader@example.com from 203.0.113.9:443",
        )
        .field("body", r#"{"password":"hunter2","lang":"vi"}"#)
        .field("url", "https://example.com/cb?token=abc123&page=2")
        .field("to", "");
    let id = ok("append", db.append(e.clone()).await)?;
    let got = ok("query_log", db.query_log(log_query()).await)?;
    let stored = got.iter().find(|x| x.id == id).ok_or("entry missing")?;
    eq!("detail round trip", &stored.event, &e)?;
    let values: Vec<String> = stored.event.fields().iter().map(|f| f.1.clone()).collect();
    eq!(
        "secrets stay redacted",
        values,
        vec![
            "a\\b".to_owned(),
            r.to_owned(),
            r.to_owned(),
            format!("reach me at {r} from {r}:443"),
            format!(r#"{{"password":"{r}","lang":"vi"}}"#),
            format!("https://example.com/cb?token={r}&page=2"),
            String::new(),
        ],
    )
}

/// The daily job applies both caps and leaves one `job.run` entry saying what it did.
pub async fn log_retention_job<S: Store>(db: &S) -> Check {
    const DAY: u64 = 24 * 60 * 60 * 1000;
    let now = 100 * DAY;
    // Two rows older than 30 days, four within; the cap of 3 then drops the oldest recent one.
    let mut recent = Vec::new();
    for t in [10 * DAY, 60 * DAY, 80 * DAY, 90 * DAY, 95 * DAY, 99 * DAY] {
        let id = ok(
            "append",
            db.append(event(t, EventKind::Deploy, None)?).await,
        )?;
        if t >= 90 * DAY {
            recent.push((t, id));
        }
    }
    let retention = plumblog_syslog::Retention {
        max_age_days: 30,
        max_rows: 3,
        per_run: 100,
        passes: 1,
    };
    let scope = plumblog_syslog::Scope::new(
        plumblog_model::RequestId::parse("job-1").ok_or("request id rejected")?,
        None,
    );
    eq!(
        "deleted by age and by count",
        ok(
            "retention_job",
            crate::retention_job(db, &scope, retention, now, |_| ()).await,
        )?,
        3,
    )?;
    let log = ok("query_log", db.query_log(log_query()).await)?;
    let job = log.first().ok_or("job event missing")?;
    eq!("job event kind", job.event.kind(), EventKind::ScheduledJob)?;
    eq!(
        "job event subject",
        job.event.subject_text(),
        crate::RETENTION_JOB
    )?;
    eq!(
        "job event request id",
        job.event.request_id().as_str(),
        "job-1"
    )?;
    eq!(
        "job event fields",
        job.event.fields(),
        &[("deleted".to_owned(), "3".to_owned())][..],
    )?;
    eq!(
        "rows kept: the newest 3, then the job event",
        log.iter().skip(1).map(|e| e.id).collect::<Vec<_>>(),
        desc(&recent).iter().map(|x| x.1).collect::<Vec<_>>(),
    )
}

/// A backlog larger than one delete drains in the same run: deletes repeat while full, up to
/// `passes`; what is left past them goes next run.
pub async fn log_retention_job_passes<S: Store>(db: &S) -> Check {
    const DAY: u64 = 24 * 60 * 60 * 1000;
    let now = 100 * DAY;
    for t in 1..=7 {
        ok(
            "append",
            db.append(event(t, EventKind::Deploy, None)?).await,
        )?;
    }
    let retention = plumblog_syslog::Retention {
        max_age_days: 30,
        max_rows: 1_000,
        per_run: 2,
        passes: 3,
    };
    let scope = plumblog_syslog::Scope::new(
        plumblog_model::RequestId::parse("job-3").ok_or("request id rejected")?,
        None,
    );
    let first = ok(
        "retention_job",
        crate::retention_job(db, &scope, retention, now, |_| ()).await,
    )?;
    eq!("three full deletes in one run", first, 6)?;
    eq!("counted as three passes", retention.passes_for(first), 3)?;
    // One old row and the first run's own entry (recent) are left.
    let second = ok(
        "retention_job",
        crate::retention_job(db, &scope, retention, now, |_| ()).await,
    )?;
    eq!("the rest next run", second, 1)?;
    eq!("one pass: it was not full", retention.passes_for(second), 1)
}

/// A failure to record the job's own entry never undoes or stops the prune: the rows are
/// gone, the job succeeds, and the failure is reported once with the job's request id.
pub async fn log_retention_job_record_failure<S: Store>(db: &S) -> Check {
    ok(
        "append",
        db.append(event(1, EventKind::Deploy, None)?).await,
    )?;
    let ghost = plumblog_model::UserId(999_999);
    let scope = plumblog_syslog::Scope::new(
        plumblog_model::RequestId::parse("job-2").ok_or("request id rejected")?,
        Some(ghost),
    );
    let retention = plumblog_syslog::Retention {
        max_age_days: 1,
        ..plumblog_syslog::Retention::default()
    };
    let mut reports = Vec::new();
    eq!(
        "the job still succeeds",
        ok(
            "retention_job",
            crate::retention_job(db, &scope, retention, 10 * 24 * 60 * 60 * 1000, |m| {
                reports.push(m.to_owned());
            })
            .await,
        )?,
        1,
    )?;
    eq!("one report", reports.len(), 1)?;
    eq!(
        "report names the request",
        reports[0].starts_with("[req=job-2] syslog.record_failed kind=job.run"),
        true,
    )?;
    eq!("pruned anyway", log_ids(db, log_query()).await?, Vec::new())
}

pub async fn site_starts_at_version_1<S: Store>(db: &S) -> Check {
    version_is(db, "migration", 1).await
}

/// Author profiles, image alt text and redirects all show in reader responses, so writing
/// them bumps the content version; failed writes and no-op deletes do not.
pub async fn reader_metadata_versions<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let v = version(db).await?;
    let profile = ok("get_user", db.get_user(u).await)?;
    let edit = crate::ProfileUpdate {
        login: profile.login,
        slug: profile.slug,
        display_name: profile.display_name,
        bio: "New bio".into(),
    };
    ok(
        "update_profile",
        db.update_profile(u, edit.clone(), T0 + 1).await,
    )?;
    version_is(db, "update_profile", v + 1).await?;
    fails(
        "update_profile missing",
        db.update_profile(plumblog_model::UserId(u.0 + 1000), edit, T0 + 1)
            .await,
        ErrorCode::UserNotFound,
    )?;
    version_is(db, "failed update_profile", v + 1).await?;

    let m = ok(
        "create_media",
        db.create_media(super::kit::media("a.jpg", T0)).await,
    )?;
    version_is(db, "create_media", v + 1).await?;
    // An item on no page: its alt text is in no page either (D1's media trigger, 0039).
    ok("set_media_alt", db.set_media_alt(m, "A cat").await)?;
    version_is(db, "set_media_alt, unused", v + 1).await?;
    let mut cover = super::kit::post(u, "en", "cover", crate::PostStatus::Published);
    cover.cover_media_id = Some(m);
    super::kit::save(db, cover).await?;
    version_is(db, "a published post with it as cover", v + 2).await?;
    ok("set_media_alt shown", db.set_media_alt(m, "A dog").await)?;
    version_is(db, "set_media_alt on a cover", v + 3).await?;
    let missing = plumblog_model::MediaId(m.0 + 1000);
    fails(
        "set_media_alt missing",
        db.set_media_alt(missing, "x").await,
        ErrorCode::NotFound,
    )?;
    version_is(db, "failed set_media_alt", v + 3).await?;

    ok("put_redirect", db.put_redirect("/vi/a", "/vi/b", T0).await)?;
    version_is(db, "put_redirect", v + 4).await?;
    fails(
        "put_redirect to itself",
        db.put_redirect("/vi/c", "/vi/c", T0).await,
        ErrorCode::InvalidInput,
    )?;
    version_is(db, "failed put_redirect", v + 4).await?;
    ok("delete_redirect", db.delete_redirect("/vi/a").await)?;
    version_is(db, "delete_redirect", v + 5).await?;
    ok("delete_redirect absent", db.delete_redirect("/vi/a").await)?;
    version_is(db, "delete_redirect of an absent path", v + 5).await
}

/// `get_comment` and the shared moderation function on each store: permission first, one
/// `comment.moderated` event with ids only, the content version bumped when readers see it.
pub async fn comment_moderation<S: Store>(db: &S) -> Check {
    use crate::comment::moderate;
    use crate::{Actor, Moderation};
    use plumblog_model::{RequestId, Role};
    use plumblog_syslog::Scope;

    let u = user(db, "alice").await?;
    let pid = save(db, post(u, "vi", "p", PostStatus::Published)).await?;
    let cid = ok(
        "add_comment",
        db.add_comment(comment(pid, None, CommentStatus::Pending))
            .await,
    )?;
    let got = ok("get_comment", db.get_comment(cid).await)?;
    eq!(
        "get_comment",
        (got.id, got.post_id, got.status, got.author_name.as_str()),
        (cid, pid, CommentStatus::Pending, "Reader"),
    )?;
    fails(
        "get_comment unknown",
        db.get_comment(CommentId(cid.0 + 99)).await,
        ErrorCode::NotFound,
    )?;
    let scope = Scope::new(RequestId::parse("req-mod").ok_or("request id")?, Some(u));
    let writer = Actor {
        id: u,
        role: Role::Writer,
    };
    let ver = version(db).await?;
    fails(
        "moderate without an actor",
        moderate(db, &scope, None, cid, Moderation::Approve, 5, |_| {}).await,
        ErrorCode::Unauthenticated,
    )?;
    version_is(db, "refused moderation changes nothing", ver).await?;
    ok(
        "moderate approve (writer)",
        moderate(
            db,
            &scope,
            Some(writer),
            cid,
            Moderation::Approve,
            6,
            |_| {},
        )
        .await,
    )?;
    version_is(db, "approve bumps", ver + 1).await?;
    eq!(
        "approved",
        ok("get_comment", db.get_comment(cid).await)?.status,
        CommentStatus::Approved,
    )?;
    fails(
        "moderate unknown",
        moderate(
            db,
            &scope,
            Some(writer),
            CommentId(cid.0 + 99),
            Moderation::Spam,
            7,
            |_| {},
        )
        .await,
        ErrorCode::NotFound,
    )?;
    ok(
        "moderate delete",
        moderate(db, &scope, Some(writer), cid, Moderation::Delete, 8, |_| {}).await,
    )?;
    fails("deleted", db.get_comment(cid).await, ErrorCode::NotFound)?;
    moderation_log(db, u, cid, pid).await
}

/// The `comment.moderated` entries `comment_moderation` leaves: ids and status only.
async fn moderation_log<S: Store>(
    db: &S,
    u: plumblog_model::UserId,
    cid: CommentId,
    pid: PostId,
) -> Check {
    let log = ok(
        "query_log",
        db.query_log(LogQuery {
            kind: Some(EventKind::CommentModerated),
            limit: 10,
            ..LogQuery::default()
        })
        .await,
    )?;
    let seen: Vec<_> = log
        .iter()
        .map(|e| (e.event.actor_id(), e.event.fields().to_vec()))
        .collect();
    let fields = |status: &str| {
        vec![
            ("comment".to_owned(), cid.0.to_string()),
            ("post".to_owned(), pid.0.to_string()),
            ("status".to_owned(), status.to_owned()),
        ]
    };
    eq!(
        "one event per action, newest first, ids only",
        seen,
        vec![(Some(u), fields("deleted")), (Some(u), fields("approved"))],
    )
}

/// `submit` stores the comment pending with its HTML rendered once; `latest_comments` keeps
/// the newest `limit`, oldest first, and says whether older ones were left out.
pub async fn comment_submit_and_latest<S: Store>(db: &S) -> Check {
    use crate::comment::{check, submit};
    use plumblog_markdown::render_comment;
    use plumblog_model::RequestId;
    use plumblog_syslog::Scope;

    let u = user(db, "alice").await?;
    let pid = save(db, post(u, "vi", "p", PostStatus::Published)).await?;
    let scope = Scope::new(RequestId::unknown(), None);
    let body = "Hi *there* [x](https://a.example/) <b>b</b>";
    let checked = check("Ann", body).map_err(|e| format!("check: {e}"))?;
    let cid = ok("submit", submit(db, &scope, pid, checked, 7, |_| {}).await)?;
    let got = ok("get_comment", db.get_comment(cid).await)?;
    eq!(
        "submitted comment",
        (got.status, got.body.as_str(), got.body_html.as_deref()),
        (
            CommentStatus::Pending,
            body,
            Some(render_comment(body).html.as_str())
        ),
    )?;

    let mut ids = Vec::new();
    for t in 0..5 {
        ids.push(ok(
            "add_comment",
            db.add_comment(at(comment(pid, None, CommentStatus::Approved), 100 + t))
                .await,
        )?);
    }
    let latest = |limit| db.latest_comments(pid, CommentStatus::Approved, limit, 0);
    let (rows, more) = ok("latest_comments 3", latest(3).await)?;
    eq!(
        "newest 3, oldest first, more left",
        (rows.iter().map(|c| c.id).collect::<Vec<_>>(), more),
        (ids[2..].to_vec(), true),
    )?;
    let (rows, more) = ok("latest_comments 5", latest(5).await)?;
    eq!("all 5, none left", (rows.len(), more), (5, false))?;
    let (rows, more) = ok(
        "latest_comments pending",
        db.latest_comments(pid, CommentStatus::Pending, 10, 0).await,
    )?;
    eq!(
        "one status only",
        (rows.iter().map(|c| c.id).collect::<Vec<_>>(), more),
        (vec![cid], false),
    )?;
    // Older pages: skipping the newest 3 leaves the 2 before them, and the newest page's 3 are
    // never repeated.
    let (rows, more) = ok(
        "latest_comments skip 3",
        db.latest_comments(pid, CommentStatus::Approved, 3, 3).await,
    )?;
    eq!(
        "older page: the 2 before the newest 3, none left",
        (rows.iter().map(|c| c.id).collect::<Vec<_>>(), more),
        (ids[..2].to_vec(), false),
    )?;
    let (rows, more) = ok(
        "latest_comments skip 1 of 2",
        db.latest_comments(pid, CommentStatus::Approved, 2, 1).await,
    )?;
    eq!(
        "skipping 1 then 2: ids 2 and 3, older left",
        (rows.iter().map(|c| c.id).collect::<Vec<_>>(), more),
        (ids[2..4].to_vec(), true),
    )
}
