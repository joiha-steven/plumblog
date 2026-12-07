//! What a post page does to the stored HTML before the template gets it. Done here, not at save
//! time, so posts written before a rule existed get it too.

use crate::images::{PostImage, sized};
use std::collections::BTreeMap;

pub(crate) fn html(
    src: &str,
    media: &BTreeMap<i64, PostImage>,
    sizes: &str,
    cover: bool,
) -> String {
    math_boxes(&sized(src, media, sizes, cover))
}

/// Each display formula in a box of its own, the one that scrolls: `WebKit` ignores `overflow`
/// on `math` itself, and scrolling the paragraph or list item would clip its marker and rings.
fn math_boxes(html: &str) -> String {
    const OPEN: &str = "<math display=\"block\"";
    const CLOSE: &str = "</math>";
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find(OPEN) {
        // Display math never nests, so the next closing tag is its own.
        let Some(len) = rest[start..].find(CLOSE) else {
            break;
        };
        let end = start + len + CLOSE.len();
        out.push_str(&rest[..start]);
        out.push_str("<span class=\"math-scroll\">");
        out.push_str(&rest[start..end]);
        out.push_str("</span>");
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::math_boxes;

    #[test]
    fn only_display_math_is_boxed() {
        let inline = "<p><math display=\"inline\"><mi>x</mi></math></p>";
        assert_eq!(math_boxes(inline), inline);
        let two = "<li><math display=\"block\"><mi>a</mi></math> and <math display=\"block\"><mi>b</mi></math></li>";
        assert_eq!(
            math_boxes(two),
            "<li><span class=\"math-scroll\"><math display=\"block\"><mi>a</mi></math></span> and \
             <span class=\"math-scroll\"><math display=\"block\"><mi>b</mi></math></span></li>"
        );
        let cut = "<math display=\"block\"><mi>a";
        assert_eq!(math_boxes(cut), cut);
    }
}
