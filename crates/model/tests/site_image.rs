//! `site_image_ok` against the shared cases the admin's TypeScript mirror runs too.

use plumblog_model::site_image::site_image_ok;
use serde_json::Value;

/// A case's value: `value`, or `prefix` followed by `count` copies of `fill`.
fn value_of(c: &Value) -> String {
    if let Some(v) = c["value"].as_str() {
        return v.to_owned();
    }
    let fill = c["fill"].as_str().unwrap();
    let count = usize::try_from(c["count"].as_u64().unwrap()).unwrap();
    format!("{}{}", c["prefix"].as_str().unwrap(), fill.repeat(count))
}

#[test]
fn matches_the_shared_cases() {
    let cases: Value = serde_json::from_str(include_str!("site-image-cases.json")).unwrap();
    let cases = cases["cases"].as_array().unwrap();
    assert!(cases.len() > 20, "the shared cases were not read");
    for c in cases {
        let v = value_of(c);
        assert_eq!(
            site_image_ok(&v),
            c["ok"].as_bool().unwrap(),
            "{}: {:?}",
            c["name"],
            v.chars().take(80).collect::<String>()
        );
    }
}
