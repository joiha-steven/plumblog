//! Shape checks for account fields sent to the auth API. Each failure is `InvalidInput`
//! naming the field; the admin maps the code to a message.

use plumblog_model::{Error, ErrorCode, Result};

const MAX_LOGIN: usize = 64;
const MAX_DISPLAY_NAME: usize = 100;
const MAX_BIO: usize = 2000;
const MAX_PASSKEY_NAME: usize = 64;

fn invalid(field: &str, why: &str) -> Error {
    Error::new(ErrorCode::InvalidInput, format!("{field}: {why}"))
}

fn plain_text(field: &str, value: &str, max: usize, multiline: bool) -> Result<()> {
    if value.chars().count() > max {
        return Err(invalid(field, "too long"));
    }
    let bad = |c: char| {
        (c.is_control() && !(multiline && (c == '\n' || c == '\t'))) || is_bidi_control(c)
    };
    if value.chars().any(bad) {
        return Err(invalid(field, "control character"));
    }
    Ok(())
}

/// Bidi embeddings, overrides and isolates (U+202A-202E, U+2066-2069): they flip the text
/// shown after them, so a name could read as something else around it.
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Characters that draw nothing: whitespace, zero-width and other format characters
/// (soft hyphen, ZWSP..RLM, word joiner.., BOM) and the Hangul and grapheme fillers.
fn is_invisible(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                | '\u{feff}'
                | '\u{ffa0}'
        )
}

/// A login: 1-64 characters, no control characters and no surrounding whitespace (it is
/// part of the password salt, so invisible differences would lock the user out).
///
/// # Errors
///
/// `InvalidInput` naming the field.
pub fn login(value: &str) -> Result<()> {
    if value.is_empty() || value.trim() != value {
        return Err(invalid("login", "empty or padded with spaces"));
    }
    plain_text("login", value, MAX_LOGIN, false)
}

/// A user slug for author URLs: [`plumblog_model::slug::is_valid`], up to 64 chars. Tags and
/// series share it.
///
/// # Errors
///
/// `InvalidInput` naming the field.
pub fn slug(value: &str) -> Result<()> {
    if plumblog_model::slug::is_valid(value, plumblog_model::slug::MAX_TAXON) {
        Ok(())
    } else {
        Err(invalid(
            "slug",
            "use 1-64 lowercase letters or digits of any script, joined by single hyphens",
        ))
    }
}

/// # Errors
///
/// `InvalidInput` naming the field.
pub fn display_name(value: &str) -> Result<()> {
    // A name of only invisible characters would show an empty byline.
    if value.chars().all(is_invisible) {
        return Err(invalid("display_name", "empty"));
    }
    plain_text("display_name", value, MAX_DISPLAY_NAME, false)
}

/// # Errors
///
/// `InvalidInput` naming the field.
pub fn bio(value: &str) -> Result<()> {
    plain_text("bio", value, MAX_BIO, true)
}

/// A passkey's label in the admin: 1-64 characters, not blank, no control characters.
///
/// # Errors
///
/// `InvalidInput` naming the field.
pub fn passkey_name(value: &str) -> Result<()> {
    if value.trim().is_empty() {
        return Err(invalid("name", "empty"));
    }
    plain_text("name", value, MAX_PASSKEY_NAME, false)
}

/// An API token's name: the rule `blog token create` shares.
///
/// # Errors
///
/// `InvalidInput` naming the field.
pub fn token_name(value: &str) -> Result<()> {
    plumblog_auth::api_token::check_name(value)
}

#[cfg(test)]
mod tests {
    use super::{bio, display_name, login, passkey_name, slug, token_name};

    #[test]
    fn accepts_and_refuses() {
        assert!(login("Alice").is_ok());
        assert!(login("Tr\u{1ea7}n").is_ok());
        for bad in ["", " a", "a ", "a\u{0}b", &"x".repeat(65)] {
            assert!(login(bad).is_err(), "{bad:?}");
        }
        assert!(slug("alice-2").is_ok());
        for bad in ["", "-a", "a-", "A", "a b", &"a".repeat(65)] {
            assert!(slug(bad).is_err(), "{bad:?}");
        }
        assert!(display_name("Alice").is_ok());
    }

    /// Issue #898 review: a byline must show something and never flip the text around it.
    #[test]
    fn display_name_refuses_invisible_and_bidi() {
        for bad in [
            "\u{200b}",
            "\u{200b}\u{200d}\u{feff}",
            "\u{2060}\u{ad}",
            "\u{3164}",
            "Mai\u{202e}",
            "\u{2066}Mai\u{2069}",
        ] {
            assert!(display_name(bad).is_err(), "{bad:?}");
        }
        // A joiner inside a visible name (an emoji sequence) is fine.
        assert!(display_name("Mai \u{1f469}\u{200d}\u{1f4bb}").is_ok());
        assert!(bio("a\u{202e}b").is_err());
    }

    #[test]
    fn slug_takes_any_script_by_chars() {
        for ok in [
            "\u{43f}\u{440}\u{438}\u{432}\u{435}\u{442}",
            "\u{65e5}\u{672c}\u{8a9e}",
            &"\u{8a9e}".repeat(64),
        ] {
            assert!(slug(ok).is_ok(), "{ok:?}");
        }
        for bad in [
            "\u{41f}\u{440}\u{438}\u{432}\u{435}\u{442}",
            "a--b",
            "e\u{301}",
            "\u{1f389}",
            &"\u{8a9e}".repeat(65),
        ] {
            assert!(slug(bad).is_err(), "{bad:?}");
        }
        assert!(display_name("  ").is_err());
        assert!(bio("line\nline").is_ok());
        assert!(bio("\u{7}").is_err());
        assert!(bio("").is_ok());
        assert!(passkey_name("Phone").is_ok());
        for bad in ["", " ", "a\nb", &"x".repeat(65)] {
            assert!(passkey_name(bad).is_err(), "{bad:?}");
        }
        assert!(token_name("Claude \u{111}\u{1ecd}c").is_ok());
        assert!(token_name(&"\u{1ecd}".repeat(64)).is_ok());
        for bad in ["", "  ", "a\nb", "a\u{7f}", "a\tb", &"x".repeat(65)] {
            assert!(token_name(bad).is_err(), "{bad:?}");
        }
    }
}
