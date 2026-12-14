//! Two-step secrets and codes (docs/decisions/2026-12-14-two-step-sign-in.md): sealing the
//! secret at rest, telling authenticator codes from recovery codes, making recovery codes,
//! and checking a code against a user's row. Nothing here logs a secret or a code.

use plumblog_auth::{Crypto as _, base64url, totp};
use plumblog_model::{Error, ErrorCode, Result, UserId};
use plumblog_store::{RECOVERY_CODES, TwoStep, TwoStepStore as _};
use plumblog_syslog::EventKind;
use plumblog_webhook::{KEY_LEN, SealKey, Secret, WebhookCrypto as _};

use crate::api::Ctx;
use crate::webhooks::crypto::WebCrypto as Aes;

/// The label of the sealing key: its own, so a two-step secret never opens as a webhook one.
const SEAL_LABEL: &[u8] = b"plumblog two-step secret v1";
/// The user id ahead of the secret in the sealed bytes; zeros fill the rest.
const ID_LEN: usize = 8;
/// Characters of a recovery code, without dashes: 80 bits, so a code hash from a D1 dump
/// is out of reach of brute force even unsalted.
const RECOVERY_LEN: usize = 16;
/// Characters between dashes in the shown form.
const GROUP: usize = 4;

/// A code as typed: an authenticator's 6 digits, or a recovery code in its stored form.
pub(super) enum Code {
    Totp(String),
    Recovery(String),
}

impl Code {
    /// Spaces are dropped (apps show `123 456`); a recovery code may come in any case, with
    /// or without its dashes.
    ///
    /// # Errors
    /// `InvalidInput` (at `code`) when it is neither shape.
    pub(super) fn parse(raw: &str) -> Result<Self> {
        let s: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
        if s.len() == 6 && s.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(Self::Totp(s));
        }
        let bare: String = s
            .to_ascii_lowercase()
            .chars()
            .filter(|&c| c != '-')
            .collect();
        if bare.len() == RECOVERY_LEN
            && bare.bytes().all(|b| matches!(b, b'a'..=b'z' | b'2'..=b'7'))
        {
            return Ok(Self::Recovery(recovery_form(&bare)));
        }
        Err(Error::new(
            ErrorCode::InvalidInput,
            "code: 6 digits or a recovery code (xxxx-xxxx-xxxx-xxxx)",
        )
        .at("code"))
    }
}

/// `xxxx-xxxx-xxxx-xxxx`, the shown and hashed form of [`RECOVERY_LEN`] recovery characters.
fn recovery_form(bare: &str) -> String {
    let groups: Vec<&str> = (0..bare.len())
        .step_by(GROUP)
        .map(|i| &bare[i..(i + GROUP).min(bare.len())])
        .collect();
    groups.join("-")
}

/// SHA-256 hex: recovery codes and sign-in challenges are stored only as this.
pub(super) async fn hash(ctx: &Ctx, text: &str) -> Result<String> {
    Ok(base64url::hex(&ctx.crypto.sha256(text.as_bytes()).await?))
}

/// A fresh set of recovery codes, and their hashes for the store.
pub(super) async fn new_recovery_codes(ctx: &Ctx) -> Result<(Vec<String>, Vec<String>)> {
    let mut codes = Vec::with_capacity(RECOVERY_CODES);
    let mut hashes = Vec::with_capacity(RECOVERY_CODES);
    for _ in 0..RECOVERY_CODES {
        // 10 bytes are exactly 16 base32 characters (80 bits).
        let mut b = [0u8; 10];
        plumblog_auth::Crypto::random_bytes(&ctx.crypto, &mut b)?;
        let bare = totp::base32(&b).to_ascii_lowercase();
        let code = recovery_form(&bare);
        hashes.push(hash(ctx, &code).await?);
        codes.push(code);
    }
    Ok((codes, hashes))
}

