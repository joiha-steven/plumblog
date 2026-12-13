//! The HTML safety checker: the allowlists and the token walk that `tests/invariants.rs` runs over
//! every fixture and hostile input, and the fuzz target `fuzz/fuzz_targets/markdown.rs` runs over
//! whatever the fuzzer makes. One copy, so the two can never disagree on what "safe" means.

const HTML_ELEMENTS: &[&str] = &[
    "p",
    "em",
    "strong",
    "del",
    "mark",
    "u",
    "code",
    "a",
    "img",
    "figure",
    "figcaption",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "label",
    "input",
    "blockquote",
    "div",
    "pre",
    "br",
    "hr",
    "table",
    "thead",
    "tbody",
    "tr",
    "th",
    "td",
    "sup",
    "section",
    // Only as a code line (`span.ln`) or punctuation kept with a formula (`span.nowrap`):
    // raw HTML never reaches the output.
    "span",
];

const MATH_ELEMENTS: &[&str] = &[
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
    "id",
    "role",
    "data-kind",
    "data-lang",
    // A numbered code block's digit count, written by the renderer from a line count.
    "data-digits",
    "data-align",
    // Written by the renderer on list items and table cells, always `auto` (checked below).
    "dir",
    // Table headers (`scope="col"`).
    "scope",
    "data-provider",
    "data-id",
    "data-color",
    "data-form",
    "data-pen",
    "href",
    // Comment links only (`nofollow ugc noopener`).
    "rel",
    "title",
    "src",
    "alt",
    "loading",
    "decoding",
    "type",
    "disabled",
    "checked",
    "start",
];

const MATH_ATTRIBUTES: &[&str] = &[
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

/// Checks one rendered document; returns the first violation.
pub fn violations(html: &str) -> Result<(), String> {
    let mut rest = html;
    let mut in_math = 0usize;
    while let Some(i) = rest.find(['<', '&']) {
        let at = &rest[i..];
        if let Some(entity) = at.strip_prefix('&') {
            let ok = entity.find(';').is_some_and(|end| {
                let name = &entity[..end];
                end < 10
                    && (name.starts_with(|c: char| c.is_ascii_alphabetic())
                        && name.chars().all(|c| c.is_ascii_alphanumeric())
                        || name.strip_prefix('#').is_some_and(|n| {
                            n.chars().all(|c| c.is_ascii_digit())
                                || n.strip_prefix('x')
                                    .is_some_and(|h| h.chars().all(|c| c.is_ascii_hexdigit()))
                        }))
                    && end > 0
            });
            if !ok {
                return Err(format!("unescaped & at {:?}", &at[..at.len().min(30)]));
            }
            rest = &at[1..];
            continue;
        }
        let end = at
            .find('>')
            .ok_or_else(|| format!("unterminated < at {at:?}"))?;
        let tag = &at[1..end];
        let (closing, body) = match tag.strip_prefix('/') {
            Some(b) => (true, b),
            None => (false, tag),
        };
        let name_end = body.find(' ').unwrap_or(body.len());
        let name = &body[..name_end];
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(format!("unescaped < or bad tag {:?}", &at[..=end]));
        }
        let math = MATH_ELEMENTS.contains(&name);
        if !(HTML_ELEMENTS.contains(&name) || math) {
            return Err(format!("element not allowed: <{tag}>"));
        }
        if math && in_math == 0 && name != "math" {
            return Err(format!("MathML element outside <math>: <{tag}>"));
        }
        if !math && in_math > 0 {
            return Err(format!("HTML element inside <math>: <{tag}>"));
        }
        if name == "math" {
            if closing { in_math -= 1 } else { in_math += 1 }
        }
        check_attributes(&body[name_end..], math).map_err(|e| format!("{e} in <{tag}>"))?;
        rest = &at[end + 1..];
    }
    if in_math != 0 {
        return Err("unbalanced <math>".into());
    }
    Ok(())
}

pub fn check_attributes(attrs: &str, math: bool) -> Result<(), String> {
    // A self-closing tag (`<mspace width="1em" />`) ends in `/`, which is not an attribute.
    let mut attrs = attrs.trim_end().strip_suffix('/').unwrap_or(attrs);
    loop {
        attrs = attrs.trim_start();
        if attrs.is_empty() {
            return Ok(());
        }
        let name_end = attrs.find(['=', ' ']).unwrap_or(attrs.len());
        let name = &attrs[..name_end];
        // `style` is never allowed: it would let an author restyle the page (overlays).
        let allowed = if math { MATH_ATTRIBUTES } else { ATTRIBUTES };
        if name.starts_with("on") || !allowed.contains(&name) {
            return Err(format!("attribute not allowed: {name}"));
        }
        attrs = &attrs[name_end..];
        let Some(v) = attrs.strip_prefix("=\"") else {
            continue;
        };
        let close = v.find('"').ok_or("unterminated attribute value")?;
        let value = &v[..close];
        if value.contains(['<', '>']) {
            return Err(format!("raw < or > in {name}={value:?}"));
        }
        if name == "dir" && value != "auto" {
            return Err(format!("dir must be auto, not {value:?}"));
        }
        if matches!(name, "href" | "src") {
            // What the browser sees: entities decoded, control and space characters gone.
            let seen: String = decode_entities(value)
                .chars()
                .filter(|c| !c.is_whitespace() && !c.is_control())
                .collect::<String>()
                .to_ascii_lowercase();
            for bad in ["javascript:", "data:", "vbscript:"] {
                if seen.starts_with(bad) {
                    return Err(format!("{name} with {bad} in {value:?}"));
                }
            }
        }
        attrs = &v[close + 1..];
    }
}

/// Decodes numeric and the few named entities that matter for URL schemes.
pub fn decode_entities(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let decoded = tail.find(';').and_then(|end| {
            let body = &tail[1..end];
            let c = if let Some(hex) = body.strip_prefix("#x").or_else(|| body.strip_prefix("#X")) {
                u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
            } else if let Some(dec) = body.strip_prefix('#') {
                dec.parse().ok().and_then(char::from_u32)
            } else {
                match body {
                    "colon" => Some(':'),
                    "Tab" => Some('\t'),
                    "NewLine" => Some('\n'),
                    "amp" => Some('&'),
                    "quot" => Some('"'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    _ => None,
                }
            };
            c.map(|c| (c, end + 1))
        });
        if let Some((c, len)) = decoded {
            out.push(c);
            rest = &tail[len..];
        } else {
            out.push('&');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}
