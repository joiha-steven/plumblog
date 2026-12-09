//! Trusted browsers end to end through the shared comment rules (`submit_as`, `edit_own`,
//! `delete_own`, `moderate`): the same cases run on the memory store and on D1.

use plumblog_comments::trust::EDIT_WINDOW_MS;
use plumblog_model::{CommentId, ErrorCode, RequestId, Role};
use plumblog_syslog::Scope;

use super::kit::{Check, T0, eq, fails, ok, post, save, user};
use crate::comment::{check, delete_own, edit_own, moderate, submit_as};
use crate::{Actor, CommentStatus, CommenterStatus, Moderation, PostStatus, Store};

fn ms(t: i64) -> u64 {
    u64::try_from(t).unwrap_or(0)
}

#[expect(
    clippy::too_many_lines,
    reason = "one case: a browser's whole life, so each step reads from the one before"
)]
pub async fn browser_flow<S: Store>(db: &S) -> Check {
    let owner = user(db, "alice").await?;
    let p = save(db, post(owner, "vi", "p", PostStatus::Published)).await?;
    let other_post = save(db, post(owner, "vi", "q", PostStatus::Published)).await?;
    let scope = Scope::new(RequestId::unknown(), None);
    let say = |name: &str, body: &str| check(name, body).map_err(|e| e.to_string());
    let mut t = T0;
    let mut send = |key: &'static str, reply: Option<CommentId>, post_id| {
        t += 1;
        (key, reply, post_id, t)
    };

    // A new browser waits; the answer is the same "pending" the reader always saw.
    let (k, r, pid, at) = send("ann", None, p);
    let first = ok(
        "first post",
        submit_as(
            db,
            &scope,
            pid,
            say("Ann", "hello").unwrap(),
            k,
            r,
            ms(at),
            |_| {},
        )
        .await,
    )?;
    eq!("a new browser waits", first.status, CommentStatus::Pending)?;
    let ann = ok("by hash", db.commenter_by_key_hash("ann").await)?.expect("created");
    eq!("browser is new", ann.status, CommenterStatus::New)?;
    let got = ok("get", db.get_comment(first.id).await)?;
    eq!(
        "linked to the browser",
        got.links.commenter_id,
        Some(ann.id)
    )?;

    // The owner approves it: the browser is trusted from now on.
    let actor = Some(Actor {
        id: owner,
        role: Role::Owner,
    });
    ok(
        "approve",
        moderate(
            db,
            &scope,
            actor,
            first.id,
            Moderation::Approve,
            ms(T0 + 10),
            |_| {},
        )
        .await,
    )?;
    eq!(
        "approval vouches for the browser",
        ok("by hash", db.commenter_by_key_hash("ann").await)?.map(|b| b.status),
        Some(CommenterStatus::Trusted)
    )?;
    // But the comment that earned the trust is closed to its author: they cannot swap its text
    // now that it is shown. Neither edit nor delete.
    fails(
        "edit after the approval that trusted the browser",
        edit_own(db, "ann", p, first.id, "swapped", ms(T0 + 11)).await,
        ErrorCode::CommentsClosed,
    )?;
    fails(
        "delete after that approval",
        delete_own(db, "ann", p, first.id, ms(T0 + 11)).await,
        ErrorCode::CommentsClosed,
    )?;
    eq!(
        "the text is the one the owner approved",
        ok("get", db.get_comment(first.id).await)?.body.as_str(),
        "hello"
    )?;
    let (k, r, pid, at) = send("ann", None, p);
    let second = ok(
        "second post",
        submit_as(
            db,
            &scope,
            pid,
            say("Ann", "again").unwrap(),
            k,
            r,
            ms(at),
            |_| {},
        )
        .await,
    )?;
    eq!(
        "a trusted browser posts at once",
        second.status,
        CommentStatus::Approved
    )?;

    // Replies: one level; a reply to a reply keeps the root; only approved comments on this post.
    let (k, _, pid, at) = send("bob", None, p);
    let reply = ok(
        "reply",
        submit_as(
            db,
            &scope,
            pid,
            say("Bob", "hi Ann").unwrap(),
            k,
            Some(second.id),
            ms(at),
            |_| {},
        )
        .await,
    )?;
    ok(
        "approve reply",
        moderate(
            db,
            &scope,
            actor,
            reply.id,
            Moderation::Approve,
            ms(T0 + 20),
            |_| {},
        )
        .await,
    )?;
    let (k, _, pid, at) = send("ann", None, p);
    let deep = ok(
        "reply to a reply",
        submit_as(
            db,
            &scope,
            pid,
            say("Ann", "thanks").unwrap(),
            k,
            Some(reply.id),
            ms(at),
            |_| {},
        )
        .await,
    )?;
    let deep = ok("get deep", db.get_comment(deep.id).await)?;
    eq!("the root stays the thread", deep.parent_id, Some(second.id))?;
    eq!(
        "answers the comment asked",
        deep.links.reply_to_id,
        Some(reply.id)
    )?;
    let (k, _, pid, at) = send("ann", None, other_post);
    fails(
        "reply across posts",
        submit_as(
            db,
            &scope,
            pid,
            say("Ann", "x").unwrap(),
            k,
            Some(second.id),
            ms(at),
            |_| {},
        )
        .await,
        ErrorCode::CommentForm,
    )?;
    let (k, r, pid, at) = send("cat", None, p);
    let waiting = ok(
        "pending post",
        submit_as(
            db,
            &scope,
            pid,
            say("Cat", "hm").unwrap(),
            k,
            r,
            ms(at),
            |_| {},
        )
        .await,
    )?;
    let (k, _, pid, at) = send("ann", None, p);
    fails(
        "reply to a pending comment",
        submit_as(
            db,
            &scope,
            pid,
            say("Ann", "x").unwrap(),
            k,
            Some(waiting.id),
            ms(at),
            |_| {},
        )
        .await,
        ErrorCode::CommentForm,
    )?;

    // A blocked browser is stored as spam, and cannot touch its comments.
    let bob = ok("bob", db.commenter_by_key_hash("bob").await)?.expect("created");
    ok(
        "block",
        db.set_commenter_status(bob.id, CommenterStatus::Blocked)
            .await,
    )?;
    let (k, r, pid, at) = send("bob", None, p);
    let spam = ok(
        "blocked post",
        submit_as(
            db,
            &scope,
            pid,
            say("Bob", "buy").unwrap(),
            k,
            r,
            ms(at),
            |_| {},
        )
        .await,
    )?;
    eq!(
        "blocked is stored as spam",
        spam.status,
        CommentStatus::Spam
    )?;
    fails(
        "blocked cannot edit",
        edit_own(db, "bob", p, spam.id, "x", ms(at)).await,
        ErrorCode::Forbidden,
    )?;

    // Edit: the author, inside 15 minutes of the first post; never anyone else.
    let created = ok("get", db.get_comment(second.id).await)?.created_at;
    ok(
        "edit",
        edit_own(db, "ann", p, second.id, "again, edited", ms(created + 1)).await,
    )?;
    let edited = ok("get", db.get_comment(second.id).await)?;
    eq!("body replaced", edited.body.as_str(), "again, edited")?;
    eq!("edit time set", edited.edited_at, Some(created + 1))?;
    eq!("status kept", edited.status, CommentStatus::Approved)?;
    fails(
        "someone else's key",
        edit_own(db, "bob", p, second.id, "mine now", ms(created + 2)).await,
        ErrorCode::Forbidden,
    )?;
    fails(
        "no such key",
        edit_own(db, "zed", p, second.id, "x", ms(created + 2)).await,
        ErrorCode::Forbidden,
    )?;
    fails(
        "edit after the window",
        edit_own(
            db,
            "ann",
            p,
            second.id,
            "late",
            ms(created + EDIT_WINDOW_MS + 1),
        )
        .await,
        ErrorCode::CommentsClosed,
    )?;
    ok(
        "last second",
        edit_own(
            db,
            "ann",
            p,
            second.id,
            "just in time",
            ms(created + EDIT_WINDOW_MS),
        )
        .await,
    )?;
    fails(
        "empty edit",
        edit_own(db, "ann", p, second.id, "   ", ms(created + 3)).await,
        ErrorCode::CommentBody,
    )?;

    // Delete: a soft trash inside the window, so replies stay; not after it, not for others.
    fails(
        "delete after the window",
        delete_own(db, "ann", p, second.id, ms(created + EDIT_WINDOW_MS + 1)).await,
        ErrorCode::CommentsClosed,
    )?;
    fails(
        "delete someone else's",
        delete_own(db, "bob", p, second.id, ms(created + 4)).await,
        ErrorCode::Forbidden,
    )?;
    ok(
        "delete own",
        delete_own(db, "ann", p, second.id, ms(created + 5)).await,
    )?;
    eq!(
        "trashed, not deleted",
        ok("get", db.get_comment(second.id).await)?.status,
        CommentStatus::Trashed
    )?;
    ok("the reply stays", db.get_comment(reply.id).await)?;
    fails(
        "a trashed comment is the moderator's",
        edit_own(db, "ann", p, second.id, "back", ms(created + 6)).await,
        ErrorCode::Forbidden,
    )?;

    // A refused post leaves nothing behind: no commenter row for a browser that only tried a bad
    // reply.
    let (_, _, pid, at) = send("dan", None, p);
    fails(
        "reply to nothing",
        submit_as(
            db,
            &scope,
            pid,
            say("Dan", "x").unwrap(),
            "dan",
            Some(CommentId(999_999)),
            ms(at),
            |_| {},
        )
        .await,
        ErrorCode::CommentForm,
    )?;
    eq!(
        "no orphan commenter",
        ok("by hash", db.commenter_by_key_hash("dan").await)?,
        None
    )?;
    // A comment is only changed through its own post.
    let (k, r, pid, at) = send("eve", None, p);
    let eve = ok(
        "eve",
        submit_as(
            db,
            &scope,
            pid,
            say("Eve", "mine").unwrap(),
            k,
            r,
            ms(at),
            |_| {},
        )
        .await,
    )?;
    fails(
        "edit through another post",
        edit_own(db, "eve", other_post, eve.id, "x", ms(at + 1)).await,
        ErrorCode::Forbidden,
    )?;
    fails(
        "delete through another post",
        delete_own(db, "eve", other_post, eve.id, ms(at + 1)).await,
        ErrorCode::Forbidden,
    )?;
    ok(
        "edit through its own post",
        edit_own(db, "eve", p, eve.id, "still mine", ms(at + 1)).await,
    )?;
    // A thread whose root is gone from view takes no replies, though the answered comment shows.
    let root = ok("root", db.get_comment(second.id).await)?;
    eq!(
        "the root was trashed above",
        root.status,
        CommentStatus::Trashed
    )?;
    let (k, _, pid, at) = send("fay", None, p);
    fails(
        "reply under a trashed root",
        submit_as(
            db,
            &scope,
            pid,
            say("Fay", "x").unwrap(),
            k,
            Some(deep.id),
            ms(at),
            |_| {},
        )
        .await,
        ErrorCode::CommentForm,
    )?;
    // Every way back to approved closes the author's window, not only pending -> approved: a
    // comment marked spam by mistake and approved from the spam queue, or trashed by its author
    // and restored by the owner. In each case the browser is trusted by that approval.
    for (route, key) in [("spam", "gus"), ("trash", "hal")] {
        let (k, r, pid, at) = send(key, None, p);
        let cmt = ok(
            "post",
            submit_as(
                db,
                &scope,
                pid,
                say("Gus", "original").unwrap(),
                k,
                r,
                ms(at),
                |_| {},
            )
            .await,
        )?;
        if route == "spam" {
            ok(
                "spam",
                moderate(
                    db,
                    &scope,
                    actor,
                    cmt.id,
                    Moderation::Spam,
                    ms(at + 1),
                    |_| {},
                )
                .await,
            )?;
        } else {
            ok(
                "author trashes",
                delete_own(db, key, p, cmt.id, ms(at + 1)).await,
            )?;
        }
        ok(
            "approve",
            moderate(
                db,
                &scope,
                actor,
                cmt.id,
                Moderation::Approve,
                ms(at + 2),
                |_| {},
            )
            .await,
        )?;
        eq!(
            "that approval trusted the browser",
            ok("by hash", db.commenter_by_key_hash(key).await)?.map(|b| b.status),
            Some(CommenterStatus::Trusted)
        )?;
        fails(
            &format!("{route}: edit after the approval"),
            edit_own(db, key, p, cmt.id, "swapped", ms(at + 3)).await,
            ErrorCode::CommentsClosed,
        )?;
        // And the write itself refuses, for an edit that was read before the approval.
        fails(
            &format!("{route}: a late edit write"),
            db.edit_comment(cmt.id, "swapped", "<p>swapped</p>", at + 3)
                .await,
            ErrorCode::CommentsClosed,
        )?;
        eq!(
            &format!("{route}: the approved text stands"),
            ok("get", db.get_comment(cmt.id).await)?.body.as_str(),
            "original"
        )?;
    }
    fails(
        "an edit write for a missing comment",
        db.edit_comment(CommentId(999_999), "x", "x", 1).await,
        ErrorCode::NotFound,
    )?;
    // The take-down is guarded in the write too: a moderator approving between the author's
    // check and the trash must win. A locked, spam or trashed comment cannot be trashed by it.
    let (k, r, pid, at) = send("ivy", None, p);
    let ivy = ok(
        "ivy",
        submit_as(
            db,
            &scope,
            pid,
            say("Ivy", "keep me").unwrap(),
            k,
            r,
            ms(at),
            |_| {},
        )
        .await,
    )?;
    ok(
        "approve",
        moderate(
            db,
            &scope,
            actor,
            ivy.id,
            Moderation::Approve,
            ms(at + 1),
            |_| {},
        )
        .await,
    )?;
    fails(
        "a late take-down of an approved, locked comment",
        db.trash_comment_if_open(ivy.id).await,
        ErrorCode::CommentsClosed,
    )?;
    eq!(
        "it stays approved",
        ok("get", db.get_comment(ivy.id).await)?.status,
        CommentStatus::Approved
    )?;
    ok(
        "spam it",
        moderate(
            db,
            &scope,
            actor,
            ivy.id,
            Moderation::Spam,
            ms(at + 2),
            |_| {},
        )
        .await,
    )?;
    fails(
        "a spam comment cannot be taken down by its author",
        db.trash_comment_if_open(ivy.id).await,
        ErrorCode::CommentsClosed,
    )?;
    fails(
        "a missing comment",
        db.trash_comment_if_open(CommentId(999_999)).await,
        ErrorCode::NotFound,
    )?;
    let (k, r, pid, at) = send("jon", None, p);
    let open = ok(
        "jon",
        submit_as(
            db,
            &scope,
            pid,
            say("Jon", "mine").unwrap(),
            k,
            r,
            ms(at),
            |_| {},
        )
        .await,
    )?;
    ok(
        "an open comment is trashed",
        db.trash_comment_if_open(open.id).await,
    )?;
    eq!(
        "trashed",
        ok("get", db.get_comment(open.id).await)?.status,
        CommentStatus::Trashed
    )?;
    Ok(())
}
