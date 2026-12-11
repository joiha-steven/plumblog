//! Keeps author text from ever becoming markup in math output.
//!
//! pulldown-latex copies the author's text into `MathML` without escaping
//! (`\operatorname{<img onerror=...>}` emits a live `<img>`). Two walls:
//! 1. `neutralize` rewrites `<` and `>` to `\lt` / `\gt` before parsing (outside text mode,
//!    where pulldown-latex escapes them itself), so every tag in its output is its own.
//! 2. `sanitize` re-serialises that output through `MathML` Core elements and attributes,
//!    escapes every text character, drops `style` (no restyling the page, strict CSP) and
//!    accepts only numeric `em` widths. Anything else makes the caller show the TeX source.

const ELEMENTS: &[&str] = &[
    "math",
    "mi",
    "mn",
    "mo",
    "ms",
    "mtext",
    "mspace",
    "mrow",
    "mfrac",
    "msqrt",
    "mroot",
    "mstyle",
    "merror",
    "mpadded",
    "mphantom",
    "msub",
    "msup",
    "msubsup",
    "munder",
    "mover",
    "munderover",
    "mmultiscripts",
    "mprescripts",
    "none",
    "mtable",
    "mtr",
    "mtd",
    "semantics",
    "annotation",
    "menclose",
];

const ATTRIBUTES: &[&str] = &[
    "class",
    "display",
    "displaystyle",
    "scriptlevel",
    "mathvariant",
    "stretchy",
    "symmetric",
    "largeop",
    "movablelimits",
    "linethickness",
    "maxsize",
    "minsize",
    "width",
    "height",
    "depth",
    "lspace",
    "rspace",
    "accent",
    "accentunder",
    "form",
    "fence",
    "separator",
    "columnalign",
    "rowspacing",
    "columnspacing",
    "voffset",
    "encoding",
    "notation",
];

/// Commands whose argument pulldown-latex treats as text and escapes itself.
const TEXT_COMMANDS: &[&str] = &[
    "text",
    "textrm",
    "textit",
    "textbf",
    "texttt",
    "textsf",
    "textnormal",
    "mbox",
];

/// Commands whose argument pulldown-latex copies into the output as raw text, without
/// interpreting commands (so `\lt` would show as the letters "\lt").
const RAW_TEXT_COMMANDS: &[&str] = &["operatorname", "mathop"];

