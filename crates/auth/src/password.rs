//! Passwords. The browser stretches the password (PBKDF2-SHA256, [`STRETCH_ITERATIONS`], salt
//! from [`stretch_salt`]) so the Worker never sees it and stays inside its CPU budget; the server
//! then hashes the 32-byte stretched value once more with a per-user random salt, so a leaked
//! database row cannot be replayed as a sign-in.
//!
//! Stored form: `p1$<iterations>$<salt b64url>$<hash b64url>` (16-byte salt, 32-byte hash).

use crate::{Crypto, base64url, constant_time_eq};
use plumblog_model::{Error, ErrorCode, Result};

/// Browser-side PBKDF2-SHA256 iterations. `web/admin/src/auth/stretch.ts` must use the same value.
pub const STRETCH_ITERATIONS: u32 = 600_000;
/// Length of the stretched value the browser sends (base64url, see [`parse_stretched`]).
pub const STRETCHED_LEN: usize = 32;
/// Server-side PBKDF2-SHA256 iterations over the stretched value: about 2 ms in workerd
/// (docs/ARCHITECTURE.md, Users and auth), a fifth of the free plan's 10 ms per request.
pub const SERVER_ITERATIONS: u32 = 20_000;
/// Lowest iteration count accepted from a stored hash: what versions before 20 000 wrote.
/// Such a hash still signs in and is replaced on that sign-in ([`needs_rehash`]).
pub const MIN_SERVER_ITERATIONS: u32 = 1_000;
/// Highest iteration count accepted from a stored hash: a corrupt row must not burn the
/// request's CPU budget.
pub const MAX_SERVER_ITERATIONS: u32 = 40_000;
pub const SALT_LEN: usize = 16;
const SCHEME: &str = "p1";

/// The browser's PBKDF2 salt: `"plumblog:" + site_id + ":" + lowercase(login)`. Deterministic,
/// so the sign-in page needs no per-user salt lookup (which would reveal who has an account).
/// Lowercasing is Unicode default (`toLowerCase()` in the browser).
#[must_use]
pub fn stretch_salt(site_id: &str, login: &str) -> String {
    format!("plumblog:{site_id}:{}", login.to_lowercase())
}

/// Decodes the stretched value sent by the browser.
///
/// # Errors
///
/// [`ErrorCode::InvalidInput`] unless it is strict base64url of exactly 32 bytes.
pub fn parse_stretched(text: &str) -> Result<[u8; STRETCHED_LEN]> {
    base64url::decode(text)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| {
            Error::new(
                ErrorCode::InvalidInput,
                "stretched password is not 32 bytes of base64url",
            )
        })
}

/// A new stored hash with a fresh random salt.
///
/// # Errors
///
/// A [`Crypto`] error (RNG or PBKDF2 failure) passes through.
pub async fn hash_password(
    crypto: &impl Crypto,
    stretched: &[u8; STRETCHED_LEN],
) -> Result<String> {
    let mut salt = [0u8; SALT_LEN];
    crypto.random_bytes(&mut salt)?;
    let hash = crypto
        .pbkdf2_sha256(stretched, &salt, SERVER_ITERATIONS)
        .await?;
    Ok(format!(
        "{SCHEME}${SERVER_ITERATIONS}${}${}",
        base64url::encode(&salt),
        base64url::encode(&hash)
    ))
}

struct Stored {
    iterations: u32,
    salt: [u8; SALT_LEN],
    hash: [u8; 32],
}

fn parse_stored(stored: &str) -> Result<Stored> {
    let corrupt = |why: &str| {
        Error::new(
            ErrorCode::Internal,
            format!("stored password hash is unreadable: {why}"),
        )
    };
    let mut parts = stored.split('$');
    let (Some(scheme), Some(iters), Some(salt), Some(hash), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return Err(corrupt("expected 4 '$'-separated fields"));
    };
    if scheme != SCHEME {
        return Err(corrupt("unknown scheme"));
    }
    // Digits only, no sign or leading zero, so each count has one spelling.
    if iters.is_empty() || iters.starts_with('0') || !iters.bytes().all(|b| b.is_ascii_digit()) {
        return Err(corrupt("bad iteration count"));
    }
    let iterations: u32 = iters.parse().map_err(|_| corrupt("bad iteration count"))?;
    if !(MIN_SERVER_ITERATIONS..=MAX_SERVER_ITERATIONS).contains(&iterations) {
        return Err(corrupt("iteration count out of range"));
    }
    let salt = base64url::decode(salt)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| corrupt("salt is not 16 bytes of base64url"))?;
    let hash = base64url::decode(hash)
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| corrupt("hash is not 32 bytes of base64url"))?;
    Ok(Stored {
        iterations,
        salt,
        hash,
    })
}