/// The sealing key: HMAC-SHA-256 of `WEBHOOK_KEY` (secret or generated) under [`SEAL_LABEL`].
async fn seal_key(ctx: &Ctx) -> Result<SealKey> {
    let rid = ctx.request_id.as_str();
    let raw = crate::generated_keys::webhook_key(&ctx.env, &ctx.store, ctx.now, rid).await?;
    let master = SealKey::parse(Some(&raw))?;
    let derived = Aes.hmac_sha256(master.bytes(), SEAL_LABEL).await?;
    Ok(SealKey::from_bytes(derived))
}

/// Seals `secret` for `user`: the id goes in with it, so a row copied onto another account
/// does not open there.
pub(super) async fn seal(
    ctx: &Ctx,
    user: UserId,
    secret: &[u8; totp::SECRET_LEN],
) -> Result<String> {
    let mut plain = [0u8; KEY_LEN];
    plain[..ID_LEN].copy_from_slice(&user.0.to_be_bytes());
    plain[ID_LEN..ID_LEN + totp::SECRET_LEN].copy_from_slice(secret);
    plumblog_webhook::seal(&Aes, &seal_key(ctx).await?, &Secret::from_bytes(plain)).await
}

/// Opens `user`'s sealed secret. `None` when it does not open or belongs to someone else:
/// logged once as an error (no secret in it), and the code counts as wrong.
pub(super) async fn open(
    ctx: &Ctx,
    user: UserId,
    sealed: &str,
) -> Result<Option<[u8; totp::SECRET_LEN]>> {
    let why = match plumblog_webhook::open(&Aes, &seal_key(ctx).await?, sealed).await {
        Ok(s) => {
            let b = s.bytes();
            let owner_ok = b[..ID_LEN] == user.0.to_be_bytes();
            let pad_ok = b[ID_LEN + totp::SECRET_LEN..].iter().all(|&x| x == 0);
            if owner_ok && pad_ok {
                return totp::secret(&b[ID_LEN..ID_LEN + totp::SECRET_LEN]).map(Some);
            }
            "sealed for another account".to_owned()
        }
        Err(e) => e.detail,
    };
    worker::console_error!(
        "[{}] two-step secret of user {} unreadable: {why}",
        ctx.request_id.as_str(),
        user.0
    );
    ctx.syslog(
        ctx.event(EventKind::Error, Some(user))
            .error(ErrorCode::WebhookSecretUnreadable)
            .subject("two-step secret"),
    )
    .await;
    Ok(None)
}

/// Whether `code` is right for `user`'s row, spending what it used: an authenticator code's
/// step (never accepted twice) or a recovery code. A pending row (`last_step` from setup)
/// never gets here: callers check that two-step is on.
pub(super) async fn check(ctx: &Ctx, user: UserId, row: &TwoStep, code: &Code) -> Result<bool> {
    match code {
        Code::Totp(digits) => {
            let Some(secret) = open(ctx, user, &row.secret_sealed).await? else {
                return Ok(false);
            };
            let Some(step) = totp::verify(&secret, digits, ctx.now, row.last_step) else {
                return Ok(false);
            };
            // Conditional on the step still being newer: of two requests with one code, one wins.
            ctx.store.use_two_step_step(user, step).await
        }
        Code::Recovery(form) => {
            let h = hash(ctx, form).await?;
            ctx.store.use_recovery_code(user, &h).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Code, recovery_form};

    #[test]
    fn codes_parse_by_shape() {
        assert!(matches!(Code::parse(" 123 456 "), Ok(Code::Totp(c)) if c == "123456"));
        let want = "abcd-efgh-2345-67xy";
        for typed in [
            want,
            "ABCD-EFGH-2345-67XY",
            "abcdefgh234567xy",
            " abcd efgh 2345 67xy ",
            "abcdefgh-234567xy",
        ] {
            assert!(
                matches!(Code::parse(typed), Ok(Code::Recovery(c)) if c == want),
                "{typed}"
            );
        }
        for bad in [
            "",
            "12345",
            "1234567",
            "abcde-fghij",
            "abcd-efgh-2345-67x",
            "abcd-efgh-2345-67xyz",
            "abcd-efgh-2345-6789",
            "12345a",
        ] {
            assert!(Code::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(recovery_form("abcdefgh234567xy"), want);
    }
}
