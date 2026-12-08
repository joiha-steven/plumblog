//! The new owner's password: one piped line, or typed twice at a terminal. Nothing here ever
//! puts it in a message.

use super::fail;
use crate::setup::Failure;
use crate::text::{Code, Text};
use plumblog_i18n::{Key, key};
use std::io::{BufRead, Read};

/// As the setup page asks (`MIN_PASSWORD`, web/admin/src/auth/screens.ts). The site only ever
/// sees the stretched value, so the length can only be checked where the password is typed.
pub const MIN_PASSWORD: usize = 12;
/// More than any password manager makes; a bound so a wrong pipe is not read whole.
const MAX_PASSWORD_BYTES: usize = 4096;

fn refuse(text: &Text, k: Key, args: &[(&str, String)]) -> Failure {
    fail(text, Code::OwnerPasswordInput, k, args)
}

/// The password on the first line of `input` (`--password-stdin`): the line ending is not part
/// of it, spaces are. A line over the bound is refused, never cut: a cut password would make
/// an owner whose real one cannot sign in.
///
/// # Errors
/// `setup.password_input` when there is none, it is too long or not UTF-8 text.
pub fn password_line(input: &mut dyn BufRead, text: &Text) -> Result<String, Failure> {
    let mut line = Vec::new();
    // Two more than the bound, for a line ending after a password of exactly that size.
    let cap = u64::try_from(MAX_PASSWORD_BYTES + 2).unwrap_or(u64::MAX);
    input.take(cap).read_until(b'\n', &mut line).map_err(|e| {
        refuse(
            text,
            key!("cli.error.owner_password_read"),
            &[("detail", e.to_string())],
        )
    })?;
    if line.last() == Some(&b'\n') {
        line.pop();
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    if line.len() > MAX_PASSWORD_BYTES {
        return Err(refuse(
            text,
            key!("cli.error.owner_password_long"),
            &[("max", MAX_PASSWORD_BYTES.to_string())],
        ));
    }
    if line.is_empty() {
        return Err(refuse(text, key!("cli.error.owner_password_empty"), &[]));
    }
    String::from_utf8(line)
        .map_err(|_| refuse(text, key!("cli.error.owner_password_not_text"), &[]))
}

/// The password typed twice at a terminal; `ask` shows its prompt and reads without echo.
///
/// # Errors
/// `setup.password_input` when the terminal cannot be read or the two differ.
pub fn password_prompt(
    ask: &mut dyn FnMut(&str) -> std::io::Result<String>,
    text: &Text,
) -> Result<String, Failure> {
    let mut one = |k: Key| {
        ask(&text.t(k, &[("min", MIN_PASSWORD.to_string())])).map_err(|e| {
            refuse(
                text,
                key!("cli.error.owner_password_read"),
                &[("detail", e.to_string())],
            )
        })
    };
    let first = one(key!("cli.owner.prompt"))?;
    // Said before it is typed again.
    long_enough(&first, text)?;
    if one(key!("cli.owner.prompt_again"))? != first {
        return Err(refuse(text, key!("cli.error.owner_password_mismatch"), &[]));
    }
    Ok(first)
}

pub(super) fn long_enough(password: &str, text: &Text) -> Result<(), Failure> {
    if password.chars().count() >= MIN_PASSWORD {
        return Ok(());
    }
    Err(fail(
        text,
        Code::OwnerPasswordShort,
        key!("cli.error.owner_password_short"),
        &[("min", MIN_PASSWORD.to_string())],
    ))
}