/// TeX with `<` and `>` turned into `\lt` / `\gt` outside text-mode arguments, and into
/// the `&lt;` / `&gt;` entities inside raw-text arguments. Either way no tag can form.
pub fn neutralize(tex: &str) -> String {
    let mut out = String::with_capacity(tex.len() + 8);
    let mut chars = tex.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '<' => out.push_str("\\lt "),
            '>' => out.push_str("\\gt "),
            '\\' => {
                out.push(c);
                let name_start = i + 1;
                let mut name_end = name_start;
                while let Some(&(j, n)) = chars.peek() {
                    if !n.is_ascii_alphabetic() {
                        break;
                    }
                    out.push(n);
                    name_end = j + 1;
                    chars.next();
                }
                if name_end == name_start {
                    // `\<`, `\{`...: a one-character control symbol, copied as is unless it
                    // is `<`/`>`, which the next iteration rewrites.
                    continue;
                }
                let name = &tex[name_start..name_end];
                let raw = RAW_TEXT_COMMANDS.contains(&name);
                if raw {
                    raw_argument(&mut chars, &mut out);
                } else if TEXT_COMMANDS.contains(&name) {
                    skip_space(&mut chars);
                    if chars.peek().is_some_and(|&(_, n)| n == '{') {
                        copy_group(&mut chars, &mut out, raw);
                    }
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// TeX skips all whitespace between a command and its argument, so a tab or newline is
/// never taken as the argument or left between the command and its group.
fn skip_space(chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>) {
    while chars.peek().is_some_and(|&(_, n)| n.is_ascii_whitespace()) {
        chars.next();
    }
}

/// The argument of a raw-text command, always written as a braced group. pulldown-latex
/// handles only `\\operatorname{...}`: the star form and a brace-less argument make it
/// copy the rest of the formula as raw text and parse it again. So the `*` (limits placement,
/// which it does not support) is dropped, and a single-token argument (`\\operatorname a`,
/// as in TeX) gets braces.
/// Whitespace is skipped before the `*` and before the argument, as TeX does, so a tab or
/// newline is never taken as the argument.
fn raw_argument(chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>, out: &mut String) {
    skip_space(chars);
    if chars.peek().is_some_and(|&(_, n)| n == '*') {
        chars.next();
    }
    skip_space(chars);
    match chars.peek().map(|&(_, n)| n) {
        Some('{') => copy_group(chars, out, true),
        Some('\\') => {
            // A command as the whole argument: pulldown-latex rejects it either way, and the
            // caller then shows the source; copy it so that message names the real input.
            out.push(' ');
        }
        Some(c) => {
            chars.next();
            out.push('{');
            match c {
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                _ => out.push(c),
            }
            out.push('}');
        }
        None => {}
    }
}

/// Copies a balanced `{...}` group (escaped braces do not count). With `raw`, `<` and `>`
/// become entities: pulldown-latex copies raw-text arguments as they are, and the sanitizer
/// keeps entities as text.
fn copy_group(
    chars: &mut std::iter::Peekable<std::str::CharIndices<'_>>,
    out: &mut String,
    raw: bool,
) {
    let mut depth = 0usize;
    while let Some((_, c)) = chars.next() {
        match c {
            '<' if raw => out.push_str("&lt;"),
            '>' if raw => out.push_str("&gt;"),
            _ => out.push(c),
        }
        match c {
            '\\' => {
                if let Some((_, n)) = chars.next() {
                    out.push(n);
                }
            }
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return;
                }
            }
            _ => {}
        }
    }
}

/// Safe copy of `raw`, or `None` if it holds anything outside the allowlist.
pub fn sanitize(raw: &str) -> Option<String> {
    // pulldown-latex writes `\ ` as an escaped entity (`&amp;nbsp;`), which would show the
    // letters "&nbsp;"; a real no-break space is what TeX means.
    let raw = raw.replace("<mtext>&amp;nbsp;</mtext>", "<mtext>\u{a0}</mtext>");
    let mut out = String::with_capacity(raw.len() + raw.len() / 8);
    let mut stack: Vec<&str> = Vec::new();
    let mut rest = raw.as_str();
    while let Some(c) = rest.chars().next() {
        if c == '<'
            && let Some((tag, len)) = parse_tag(rest)
        {
            check(&tag, &mut stack)?;
            write_tag(&mut out, &tag);
            rest = &rest[len..];
            continue;
        }
        if stack.is_empty() {
            // Text outside <math> means the structure was not what pulldown-latex writes.
            return None;
        }
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '&' if is_entity(rest) => out.push('&'),
            '&' => out.push_str("&amp;"),
            _ => out.push(c),
        }
        rest = &rest[c.len_utf8()..];
    }
    stack.is_empty().then_some(out)
}

struct Tag<'a> {
    name: &'a str,
    closing: bool,
    self_closing: bool,
    attrs: Vec<(&'a str, &'a str)>,
}

/// Parses `<name a="v" ...>`, `</name>`, `<name .../>` or `<name ... />` at the start of
/// `s`; `None` when it is not a well-formed tag (then the `<` is text).
fn parse_tag(s: &str) -> Option<(Tag<'_>, usize)> {
    let bytes = s.as_bytes();
    let mut pos = 1;
    let closing = bytes.get(pos) == Some(&b'/');
    if closing {
        pos += 1;
    }
    let start = pos;
    while bytes.get(pos).is_some_and(u8::is_ascii_lowercase) {
        pos += 1;
    }
    let name = &s[start..pos];
    if name.is_empty() {
        return None;
    }
    let mut tag = Tag {
        name,
        closing,
        self_closing: false,
        attrs: Vec::new(),
    };
    loop {
        let spaced = bytes.get(pos) == Some(&b' ');
        while bytes.get(pos) == Some(&b' ') {
            pos += 1;
        }
        match bytes.get(pos)? {
            b'>' => return Some((tag, pos + 1)),
            b'/' if bytes.get(pos + 1) == Some(&b'>') && !closing => {
                tag.self_closing = true;
                return Some((tag, pos + 2));
            }
            c if c.is_ascii_lowercase() && spaced && !closing => {
                let attr_start = pos;
                while bytes
                    .get(pos)
                    .is_some_and(|c| c.is_ascii_lowercase() || *c == b'-')
                {
                    pos += 1;
                }
                let attr = &s[attr_start..pos];
                if bytes.get(pos) != Some(&b'=') || bytes.get(pos + 1) != Some(&b'"') {
                    return None;
                }
                pos += 2;
                let value_start = pos;
                while bytes
                    .get(pos)
                    .is_some_and(|c| !matches!(c, b'"' | b'<' | b'>'))
                {
                    pos += 1;
                }
                if bytes.get(pos) != Some(&b'"') {
                    return None;
                }
                tag.attrs.push((attr, &s[value_start..pos]));
                pos += 1;
            }
            _ => return None,
        }
    }
}

