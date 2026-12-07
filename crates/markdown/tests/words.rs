//! Word count, reading time and excerpt cut across scripts. The admin editor counts the same
//! way (web/admin/src/editor/words.ts) and runs `word-cases.json` too, so a change to one side
//! without the other fails here or in tools/admin-test/word-count.test.mjs.

use plumblog_markdown::{Options, excerpt, render, word_count};
use serde_json::Value;

fn cases() -> Value {
    serde_json::from_str(include_str!("word-cases.json")).unwrap()
}

fn text_of(c: &Value) -> String {
    let n = c["repeat"]
        .as_u64()
        .map_or(1, |n| usize::try_from(n).unwrap());
    let tail = c["tail"].as_str().unwrap_or("");
    format!("{}{tail}", c["text"].as_str().unwrap().repeat(n))
}

#[test]
fn counts_and_reading_minutes_follow_the_shared_cases() {
    for c in cases()["counts"].as_array().unwrap() {
        let (name, text) = (c["name"].as_str().unwrap(), text_of(c));
        assert_eq!(
            word_count(&text) as u64,
            c["words"].as_u64().unwrap(),
            "{name}: words"
        );
        let r = render(&text, Options::default());
        assert_eq!(
            u64::from(r.reading_minutes),
            c["minutes"].as_u64().unwrap(),
            "{name}: minutes"
        );
    }
}

#[test]
fn excerpts_follow_the_shared_cases() {
    for c in cases()["excerpts"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let max = usize::try_from(c["max"].as_u64().unwrap()).unwrap();
        assert_eq!(
            excerpt(c["text"].as_str().unwrap(), max),
            c["excerpt"].as_str().unwrap(),
            "{name}"
        );
    }
}
