//! A code block's HTML. A block of three lines or more gets one span per line and the width of
//! its last line number (`data-digits`), so a theme can number the lines with a CSS counter: no
//! script, nothing copied or read aloud, and a wrapped line keeps its number on its first visual
//! line. One or two lines are not worth a gutter.

use super::{Writer, escape};

/// Fewest lines that get line spans.
const NUMBERED: usize = 3;

/// A line longer than this many characters marks its block `wide`: a theme with the `layout`
/// sheet lets it use the room beside the text column before it scrolls.
const WIDE_LINE: usize = 72;

/// Appends the block: `lang` is already reduced to safe characters (`code_lang`), `src` is the
/// raw code with its trailing newline.
fn block(out: &mut String, lang: &str, src: &str) {
    let lines = src.split_inclusive('\n').count();
    let wide = src.lines().any(|l| l.chars().count() > WIDE_LINE);
    out.push_str(if wide {
        "<div class=\"code wide\""
    } else {
        "<div class=\"code\""
    });
    if !lang.is_empty() {
        out.push_str(" data-lang=\"");
        escape(out, lang);
        out.push('"');
    }
    if lines >= NUMBERED {
        out.push_str(" data-digits=\"");
        out.push_str(&lines.to_string().len().to_string());
        out.push('"');
    }
    out.push_str("><pre><code>");
    if lines >= NUMBERED {
        // Each span keeps its own newline, so the code's text (copy, highlighting) is unchanged.
        for line in src.split_inclusive('\n') {
            out.push_str("<span class=\"ln\">");
            escape(out, line);
            out.push_str("</span>");
        }
    } else {
        escape(out, src);
    }
    out.push_str("</code></pre></div>\n");
}

impl Writer {
    /// Writes the open code block, buffered since it started.
    pub(super) fn end_code(&mut self) {
        let out = self.bufs.last_mut().expect("output stack is never empty");
        block(out, &self.code_lang, &self.code_src);
    }
}
