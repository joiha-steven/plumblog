//! Source line marks for the editor preview's scroll sync (`Options::source_lines`): each block's
//! element says which Markdown line it came from. Never on for stored or public HTML.

use pulldown_cmark::{Event, Tag, TagEnd};
use std::collections::VecDeque;
use std::fmt::Write;
use std::ops::Range;

/// Where an open block began in the output, to mark the element written for it.
struct Open {
    line: usize,
    depth: usize,
    at: usize,
}

#[derive(Default)]
pub(super) struct Lines {
    /// The line of each block start and rule, in event order.
    queue: VecDeque<usize>,
    open: Vec<Open>,
}

impl Lines {
    /// Reads the lines off the parser's offsets, before later passes drop them.
    pub(super) fn new(src: &str, parsed: &[(Event, Range<usize>)]) -> Self {
        let mut line = 1;
        let mut at = 0;
        let queue = parsed
            .iter()
            .filter(|(e, _)| matches!(e, Event::Rule) || matches!(e, Event::Start(t) if block(t)))
            .map(|(_, range)| {
                // Block starts never go backwards, so the text is counted once.
                let start = range.start.max(at);
                line += src[at..start].bytes().filter(|&b| b == b'\n').count();
                at = start;
                line
            })
            .collect();
        Self {
            queue,
            open: Vec::new(),
        }
    }

    /// Before `event` is written: notes where a block (or a rule) starts in `bufs`.
    pub(super) fn before(&mut self, event: &Event, bufs: &[String]) {
        if matches!(event, Event::Rule) || matches!(event, Event::Start(t) if block(t)) {
            let Some(line) = self.queue.pop_front() else {
                return;
            };
            self.open.push(Open {
                line,
                depth: bufs.len(),
                at: bufs.last().map_or(0, String::len),
            });
        }
    }

    /// After `events[from..=to]` were written: marks each block that ended among them. A block
    /// that is not on the page where it stands (a footnote's) stays unmarked.
    pub(super) fn after(
        &mut self,
        events: &[Event],
        from: usize,
        to: usize,
        bufs: &mut [String],
        in_note: bool,
    ) {
        // A block written whole at its start (an embed paragraph) is consumed in one step.
        let ended = events[from..=to]
            .iter()
            .filter(|e| matches!(e, Event::Rule) || matches!(e, Event::End(t) if block_end(*t)))
            .count();
        for _ in 0..ended {
            let Some(open) = self.open.pop() else {
                return;
            };
            if !in_note && open.depth == bufs.len() {
                mark(&mut bufs[open.depth - 1], open.at, open.line);
            }
        }
    }
}

fn block(tag: &Tag) -> bool {
    matches!(
        tag,
        Tag::Paragraph
            | Tag::Heading { .. }
            | Tag::BlockQuote(_)
            | Tag::CodeBlock(_)
            | Tag::Item
            | Tag::Table(_)
            | Tag::TableRow
    )
}

fn block_end(tag: TagEnd) -> bool {
    matches!(
        tag,
        TagEnd::Paragraph
            | TagEnd::Heading(_)
            | TagEnd::BlockQuote(_)
            | TagEnd::CodeBlock
            | TagEnd::Item
            | TagEnd::Table
            | TagEnd::TableRow
    )
}

/// Puts the line on the first element written from `at` on.
fn mark(out: &mut String, at: usize, line: usize) {
    let Some(tail) = out.get(at..) else {
        return;
    };
    let found = tail
        .match_indices('<')
        .map(|(i, _)| at + i + 1)
        .find(|&i| out.as_bytes().get(i).is_some_and(u8::is_ascii_alphabetic));
    if let Some(name) = found {
        let end = out[name..]
            .find(|c: char| !c.is_ascii_alphanumeric())
            .map_or(out.len(), |n| name + n);
        let mut attr = String::new();
        let _ = write!(attr, " data-src-line=\"{line}\"");
        out.insert_str(end, &attr);
    }
}
