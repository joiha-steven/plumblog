//! The plumblog mark: the default icon of a reader site (the owner's `site_icon` wins) and the
//! admin's own. The two differ only in the plate colour, which tells the tabs and installed apps
//! apart. The PNGs in `web/icons/` are drawn from these paths and colours by `scripts/icon-render.mjs`
//! (the Worker has no rasterizer) and ship as static assets, outside the wasm and its size budget;
//! `scripts/check` fails when they differ.

/// The mark (decision 2026-12-07-default-icons-logo): the fruit, one even-odd path with its slit
/// and page curl, and the leaf, traced from the owner's artwork. The admin draws the same paths and
/// colours (web/admin/css/tokens.css `--mark-fruit`, `--mark-leaf`, `--brand-*`); a test below keeps
/// them equal.
pub const FRUIT: &str = "M48.4 62.6c1.2-3 10.2-14.2 4.9-26.6-2.2-5.2-6.8-8.9-12.1-10.4-30.9-9-50.6 47.2-12.6 67 33.3 17.3 65.7-22.1 50-53.4-3.2-6.4-8-11.9-14.4-15.2-1.7-.9-10.1-4.3-11.2-1.8-.5 1.1 15.8 15.5 2 34.2-1.2 1.7-4.4 5.2-6.6 6.2zm30.8 4.7c-5.7 1.1-12.7 1.7-17.8 2.3-4.8.6-6.8 3.4-7.2 7l-1.6 16.2c8.9-4 21.6-16.4 26.6-25.5z";
pub const LEAF: &str = "M10.9 7.2c2.4 6.4 8.6 14.7 17.6 15 4.5.2 8-.6 12.1 0 3 .4 5.9 1.6 8.7 2.8-.1-2.5-.6-4.4-1.1-5.8-4.5-12.5-17.7-16.6-29.9-14.2-2.8.6-5.3 1.3-7.4 2.2z";
/// The owner's colours, sampled from the artwork.
pub const BRAND_PLUM: &str = "#742d5e";
pub const BRAND_LEAF: &str = "#608b5d";
/// The admin's plate.
pub const BRAND_PLATE: &str = "#e6cedf";
/// The reader site's plate: the default theme's light background. Light in dark mode too, so the
/// plum never sinks into a dark tab strip.
pub const SITE_PLATE: &str = "#fbf9f8";

/// Where the mark sits on the 512 square: large in a tab, inside the safe zone when the platform
/// cuts the shape, and between the two on iOS, which cuts only the corners. With the corner radius,
/// `scripts/icon-render.mjs` reads them here too.
const PLACE_ANY: &str = "translate(53 28) scale(4.5)";
const PLACE_MASKABLE: &str = "translate(93 74) scale(3.6)";
#[expect(
    dead_code,
    reason = "the source of the 180 px placement for scripts/icon-render.mjs"
)]
const PLACE_TOUCH: &str = "translate(80 59) scale(3.9)";
const CORNER: &str = "96";

/// A 512x512 SVG of the mark on `plate`. `maskable` fills the whole square and keeps the mark inside
/// the safe zone (radius 204.8; the platform cuts its own shape); otherwise the plate is a rounded
/// square and the mark is larger, so it reads in a 16 px tab.
#[must_use]
pub fn plum_icon(plate: &str, maskable: bool) -> String {
    let (corner, transform) = if maskable {
        (String::new(), PLACE_MASKABLE)
    } else {
        (format!(" rx=\"{CORNER}\""), PLACE_ANY)
    };
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 512 512\">\
<rect width=\"512\" height=\"512\"{corner} fill=\"{plate}\"/>\
<g transform=\"{transform}\"><path fill=\"{BRAND_LEAF}\" d=\"{LEAF}\"/>\
<path fill=\"{BRAND_PLUM}\" fill-rule=\"evenodd\" d=\"{FRUIT}\"/></g></svg>",
        plate = escape(plate)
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
    use super::{
        BRAND_LEAF, BRAND_PLATE, BRAND_PLUM, FRUIT, LEAF, SITE_PLATE, plum_icon, take_clusters,
    };

    #[test]
    fn the_admin_draws_the_same_plum_mark() {
        let css = include_str!("../../../web/admin/css/tokens.css");
        for (name, d) in [("--mark-fruit", FRUIT), ("--mark-leaf", LEAF)] {
            assert!(
                css.contains(&format!("d='{d}'")),
                "tokens.css {name} differs"
            );
        }
        // The square the traced paths are drawn in.
        assert_eq!(css.matches("viewBox='0 3.35 94 94'").count(), 2);
        for (name, c) in [
            ("--brand-plum", BRAND_PLUM),
            ("--brand-leaf", BRAND_LEAF),
            ("--brand-plate", BRAND_PLATE),
        ] {
            assert!(
                css.contains(&format!("{name}: {c};")),
                "tokens.css {name} differs"
            );
        }
        let s = plum_icon("a\"b", false);
        assert!(s.contains("rx=") && s.contains("fill=\"a&quot;b\""), "{s}");
        let m = plum_icon(SITE_PLATE, true);
        assert!(!m.contains("rx="), "{m}");
        for s in [s, m] {
            assert!(s.starts_with("<svg") && s.ends_with("</svg>"));
            assert!(s.contains(&format!("fill=\"{BRAND_PLUM}\"")));
            assert!(s.contains(&format!("fill=\"{BRAND_LEAF}\"")));
            assert!(!s.contains("<text") && s.len() < 1024, "{}", s.len());
        }
    }

    #[test]
    fn the_default_pngs_have_their_sizes_and_stay_small() {
        macro_rules! png {
            ($name:literal) => {
                include_bytes!(concat!("../../../web/icons/", $name, ".png")).as_slice()
            };
        }
        let pngs = [
            (180_u16, png!("site-180")),
            (192, png!("site-192")),
            (512, png!("site-512")),
            (180, png!("admin-180")),
        ];
        for (size, png) in pngs {
            assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
            let wide = u32::from(size).to_be_bytes();
            assert_eq!((&png[16..20], &png[20..24]), (&wide[..], &wide[..]));
            assert!(png.len() < 12 * 1024, "{size}: {} bytes", png.len());
        }
    }

    #[test]
    fn take_never_cuts_inside_a_character() {
        let s = "abcdefghijke\u{0301}x";
        // The 12th character is `e` with its accent: kept whole.
        assert_eq!(take_clusters(s, 12), "abcdefghijke\u{0301}");
        assert_eq!(take_clusters(s, 11), "abcdefghijk");
        assert_eq!(take_clusters("ab", 5), "ab");
        assert_eq!(take_clusters("A\u{0323}bc", 1), "A\u{0323}");
        assert_eq!(
            take_clusters("\u{1F1FB}\u{1F1F3}\u{1F1FA}\u{1F1F8}", 1),
            "\u{1F1FB}\u{1F1F3}"
        );
        assert_eq!(
            take_clusters("\u{1F469}\u{200D}\u{1F680} x", 1),
            "\u{1F469}\u{200D}\u{1F680}"
        );
    }
}
