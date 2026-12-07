//! Keeps punctuation on the line of the inline formula it touches: browsers may break between
//! `<math>` and a neighbouring character, so a line could start with a comma. A word joiner does
//! not stop that, so the pair is wrapped in `span.nowrap`, which the theme styles.

const MATH: &str = "<math display=\"inline\">";
const END: &str = "</math>";

/// Characters that must not end a line before a formula.
const OPENERS: &str =
    "([{\u{ff08}\u{ff3b}\u{ff5b}\u{300c}\u{300e}\u{3010}\u{3008}\u{300a}\u{3014}\u{201c}\u{2018}";
/// Characters that must not start a line after one.
const CLOSERS: &str = ",.;:!?%)]}\u{2026}\u{3002}\u{3001}\u{ff0c}\u{ff0e}\u{ff1a}\u{ff1b}\u{ff01}\u{ff1f}\u{ff05}\u{ff09}\u{ff3d}\u{ff5d}\u{300d}\u{300f}\u{3011}\u{3009}\u{300b}\u{3015}\u{201d}\u{2019}";

/// `html` is the renderer's own output: text and attributes are escaped, so `<math` and
/// `</math>` only ever come from a formula, and formulas never nest.
pub(crate) fn punctuation(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find(MATH) {
        let Some(len) = rest[start..].find(END) else {
            break;
        };
        let end = start + len + END.len();
        let head = rest[..start].trim_end_matches(|c| OPENERS.contains(c));
        let after = &rest[end..];
        let tail = after.len() - after.trim_start_matches(|c| CLOSERS.contains(c)).len();
        let wrap = head.len() < start || tail > 0;
        out.push_str(head);
        if wrap {
            out.push_str("<span class=\"nowrap\">");
        }
        out.push_str(&rest[head.len()..end + tail]);
        if wrap {
            out.push_str("</span>");
        }
        rest = &rest[end + tail..];
    }
    out.push_str(rest);
    out
}
