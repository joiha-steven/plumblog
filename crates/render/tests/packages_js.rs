//! crates/worker/js/packages.mjs repeats a few numbers and prefixes the core owns: each must be
//! written there exactly as here, or an install and the reader disagree.

use plumblog_model::package_store::{MAX_FILE_BYTES, MAX_THEME_UPLOAD, PREFIX};
use plumblog_render::pushed::MAX_DOCUMENT;
use plumblog_render::{API, THEME_API};

#[test]
fn packages_mjs_constants_match_the_core() {
    let js = include_str!("../../worker/js/packages.mjs");
    for line in [
        format!("const API = {API};"),
        format!("const THEME_API = {THEME_API};"),
        format!("const MAX_DOCUMENT = {MAX_DOCUMENT};"),
        format!("const MAX_THEME_UPLOAD = {MAX_THEME_UPLOAD};"),
        format!("const MAX_FILE_BYTES = {MAX_FILE_BYTES};"),
        format!("const PREFIX = {PREFIX:?};"),
    ] {
        assert!(
            js.lines().any(|l| l == line),
            "packages.mjs lacks the line `{line}`"
        );
    }
}