fn check<'a>(tag: &Tag<'a>, stack: &mut Vec<&'a str>) -> Option<()> {
    if !ELEMENTS.contains(&tag.name) {
        return None;
    }
    // `<math>` opens only at the top level and nothing else does.
    if !tag.closing && (tag.name == "math") != stack.is_empty() {
        return None;
    }
    for (name, value) in &tag.attrs {
        // `style` is dropped on output, never trusted (see module docs).
        if *name != "style" && (!ATTRIBUTES.contains(name) || !safe_value(name, value)) {
            return None;
        }
    }
    if tag.closing {
        (stack.pop()? == tag.name).then_some(())
    } else {
        if !tag.self_closing {
            stack.push(tag.name);
        }
        Some(())
    }
}

/// Writes the tag from its parsed parts, so only checked names and values reach the page.
fn write_tag(out: &mut String, tag: &Tag<'_>) {
    out.push('<');
    if tag.closing {
        out.push('/');
    }
    out.push_str(tag.name);
    for (name, value) in tag.attrs.iter().filter(|(n, _)| *n != "style") {
        out.push(' ');
        out.push_str(name);
        out.push_str("=\"");
        out.push_str(value);
        out.push('"');
    }
    out.push_str(if tag.self_closing { " />" } else { ">" });
}

/// Values pulldown-latex writes are numbers, keywords and `em` lengths. `width` must be a
/// plain number of `em`, so no space can cover the page.
fn safe_value(name: &str, value: &str) -> bool {
    if name == "width" {
        let digits = value.strip_suffix("em").unwrap_or("x");
        let digits = digits.strip_prefix('-').unwrap_or(digits);
        return !digits.is_empty()
            && digits.bytes().all(|c| c.is_ascii_digit() || c == b'.')
            && digits.parse::<f32>().is_ok_and(|w| w <= 4.0);
    }
    value
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b" .-%".contains(&c))
}

/// Elements whose children form one row, so merging two of them changes no structure.
/// Every other element (`msub`, `mfrac`...) counts its children; those are left alone.
const ROWS: &[&str] = &[
    "math", "mrow", "mstyle", "msqrt", "mtd", "mpadded", "mphantom", "menclose", "merror",
];

const MI_NORMAL: &str = "<mi mathvariant=\"normal\">";

/// How pulldown-latex writes TeX's `{,}`.
const BRACED_COMMA: &str = "<mrow><mo>,</mo></mrow>";

