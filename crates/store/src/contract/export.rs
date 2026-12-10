//! The id-ordered listings a full export pages through: every comment and every user.

use plumblog_model::{CommentId, Role, UserId};

use super::kit::{ADMIN, Check, T0, eq, new_user, ok, post, save, user};
use super::posts::comment;
use crate::{Comment, CommentStatus, MAX_PAGE, PostStatus, Store, User};

fn comment_ids(rows: &[Comment]) -> Vec<CommentId> {
    rows.iter().map(|c| c.id).collect()
}

fn user_ids(rows: &[User]) -> Vec<UserId> {
    rows.iter().map(|u| u.id).collect()
}

pub async fn comments_by_id_pages_every_status<S: Store>(db: &S) -> Check {
    let (rows, more) = ok("comments_by_id", db.comments_by_id(None, 10).await)?;
    eq!(
        "empty store: no rows, no more",
        (rows.len(), more),
        (0, false)
    )?;

    let u = user(db, "alice").await?;
    let p = save(db, post(u, "en", "p", PostStatus::Published)).await?;
    let q = save(db, post(u, "en", "q", PostStatus::Draft)).await?;
    // Created out of id order and over two posts: the listing follows the id alone.
    let mut ids = Vec::new();
    for (i, (on, status)) in [
        (p, CommentStatus::Approved),
        (q, CommentStatus::Pending),
        (p, CommentStatus::Spam),
        (p, CommentStatus::Trashed),
        (q, CommentStatus::Approved),
    ]
    .into_iter()
    .enumerate()
    {
        let mut c = comment(on, None, status);
        c.created_at = T0 + 100 - i64::try_from(i).unwrap_or(0) * 10;
        if i == 2 {
            c.parent_id = Some(ids[0]);
        }
        ids.push(ok("add_comment", db.add_comment(c).await)?);
    }

    let (first, more) = ok("comments_by_id", db.comments_by_id(None, 2).await)?;
    eq!("page 1", comment_ids(&first), ids[..2].to_vec())?;
    eq!("page 1 has more", more, true)?;
    let whole = ok("get_comment", db.get_comment(ids[0]).await)?;
    eq!("rows are whole", first[0], whole)?;
    let (second, more) = ok("comments_by_id", db.comments_by_id(Some(ids[1]), 2).await)?;
    eq!("page 2", comment_ids(&second), ids[2..4].to_vec())?;
    eq!("page 2 has more", more, true)?;
    eq!("reply keeps its parent", second[0].parent_id, Some(ids[0]))?;
    let (last, more) = ok("comments_by_id", db.comments_by_id(Some(ids[3]), 2).await)?;
    eq!("page 3", comment_ids(&last), ids[4..].to_vec())?;
    eq!("page 3 is the last", more, false)?;
    let (exact, more) = ok("comments_by_id", db.comments_by_id(None, 5).await)?;
    eq!("a full page", comment_ids(&exact), ids.clone())?;
    eq!("a full page that is the last", more, false)?;
    let (past, more) = ok("comments_by_id", db.comments_by_id(Some(ids[4]), 2).await)?;
    eq!("past the end", (past.len(), more), (0, false))?;
    Ok(())
}

pub async fn users_by_id_pages<S: Store>(db: &S) -> Check {
    let mut owner = new_user("Olga");
    owner.role = Role::Owner;
    owner.password_hash = Some("hash".into());
    let a = ok("create_user", db.create_user(owner).await)?;
    let b = user(db, "bob").await?;
    let c = user(db, "carol").await?;
    ok(
        "set_disabled",
        db.set_disabled(&ADMIN, c, Some(T0 + 5), T0 + 5).await,
    )?;

    let (first, more) = ok("users_by_id", db.users_by_id(None, 2).await)?;
    eq!("page 1", user_ids(&first), vec![a, b])?;
    eq!("page 1 has more", more, true)?;
    let whole = ok("get_user", db.get_user(a).await)?;
    eq!("rows are whole", first[0], whole)?;
    let (last, more) = ok("users_by_id", db.users_by_id(Some(b), 2).await)?;
    eq!("page 2", user_ids(&last), vec![c])?;
    eq!("page 2 is the last", more, false)?;
    eq!(
        "disabled users are listed",
        last[0].disabled_at,
        Some(T0 + 5)
    )?;
    let (past, more) = ok("users_by_id", db.users_by_id(Some(c), 2).await)?;
    eq!("past the end", (past.len(), more), (0, false))?;
    Ok(())
}

