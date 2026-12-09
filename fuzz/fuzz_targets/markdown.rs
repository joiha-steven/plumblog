//! Posts and comments: any text renders without a panic, and the HTML passes the same safety
//! checker as the fixtures (allowlisted tags and attributes, no handlers, no script URLs).
#![no_main]

use libfuzzer_sys::fuzz_target;
use plumblog_markdown::{Options, render, render_comment};

#[path = "../../crates/markdown/tests/common/safe_html.rs"]
#[allow(dead_code)]
mod safe_html;

fuzz_target!(|data: &[u8]| {
    let Ok(src) = std::str::from_utf8(data) else {
        return;
    };
    let post = render(src, Options::default());
    if let Err(why) = safe_html::violations(&post.html) {
        panic!("unsafe post HTML: {why}\ninput: {src:?}\nhtml: {}", post.html);
    }
    let comment = render_comment(src);
    if let Err(why) = safe_html::violations(&comment.html) {
        panic!("unsafe comment HTML: {why}\ninput: {src:?}\nhtml: {}", comment.html);
    }
});
