use crate::trust::{
    COOKIE_NAME, EDIT_WINDOW_MS, ReplyError, clear_cookie, hex, key_from_cookie_header, key_hex,
    may_edit, reply_links, set_cookie, status_for,
};
use crate::{Comment, CommentId, CommentRefs, CommentStatus, CommenterStatus};
use plumblog_model::PostId;

fn comment(id: i64, parent: Option<i64>, post: i64, status: CommentStatus) -> Comment {
    Comment {
        id: CommentId(id),
        post_id: PostId(post),
        parent_id: parent.map(CommentId),
        author_name: "A".into(),
        body: "b".into(),
        body_html: None,
        status,
        created_at: 0,
        links: CommentRefs::default(),
        edited_at: None,
        edit_locked: false,
    }
}

#[test]
fn a_key_is_64_lowercase_hex_and_only_that_is_read_from_the_cookie() {
    let key = key_hex(&[0xab; 32]);
    assert_eq!(key.len(), 64);
    assert_eq!(hex(&[0, 15, 255]), "000fff");
    let header = format!("a=1; {COOKIE_NAME}={key}; b=2");
    assert_eq!(key_from_cookie_header(&header), Some(key.as_str()));
    for bad in [
        String::new(),
        format!("{COOKIE_NAME}="),
        format!("{COOKIE_NAME}={}", &key[..63]),
        format!("{COOKIE_NAME}={key}0"),
        format!("{COOKIE_NAME}={}", key.to_uppercase()),
        format!("{COOKIE_NAME}={}", "g".repeat(64)),
        format!("other={key}"),
        format!("x{COOKIE_NAME}={key}"),
    ] {
        assert_eq!(key_from_cookie_header(&bad), None, "{bad:?}");
    }
}

#[test]
fn the_cookie_is_host_prefixed_secure_http_only_and_cleared_the_same_way() {
    let set = set_cookie(&key_hex(&[1; 32]));
    for part in [
        "__Host-pb_commenter=",
        "Max-Age=34560000",
        "Path=/",
        "Secure",
        "HttpOnly",
        "SameSite=Lax",
    ] {
        assert!(set.contains(part), "{set}");
    }
    assert!(!set.contains("Domain"), "{set}");
    let clear = clear_cookie();
    assert!(
        clear.starts_with("__Host-pb_commenter=;") && clear.contains("Max-Age=0"),
        "{clear}"
    );
    assert!(clear.contains("Secure") && clear.contains("Path=/"));
}

#[test]
fn status_follows_the_browser() {
    assert_eq!(status_for(None), CommentStatus::Pending);
    assert_eq!(
        status_for(Some(CommenterStatus::New)),
        CommentStatus::Pending
    );
    assert_eq!(
        status_for(Some(CommenterStatus::Trusted)),
        CommentStatus::Approved
    );
    assert_eq!(
        status_for(Some(CommenterStatus::Blocked)),
        CommentStatus::Spam
    );
}

#[test]
fn the_edit_window_is_fifteen_minutes_from_creation() {
    assert!(may_edit(1_000, 1_000));
    assert!(may_edit(1_000, 1_000 + EDIT_WINDOW_MS));
    assert!(!may_edit(1_000, 1_000 + EDIT_WINDOW_MS + 1));
    assert!(
        !may_edit(1_000, 999),
        "a clock behind creation is no window"
    );
    assert_eq!(EDIT_WINDOW_MS, 900_000);
}

#[test]
fn a_reply_stays_one_level_deep() {
    let post = PostId(1);
    let root = comment(10, None, 1, CommentStatus::Approved);
    let (parent, links) = reply_links(&root, None, post).unwrap();
    assert_eq!(
        (parent, links.reply_to_id),
        (CommentId(10), Some(CommentId(10)))
    );
    // A reply to a reply: the root stays the parent, the answered one is reply_to.
    let reply = comment(11, Some(10), 1, CommentStatus::Approved);
    let (parent, links) = reply_links(&reply, Some(&root), post).unwrap();
    assert_eq!(
        (parent, links.reply_to_id),
        (CommentId(10), Some(CommentId(11)))
    );
}

#[test]
fn only_a_shown_comment_of_the_same_post_can_be_answered() {
    let post = PostId(1);
    for c in [
        comment(10, None, 2, CommentStatus::Approved),
        comment(10, None, 1, CommentStatus::Pending),
        comment(10, None, 1, CommentStatus::Spam),
        comment(10, None, 1, CommentStatus::Trashed),
    ] {
        assert_eq!(
            reply_links(&c, None, post),
            Err(ReplyError::NotAnswerable),
            "{c:?}"
        );
    }
}

#[test]
fn a_reply_needs_a_shown_root_too() {
    let post = PostId(1);
    let reply = comment(11, Some(10), 1, CommentStatus::Approved);
    for root in [
        CommentStatus::Pending,
        CommentStatus::Spam,
        CommentStatus::Trashed,
    ] {
        let root = comment(10, None, 1, root);
        assert_eq!(
            reply_links(&reply, Some(&root), post),
            Err(ReplyError::NotAnswerable),
            "{root:?}"
        );
    }
    // The root missing (a caller that did not load it) is no answer either.
    assert_eq!(
        reply_links(&reply, None, post),
        Err(ReplyError::NotAnswerable)
    );
    // A root of another post is not the thread.
    let elsewhere = comment(10, None, 2, CommentStatus::Approved);
    assert_eq!(
        reply_links(&reply, Some(&elsewhere), post),
        Err(ReplyError::NotAnswerable)
    );
}
