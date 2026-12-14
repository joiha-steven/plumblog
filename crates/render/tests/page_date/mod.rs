//! A static page (About, Contact) shows no publish date: after a move from another blog every
//! page would show the import day.

use super::*;

#[test]
fn a_static_page_shows_no_publish_date() {
    let mut about = post("about", "About", 0, false);
    about.is_page = true;
    let article = post("hello", "Hello", 0, false);
    for style in ["writer", "book", "magazine"] {
        let chosen = [("style", serde_json::Value::from(style))];
        let shown = |post: &Post| {
            let body = Body::Post {
                post,
                prev: None,
                next: None,
                comments: None,
            };
            render_with(&chosen, "en", &body)
        };
        assert!(
            shown(&article).contains("<time "),
            "{style}: a post keeps its date"
        );
        let page = shown(&about);
        assert!(!page.contains("<time "), "{style}: a page shows a date");
        assert!(
            page.contains("class=\"meta\""),
            "{style}: reading time stays"
        );

        // A page found by search is a list row, and shows no date there either.
        let posts = [&about, &article];
        let body = Body::Search {
            query: "about",
            posts: &posts,
            more: false,
        };
        let rows = render_with(&chosen, "en", &body);
        assert_eq!(rows.matches("<time ").count(), 1, "{style}: search rows");
    }
}