/// Fewer elements, same rendering (issue #160). pulldown-latex writes one
/// `<mi mathvariant="normal">` per upright letter (`\mathrm{PbCO_3}`: four `mi` and an
/// `msub`) and wraps a `\mathrm{...}` formula in an `<mrow>` that `<math>` already is.
/// - A run of two or more such ASCII letters becomes one `<mi>`: an `mi` of more than
///   one character is upright by default in `MathML` Core, as pulldown-latex's own
///   `<mi>sin</mi>` relies on. Digits (`mn`), other variants and single letters stay.
/// - An `<mrow>` without attributes that is the only child of `<math>` is dropped.
/// - `{,}` (TeX's spacing-free comma, the decimal comma in `0{,}5`) arrives as
///   `<mrow><mo>,</mo></mrow>`, which browsers space like a separator ("0, 5"). Between two
///   `<mn>` it joins them into one number, as `1,5` without braces already is; elsewhere it
///   becomes an `<mo>` with no spacing.
///
/// Takes `sanitize` output: every `<` there starts a tag, since text is escaped.
pub fn compact(safe: &str) -> String {
    let mut out = String::with_capacity(safe.len());
    let mut parents: Vec<&str> = Vec::new();
    let mut rest = safe;
    while !rest.is_empty() {
        if parents.last().is_some_and(|p| ROWS.contains(p))
            && let Some((letters, len)) = upright_run(rest)
        {
            out.push_str("<mi>");
            out.push_str(&letters);
            out.push_str("</mi>");
            rest = &rest[len..];
            continue;
        }
        if parents.last().is_some_and(|p| ROWS.contains(p))
            && let Some(after) = rest.strip_prefix(BRACED_COMMA)
        {
            // Only plain `<mn>` on both sides: a number with its own `mathvariant` (bold...)
            // must not lend it to, or take it from, the other half.
            let plain_before = out.ends_with("</mn>")
                && out
                    .rfind("<mn")
                    .is_some_and(|i| out[i..].starts_with("<mn>"));
            if plain_before && let Some(next) = after.strip_prefix("<mn>") {
                // Reopen the number before: its `</mn>` already left `parents`.
                out.truncate(out.len() - "</mn>".len());
                out.push(',');
                parents.push("mn");
                rest = next;
            } else {
                out.push_str("<mo lspace=\"0\" rspace=\"0\">,</mo>");
                rest = after;
            }
            continue;
        }
        if !rest.starts_with('<') {
            let text = rest.find('<').unwrap_or(rest.len());
            out.push_str(&rest[..text]);
            rest = &rest[text..];
            continue;
        }
        // `sanitize` never leaves an unclosed tag; if one comes anyway, change nothing
        // rather than loop on it.
        let Some(end) = rest.find('>') else {
            return safe.to_owned();
        };
        let tag = &rest[..=end];
        if tag.starts_with("</") {
            parents.pop();
        } else if !tag.ends_with("/>") {
            let name_end = tag[1..].find([' ', '>']).map_or(tag.len() - 1, |i| i + 1);
            parents.push(&rest[1..name_end]);
        }
        out.push_str(tag);
        rest = &rest[end + 1..];
    }
    drop_sole_mrow(out)
}

/// The letters of two or more `<mi mathvariant="normal">X</mi>` in a row at the start of
/// `s`, each X one ASCII letter, and the length they take.
fn upright_run(s: &str) -> Option<(String, usize)> {
    let mut letters = String::new();
    let mut count = 0;
    let mut pos = 0;
    while let Some(body) = s[pos..].strip_prefix(MI_NORMAL) {
        let mut chars = body.chars();
        let (Some(c), true) = (chars.next(), chars.as_str().starts_with("</mi>")) else {
            break;
        };
        // ASCII letters only: `\Gamma\Delta` is a product of two variables more often
        // than a name, and a screen reader should meet them one by one (see the decision).
        if !c.is_ascii_alphabetic() {
            break;
        }
        letters.push(c);
        count += 1;
        pos += MI_NORMAL.len() + c.len_utf8() + "</mi>".len();
    }
    (count >= 2).then_some((letters, pos))
}

/// `<math ...><mrow>X</mrow></math>` as `<math ...>X</math>`, when that `<mrow>` closes
/// right before `</math>` (it is the only child) and has no attributes.
fn drop_sole_mrow(math: String) -> String {
    let Some(open_end) = math.find('>') else {
        return math;
    };
    let inner = &math[open_end + 1..];
    let Some(body) = inner
        .strip_prefix("<mrow>")
        .and_then(|b| b.strip_suffix("</mrow></math>"))
    else {
        return math;
    };
    // The `</mrow>` at the end must close the first `<mrow>`, not a later one
    // (`<mrow>a</mrow><mrow>b</mrow>`): the body itself must be balanced.
    let mut depth = 0i32;
    let mut rest = body;
    while let Some(i) = rest.find('<') {
        rest = &rest[i..];
        let end = rest.find('>').unwrap_or(rest.len() - 1);
        let tag = &rest[..=end];
        if tag.starts_with("</mrow") {
            depth -= 1;
            if depth < 0 {
                return math;
            }
        } else if (tag.starts_with("<mrow>") || tag.starts_with("<mrow ")) && !tag.ends_with("/>") {
            depth += 1;
        }
        rest = &rest[end + 1..];
    }
    if depth != 0 {
        return math;
    }
    format!("{}{body}</math>", &math[..=open_end])
}

