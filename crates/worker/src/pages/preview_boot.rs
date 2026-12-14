//! The editor's side of the preview frame's message channel (docs/decisions/2026-12-09-exact-preview.md).
//!
//! The frame is an opaque-origin sandbox that runs the theme's scripts, so the editor cannot read
//! its document. A small block first in `<head>` posts `ready`, `scroll` and `script-error` to the
//! editor and takes `init`, `scheme` and `goto` back. Every message carries the frame's nonce, which the
//! editor made for that one frame and sent in the form; only the parent window is listened to.
//! `goto` (and `init`, side by side) puts a Markdown source line at a height in the frame, read
//! off the `data-src-line` marks the preview render adds, and interpolated between them; the same
//! map turns the reader's own scroll back into a line. `init` applies the scheme and reading position, then `applied` is sent once the theme's fonts are
//! in (at most 1.5 s), so the frame is shown without a font swap. A storage call throws a
//! `SecurityError` only in this opaque frame, so a script error carries `s` to be told apart from a
//! real failure. The script is written compactly on purpose: it is embedded in the wasm, whose raw
//! size is capped. Pictures re-measure the blocks once a
//! frame, not once a picture; `X` is where the editor put the page, null once the reader moved it.

use plumblog_model::{Error, ErrorCode, Result};

const SCRIPT: &str = include_str!("preview_boot.js");

/// A nonce is 16 to 64 ASCII letters and digits; the editor sends 32 hex characters. An empty
/// one means no channel (a caller that only wants the page).
///
/// # Errors
/// `InvalidInput` on the field `nonce` for anything else.
pub fn check(nonce: &str) -> Result<()> {
    let ok = nonce.is_empty()
        || ((16..=64).contains(&nonce.len()) && nonce.bytes().all(|b| b.is_ascii_alphanumeric()));
    if ok {
        Ok(())
    } else {
        Err(Error::new(ErrorCode::InvalidInput, "nonce: 16-64 letters or digits").at("nonce"))
    }
}

/// The page with the channel's script first in its `<head>`, after the preview mark. The nonce
/// must have passed [`check`], so it cannot end the script element.
#[must_use]
pub fn inject(html: String, nonce: &str) -> String {
    if nonce.is_empty() {
        return html;
    }
    let at = html
        .find(super::preview::PREVIEW_MARK)
        .map(|i| i + super::preview::PREVIEW_MARK.len());
    match at {
        Some(at) => format!(
            "{}<script>{}</script>{}",
            &html[..at],
            SCRIPT.replace("__NONCE__", nonce),
            &html[at..]
        ),
        None => html,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nonce_shape() {
        assert!(check("").is_ok());
        assert!(check("0123456789abcdef").is_ok());
        assert!(check("short").is_err());
        assert!(check("0123456789abcdef\"</script>").is_err());
        assert!(check(&"a".repeat(65)).is_err());
    }

    #[test]
    fn script_goes_after_the_mark_with_the_nonce() {
        let html = format!("<head>{}<title>x</title>", super::super::PREVIEW_MARK);
        let out = inject(html.clone(), "0123456789abcdef");
        assert!(out.contains("var N=\"0123456789abcdef\""));
        assert!(out.find("<script>") > out.find(super::super::PREVIEW_MARK));
        assert!(out.find("<script>") < out.find("<title>"));
        assert_eq!(inject(html.clone(), ""), html);
    }
}
