//! The default site mark, shared by the reader site's icon and the admin's: the site's first
//! letter on a disc, on a plate. The two differ only in color, which tells the installed apps
//! apart. The disc stays inside the maskable safe zone (80%).

/// A 512x512 SVG: `plate` fills the square, `disc` the circle, `ink` the letter.
pub fn svg(site: &str, plate: &str, disc: &str, ink: &str) -> String {
    let letter = first_cluster(site.trim()).to_uppercase();
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 512 512\">\
<rect width=\"512\" height=\"512\" fill=\"{}\"/>\
<circle cx=\"256\" cy=\"256\" r=\"150\" fill=\"{}\"/>\
<text x=\"256\" y=\"256\" dy=\".35em\" text-anchor=\"middle\" font-family=\"system-ui, sans-serif\" \
font-size=\"170\" font-weight=\"600\" fill=\"{}\">{}</text></svg>",
        escape(plate),
        escape(disc),
        escape(ink),
        escape(&letter)
    )
}

/// The tab and "any" variant: no plate, the disc fills the square, so it stays readable at
/// 16 px and sits cleanly on a light or a dark tab strip. The letter is scaled to the disc.
pub fn svg_tab(site: &str, disc: &str, ink: &str) -> String {
    let letter = first_cluster(site.trim()).to_uppercase();
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 512 512\">\
<circle cx=\"256\" cy=\"256\" r=\"256\" fill=\"{}\"/>\
<text x=\"256\" y=\"256\" dy=\".35em\" text-anchor=\"middle\" font-family=\"system-ui, sans-serif\" \
font-size=\"300\" font-weight=\"600\" fill=\"{}\">{}</text></svg>",
        escape(disc),
        escape(ink),
        escape(&letter)
    )
}

/// The plumblog mark (decision 2026-12-03-plum-leaf-mark) on a 32 grid, one even-odd path: the
/// plum with its slit and folded corner, and the leaf. The admin draws the same path
/// (web/admin/css/tokens.css `--mark-img`); a test below keeps the two equal.
pub const PLUM: &str = "M4.1 1.2C7 .2 10.5-.2 13 1c2.3 1.1 3.8 3.4 4.5 6.4-1.5-1.5-3.5-2.3-5.7-2.25L10.6 5.2C7.6 5.5 5.2 4 4.1 1.2ZM11 6.48C17.5 5.2 22.2 12.8 16.9 20.5 21.6 16.4 23.2 10.6 20.4 7.2 19.9 6.8 19.9 6.2 20.5 6.29A13.2 13.2 0 1 1 11 6.48ZM21.6 22.6C19.8 22.8 19.3 24.2 19.2 25.2L18.6 30.3C22.5 28.5 25.8 25.3 27.7 21.9Z";

/// A 512x512 SVG of the plumblog mark in `ink` on a `plate` square. Scaled 10.5x and centered,
/// its farthest point (the leaf tip) stays within the maskable safe zone (radius 204.8).
pub fn plum_svg(plate: &str, ink: &str) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 512 512\">\
<rect width=\"512\" height=\"512\" fill=\"{}\"/>\
<path transform=\"translate(88 88) scale(10.5)\" fill=\"{}\" fill-rule=\"evenodd\" d=\"{PLUM}\"/></svg>",
        escape(plate),
        escape(ink),
    )
}

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Whether `c` attaches to the character before it: combining marks, variation selectors,
/// emoji skin tones and the zero-width joiner. Not full Unicode segmentation (no new crate),
/// but it keeps a decomposed letter, a flag or a joined emoji whole.
fn attaches(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}'
        | '\u{20D0}'..='\u{20FF}' | '\u{FE00}'..='\u{FE0F}' | '\u{FE20}'..='\u{FE2F}'
        | '\u{1F3FB}'..='\u{1F3FF}' | '\u{200D}')
}

fn regional(c: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&c)
}

/// Byte length of the first user-perceived character of `s` (0 when empty).
fn cluster_len(s: &str) -> usize {
    let mut it = s.char_indices().peekable();
    let Some((_, first)) = it.next() else {
        return 0;
    };
    let mut end = first.len_utf8();
    if let Some(&(i, c)) = it.peek().filter(|(_, c)| regional(first) && regional(*c)) {
        end = i + c.len_utf8();
        it.next();
    }
    // After a joiner the next character belongs to the sequence too.
    let mut joined = false;
    while let Some(&(i, c)) = it.peek() {
        if !(attaches(c) || joined) {
            break;
        }
        joined = c == '\u{200D}';
        end = i + c.len_utf8();
        it.next();
    }
    end
}

/// The first user-perceived character of `s`.
pub fn first_cluster(s: &str) -> &str {
    &s[..cluster_len(s)]
}

/// The first `n` user-perceived characters of `s`, never cut inside one.
pub fn take_clusters(s: &str, n: usize) -> &str {
    let mut end = 0;
    for _ in 0..n {
        let len = cluster_len(&s[end..]);
        if len == 0 {
            break;
        }
        end += len;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::{PLUM, first_cluster, plum_svg, svg, take_clusters};

    #[test]
    fn the_admin_draws_the_same_plum_mark() {
        let css = include_str!("../../../web/admin/css/tokens.css");
        assert!(
            css.contains(&format!("d='{PLUM}'")),
            "tokens.css --mark-img differs from mark::PLUM"
        );
        let s = plum_svg("#000", "<");
        assert!(s.contains("fill=\"&lt;\""), "{s}");
        assert!(s.starts_with("<svg") && s.ends_with("</svg>"));
    }

    #[test]
    fn a_letter_keeps_its_marks_and_flags_and_joined_emoji_stay_whole() {
        assert_eq!(first_cluster("A\u{0323}bc"), "A\u{0323}");
        assert_eq!(first_cluster("a\u{0302}\u{0301}x"), "a\u{0302}\u{0301}");
        assert_eq!(
            first_cluster("\u{1F1FB}\u{1F1F3} blog"),
            "\u{1F1FB}\u{1F1F3}"
        );
        assert_eq!(
            first_cluster("\u{1F1FB}\u{1F1F3}\u{1F1FA}\u{1F1F8}"),
            "\u{1F1FB}\u{1F1F3}"
        );
        assert_eq!(
            first_cluster("\u{1F469}\u{200D}\u{1F680} x"),
            "\u{1F469}\u{200D}\u{1F680}"
        );
        assert_eq!(first_cluster(""), "");
        assert!(svg("a\u{0323}b", "#fff", "#000", "#fff").contains(">A\u{0323}</text>"));
        assert!(
            svg("\u{1F1FB}\u{1F1F3} blog", "#fff", "#000", "#fff")
                .contains(">\u{1F1FB}\u{1F1F3}</text>")
        );
    }

    #[test]
    fn take_never_cuts_before_a_mark() {
        let s = "abcdefghijke\u{0301}x";
        // The 12th character is `e` with its accent: kept whole.
        assert_eq!(take_clusters(s, 12), "abcdefghijke\u{0301}");
        assert_eq!(take_clusters(s, 11), "abcdefghijk");
        assert_eq!(take_clusters("ab", 5), "ab");
    }
}
