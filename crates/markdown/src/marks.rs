//! Highlight (`==text==`, `=={green}text==`), underline (`++text++`) and ring (`@@text@@`,
//! `@@{red}text@@`), docs/ARCHITECTURE.md, Content > Markdown. pulldown-cmark parses neither, so this pass pairs the delimiters in its
//! events before the writer runs.
//!
//! Pairing follows `CommonMark`'s `_` rules: a delimiter is a run of exactly two `=`, `+` or `@`
//! characters, opens when followed by text and not preceded by a letter or digit, closes when
//! preceded by text and not followed by one (so `a==b`, `C++` and `x++y++` stay text); Chinese,
//! Japanese and Korean letters do not count as such a letter. Both ends
//! must sit in the same element (no crossing into a link or emphasis), a closer takes the
//! nearest open delimiter of its kind and drops any unclosed one in between, and nothing is
//! paired inside code, math, alt text or metadata. Escaped characters (`\==`) never count.

use crate::text::{is_cjk, is_mark};
use pulldown_cmark::{CowStr, Event, Tag, TagEnd};
use std::ops::Range;

/// Marker colors; the first is the default and the fallback for an unknown name.
pub const HIGHLIGHT_COLORS: &[&str] = &["yellow", "green", "pink", "orange", "blue"];

/// Ring inks; the first is the default and is not written out.
pub const RING_COLORS: &[&str] = &["ink", "red"];

/// Writer sentinels carry the HTML to emit after this byte. Raw HTML from the source always
/// starts with `<`, so it can never look like one (and any that did is dropped below).
pub(crate) const SENTINEL: char = '\0';

/// A color name is short ASCII letters (any case) inside braces right after the opener.
const MAX_COLOR_LEN: usize = 16;

/// Pens per theme style; a theme draws each mark kind in this many variants.
const PENS: u32 = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Punct,
    Word,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if (c.is_alphanumeric() || is_mark(c)) && !is_cjk(c) {
        // CJK letters count as punctuation: a mark may touch them on either side, while a
        // Latin letter or digit still blocks (`a==b`, `C++` stay text).
        Class::Word
    } else {
        Class::Punct
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Mark,
    Under,
    Ring,
}

const KINDS: usize = 3;

impl Kind {
    fn of(c: u8) -> Option<Self> {
        match c {
            b'=' => Some(Self::Mark),
            b'+' => Some(Self::Under),
            b'@' => Some(Self::Ring),
            _ => None,
        }
    }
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
}

/// One element's share of the open-delimiter stack: its entries start at `base`. Below
/// `bottom[kind]` there is no opener of that kind (an earlier closer searched there and found
/// none), so no closer searches it again and matching stays linear (`CommonMark`'s
/// `openers_bottom`).
struct Scope {
    base: usize,
    bottom: [usize; KINDS],
}