/// Checks a stretched value against a stored hash, comparing in constant time.
///
/// # Errors
///
/// [`ErrorCode::Internal`] when `stored` is not a hash this version can read: refuse the
/// sign-in and log it (the detail never contains the hash). A [`Crypto`] error passes through.
pub async fn verify_password(
    crypto: &impl Crypto,
    stored: &str,
    stretched: &[u8; STRETCHED_LEN],
) -> Result<bool> {
    let s = parse_stored(stored)?;
    let got = crypto
        .pbkdf2_sha256(stretched, &s.salt, s.iterations)
        .await?;
    let matched = constant_time_eq(&got, &s.hash);
    // A wrong password on a hash older than SERVER_ITERATIONS is topped up to the same work
    // as an unknown login ([`dummy_verify`]), so timing does not tell which logins exist.
    // A match needs no padding: it then rehashes at SERVER_ITERATIONS anyway.
    if !matched && s.iterations < SERVER_ITERATIONS {
        let pad = crypto
            .pbkdf2_sha256(stretched, &[0; SALT_LEN], SERVER_ITERATIONS - s.iterations)
            .await?;
        std::hint::black_box(pad);
    }
    Ok(matched)
}

/// Whether a stored hash that just verified is weaker than [`SERVER_ITERATIONS`] and should be
/// replaced with [`hash_password`] of the same stretched value. An unreadable hash is `false`:
/// it never verifies, so there is nothing to replace.
#[must_use]
pub fn needs_rehash(stored: &str) -> bool {
    parse_stored(stored).is_ok_and(|s| s.iterations < SERVER_ITERATIONS)
}

