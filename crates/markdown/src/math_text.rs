//! A formula as the plain text of an excerpt (cards, descriptions, feeds). Only what reads the
//! same on one line is written out: letters, numbers, operators, words, squares and cubes. For a
//! fraction, root, index or table the flat text would say something else, so there is none.

/// `E = mc` and a superscript two, from the sanitised `MathML`; `None` when it does not fit a line.
pub(crate) fn plain(mathml: &str) -> Option<String> {
    let mathml = mathml
        .replace("<mn>2</mn></msup>", "<mn>\u{b2}</mn></mrow>")
        .replace("<mn>3</mn></msup>", "<mn>\u{b3}</mn></mrow>");
    // Any other exponent keeps its closing tag.
    if mathml.contains("</msup>") {
        return None;
    }
    let mut out = String::new();
    let mut element = "";
    let mut rest = mathml.as_str();
    while let Some(open) = rest.find('<') {
        push(&mut out, element, &decode(&rest[..open])?);
        let close = open + rest[open..].find('>')?;
        let tag = &rest[open + 1..close];
        let name = tag.split([' ', '/']).find(|p| !p.is_empty())?;
        if !matches!(
            name,
            "math" | "mrow" | "msup" | "mi" | "mn" | "mo" | "mtext" | "mspace"
        ) {
            return None;
        }
        if name == "mspace" && !out.ends_with(' ') {
            out.push(' ');
        }
        element = if tag.starts_with('/') { "" } else { name };
        rest = &rest[close + 1..];
    }
    let out = out.trim();
    (!out.is_empty()).then(|| out.to_owned())
}

/// One token's text. An operator between two operands is spaced as a writer types it.
fn push(out: &mut String, element: &str, text: &str) {
    // The invisible operators (function application and friends) have no text.
    let text = text.trim_matches(|c| ('\u{2061}'..='\u{2064}').contains(&c));
    let binary = element == "mo"
        && "=+<>\u{2212}\u{d7}\u{f7}\u{b1}\u{22c5}\u{2264}\u{2265}\u{2260}\u{2248}".contains(text)
        && !text.is_empty()
        && !out.is_empty()
        && !out.ends_with(['(', '[', ' ']);
    if binary {
        out.push(' ');
        out.push_str(text);
        out.push(' ');
    } else {
        out.push_str(text);
    }
}

/// The text of a node as the sanitiser wrote it: its own escapes, and any entity it let through.
/// A named one this does not know has no text here, so the formula becomes an ellipsis.
fn decode(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let end = at + rest[at..].find(';')?;
        let name = &rest[at + 1..end];
        out.push(match name {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            "nbsp" => ' ',
            _ => {
                let number = name.strip_prefix('#')?;
                let code = number.strip_prefix('x').map_or_else(
                    || number.parse().ok(),
                    |hex| u32::from_str_radix(hex, 16).ok(),
                )?;
                char::from_u32(code)?
            }
        });
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}
