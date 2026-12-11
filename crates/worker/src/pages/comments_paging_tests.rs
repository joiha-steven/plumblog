//! A post with more comments than one page holds: the post's page shows the newest 100 with a
//! link to older ones, `/<post>/comments/N` the N-th page back, and nothing is lost or repeated.
//! Over the in-memory store; the order and the offset on D1 are the store contract's.

use super::db::Db;
use super::tests_support::run;
use super::{Outcome, render, seed};
use plumblog_store::memory::MemoryStore;
use plumblog_store::{CommentRefs, CommentStatus, CommentStore, NewComment, PostStore};

fn get(db: &MemoryStore, path: &str) -> (u16, String) {
    match run(render(&Db(db), &Db(db), &Db(db), path, "")).unwrap() {
        Outcome::Page { status, body, .. } => (status, body),
        Outcome::Redirect(to) | Outcome::Stored(to) => (301, to),
        Outcome::TempRedirect(to) | Outcome::ExternalRedirect(to) => (302, to),
    }
}

/// A site whose `first-post` has `n` approved comments written as "c1" .. "cN", oldest first.
fn with_comments(n: usize) -> MemoryStore {
    let db = MemoryStore::default();
    run(seed::sample_posts(&db)).unwrap();
    let post = run(db.find_post("en", "first-post")).unwrap().unwrap();
    for i in 1..=n {
        run(db.add_comment(NewComment {
            post_id: post.id,
            parent_id: None,
            author_name: "A".into(),
            body: format!("c{i}"),
            body_html: Some(format!("<p>c{i}x</p>\n")),
            status: CommentStatus::Approved,
            created_at: i64::try_from(i).unwrap(),
            links: CommentRefs::default(),
        }))
        .unwrap();
    }
    db
}

/// The comment bodies a page shows, as numbers, in page order.
fn shown(html: &str) -> Vec<usize> {
    html.split("<p>c")
        .skip(1)
        .filter_map(|r| r.split_once("x</p>").and_then(|(n, _)| n.parse().ok()))
        .collect()
}

#[test]
fn up_to_100_comments_have_no_paging_links() {
    let (status, html) = get(&with_comments(100), "/first-post");
    assert_eq!(status, 200);
    assert_eq!(shown(&html), (1..=100).collect::<Vec<_>>());
    assert!(!html.contains("class=\"comments-pages\""));
}

#[test]
fn comment_101_puts_the_oldest_on_a_second_page() {
    let db = with_comments(101);
    let (_, first) = get(&db, "/first-post");
    assert_eq!(
        shown(&first),
        (2..=101).collect::<Vec<_>>(),
        "the newest 100"
    );
    assert!(first.contains("<a rel=\"next\" href=\"/first-post/comments/2\">Older comments</a>"));
    assert!(!first.contains("Newer comments"));
    let (status, second) = get(&db, "/first-post/comments/2");
    assert_eq!(status, 200);
    assert_eq!(shown(&second), vec![1], "the one comment before them");
    assert!(second.contains("<a rel=\"prev\" href=\"/first-post\">Newer comments</a>"));
    assert!(!second.contains("Older comments"));
    // Older comments are the post with other comments: the post is the canonical, for both pages.
    let canonical = |html: &str| {
        html.split("rel=\"canonical\" href=\"")
            .nth(1)
            .and_then(|r| r.split('"').next())
            .map(str::to_owned)
    };
    assert_eq!(canonical(&second), canonical(&first), "{second}");
    assert!(canonical(&second).is_some_and(|c| c.ends_with("/first-post")));
    // Past the last page, and page 1 is the post itself.
    assert_eq!(get(&db, "/first-post/comments/3").0, 404);
    assert_eq!(
        get(&db, "/first-post/comments/1"),
        (301, "/first-post".to_owned())
    );
}

#[test]
fn two_hundred_fifty_comments_make_three_pages_that_cover_every_comment_once() {
    let db = with_comments(250);
    let pages = [
        "/first-post",
        "/first-post/comments/2",
        "/first-post/comments/3",
    ];
    let mut seen = Vec::new();
    for (i, path) in pages.iter().enumerate() {
        let (status, html) = get(&db, path);
        assert_eq!(status, 200, "{path}");
        let got = shown(&html);
        assert_eq!(got.len(), [100, 100, 50][i], "{path}");
        assert_eq!(html.contains("Older comments"), i < 2, "{path}");
        assert_eq!(html.contains("Newer comments"), i > 0, "{path}");
        seen.splice(0..0, got);
    }
    assert_eq!(
        seen,
        (1..=250).collect::<Vec<_>>(),
        "every comment once, oldest first overall"
    );
    assert_eq!(get(&db, "/first-post/comments/4").0, 404);
    assert_eq!(get(&db, "/first-post/comments/0").0, 404);
}

#[test]
fn a_post_with_few_or_no_comments_has_no_older_page() {
    let db = with_comments(0);
    assert_eq!(get(&db, "/first-post/comments/2").0, 404);
    assert_eq!(get(&with_comments(5), "/first-post/comments/2").0, 404);
}
