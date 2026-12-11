//! A reader's reply subscription, asked for with the comment form (`subscribe`, `sub_email`;
//! docs/architecture/mail.md, subscriptions). Read only after the comment is stored and only
//! when the box was ticked, so a post without it costs no extra D1 call. It never fails the
//! comment, and the address is never logged, echoed or put in a URL.

use plumblog_mail::valid_address;
use plumblog_model::{CommentId, Error, ErrorCode};
use plumblog_syslog::Scope;
use worker::{Env, console_error};

use crate::d1::D1Store;

/// The address a ticked box sends, as stored: trimmed and lower-cased, so the one-mail-a-day
/// rule cannot be dodged by changing case.
#[must_use]
pub(super) fn normalized(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

/// A ticked box with an address that is not one plain address is a form error, refused before
/// the gate and Turnstile (no comment stored). The detail never quotes the address.
///
/// # Errors
/// `comments.form_invalid`.
pub(super) fn check(subscribe: bool, sub_email: &str) -> Result<(), Error> {
    if subscribe && !valid_address(&normalized(sub_email)) {
        return Err(Error::new(ErrorCode::CommentForm, "subscription address"));
    }
    Ok(())
}

/// Unconfirmed rows the whole site may hold. A flood of fake addresses stops here instead of
/// pushing real readers' confirmations (2 a run) past their 7 days.
pub const MAX_PENDING: i64 = 200;
/// Unconfirmed rows one browser (`comments.commenter_id`) may hold. No IP is stored for this.
pub const MAX_PENDING_PER_BROWSER: i64 = 3;

/// The post-time insert ([`D1Store::subscribe`]), one statement so caps and gate cannot race:
/// only while the switch is on, anonymity mode is off and the comment is live (pending or
/// approved). An address that already confirmed a row gets an `active` row at once (no mail)
/// and skips the caps; otherwise the row is `pending` and stored only under [`MAX_PENDING`]
/// site-wide (`?4`) and [`MAX_PENDING_PER_BROWSER`] for the comment's browser (`?5`).
pub(crate) const SUBSCRIBE_SQL: &str = "INSERT INTO comment_subscriptions \
     (comment_id, email, status, created_at) \
     SELECT ?1, ?2, CASE WHEN EXISTS (SELECT 1 FROM comment_subscriptions \
       WHERE email = ?2 AND status = 'active') THEN 'active' ELSE 'pending' END, ?3 \
     WHERE EXISTS (SELECT 1 FROM settings WHERE key = 'mail_replies' AND value_json = 'true') \
     AND NOT EXISTS (SELECT 1 FROM settings WHERE key = 'anonymity' AND value_json = 'true') \
     AND EXISTS (SELECT 1 FROM comments WHERE id = ?1 AND status IN ('pending', 'approved')) \
     AND (EXISTS (SELECT 1 FROM comment_subscriptions WHERE email = ?2 AND status = 'active') \
       OR ((SELECT count(*) FROM comment_subscriptions WHERE status = 'pending') < ?4 \
         AND (SELECT count(*) FROM comment_subscriptions s JOIN comments c ON c.id = s.comment_id \
           WHERE s.status = 'pending' \
           AND c.commenter_id = (SELECT commenter_id FROM comments WHERE id = ?1)) < ?5)) \
     ON CONFLICT (comment_id) DO NOTHING";

/// After the comment is stored: the gate in one read, then one insert ([`SUBSCRIBE_SQL`]).
/// `false` only when the reader should hear that replies cannot be emailed right now: the gate
/// was open but nothing was stored (a cap, a race with the switch, a failed write).
pub(super) async fn after_post(
    store: &D1Store,
    env: &Env,
    scope: &Scope,
    comment: CommentId,
    sub_email: &str,
    now: u64,
) -> bool {
    let prefix = scope.log_prefix();
    // No Email binding: nothing could be sent, so nothing is kept (and no D1 read).
    if !crate::mail::has_binding(env) {
        return true;
    }
    let gate = match store.replies_gate().await {
        Ok(g) => g,
        Err(e) => {
            console_error!(
                "{prefix} comments: subscription gate read failed: {}",
                e.code.as_str()
            );
            return false;
        }
    };
    if crate::mail::replies_word(&gate, true) != "on" {
        return true;
    }
    let now = i64::try_from(now).unwrap_or(i64::MAX);
    // The code only: a D1 message could quote the bound address.
    match store
        .subscribe(comment.0, &normalized(sub_email), now)
        .await
    {
        Ok(stored) => stored,
        Err(e) => {
            console_error!(
                "{prefix} comments: subscription for comment {} not stored: {}",
                comment.0,
                e.code.as_str()
            );
            false
        }
    }
}

/// The next confirmations to send, oldest first, with their post (`?1` how many). Only for a
/// live comment on a published post: a row whose post went back to draft or the trash waits,
/// unmailed, until it is confirmed by another link or expires.
pub(crate) const UNSENT_SQL: &str = "SELECT s.id, s.email, s.created_at, p.title, p.lang, p.slug \
     FROM comment_subscriptions s INDEXED BY comment_subscriptions_unsent \
     JOIN comments c ON c.id = s.comment_id JOIN posts p ON p.id = c.post_id \
     WHERE s.status = 'pending' AND s.confirm_sent_at IS NULL \
     AND c.status IN ('pending', 'approved') AND p.status = 'published' ORDER BY s.id LIMIT ?1";

#[cfg(test)]
#[path = "subscribe_tests.rs"]
mod rows_tests;

#[cfg(test)]
mod tests {
    use super::check;

    #[test]
    fn a_ticked_box_needs_one_plain_address() {
        assert!(check(false, "").is_ok());
        assert!(check(false, "junk").is_ok());
        assert!(check(true, " Reader@Example.com ").is_ok());
        for bad in ["", "junk", "a@b", "a b@c.de", "x@y.zz\r\nBcc: e@f.gh"] {
            let e = check(true, bad).unwrap_err();
            assert_eq!(e.code.as_str(), "comments.form_invalid");
            assert!(!e.to_string().contains('@'), "the detail never quotes it");
        }
    }
}
