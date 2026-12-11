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

/// After the comment is stored: the gate in one read, then one insert that writes only while
/// the switch is on and anonymity mode is off. Anything else stores nothing.
pub(super) async fn after_post(
    store: &D1Store,
    env: &Env,
    scope: &Scope,
    comment: CommentId,
    sub_email: &str,
    now: u64,
) {
    let prefix = scope.log_prefix();
    // No Email binding: nothing could be sent, so nothing is kept (and no D1 read).
    if !crate::mail::has_binding(env) {
        return;
    }
    let gate = match store.replies_gate().await {
        Ok(g) => g,
        Err(e) => {
            console_error!(
                "{prefix} comments: subscription gate read failed: {}",
                e.code.as_str()
            );
            return;
        }
    };
    if crate::mail::replies_word(&gate, true) != "on" {
        return;
    }
    let now = i64::try_from(now).unwrap_or(i64::MAX);
    // The code only: a D1 message could quote the bound address.
    if let Err(e) = store
        .subscribe(comment.0, &normalized(sub_email), now)
        .await
    {
        console_error!(
            "{prefix} comments: subscription for comment {} not stored: {}",
            comment.0,
            e.code.as_str()
        );
    }
}

/// The next confirmations to send, oldest first, with their post (`?1` how many).
pub(crate) const UNSENT_SQL: &str = "SELECT s.id, s.email, s.created_at, p.title, p.lang, p.slug \
     FROM comment_subscriptions s INDEXED BY comment_subscriptions_unsent \
     JOIN comments c ON c.id = s.comment_id JOIN posts p ON p.id = c.post_id \
     WHERE s.status = 'pending' AND s.confirm_sent_at IS NULL ORDER BY s.id LIMIT ?1";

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
