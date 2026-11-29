//! Highlight (`==text==`, `=={green}text==`) and underline (`++text++`), docs/ARCHITECTURE.md,
//! Content > Markdown. pulldown-cmark parses neither, so this pass pairs the delimiters in its
//! events before the writer runs.
//!
//! Pairing follows `CommonMark`'s `_` rules: a delimiter is a run of exactly two `=` or `+`
//! characters, opens when followed by text and not preceded by a letter or digit, closes when
//! preceded by text and not followed by one (so `a==b`, `C++` and `x++y++` stay text). Both ends
//! must sit in the same element (no crossing into a link or emphasis), a closer takes the
//! nearest open delimiter of its kind and drops any unclosed one in between, and nothing is
//! paired inside code, math, alt text or metadata. Escaped characters (`\==`) never count.

use crate::text::is_mark;
use pulldown_cmark::{CowStr, Event, Tag, TagEnd};
use std::ops::Range;

/// Marker colors; the first is the default and the fallback for an unknown name.
pub const HIGHLIGHT_COLORS: &[&str] = &["yellow", "green", "pink"];

/// Writer sentinels carry the HTML to emit after this byte. Raw HTML from the source always
/// starts with `<`, so it can never look like one (and any that did is dropped below).
pub(crate) const SENTINEL: char = '\0';

/// A color name is short lowercase ASCII inside braces right after the opener.
const MAX_COLOR_LEN: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Punct,
    Word,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if c.is_alphanumeric() || is_mark(c) {
        Class::Word
    } else {
        Class::Punct
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Mark,
    Under,
}

/// What a text run neighbours: a block edge or a break reads as space, an inline element as
/// punctuation (its source delimiter is), so `**b**==x==` and `[a](u)==x==` still pair.
fn edge(ev: Option<&Event>) -> Class {
    match ev {
        Some(Event::Start(t)) if inline_tag(t) => Class::Punct,
        Some(Event::End(t)) if inline_end(*t) => Class::Punct,
        Some(
            Event::Code(_)
            | Event::InlineMath(_)
            | Event::FootnoteReference(_)
            | Event::InlineHtml(_),
        ) => Class::Punct,
        _ => Class::Space,
    }
}

fn inline_tag(t: &Tag) -> bool {
    matches!(
        t,
        Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. } | Tag::Image { .. }
    )
}

fn inline_end(t: TagEnd) -> bool {
    matches!(
        t,
        TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link | TagEnd::Image
    )
}

/// Tags whose text is never prose.
fn opaque(t: &Tag) -> bool {
    matches!(
        t,
        Tag::CodeBlock(_) | Tag::Image { .. } | Tag::MetadataBlock(_)
    )
}

fn opaque_end(t: TagEnd) -> bool {
    matches!(
        t,
        TagEnd::CodeBlock | TagEnd::Image | TagEnd::MetadataBlock(_)
    )
}

/// Consecutive text events merged, with which bytes came from the source as typed.
struct Run {
    first: usize,
    last: usize,
    text: String,
    literal: Vec<bool>,
}

struct Open {
    run: usize,
    at: usize,
    kind: Kind,
    scope: usize,
}

/// One replacement inside a run: `len` source bytes at `at` become `html`.
struct Edit {
    at: usize,
    len: usize,
    html: String,
}

pub(crate) fn apply<'a>(src: &'a str, parsed: Vec<(Event<'a>, Range<usize>)>) -> Vec<Event<'a>> {
    let mut events = Vec::with_capacity(parsed.len());
    let mut literal = Vec::with_capacity(parsed.len());
    for (ev, range) in parsed {
        let ev = match ev {
            Event::InlineHtml(h) | Event::Html(h) if h.starts_with(SENTINEL) => {
                Event::InlineHtml(CowStr::Borrowed(""))
            }
            ev => ev,
        };
        // An escape (`\==`) starts a new text event at the escaped character, and entities
        // differ from their source, so neither can be a delimiter.
        let typed = matches!(&ev, Event::Text(t) if src.get(range.clone()) == Some(&**t));
        let escaped = range.start > 0 && src.as_bytes()[range.start - 1] == b'\\';
        literal.push((typed, escaped));
        events.push(ev);
    }
    let runs = runs(&events, &literal);
    let edits = pair(&events, &runs);
    if edits.iter().all(Vec::is_empty) {
        return events;
    }
    emit(events, &runs, edits)
}

fn runs(events: &[Event], literal: &[(bool, bool)]) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for (i, ev) in events.iter().enumerate() {
        let Event::Text(t) = ev else { continue };
        match runs.last_mut() {
            Some(r) if r.last + 1 == i => r.last = i,
            _ => runs.push(Run {
                first: i,
                last: i,
                text: String::new(),
                literal: Vec::new(),
            }),
        }
        let r = runs.last_mut().expect("just pushed");
        let (typed, escaped) = literal[i];
        let from = r.text.len();
        r.text.push_str(t);
        r.literal.resize(r.text.len(), typed);
        if escaped && from < r.literal.len() {
            r.literal[from] = false;
        }
    }
    runs
}

