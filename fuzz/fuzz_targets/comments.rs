//! The reader's comment form check: never panics, and what it accepts is within the limits and
//! stable (checking an accepted comment again gives the same comment).
#![no_main]

use libfuzzer_sys::fuzz_target;
use plumblog_comments::{BODY_MAX, LINKS_MAX, NAME_MAX, check};
use plumblog_markdown::render_comment;

fuzz_target!(|fields: (&str, &str)| {
    let (name, body) = fields;
    let Ok(ok) = check(name, body) else {
        return;
    };
    let names = ok.name.chars().count();
    assert!((1..=NAME_MAX).contains(&names), "name of {names} characters: {:?}", ok.name);
    assert_eq!(ok.name, ok.name.trim(), "name keeps outer spaces");
    let bodies = ok.body.chars().count();
    assert!((1..=BODY_MAX).contains(&bodies), "body of {bodies} characters");
    assert!(!ok.body.contains('\r'), "body keeps a carriage return");
    assert!(render_comment(&ok.body).links <= LINKS_MAX, "too many links accepted");
    let again = check(&ok.name, &ok.body).expect("an accepted comment checks again");
    assert_eq!((again.name, again.body), (ok.name, ok.body), "check is not stable");
});
