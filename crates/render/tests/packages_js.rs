//! crates/worker/js/packages.mjs (which packages-api.mjs imports) repeats a few numbers and prefixes the core owns: each must be
//! written there exactly as here, or an install and the reader disagree.

use plumblog_model::package_store::{MAX_FILE_BYTES, MAX_THEME_UPLOAD, PREFIX};
use plumblog_render::pushed::MAX_DOCUMENT;
use plumblog_render::{API, THEME_API, THEME_API_POOL};

#[test]
fn packages_mjs_constants_match_the_core() {
    let js = include_str!("../../worker/js/packages.mjs");
    for line in [
        format!("export const API = {API};"),
        format!("export const THEME_API = {THEME_API};"),
        format!("export const THEME_API_POOL = {THEME_API_POOL};"),
        format!("export const MAX_DOCUMENT = {MAX_DOCUMENT};"),
        format!("export const MAX_THEME_UPLOAD = {MAX_THEME_UPLOAD};"),
        format!("export const MAX_FILE_BYTES = {MAX_FILE_BYTES};"),
        format!("export const PREFIX = {PREFIX:?};"),
    ] {
        assert!(
            js.lines().any(|l| l == line),
            "packages.mjs lacks the line `{line}`"
        );
    }
}