fn pair(events: &[Event], runs: &[Run]) -> Vec<Vec<Edit>> {
    let mut edits: Vec<Vec<Edit>> = runs.iter().map(|_| Vec::new()).collect();
    let mut stack: Vec<Open> = Vec::new();
    let mut scopes = vec![0usize];
    let mut next_scope = 1;
    let mut opaque_depth = 0usize;
    let mut run_at = 0;
    let mut i = 0;
    while i < events.len() {
        match &events[i] {
            Event::Start(t) => {
                if opaque(t) {
                    opaque_depth += 1;
                }
                scopes.push(next_scope);
                next_scope += 1;
            }
            Event::End(t) => {
                if opaque_end(*t) {
                    opaque_depth -= 1;
                }
                let gone = scopes.pop().unwrap_or(0);
                while stack.last().is_some_and(|o| o.scope == gone) {
                    stack.pop();
                }
            }
            Event::Text(_) => {
                let r = &runs[run_at];
                if opaque_depth == 0 {
                    let scope = *scopes.last().unwrap_or(&0);
                    let before = edge(r.first.checked_sub(1).and_then(|j| events.get(j)));
                    let after = edge(events.get(r.last + 1));
                    scan(runs, run_at, scope, (before, after), &mut stack, &mut edits);
                }
                i = r.last;
                run_at += 1;
            }
            _ => {}
        }
        i += 1;
    }
    for e in &mut edits {
        e.sort_by_key(|e| e.at);
    }
    edits
}

fn scan(
    runs: &[Run],
    run: usize,
    scope: usize,
    (before, after): (Class, Class),
    stack: &mut Vec<Open>,
    edits: &mut [Vec<Edit>],
) {
    let r = &runs[run];
    let b = r.text.as_bytes();
    let mut at = 0;
    while at < b.len() {
        let c = b[at];
        if !(c == b'=' || c == b'+') || !r.literal[at] {
            at += 1;
            continue;
        }
        let mut end = at;
        while end < b.len() && b[end] == c && r.literal[end] {
            end += 1;
        }
        if end - at == 2 {
            let prev = r.text[..at].chars().next_back().map_or(before, class);
            let next = r.text[end..].chars().next().map_or(after, class);
            let left = next != Class::Space && (next != Class::Punct || prev != Class::Word);
            let right = prev != Class::Space && (prev != Class::Punct || next != Class::Word);
            let opens = left && (!right || prev == Class::Punct);
            let closes = right && (!left || next == Class::Punct);
            let kind = if c == b'=' { Kind::Mark } else { Kind::Under };
            // The nearest open delimiter of this kind in this element; any above it stay text.
            let found = if closes {
                stack
                    .iter()
                    .rposition(|o| o.scope != scope || o.kind == kind)
                    .filter(|&k| stack[k].scope == scope)
            } else {
                None
            };
            if let Some(k) = found {
                let open = stack.remove(k);
                stack.truncate(k);
                close(runs, &open, (run, at), edits);
            } else if opens {
                stack.push(Open {
                    run,
                    at,
                    kind,
                    scope,
                });
            }
        }
        at = end;
    }
}

fn close(runs: &[Run], open: &Open, (run, at): (usize, usize), edits: &mut [Vec<Edit>]) {
    let (open_html, close_html, tag_len) = match open.kind {
        Kind::Under => ("<u>".to_owned(), "</u>", 0),
        Kind::Mark => {
            // The color tag must end before the closer when both share a run.
            let limit = if open.run == run { at } else { usize::MAX };
            let (color, len) = color_tag(&runs[open.run], open.at + 2, limit);
            (format!("<mark data-color=\"{color}\">"), "</mark>", len)
        }
    };
    edits[open.run].push(Edit {
        at: open.at,
        len: 2 + tag_len,
        html: open_html,
    });
    edits[run].push(Edit {
        at,
        len: 2,
        html: close_html.to_owned(),
    });
}

/// `{name}` at `from`: the color (unknown names fall back to the default) and its length.
fn color_tag(r: &Run, from: usize, limit: usize) -> (&'static str, usize) {
    let default = (HIGHLIGHT_COLORS[0], 0);
    let rest = &r.text.as_bytes()[from..];
    if rest.first() != Some(&b'{') {
        return default;
    }
    let Some(end) = rest.iter().take(MAX_COLOR_LEN + 2).position(|&c| c == b'}') else {
        return default;
    };
    let name = &rest[1..end];
    let typed = r.literal[from..=from + end].iter().all(|&l| l);
    if name.is_empty() || !name.iter().all(u8::is_ascii_lowercase) || !typed || from + end >= limit
    {
        return default;
    }
    let color = HIGHLIGHT_COLORS
        .iter()
        .find(|c| c.as_bytes() == name)
        .unwrap_or(&HIGHLIGHT_COLORS[0]);
    (color, end + 1)
}

fn emit<'a>(events: Vec<Event<'a>>, runs: &[Run], edits: Vec<Vec<Edit>>) -> Vec<Event<'a>> {
    let mut out = Vec::with_capacity(events.len() + 8);
    let mut run_at = 0;
    let mut edits = edits.into_iter();
    for (i, ev) in events.into_iter().enumerate() {
        let Some(r) = runs.get(run_at).filter(|r| r.first <= i) else {
            out.push(ev);
            continue;
        };
        if i < r.last {
            continue;
        }
        // The last event of a run: the whole run is written here, split at its edits.
        let mut from = 0;
        for e in edits.next().unwrap_or_default() {
            if e.at > from {
                out.push(Event::Text(r.text[from..e.at].to_owned().into()));
            }
            out.push(Event::InlineHtml(format!("{SENTINEL}{}", e.html).into()));
            from = e.at + e.len;
        }
        if from < r.text.len() {
            out.push(Event::Text(r.text[from..].to_owned().into()));
        }
        run_at += 1;
    }
    out
}
