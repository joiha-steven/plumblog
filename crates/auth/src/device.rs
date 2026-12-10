//! The known-device cookie (docs/decisions/2026-12-03-auth-hardening.md): set at
//! every successful sign-in, it marks a browser that signed in before. Such a browser is not
//! counted by the site-wide sign-in cap, so a flood from many addresses cannot lock its owner
//! out; it still counts against the per-address limit and, for the account it names, a per-login
//! limit of its own. The value is the issue time, the id of the account it was issued to and an
//! HMAC-SHA256 of both under a per-site key that never leaves the Worker, so it cannot be forged
//! or moved to another account without that key.

use crate::base64url;
use crate::sha256::sha256;

/// `__Host-`: Secure, `Path=/`, no `Domain`, so no subdomain or plain-HTTP page can plant one.
pub const COOKIE_NAME: &str = "__Host-plumblog_device";
/// Bytes of the per-site key.
pub const KEY_BYTES: usize = 32;
/// 400 days, the longest a browser keeps a cookie; each sign-in issues a fresh one.
pub const LIFETIME_MS: i64 = 400 * 24 * 60 * 60 * 1000;

const BLOCK: usize = 64;

/// HMAC-SHA256 (RFC 2104) over `message`.
#[must_use]
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&sha256(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Vec::with_capacity(BLOCK + message.len());
    inner.extend(k.iter().map(|b| b ^ 0x36));
    inner.extend_from_slice(message);
    let mut outer = Vec::with_capacity(BLOCK + 32);
    outer.extend(k.iter().map(|b| b ^ 0x5c));
    outer.extend_from_slice(&sha256(&inner));
    sha256(&outer)
}

fn mac(key: &[u8], issued_at: i64, user: Option<i64>) -> String {
    let text = match user {
        // Cookies made before they named a user: valid for the site-wide cap only.
        None => format!("plumblog-device:{issued_at}"),
        Some(u) => format!("plumblog-device:{issued_at}:{u}"),
    };
    base64url::encode(&hmac_sha256(key, text.as_bytes()))
}

/// The cookie value issued at `now` to `user`: `<issued_at>.<user id>.<mac>`, all safe inside a
/// `Set-Cookie`. The user id is under the MAC, so a cookie from one account never passes for
/// another's.
#[must_use]
pub fn value(key: &[u8], now: i64, user: i64) -> String {
    format!("{now}.{user}.{}", mac(key, now, Some(user)))
}

/// A value split into its issue time, its user (when it names one) and its MAC, if each part
/// has a plausible shape.
fn parts(value: &str) -> Option<(i64, Option<i64>, &str)> {
    let mut it = value.split('.');
    let at = it.next()?;
    let second = it.next()?;
    let third = it.next();
    if it.next().is_some() {
        return None;
    }
    // No leading zeros: each (time, account) has exactly one spelling, so a value cannot be
    // respelled into a second sign-in budget.
    let digits = |s: &str| {
        !s.is_empty()
            && s.len() <= 16
            && s.bytes().all(|b| b.is_ascii_digit())
            && (s == "0" || !s.starts_with('0'))
    };
    if !digits(at) {
        return None;
    }
    let at = at.parse::<i64>().ok()?;
    match third {
        None => Some((at, None, second)),
        Some(got) if digits(second) => Some((at, Some(second.parse::<i64>().ok()?), got)),
        Some(_) => None,
    }
}

/// Whether `value` was issued under `key`, not in the future, and less than [`LIFETIME_MS`]
/// ago, whichever account it names. The comparison is constant time.
#[must_use]
pub fn verify(key: &[u8], value: &str, now: i64) -> bool {
    named(key, value, now).is_some() || verify_old(key, value, now)
}

fn verify_old(key: &[u8], value: &str, now: i64) -> bool {
    let Some((at, None, got)) = parts(value) else {
        return false;
    };
    fresh(at, now) && crate::constant_time_eq(mac(key, at, None).as_bytes(), got.as_bytes())
}

