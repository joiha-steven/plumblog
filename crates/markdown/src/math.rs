//! Which `$` pairs are prices rather than formulas (docs/architecture/content.md, Markdown).
//!
//! pulldown-cmark pairs `$` before it looks at emphasis, so `**300$** ... **300$**` reads as one
//! formula. The `$` of a rejected pair is escaped in the source and parsed again: that way the
//! markup between the two prices is read as ordinary Markdown.

use pulldown_cmark::{Event, Options, Parser};
use std::borrow::Cow;

/// The source with the `$` of every price escaped.
pub(crate) fn escape_prices(src: &str, options: Options) -> Cow<'_, str> {
    let mut out = Cow::Borrowed(src);
    loop {
        let escapes = price_signs(&out, options);
        if escapes.is_empty() {
            return out;
        }
        let text = out.to_mut();
        // From the end, so earlier positions stay valid.
        for &at in escapes.iter().rev() {
            text.insert(at, '\\');
        }
    }
}

/// Positions, in order, of the `$` that must be text. Inline math is not math when its opening
/// `$` follows a digit (`300$`) or its content holds `**` (bold, so `**$5**` is a price).
fn price_signs(src: &str, options: Options) -> Vec<usize> {
    let bytes = src.as_bytes();
    let after_digit = |at: usize| at > 0 && bytes[at - 1].is_ascii_digit();
    let mut signs = Vec::new();
    for (event, range) in Parser::new_ext(src, options).into_offset_iter() {
        let Event::InlineMath(tex) = event else {
            continue;
        };
        if !after_digit(range.start) && !tex.contains("**") {
            continue;
        }
        signs.push(range.start);
        // A closer after a digit could never open a formula later: settle it in this round,
        // so a line full of prices does not take one parse per price.
        let close = range.end - 1;
        if after_digit(close) {
            signs.push(close);
        }
    }
    signs
}
