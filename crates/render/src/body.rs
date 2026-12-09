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
    wide_tables(&wide_code(&math_boxes(&sized(src, media, sizes, cover))))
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

/// Columns of a code line over which its block is `wide` (about a column of mono text); a theme
/// with the `layout` sheet lets such a block use the room beside the text. Decided here, not at
/// save time, so posts stored before the rule get it too.
const WIDE_COLUMNS: usize = 72;

/// Terminal columns of `c`: 2 for East Asian wide and fullwidth letters, 1 otherwise.
fn columns(c: char) -> usize {
    let n = u32::from(c);
    let wide = matches!(n, 0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF
        | 0xFE30..=0xFE6F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x2_0000..=0x3_FFFD);
    if wide { 2 } else { 1 }
}

/// A Hangul syllable: Korean is kept whole at a word, not broken per letter.
fn hangul(c: char) -> bool {
    matches!(u32::from(c), 0xAC00..=0xD7A3)
}

/// The text of a code block's inner HTML: tags dropped, the four escapes the renderer writes undone.
/// One pass with no `replace` chain, which costs the wasm more than the rule is worth.
#[inline(never)] // one copy in the wasm, not one per caller
fn code_text(inner: &str) -> String {
    const ESCAPES: [(&str, char); 4] = [
        ("&lt;", '<'),
        ("&gt;", '>'),
        ("&quot;", '"'),
        ("&amp;", '&'),
    ];
    let mut out = String::with_capacity(inner.len());
    let mut in_tag = false;
    let mut skip = 0;
    for (i, c) in inner.char_indices() {
        if skip > 0 {
            skip -= 1;
            continue;
        }
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if in_tag => {}
            '&' => match ESCAPES.iter().find(|(e, _)| inner[i..].starts_with(e)) {
                Some((e, plain)) => {
                    out.push(*plain);
                    skip = e.len() - 1;
                }
                None => out.push(c),
            },
            _ => out.push(c),
        }
    }
    out
}

/// Marks each code block that has a line over [`WIDE_COLUMNS`] columns `class="code wide"`.
#[inline(never)] // one copy in the wasm, not one per caller
fn wide_code(html: &str) -> String {
    const OPEN: &str = "<div class=\"code\"";
    const CLOSE: &str = "</code></pre></div>";
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find(OPEN) {
        let Some(len) = rest[start..].find(CLOSE) else {
            break;
        };
        let block = &rest[start..start + len];
        let wide = code_text(block)
            .lines()
            .any(|l| l.chars().map(columns).sum::<usize>() > WIDE_COLUMNS);
        out.push_str(&rest[..start]);
        out.push_str(if wide {
            "<div class=\"code wide\""
        } else {
            OPEN
        });
        out.push_str(&rest[start + OPEN.len()..start + len + CLOSE.len()]);
        rest = &rest[start + len + CLOSE.len()..];
    }
    out.push_str(rest);
    out
}

/// A table with at least this many columns is `wide`.
const WIDE_TABLE_COLUMNS: usize = 5;

/// Width of the longest piece of a cell that cannot wrap: a word, or a whole inline code span.
/// East Asian letters break anywhere, so each counts as its own piece (Hangul does not: Spring
/// keeps Korean words whole). With `nowrap`, a header cell (Spring never wraps `th`), the whole
/// text is one piece. A single pass over the cell's HTML: tags and the tail of an `&...;` escape
/// add nothing.
#[inline(never)] // one copy in the wasm, not one per caller
fn unbreakable(cell: &str, nowrap: bool) -> usize {
    let (mut best, mut run, mut span) = (0, 0, 0);
    let (mut tag, mut in_tag, mut in_code, mut in_escape) = (0, false, false, false);
    for (i, c) in cell.char_indices() {
        if in_tag {
            if c == '>' {
                in_tag = false;
                let name = &cell[tag..i];
                if name.starts_with("code") {
                    in_code = true;
                } else if name.starts_with("/code") {
                    in_code = false;
                    if nowrap {
                        run += span;
                    } else {
                        best = best.max(span);
                    }
                    span = 0;
                }
            }
        } else if c == '<' {
            (in_tag, tag) = (true, i + 1);
        } else if in_escape {
            in_escape = c != ';';
        } else if in_code {
            span += columns(c);
            in_escape = c == '&';
        } else if !nowrap && (c.is_ascii_whitespace() || (columns(c) == 2 && !hangul(c))) {
            best = best.max(run).max(columns(c) * (columns(c) - 1));
            run = 0;
        } else {
            run += columns(c);
            in_escape = c == '&';
        }
    }
    best.max(run).max(span)
}