impl Scope {
    fn at(base: usize) -> Self {
        Self {
            base,
            bottom: [base; KINDS],
        }
    }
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
    let mut scopes = vec![Scope::at(0)];
    let mut opaque_depth = 0usize;
    let mut run_at = 0;
    let mut i = 0;
    while i < events.len() {
        match &events[i] {
            Event::Start(t) => {
                if opaque(t) {
                    opaque_depth += 1;
                }
                scopes.push(Scope::at(stack.len()));
            }
            Event::End(t) => {
                if opaque_end(*t) {
                    opaque_depth -= 1;
                }
                // Delimiters left open in the element stay text.
                if let Some(gone) = scopes.pop() {
                    stack.truncate(gone.base);
                }
                if scopes.is_empty() {
                    scopes.push(Scope::at(0));
                }
            }
            Event::Text(_) => {
                let r = &runs[run_at];
                if opaque_depth == 0 {
                    let scope = scopes.last_mut().expect("never empty");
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
    scope: &mut Scope,
    (before, after): (Class, Class),
    stack: &mut Vec<Open>,
    edits: &mut [Vec<Edit>],
) {
    let r = &runs[run];
    let b = r.text.as_bytes();
    let mut at = 0;
    while at < b.len() {
        let c = b[at];
        let Some(kind) = Kind::of(c).filter(|_| r.literal[at]) else {
            at += 1;
            continue;
        };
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
            // The nearest open delimiter of this kind in this element; any above it stay text.
            let k = kind as usize;
            let found = if closes {
                let hit = (scope.bottom[k]..stack.len())
                    .rev()
                    .find(|&j| stack[j].kind == kind);
                if hit.is_none() {
                    scope.bottom[k] = stack.len();
                }
                hit
            } else {
                None
            };
            if let Some(j) = found {
                let open = stack.remove(j);
                stack.truncate(j);
                for b in &mut scope.bottom {
                    *b = (*b).min(j);
                }
                close(runs, &open, (run, at), edits);
            } else if opens {
                stack.push(Open { run, at, kind });
            }
        }
        at = end;
    }
}

fn close(runs: &[Run], open: &Open, (run, at): (usize, usize), edits: &mut [Vec<Edit>]) {
    // The color tag must end before the closer when both share a run.
    let limit = if open.run == run { at } else { usize::MAX };
    let (color, tag_len) = match open.kind {
        Kind::Under => (None, 0),
        Kind::Mark => color_tag(&runs[open.run], open.at + 2, limit, HIGHLIGHT_COLORS),
        Kind::Ring => color_tag(&runs[open.run], open.at + 2, limit, RING_COLORS),
    };
    let pen = pen(runs, open.run, open.at + 2 + tag_len, (run, at));
    let (open_html, close_html) = match (open.kind, color) {
        (Kind::Under, _) => (format!("<u data-pen=\"{pen}\">"), "</u>"),
        (Kind::Mark, c) => {
            let c = c.unwrap_or(HIGHLIGHT_COLORS[0]);
            (
                format!("<mark data-color=\"{c}\" data-pen=\"{pen}\">"),
                "</mark>",
            )
        }
        (Kind::Ring, c) => {
            // The default ink is the absence of a color.
            let c = c
                .filter(|c| *c != RING_COLORS[0])
                .map_or(String::new(), |c| format!(" data-color=\"{c}\""));
            (
                format!("<mark data-form=\"ring\"{c} data-pen=\"{pen}\">"),
                "</mark>",
            )
        }
    };
    // Nothing between the marks (`=={green}==`): nothing to show.
    let empty = open.run == run && open.at + 2 + tag_len == at;
    edits[open.run].push(Edit {
        at: open.at,
        len: 2 + tag_len,
        html: if empty { String::new() } else { open_html },
    });
    edits[run].push(Edit {
        at,
        len: 2,
        html: if empty {
            String::new()
        } else {
            close_html.to_owned()
        },
    });
}

/// Which of the theme's pens draws this mark: FNV-1a of the marked source text, so the same
/// words always get the same stroke. Text only; code or math between the ends does not count.
fn pen(runs: &[Run], open_run: usize, from: usize, (run, at): (usize, usize)) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for (k, r) in runs.iter().enumerate().take(run + 1).skip(open_run) {
        let lo = if k == open_run { from } else { 0 };
        let hi = if k == run { at } else { r.text.len() };
        for b in r.text.as_bytes().get(lo..hi).unwrap_or_default() {
            h = (h ^ u32::from(*b)).wrapping_mul(0x0100_0193);
        }
    }
    h % PENS
}

/// `{name}` at `from`: the color (unknown names fall back to the first of `names`) and its
/// length. `None` when there is no tag.
fn color_tag(
    r: &Run,
    from: usize,
    limit: usize,
    names: &'static [&'static str],
) -> (Option<&'static str>, usize) {
    let rest = &r.text.as_bytes()[from..];
    if rest.first() != Some(&b'{') {
        return (None, 0);
    }
    let Some(end) = rest.iter().take(MAX_COLOR_LEN + 2).position(|&c| c == b'}') else {
        return (None, 0);
    };
    let name = &rest[1..end];
    let typed = r.literal[from..=from + end].iter().all(|&l| l);
    if name.is_empty() || !name.iter().all(u8::is_ascii_alphabetic) || !typed || from + end >= limit
    {
        return (None, 0);
    }
    let color = names
        .iter()
        .find(|c| c.as_bytes().eq_ignore_ascii_case(name))
        .unwrap_or(&names[0]);
    (Some(color), end + 1)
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
            if !e.html.is_empty() {
                out.push(Event::InlineHtml(format!("{SENTINEL}{}", e.html).into()));
            }
            from = e.at + e.len;
        }
        if from < r.text.len() {
            out.push(Event::Text(r.text[from..].to_owned().into()));
        }
        run_at += 1;
    }
    out
}
