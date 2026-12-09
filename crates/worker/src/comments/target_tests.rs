//! Tests of the comment target lookup, on the shared multilang fixture of the page tests.

use super::comment_target;
use crate::pages::off_tests::{get, site};
use crate::pages::tests::run;
use plumblog_store::{PostStore, SettingsStore};

/// Comments go through `/<slug>/comments`, for any representative: the form posts there, and
/// the comment route finds the post the page shows. Nothing else takes one.
#[test]
fn comments_resolve_through_the_representative() {
    let db = site(true).db;
    for (slug, lang) in [("ban-goc", "vi"), ("m4", "en")] {
        let html = get(&db, &format!("/{slug}")).1;
        assert!(
            html.contains(&format!("action=\"/{slug}/comments\"")),
            "{slug}: {html}"
        );
        assert!(html.contains("<p>Nice</p>"), "{slug}");
        let target = run(comment_target(&db, None, slug)).unwrap();
        let id = run(db.find_post(lang, slug)).unwrap().unwrap().id;
        assert_eq!(target, Some((id, true)), "{slug}");
    }
    // A translation is no page of its own, so it takes no comment; neither does a prefixed form.
    for (lang, slug) in [
        (None, "m1-vi"),
        (None, "ban-goc-fr"),
        (Some("vi"), "ban-goc"),
    ] {
        assert_eq!(
            run(comment_target(&db, lang, slug)).unwrap(),
            None,
            "{lang:?} {slug}"
        );
    }
    // A representative whose own switch is off is found, but closed.
    let (id, open) = run(comment_target(&db, None, "m1")).unwrap().unwrap();
    assert!(!open);
    assert_eq!(id, run(db.find_post("en", "m1")).unwrap().unwrap().id);
    // By language the form is where it was: the prefixed address of an original.
    run(db.put_setting("multilang", "\"by_lang\"", 2)).unwrap();
    assert!(run(comment_target(&db, None, "ban-goc")).unwrap().is_none());
    assert!(
        run(comment_target(&db, Some("vi"), "ban-goc"))
            .unwrap()
            .is_some()
    );
}
