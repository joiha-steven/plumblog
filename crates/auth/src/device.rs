//! The known-device cookie (docs/decisions/2026-12-03-auth-hardening.md): set at
//! every successful sign-in, it marks a browser that signed in before. Such a browser is not
//! counted by the site-wide sign-in cap, so a flood from many addresses cannot lock its owner
//! out; it still counts against the per-address and per-login limits. The value is the issue
//! time and an HMAC-SHA256 of it under a per-site key that never leaves the Worker, so it cannot
//! be forged without that key. It names no user: it only says "this browser signed in here".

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

fn mac(key: &[u8], issued_at: i64) -> String {
    base64url::encode(&hmac_sha256(
        key,
        format!("plumblog-device:{issued_at}").as_bytes(),
    ))
}

/// The cookie value issued at `now`: `<issued_at>.<mac>`, all safe inside a `Set-Cookie`.
#[must_use]
pub fn value(key: &[u8], now: i64) -> String {
    format!("{now}.{}", mac(key, now))
}

/// Whether `value` was issued under `key`, not in the future, and less than [`LIFETIME_MS`]
/// ago. The comparison is constant time.
#[must_use]
pub fn verify(key: &[u8], value: &str, now: i64) -> bool {
    let Some((at, got)) = value.split_once('.') else {
        return false;
    };
    if at.is_empty() || at.len() > 16 || !at.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let Ok(issued_at) = at.parse::<i64>() else {
        return false;
    };
    if issued_at > now || now.saturating_sub(issued_at) >= LIFETIME_MS {
        return false;
    }
    crate::constant_time_eq(mac(key, issued_at).as_bytes(), got.as_bytes())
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
    use super::{LIFETIME_MS, from_cookie_header, hmac_sha256, set_cookie, value, verify};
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
        let v = value(&key, now);
        assert!(verify(&key, &v, now));
        assert!(verify(&key, &v, now + LIFETIME_MS - 1));
        assert!(!verify(&key, &v, now + LIFETIME_MS), "expired");
        assert!(!verify(&key, &v, now - 1), "issued in the future");
        assert!(!verify(&[8u8; 32], &v, now), "another site's key");
        let (_, mac) = v.split_once('.').unwrap();
        assert!(
            !verify(&key, &format!("{}.{mac}", now + 1), now + 1),
            "moved time"
        );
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