/// Marks each table box that cannot wrap into the text column `class="table wide"`: five or more
/// columns, or the longest unbreakable piece of each column (a word or a code span) adding up to
/// more than [`WIDE_COLUMNS`], or one such piece over it alone. A "term + long sentence" table
/// wraps fine and stays plain. The browser decides the real width, so a flagged table that fits
/// loses nothing. Done here so posts stored earlier get it too.
#[inline(never)] // one copy in the wasm, not one per caller
fn wide_tables(html: &str) -> String {
    const OPEN: &str = "<div class=\"table\">";
    const CLOSE: &str = "</table></div>";
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find(OPEN) {
        let Some(len) = rest[start..].find(CLOSE) else {
            break;
        };
        let table = &rest[start..start + len];
        let mut widest: Vec<usize> = Vec::new();
        let mut many = false;
        for row in table.split("<tr>").skip(1) {
            let row = row.replace("</th>", "</td>");
            let cells: Vec<&str> = row.split("</td>").collect();
            many |= cells.len() > WIDE_TABLE_COLUMNS;
            for (i, cell) in cells.iter().enumerate() {
                if widest.len() <= i {
                    widest.push(0);
                }
                widest[i] = widest[i].max(unbreakable(cell, cell.contains("<th")));
            }
        }
        let wide = many || widest.iter().sum::<usize>() > WIDE_COLUMNS;
        out.push_str(&rest[..start]);
        out.push_str(if wide {
            "<div class=\"table wide\">"
        } else {
            OPEN
        });
        out.push_str(&rest[start + OPEN.len()..start + len + CLOSE.len()]);
        rest = &rest[start + len + CLOSE.len()..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::{math_boxes, wide_code, wide_tables};

    fn table(rows: &[&[&str]]) -> String {
        use std::fmt::Write;
        let mut body = String::new();
        for r in rows {
            body.push_str("<tr>");
            for c in *r {
                write!(body, "<td>{c}</td>").unwrap();
            }
            body.push_str("</tr>");
        }
        format!("<div class=\"table\"><table><tbody>{body}</tbody></table></div>\n")
    }

    #[test]
    fn a_table_that_cannot_wrap_is_wide() {
        let small = table(&[&["a", "b"], &["c", "d"]]);
        assert_eq!(wide_tables(&small), small);
        let four = table(&[&["a", "b", "c", "d"]]);
        assert_eq!(wide_tables(&four), four);
        assert!(
            wide_tables(&table(&[&["a", "b", "c", "d", "e"]]))
                .starts_with("<div class=\"table wide\">")
        );
        // Term plus a long sentence wraps: stays plain.
        let long = "word ".repeat(30);
        let term = table(&[&["Term", &long]]);
        assert_eq!(wide_tables(&term), term);
        // Long CJK text breaks anywhere: stays plain.
        let cjk = table(&[&[&"\u{4e2d}".repeat(60), "x"]]);
        assert_eq!(wide_tables(&cjk), cjk);
        // Unbreakable pieces that add up past the measure, even in short rows.
        let a = "x".repeat(40);
        assert!(wide_tables(&table(&[&[&a, &a]])).contains("table wide"));
        // One code span over the measure, spaces included.
        let code = format!("<code>{}</code>", "ab ".repeat(30));
        assert!(wide_tables(&table(&[&[&code, "x"]])).contains("table wide"));
        let short = table(&[&["<code>a b</code>", "x"]]);
        assert_eq!(wide_tables(&short), short);
        // Header cells never wrap: four long headers add up, however short the body is.
        let head = "<th>Average response time</th>".repeat(4);
        let heads =
            format!("<div class=\"table\"><table><thead><tr>{head}</tr></thead></table></div>\n");
        assert!(wide_tables(&heads).contains("table wide"));
        let body = table(&[&[
            "Average response time",
            "Average response time",
            "Average response time",
            "Average response time",
        ]]);
        assert_eq!(wide_tables(&body), body);
        // A header with a code span counts the span with its words: 8 + 10 + 6 = 24 per cell, 96 in all.
        let code_head = "<th>Request <code>timeout_ms</code> limit</th>".repeat(4);
        let code_heads = format!(
            "<div class=\"table\"><table><thead><tr>{code_head}</tr></thead></table></div>\n"
        );
        assert!(wide_tables(&code_heads).contains("table wide"));
        // Korean words stay whole: forty syllables in one word plus another do not wrap.
        let ko = "\u{d55c}".repeat(20);
        assert!(wide_tables(&table(&[&[&ko, &ko]])).contains("table wide"));
    }

    #[test]
    fn only_the_wide_table_changes() {
        let wide = table(&[&["1", "2", "3", "4", "5"]]);
        let html = format!("<p>a</p>{}{wide}<p>b</p>", table(&[&["x", "y"]]));
        let want = format!(
            "<p>a</p>{}{}<p>b</p>",
            table(&[&["x", "y"]]),
            wide.replacen("table\"", "table wide\"", 1)
        );
        assert_eq!(wide_tables(&html), want);
        let cut = "<div class=\"table\"><table><tr><td>unfinished";
        assert_eq!(wide_tables(cut), cut);
    }

    fn block(code: &str) -> String {
        format!("<div class=\"code\" data-lang=\"rust\"><pre><code>{code}\n</code></pre></div>\n")
    }

    #[test]
    fn a_line_over_72_columns_makes_its_block_wide() {
        let ok = block(&"x".repeat(72));
        assert_eq!(wide_code(&ok), ok);
        assert!(
            wide_code(&block(&"x".repeat(73))).starts_with("<div class=\"code wide\" data-lang")
        );
        // Tags and escapes count as what they show: 72 columns of `<` are not 288.
        let spans = block(&format!("<span class=\"ln\">{}</span>", "&lt;".repeat(72)));
        assert_eq!(wide_code(&spans), spans);
    }

    #[test]
    fn east_asian_letters_count_two_columns() {
        assert_eq!(
            wide_code(&block(&"\u{3042}".repeat(36))),
            block(&"\u{3042}".repeat(36))
        );
        assert!(wide_code(&block(&"\u{3042}".repeat(37))).contains("code wide"));
        let mixed = block(&format!("{}{}", "a".repeat(40), "\u{4e2d}".repeat(17)));
        assert!(wide_code(&mixed).contains("code wide"));
    }

    #[test]
    fn only_the_long_block_changes_and_text_is_kept() {
        let long = block(&"y".repeat(80));
        let html = format!("<p>a</p>{}{long}<p>b</p>", block("short"));
        let want = format!(
            "<p>a</p>{}{}<p>b</p>",
            block("short"),
            long.replacen("code\"", "code wide\"", 1)
        );
        assert_eq!(wide_code(&html), want);
        let cut = "<div class=\"code\"><pre><code>unfinished";
        assert_eq!(wide_code(cut), cut);
    }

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