fn is_entity(s: &str) -> bool {
    let Some(end) = s.get(..12).unwrap_or(s).find(';') else {
        return false;
    };
    let body = &s[1..end];
    !body.is_empty()
        // A named reference starts with a letter (`&frac12;`); `&106;` is plain text.
        && (body.starts_with(|c: char| c.is_ascii_alphabetic())
            && body.bytes().all(|c| c.is_ascii_alphanumeric())
            || body.strip_prefix('#').is_some_and(|n| {
                !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())
                    || n.strip_prefix('x')
                        .is_some_and(|h| !h.is_empty() && h.bytes().all(|c| c.is_ascii_hexdigit()))
            }))
}

/// The sanitised `MathML` of `tex`, or why there is none.
pub(crate) fn convert(tex: &str, display: bool) -> Result<String, String> {
    use pulldown_latex::{Parser, RenderConfig, Storage, config::DisplayMode, push_mathml};
    let storage = Storage::new();
    // Parse once to find errors: pulldown-latex would print a multi-line diagnostic into the
    // page. Its output is untrusted even without errors.
    let safe_tex = neutralize(tex);
    if let Some(err) = Parser::new(&safe_tex, &storage).find_map(Result::err) {
        return Err(err
            .to_string()
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned());
    }
    let storage = Storage::new();
    let config = RenderConfig {
        display_mode: if display {
            DisplayMode::Block
        } else {
            DisplayMode::Inline
        },
        ..RenderConfig::default()
    };
    let mut raw = String::new();
    push_mathml(&mut raw, Parser::new(&safe_tex, &storage), config).map_err(|e| e.to_string())?;
    sanitize(&raw).ok_or_else(|| "markup outside the MathML allowlist".to_owned())
}

#[cfg(test)]
mod tests {
    use super::{compact, neutralize, sanitize};

    const N: &str = "<mi mathvariant=\"normal\">";

    #[test]
    fn upright_letter_runs_merge_in_rows_only() {
        let mi = |c: &str| format!("{N}{c}</mi>");
        // A run in a row merges; digits and the script's base do not join it.
        let src = format!(
            "<math><mn>2</mn>{}{}{}<msub>{}<mn>3</mn></msub></math>",
            mi("P"),
            mi("b"),
            mi("C"),
            mi("O")
        );
        assert_eq!(
            compact(&src),
            format!(
                "<math><mn>2</mn><mi>PbC</mi><msub>{}<mn>3</mn></msub></math>",
                mi("O")
            )
        );
        // Children of `msub`, `mfrac`... are counted: two letters there are two children.
        let src = format!("<math><msub>{}{}</msub></math>", mi("a"), mi("b"));
        assert_eq!(compact(&src), src);
        // One letter alone keeps its variant; italic and bold letters never merge.
        let src = format!(
            "<math><mi>x</mi>{}<mi>y</mi><mi>\u{1d400}</mi><mi>\u{1d401}</mi></math>",
            mi("d")
        );
        assert_eq!(compact(&src), src);
        // Non-letters (an escaped `<`, an operator in `mi`) end a run.
        let src = format!("<math>{}{N}&lt;</mi>{}</math>", mi("a"), mi("b"));
        assert_eq!(compact(&src), src);
        // Greek letters stay one `mi` each: `\Gamma\Delta` (two variables) and `\Delta H`.
        let src = format!("<math>{}{}{}</math>", mi("\u{393}"), mi("\u{394}"), mi("H"));
        assert_eq!(compact(&src), src);
        let src = format!("<math><mrow>{}{}</mrow><mi>x</mi></math>", mi("O"), mi("H"));
        assert_eq!(
            compact(&src),
            "<math><mrow><mi>OH</mi></mrow><mi>x</mi></math>"
        );
    }

