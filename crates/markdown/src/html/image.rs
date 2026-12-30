//! An image's HTML: the figure around a lone one, its caption, and the size hint.

use super::Writer;

/// `(address, size)` for an image address ending in `#wide` or `#full`; any other fragment stays.
pub(super) fn split_size_hint(src: &str) -> (&str, Option<&'static str>) {
    for size in ["wide", "full"] {
        if let Some(rest) = src.strip_suffix(size).and_then(|r| r.strip_suffix('#')) {
            return (rest, Some(size));
        }
    }
    (src, None)
}

impl Writer {
    pub(super) fn image_end(&mut self) {
        let Some((src, title, safe)) = self.image.pop() else {
            return;
        };
        if !self.image.is_empty() {
            // Image inside another image's alt text: only its alt survives.
            return;
        }
        let alt = std::mem::take(&mut self.alt);
        if !safe {
            // Unsafe source: keep what the author wrote about the image, as text.
            if self.figure {
                self.push("<p>");
            }
            self.esc(&alt);
            if self.figure {
                self.push("</p>\n");
            }
            return;
        }
        // `#wide` or `#full` after the address asks for room beyond the text column (reading
        // layout, core sheet `layout`); it is a hint, never part of the address.
        let (src, size) = split_size_hint(&src);
        if self.figure {
            self.push("<figure");
            if let Some(size) = size {
                self.push(" class=\"");
                self.push(size);
                self.push("\"");
            }
            self.push(">");
        }
        self.push("<img src=\"");
        self.esc(src);
        self.push("\" alt=\"");
        self.esc(&alt);
        self.push("\" loading=\"lazy\" decoding=\"async\">");
        if self.figure {
            if !title.is_empty() {
                self.push("<figcaption>");
                self.esc(&title);
                self.push("</figcaption>");
            }
            self.push("</figure>\n");
        }
    }
}