/// Same work as [`verify_password`] against a fixed hash, for unknown logins, so a sign-in
/// takes as long whether the account exists or not. Always `Ok(false)`.
///
/// # Errors
///
/// A [`Crypto`] error passes through.
pub async fn dummy_verify(crypto: &impl Crypto, stretched: &[u8; STRETCHED_LEN]) -> Result<bool> {
    // A well-formed hash of nothing anyone can send: parsed like a real row, and at the
    // iterations every new or rehashed row uses.
    let dummy = format!(
        "{SCHEME}${SERVER_ITERATIONS}$AAAAAAAAAAAAAAAAAAAAAA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
    );
    let matched = verify_password(crypto, &dummy, stretched).await?;
    // Consume the result so the comparison is not optimised away, but never let it through.
    std::hint::black_box(matched);
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::{
        SERVER_ITERATIONS, dummy_verify, hash_password, needs_rehash, parse_stretched,
        stretch_salt, verify_password,
    };
    use crate::testutil::{FakeCrypto, block_on};
    use crate::{Crypto, base64url};
    use plumblog_model::ErrorCode;

    #[test]
    fn salt_builder_lowercases_login_only() {
        assert_eq!(stretch_salt("S1te", "Alice"), "plumblog:S1te:alice");
        assert_eq!(stretch_salt("x", "\u{c9}MILE"), "plumblog:x:\u{e9}mile");
    }

    #[test]
    fn hash_then_verify() {
        let crypto = FakeCrypto::new();
        let pw = [7u8; 32];
        let stored = block_on(hash_password(&crypto, &pw)).unwrap();
        let parts: Vec<&str> = stored.split('$').collect();
        assert_eq!(parts[0], "p1");
        assert_eq!(parts[1], "20000");
        assert_eq!(base64url::decode(parts[2]).unwrap().len(), 16);
        assert_eq!(base64url::decode(parts[3]).unwrap().len(), 32);
        assert!(block_on(verify_password(&crypto, &stored, &pw)).unwrap());
        assert!(!block_on(verify_password(&crypto, &stored, &[8u8; 32])).unwrap());
        // Fresh salt each time.
        let again = block_on(hash_password(&crypto, &pw)).unwrap();
        assert_ne!(stored, again);
        assert!(block_on(verify_password(&crypto, &again, &pw)).unwrap());
    }

    #[test]
    fn rng_failure_is_an_error_not_a_weak_salt() {
        let crypto = FakeCrypto::new();
        crypto.rng_fails.set(true);
        let err = block_on(hash_password(&crypto, &[1; 32])).unwrap_err();
        assert_eq!(err.code, ErrorCode::Internal);
        assert!(crypto.pbkdf2_calls.borrow().is_empty());
    }

    #[test]
    fn garbled_hashes_are_refused_without_running_pbkdf2() {
        let crypto = FakeCrypto::new();
        let good = block_on(hash_password(&crypto, &[1; 32])).unwrap();
        let (salt, hash) = {
            let p: Vec<&str> = good.split('$').collect();
            (p[2].to_string(), p[3].to_string())
        };
        crypto.pbkdf2_calls.borrow_mut().clear();
        let bad = [
            String::new(),
            "p1".into(),
            "plain-text-password".into(),
            format!("p2$1000${salt}${hash}"),
            format!("P1$1000${salt}${hash}"),
            format!("p1$01000${salt}${hash}"),
            format!("p1$+1000${salt}${hash}"),
            format!("p1$-1000${salt}${hash}"),
            format!("p1$999${salt}${hash}"),
            format!("p1$40001${salt}${hash}"),
            format!("p1$99999999999${salt}${hash}"),
            format!("p1$${salt}${hash}"),
            format!("p1$1000$${hash}"),
            format!("p1$1000${salt}$"),
            format!("p1$1000${salt}=${hash}"),
            format!("p1$1000${salt}A${hash}"),
            format!("p1$1000${salt}${hash}AAAA"),
            format!("p1$1000${salt}${hash}$"),
            format!("p1$1000${salt}"),
            format!("$p1$1000${salt}${hash}"),
            format!("p1 $1000${salt}${hash}"),
            "$pbkdf2-sha256$29000$abc$def".into(),
        ];
        for stored in bad {
            let err = block_on(verify_password(&crypto, &stored, &[1; 32])).unwrap_err();
            assert_eq!(err.code, ErrorCode::Internal, "{stored:?}");
            assert!(!err.detail.contains(&hash), "detail leaks the hash");
        }
        assert!(crypto.pbkdf2_calls.borrow().is_empty());
        // Higher counts within the cap still verify (room to raise SERVER_ITERATIONS later).
        assert!(
            !block_on(verify_password(
                &crypto,
                &format!("p1$5000${salt}${hash}"),
                &[1; 32]
            ))
            .unwrap()
        );
    }

    #[test]
    fn hashes_from_before_20000_iterations_verify_and_need_a_rehash() {
        let crypto = FakeCrypto::new();
        let pw = [5u8; 32];
        // What every version before this one stored: 1 000 iterations.
        let old = block_on(crypto.pbkdf2_sha256(&pw, &[2; 16], 1_000)).unwrap();
        let legacy = format!(
            "p1$1000${}${}",
            base64url::encode(&[2; 16]),
            base64url::encode(&old)
        );
        assert!(block_on(verify_password(&crypto, &legacy, &pw)).unwrap());
        assert!(!block_on(verify_password(&crypto, &legacy, &[6; 32])).unwrap());
        assert!(needs_rehash(&legacy));
        let fresh = block_on(hash_password(&crypto, &pw)).unwrap();
        assert!(!needs_rehash(&fresh));
        assert!(!needs_rehash("garbage"));
        assert!(block_on(verify_password(&crypto, &fresh, &pw)).unwrap());
    }

    #[test]
    fn a_wrong_password_on_an_old_hash_costs_what_an_unknown_login_costs() {
        let crypto = FakeCrypto::new();
        let pw = [5u8; 32];
        let old = block_on(crypto.pbkdf2_sha256(&pw, &[2; 16], 1_000)).unwrap();
        let legacy = format!(
            "p1$1000${}${}",
            base64url::encode(&[2; 16]),
            base64url::encode(&old)
        );
        let work = |c: &FakeCrypto| -> u32 { c.pbkdf2_calls.borrow().iter().map(|x| x.2).sum() };
        crypto.pbkdf2_calls.borrow_mut().clear();
        assert!(!block_on(dummy_verify(&crypto, &[6; 32])).unwrap());
        let unknown = work(&crypto);
        crypto.pbkdf2_calls.borrow_mut().clear();
        assert!(!block_on(verify_password(&crypto, &legacy, &[6; 32])).unwrap());
        assert_eq!(work(&crypto), unknown, "wrong password, old hash");
        assert_eq!(unknown, SERVER_ITERATIONS);
        // The right password is not padded: the sign-in rehashes at SERVER_ITERATIONS.
        crypto.pbkdf2_calls.borrow_mut().clear();
        assert!(block_on(verify_password(&crypto, &legacy, &pw)).unwrap());
        assert_eq!(work(&crypto), 1_000);
    }

    #[test]
    fn dummy_verify_costs_the_same_and_never_matches() {
        let crypto = FakeCrypto::new();
        let stored = block_on(hash_password(&crypto, &[0; 32])).unwrap();
        crypto.pbkdf2_calls.borrow_mut().clear();
        assert!(!block_on(dummy_verify(&crypto, &[0; 32])).unwrap());
        assert!(!block_on(verify_password(&crypto, &stored, &[9; 32])).unwrap());
        let calls = crypto.pbkdf2_calls.borrow();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].2, SERVER_ITERATIONS);
        assert_eq!(calls[0].2, calls[1].2);
        assert_eq!(calls[0].1.len(), calls[1].1.len());
    }

    #[test]
    fn stretched_value_is_strict() {
        let ok = base64url::encode(&[3; 32]);
        assert_eq!(parse_stretched(&ok).unwrap(), [3; 32]);
        for bad in [
            String::new(),
            base64url::encode(&[3; 31]),
            base64url::encode(&[3; 33]),
            format!("{ok}="),
            format!(" {ok}"),
            "not base64!".into(),
        ] {
            assert_eq!(
                parse_stretched(&bad).unwrap_err().code,
                ErrorCode::InvalidInput
            );
        }
    }
}