    /// A `<` without a `>` used to loop forever; it must return the input unchanged.
    #[test]
    fn braced_comma_has_no_operator_spacing() {
        // Between digits it joins one number, like `1,5` already is.
        assert_eq!(
            compact("<math><mn>0</mn><mrow><mo>,</mo></mrow><mn>5</mn><mi>%</mi></math>"),
            "<math><mn>0,5</mn><mi>%</mi></math>"
        );
        assert_eq!(
            compact(
                "<math><mn>1</mn><mrow><mo>,</mo></mrow><mn>2</mn><mrow><mo>,</mo></mrow><mn>3</mn></math>"
            ),
            "<math><mn>1,2,3</mn></math>"
        );
        // Elsewhere it stays an operator, without the separator's space.
        assert_eq!(
            compact("<math><mi>a</mi><mrow><mo>,</mo></mrow><mi>b</mi></math>"),
            "<math><mi>a</mi><mo lspace=\"0\" rspace=\"0\">,</mo><mi>b</mi></math>"
        );
        // A number with its own variant is never merged with a plain one.
        assert_eq!(
            compact(
                "<math><mn mathvariant=\"bold\">1</mn><mrow><mo>,</mo></mrow><mn>5</mn></math>"
            ),
            "<math><mn mathvariant=\"bold\">1</mn><mo lspace=\"0\" rspace=\"0\">,</mo><mn>5</mn></math>"
        );
        assert_eq!(
            compact(
                "<math><mn>1</mn><mrow><mo>,</mo></mrow><mn mathvariant=\"bold\">5</mn></math>"
            ),
            "<math><mn>1</mn><mo lspace=\"0\" rspace=\"0\">,</mo><mn mathvariant=\"bold\">5</mn></math>"
        );
        // A plain comma keeps its spacing; scripts count children, so they are left alone.
        let plain = "<math><mi>x</mi><mo>,</mo><mi>y</mi></math>";
        assert_eq!(compact(plain), plain);
        let script = "<math><msub><mn>0</mn><mrow><mo>,</mo></mrow></msub></math>";
        assert_eq!(compact(script), script);
    }

