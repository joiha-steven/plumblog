use crate::{Comment, CommentId, CommentRefs, CommentStatus, ViewInput, view};
use plumblog_model::{PostId, UserId};

fn row(id: i64, parent: Option<i64>, reply_to: Option<i64>, name: &str) -> Comment {
    Comment {
        id: CommentId(id),
        post_id: PostId(1),
        parent_id: parent.map(CommentId),
        author_name: name.into(),
        body: format!("body {id}"),
        body_html: Some(format!("<p>body {id}</p>")),
        status: CommentStatus::Approved,
        created_at: id * 1000,
        links: CommentRefs {
            reply_to_id: reply_to.map(CommentId),
            ..CommentRefs::default()
        },
        edited_at: None,
        edit_locked: false,
    }
}

fn page(rows: Vec<Comment>) -> crate::Comments {
    view(ViewInput {
        switched_on: true,
        turnstile_key: "key".into(),
        subscribe: false,
        action_url: "/p/comments".into(),
        rows,
        more: false,
        page: 1,
    })
    .unwrap()
}

#[test]
fn replies_nest_under_their_root_oldest_first() {
    let c = page(vec![
        row(1, None, None, "Ann"),
        row(2, None, None, "Bob"),
        row(3, Some(1), Some(1), "Cy"),
        row(4, Some(1), Some(3), "Di"),
        row(5, Some(2), Some(2), "Ed"),
    ]);
    assert_eq!(c.count, 5);
    let roots: Vec<_> = c.items.iter().map(|i| i.id).collect();
    assert_eq!(roots, [1, 2]);
    let under: Vec<_> = c.items[0].replies.iter().map(|i| i.id).collect();
    assert_eq!(under, [3, 4]);
    assert_eq!(c.items[1].replies.len(), 1);
    assert!(c.items[0].replies.iter().all(|r| r.replies.is_empty()));
}

#[test]
fn a_reply_to_a_reply_names_who_it_answers_and_a_direct_reply_does_not() {
    let c = page(vec![
        row(1, None, None, "Ann"),
        row(3, Some(1), Some(1), "Cy"),
        row(4, Some(1), Some(3), "Di"),
    ]);
    assert_eq!(c.items[0].replies[0].reply_to, "");
    assert_eq!(c.items[0].replies[1].reply_to, "Cy");
}

#[test]
fn a_reply_whose_root_is_not_on_the_page_stands_alone_and_loses_nothing() {
    let c = page(vec![
        row(7, Some(1), Some(5), "Di"),
        row(8, Some(7), Some(7), "Ed"),
    ]);
    assert_eq!(c.count, 2);
    assert_eq!(
        c.items.len(),
        1,
        "the orphan is a root, its own reply nests under it"
    );
    assert_eq!(c.items[0].id, 7);
    assert_eq!(
        c.items[0].reply_to, "",
        "its target is not shown, so no @name"
    );
    assert_eq!(c.items[0].replies[0].id, 8);
}

#[test]
fn the_author_badge_and_the_edited_mark_come_from_the_row() {
    let mut mine = row(1, None, None, "Owner");
    mine.links.author_user_id = Some(UserId(1));
    mine.edited_at = Some(5);
    let c = page(vec![mine, row(2, None, None, "Reader")]);
    assert!(c.items[0].owner && c.items[0].edited);
    assert!(!c.items[1].owner && !c.items[1].edited);
}

#[test]
fn closed_with_nothing_approved_has_no_section() {
    assert!(
        view(ViewInput {
            switched_on: false,
            turnstile_key: String::new(),
            subscribe: false,
            action_url: String::new(),
            rows: vec![],
            more: false,
            page: 1,
        })
        .is_none()
    );
}

#[test]
fn the_reply_box_shows_only_on_an_open_form() {
    let input = |key: &str, subscribe: bool| ViewInput {
        switched_on: true,
        turnstile_key: key.into(),
        subscribe,
        action_url: "/p/comments".into(),
        rows: vec![],
        more: false,
        page: 1,
    };
    assert!(view(input("key", true)).unwrap().subscribe);
    assert!(!view(input("key", false)).unwrap().subscribe);
    // No Turnstile key: no form, so no box either.
    assert!(!view(input("", true)).unwrap().subscribe);
}