/// A full page of [`MAX_PAGE`] still says whether one more row follows: the store reads one
/// row past the cap itself, so `limit = 100` with 101 rows is not reported as the last page.
pub async fn export_pages_past_max_page<S: Store>(db: &S) -> Check {
    let u = user(db, "alice").await?;
    let p = save(db, post(u, "en", "p", PostStatus::Published)).await?;
    let over = MAX_PAGE + 1;
    for i in 0..over {
        ok(
            "add_comment",
            db.add_comment(comment(p, None, CommentStatus::Pending))
                .await,
        )?;
        // `alice` is user 1 of 101.
        if i + 1 < over {
            user(db, &format!("u{i}")).await?;
        }
    }
    let (first, more) = ok("comments_by_id", db.comments_by_id(None, MAX_PAGE).await)?;
    eq!("comments page 1", (first.len(), more), (100, true))?;
    let last = first.last().map(|c| c.id);
    let (rest, more) = ok("comments_by_id", db.comments_by_id(last, MAX_PAGE).await)?;
    eq!("comments page 2", (rest.len(), more), (1, false))?;
    let (first, more) = ok("users_by_id", db.users_by_id(None, MAX_PAGE).await)?;
    eq!("users page 1", (first.len(), more), (100, true))?;
    let last = first.last().map(|u| u.id);
    let (rest, more) = ok("users_by_id", db.users_by_id(last, MAX_PAGE).await)?;
    eq!("users page 2", (rest.len(), more), (1, false))?;
    Ok(())
}

/// `pending_after` (the owner notice's read): only pending comments above the cursor, lowest id
/// first, each with its post, and how many wait in all whatever the cursor.
pub async fn pending_after_reads_only_pending<S: Store>(db: &S) -> Check {
    eq!(
        "no pending: 0",
        ok("newest_pending", db.newest_pending().await)?,
        CommentId(0)
    )?;
    let none = ok("pending_after", db.pending_after(CommentId(0), 10).await)?;
    eq!("nothing pending", (none.items.len(), none.waiting), (0, 0))?;

    let u = user(db, "alice").await?;
    let p = save(db, post(u, "en", "p", PostStatus::Published)).await?;
    let q = save(db, post(u, "vi", "q", PostStatus::Draft)).await?;
    let mut ids = Vec::new();
    for (on, status) in [
        (p, CommentStatus::Approved),
        (q, CommentStatus::Pending),
        (p, CommentStatus::Spam),
        (p, CommentStatus::Pending),
        (q, CommentStatus::Trashed),
        (p, CommentStatus::Pending),
    ] {
        ids.push(ok(
            "add_comment",
            db.add_comment(comment(on, None, status)).await,
        )?);
    }
    let pending = [ids[1], ids[3], ids[5]];
    eq!(
        "the newest pending id, not the newest comment",
        ok("newest_pending", db.newest_pending().await)?,
        pending[2]
    )?;
    let all = ok("pending_after", db.pending_after(CommentId(0), 10).await)?;
    eq!(
        "every pending comment, lowest id first",
        comment_ids_of(&all),
        pending.to_vec()
    )?;
    eq!("all three wait", all.waiting, 3)?;
    eq!(
        "each carries its post",
        all.items
            .iter()
            .map(|i| (i.post_slug.as_str(), i.post_lang.as_str()))
            .collect::<Vec<_>>(),
        vec![("q", "vi"), ("p", "en"), ("p", "en")],
    )?;
    let rest = ok("pending_after", db.pending_after(pending[0], 10).await)?;
    eq!(
        "strictly above the cursor",
        comment_ids_of(&rest),
        pending[1..].to_vec()
    )?;
    eq!("the count ignores the cursor", rest.waiting, 3)?;
    let one = ok("pending_after", db.pending_after(CommentId(0), 1).await)?;
    eq!(
        "a short window",
        (comment_ids_of(&one), one.waiting),
        (pending[..1].to_vec(), 3)
    )?;
    let past = ok("pending_after", db.pending_after(pending[2], 10).await)?;
    eq!(
        "nothing past the last",
        (past.items.len(), past.waiting),
        (0, 0)
    )
}

fn comment_ids_of(w: &crate::PendingWindow) -> Vec<CommentId> {
    w.items.iter().map(|i| i.comment.id).collect()
}