    #[test]
    fn an_unclosed_tag_is_left_as_is() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(compact("<math><mi"));
        });
        let got = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("compact returned within 5 s");
        assert_eq!(got, "<math><mi");
    }

    /// Elements that count their children (`mfrac`, `mroot`, `munderover`): two upright
    /// letters there are two arguments and must stay two.
    #[test]
    fn no_merge_in_elements_that_count_children() {
        let two = format!("{N}a</mi>{N}b</mi>");
        for parent in ["mfrac", "mroot"] {
            let src = format!("<math><{parent}>{two}</{parent}></math>");
            assert_eq!(compact(&src), src);
        }
        let src = format!("<math><munderover><mo>x</mo>{two}</munderover></math>");
        assert_eq!(compact(&src), src);
    }

    #[test]
    fn only_a_sole_plain_mrow_under_math_goes() {
        assert_eq!(
            compact("<math display=\"inline\"><mrow><mi>x</mi><mo>+</mo></mrow></math>"),
            "<math display=\"inline\"><mi>x</mi><mo>+</mo></math>"
        );
        assert_eq!(
            compact("<math><mrow><mrow><mi>a</mi></mrow><mi>b</mi></mrow></math>"),
            "<math><mrow><mi>a</mi></mrow><mi>b</mi></math>"
        );
        for kept in [
            "<math><mrow><mi>a</mi></mrow><mrow><mi>b</mi></mrow></math>",
            "<math><mrow class=\"x\"><mi>a</mi></mrow></math>",
            "<math><mi>a</mi><mrow><mi>b</mi></mrow></math>",
            "<math><msqrt><mrow><mi>a</mi></mrow></msqrt></math>",
        ] {
            assert_eq!(compact(kept), kept);
        }
    }

    #[test]
    fn author_angle_brackets_never_reach_the_parser_outside_text() {
        assert_eq!(neutralize("a<b>c"), "a\\lt b\\gt c");
        assert_eq!(neutralize("\\text{a<b}<c"), "\\text{a<b}\\lt c");
        assert_eq!(neutralize("\\text {x{<}y}>"), "\\text{x{<}y}\\gt ");
        assert_eq!(
            neutralize("\\operatorname{<mtext style=x>}"),
            "\\operatorname{&lt;mtext style=x&gt;}"
        );
        assert_eq!(neutralize("\\mathop {a>b}<c"), "\\mathop{a&gt;b}\\lt c");
        assert_eq!(neutralize("\\operatorname*{a<b}"), "\\operatorname{a&lt;b}");
        assert_eq!(neutralize("\\operatorname a<b"), "\\operatorname{a}\\lt b");
        assert_eq!(neutralize("\\operatorname*  <b"), "\\operatorname{&lt;}b");
        // Brace-less `<` and `>` arguments.
        assert_eq!(neutralize("\\mathop>x"), "\\mathop{&gt;}x");
        assert_eq!(neutralize("\\mathop<x"), "\\mathop{&lt;}x");
    }

    /// Text-mode arguments skip every kind of whitespace too (#44): a tab or newline before
    /// the group must not leave its `<` outside text mode, where it would show as `\lt`.
    #[test]
    fn text_argument_skips_tex_whitespace() {
        assert_eq!(neutralize("\\text\t{<img src=x>}"), "\\text{<img src=x>}");
        assert_eq!(neutralize("\\text\n{a<b}<c"), "\\text{a<b}\\lt c");
        assert_eq!(neutralize("\\text \r\n {a<b}"), "\\text{a<b}");
    }

    /// TeX skips every kind of whitespace before `*` and before the argument (#38).
    #[test]
    fn raw_argument_skips_tex_whitespace() {
        assert_eq!(neutralize("\\operatorname *{lim}"), "\\operatorname{lim}");
        assert_eq!(
            neutralize("\\operatorname\t*\n{a<b}"),
            "\\operatorname{a&lt;b}"
        );
        assert_eq!(neutralize("\\mathop\t<x"), "\\mathop{&lt;}x");
        assert_eq!(neutralize("\\operatorname\nx"), "\\operatorname{x}");
        assert_eq!(neutralize("\\operatorname\r\n {x}"), "\\operatorname{x}");
    }

    #[test]
    fn output_is_rebuilt_from_checked_parts() {
        assert_eq!(
            sanitize("<math><mo><</mo><mi>a</mi></math>").as_deref(),
            Some("<math><mo>&lt;</mo><mi>a</mi></math>")
        );
        // pulldown-latex's own spacing, with and without the space before `/>`.
        assert_eq!(
            sanitize("<math><mspace width=\"0.16666667em\" /><mspace width=\"1em\"/></math>")
                .as_deref(),
            Some("<math><mspace width=\"0.16666667em\" /><mspace width=\"1em\" /></math>")
        );
        // `style` is dropped, not copied; `\!` keeps its negative width.
        assert_eq!(
            sanitize("<math><mspace width=\"-0.16666667em\" style=\"margin-left: -0.16666667em\" /><mrow style=\"color: rgb(255 0 0)\"><mi>x</mi></mrow></math>")
                .as_deref(),
            Some("<math><mspace width=\"-0.16666667em\" /><mrow><mi>x</mi></mrow></math>")
        );
        assert_eq!(
            sanitize("<math><mtext>&amp;nbsp;</mtext></math>").as_deref(),
            Some("<math><mtext>\u{a0}</mtext></math>")
        );
        // `&106;` is not an entity (a name starts with a letter): it is escaped, not passed raw.
        assert_eq!(
            sanitize("<math><mi>&106;x</mi></math>").as_deref(),
            Some("<math><mi>&amp;106;x</mi></math>")
        );
        assert_eq!(
            sanitize("<math><mi>&frac12;&#106;</mi></math>").as_deref(),
            Some("<math><mi>&frac12;&#106;</mi></math>")
        );
        assert_eq!(sanitize("<math><mi><img src=\"x\"></mi></math>"), None);
        assert_eq!(sanitize("<math><mi>x</mi></math><img src=\"x\">"), None);
        assert_eq!(sanitize("<math><mi>x</math>"), None);
        assert_eq!(sanitize("<math><mi onclick=\"x\">x</mi></math>"), None);
        assert_eq!(sanitize("<math><mspace width=\"999em\" /></math>"), None);
        assert_eq!(sanitize("<math><mspace width=\"100%\" /></math>"), None);
    }
}
