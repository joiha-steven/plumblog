//! Theme CSS is inlined into every page (Budgets: <= 15 KB), so comments and layout whitespace
//! are dropped once at theme load. Deliberately conservative: only whitespace that can never
//! carry meaning is removed, so selectors like `a :hover` keep their space.

/// What `/* post-only */` and `/* end post-only */` become in [`minify_marked`]'s output: rules
/// between them style only post and page bodies, so list pages leave them out ([`without_post_only`]).
const OPEN: char = '\u{2}';
const CLOSE: char = '\u{3}';

/// Strips `/* */` comments, collapses whitespace runs to one space and drops spaces around
/// `{`, `}`, `;` and `,`. Quoted strings are copied untouched (`content: "/*"` stays).
pub fn minify(src: &str) -> String {
    scan(src, false)
}

/// [`minify`] that keeps the post-only marks, for the two sheets the theme loader makes of it.
pub fn minify_marked(src: &str) -> String {
    scan(src, true)
}

/// Whether every mark in one sheet has its partner in it and each marked block holds whole
/// rules, so leaving it out cannot change how anything around it parses. Each sheet is held to
/// this on its own: the sheets are joined before the blocks are cut.
pub fn marks_balanced(marked: &str) -> bool {
    let (mut open, mut depth, mut last) = (None, 0_i32, None);
    let mut chars = marked.chars();
    let mut quote = None;
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            c if quote == Some(c) => quote = None,
            _ if quote.is_some() => {}
            '"' | '\'' => quote = Some(c),
            // A mark inside a selector or a value would leave half a rule behind.
            OPEN | CLOSE if !matches!(last, None | Some('{' | '}' | ';')) => return false,
            OPEN if open.is_some() => return false,
            OPEN => open = Some(depth),
            CLOSE if open.take() != Some(depth) => return false,
            CLOSE => {}
            '{' => depth += 1,
            '}' if open == Some(depth) => return false,
            '}' => depth -= 1,
            _ => {}
        }
        if c != OPEN && c != CLOSE {
            last = Some(c);
        }
    }
    open.is_none()
}

/// The sheet as post and page bodies need it: every rule, the marks dropped.
pub fn with_post_only(marked: &str) -> String {
    // One char at a time on purpose: it runs on every request, and matching a set of chars
    // decodes the whole sheet, which was 5 ms a page in a debug build.
    marked
        .split(OPEN)
        .flat_map(|part| part.split(CLOSE))
        .collect()
}

/// The sheet for pages with no post body: the marked rules dropped. The loader refuses a sheet
/// that fails [`marks_balanced`]; a mark with no partner still drops nothing here.
pub fn without_post_only(marked: &str) -> String {
    let mut out = String::with_capacity(marked.len());
    let mut rest = marked;
    while let Some(start) = rest.find(OPEN) {
        let Some(len) = rest[start..].find(CLOSE) else {
            break;
        };
        out.push_str(&rest[..start]);
        rest = &rest[start + len + 1..];
    }
    out.push_str(rest);
    with_post_only(&out)
}

fn scan(src: &str, marks: bool) -> String {
    let mut out = String::with_capacity(src.len());
    let mut chars = src.chars().peekable();
    let mut pending_space = false;
    while let Some(c) = chars.next() {
        match c {
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut body = String::new();
                for c in chars.by_ref() {
                    if c == '/' && body.ends_with('*') {
                        body.pop();
                        break;
                    }
                    body.push(c);
                }
                match body.trim() {
                    "post-only" if marks => push_mark(&mut out, &mut pending_space, OPEN),
                    "end post-only" if marks => push_mark(&mut out, &mut pending_space, CLOSE),
                    _ => pending_space = true,
                }
            }
            '"' | '\'' => {
                flush_space(&mut out, &mut pending_space);
                out.push(c);
                let mut escaped = false;
                for s in chars.by_ref() {
                    out.push(s);
                    if escaped {
                        escaped = false;
                    } else if s == '\\' {
                        escaped = true;
                    } else if s == c {
                        break;
                    }
                }
            }
            c if c.is_whitespace() => pending_space = true,
            '{' | '}' | ';' | ',' => {
                pending_space = false;
                while out.ends_with(' ') {
                    out.pop();
                }
                // `;}` is redundant; dropping it is safe and common.
                if c == '}' && out.ends_with(';') {
                    out.pop();
                }
                out.push(c);
            }
            c => {
                flush_space(&mut out, &mut pending_space);
                out.push(c);
            }
        }
    }
    out
}

/// [`minify_marked`] that keeps `keep` (`{value}`) whole: its braces would lose the space before
/// them (`0 {value}px` -> `0{value}px`).
pub fn minify_keeping(keep: &str, src: &str) -> String {
    const MARK: &str = "\u{1}";
    minify_marked(&src.replace(keep, MARK)).replace(MARK, keep)
}

/// A mark stands between rules, so no space is kept on either side of it.
fn push_mark(out: &mut String, pending: &mut bool, mark: char) {
    *pending = false;
    out.push(mark);
}

fn flush_space(out: &mut String, pending: &mut bool) {
    // After `:` a space never matters (`color: red`, `(min-width: 1px)`); before it, it does
    // (`a :hover`), and that case is not touched.
    if *pending && !out.is_empty() && !out.ends_with(['{', '}', ';', ',', ':', ' ', OPEN, CLOSE]) {
        out.push(' ');
    }
    *pending = false;
}

#[cfg(test)]
mod tests {
    use super::{marks_balanced, minify, minify_marked, with_post_only, without_post_only};

    #[test]
    fn post_only_rules_leave_the_list_sheet_and_nothing_else_moves() {
        let src = "a{b:c}\n/* post-only */\n.prose p{d:e}\n/* end post-only */\n@media print {\n  .x{y:z}\n  /* post-only */\n  .toc{y:z}\n  /* end post-only */\n}\n";
        let marked = minify_marked(src);
        assert_eq!(with_post_only(&marked), minify(src));
        assert_eq!(without_post_only(&marked), "a{b:c}@media print{.x{y:z}}");
    }

    #[test]
    fn a_mark_without_its_partner_drops_nothing() {
        let marked = minify_marked("/* post-only */ .prose{a:b} .y{c:d}");
        assert_eq!(without_post_only(&marked), ".prose{a:b}.y{c:d}");
    }

    #[test]
    fn marks_must_pair_up_around_whole_rules() {
        let ok = |src| marks_balanced(&minify_marked(src));
        assert!(ok("a{b:c}"));
        assert!(ok(
            "@media print{/* post-only */.x{a:'}'}/* end post-only */}"
        ));
        assert!(ok("a{content:\"/* post-only */\"}"));
        assert!(!ok("/* post-only */.x{a:b}"));
        assert!(!ok(".x{a:b}/* end post-only */"));
        assert!(!ok("/* post-only */.x{/* end post-only */}"));
    }

    #[test]
    fn keeps_meaning_and_drops_noise() {
        let src = "/* head */\n:root {\n  --a: 1px; /* why */\n}\na :hover , b>c { content: \"/* x */\"; }\n.x::before{content:'a  b';}\n";
        assert_eq!(
            minify(src),
            ":root{--a:1px}a :hover,b>c{content:\"/* x */\"}.x::before{content:'a  b'}"
        );
    }

    #[test]
    fn media_queries_keep_required_spaces() {
        assert_eq!(
            minify("@media (min-width: 64rem) and (hover: hover) {\n  .a { b: c }\n}"),
            "@media (min-width:64rem) and (hover:hover){.a{b:c}}"
        );
    }
}