fn fresh(at: i64, now: i64) -> bool {
    at <= now && now.saturating_sub(at) < LIFETIME_MS
}

/// The account a valid value was issued to; `None` for an invalid one or a value from before
/// cookies named an account.
#[must_use]
pub fn named(key: &[u8], value: &str, now: i64) -> Option<i64> {
    let (at, Some(user), got) = parts(value)? else {
        return None;
    };
    (fresh(at, now) && crate::constant_time_eq(mac(key, at, Some(user)).as_bytes(), got.as_bytes()))
        .then_some(user)
}

/// `Set-Cookie` value for [`value`]. `SameSite=Strict` and `HttpOnly` like the session cookie.
#[must_use]
pub fn set_cookie(value: &str) -> String {
    format!(
        "{COOKIE_NAME}={value}; HttpOnly; Secure; SameSite=Strict; Path=/; Max-Age={}",
        LIFETIME_MS / 1000
    )
}

/// The device cookie from a `Cookie` header; `None` when absent or sent more than once.
#[must_use]
pub fn from_cookie_header(header: &str) -> Option<&str> {
    let mut found = None;
    for pair in header.split(';') {
        let Some((name, value)) = pair.trim_matches([' ', '\t']).split_once('=') else {
            continue;
        };
        if name == COOKIE_NAME {
            if found.is_some() {
                return None;
            }
            found = Some(value);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::{LIFETIME_MS, from_cookie_header, hmac_sha256, named, set_cookie, value, verify};
    use crate::base64url::hex;

    #[test]
    fn hmac_matches_rfc_4231() {
        // Test case 2 and test case 6 (a key longer than the block).
        assert_eq!(
            hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            hex(&hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn only_a_fresh_value_under_the_same_key_verifies() {
        let key = [7u8; 32];
        let now = 1_700_000_000_000;
        let v = value(&key, now, 4);
        assert!(verify(&key, &v, now));
        assert!(verify(&key, &v, now + LIFETIME_MS - 1));
        assert!(!verify(&key, &v, now + LIFETIME_MS), "expired");
        assert!(!verify(&key, &v, now - 1), "issued in the future");
        assert!(!verify(&[8u8; 32], &v, now), "another site's key");
        let mac = v.rsplit('.').next().unwrap();
        assert!(
            !verify(&key, &format!("{}.4.{mac}", now + 1), now + 1),
            "moved time"
        );
        assert_eq!(named(&key, &v, now), Some(4));
        assert!(
            !verify(&key, &format!("{now}.5.{mac}"), now),
            "another account's id on the same MAC"
        );
        assert_eq!(named(&key, &format!("{now}.5.{mac}"), now), None);
        assert_eq!(
            named(&key, &format!("{now}.04.{mac}"), now),
            None,
            "zero-padded id"
        );
        assert_eq!(
            named(&key, &format!("0{now}.4.{mac}"), now),
            None,
            "zero-padded time"
        );
        assert!(!verify(&key, &format!("{now}.004.{mac}"), now));
        for bad in [
            "",
            ".",
            "x",
            "1.",
            ".abc",
            "-1.abc",
            "1e3.abc",
            &format!("{v}x"),
        ] {
            assert!(!verify(&key, bad, now), "{bad:?}");
        }
    }

    #[test]
    fn cookie_header() {
        assert_eq!(
            set_cookie("1.m"),
            "__Host-plumblog_device=1.m; HttpOnly; Secure; SameSite=Strict; Path=/; Max-Age=34560000"
        );
        assert_eq!(
            from_cookie_header("a=b; __Host-plumblog_device=1.m; c=d"),
            Some("1.m")
        );
        assert_eq!(from_cookie_header("a=b"), None);
        assert_eq!(from_cookie_header("plumblog_device=1.m"), None);
        assert_eq!(
            from_cookie_header("__Host-plumblog_device=1.m; __Host-plumblog_device=1.m"),
            None
        );
    }
}
