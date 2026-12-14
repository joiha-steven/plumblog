//! Authenticator codes for two-step sign-in (RFC 6238 TOTP over RFC 4226 HOTP): HMAC-SHA-1,
//! 6 digits, 30-second steps, the step before and after accepted for clock drift. SHA-1 is
//! the only hash every authenticator app supports for these codes; it is used here as HMAC,
//! where its collision weakness does not apply. Pure Rust: no I/O, tested on the RFC vectors.

use plumblog_model::{Error, ErrorCode, Result};

/// The length of a secret in bytes (160 bits, the RFC 4226 recommendation).
pub const SECRET_LEN: usize = 20;
/// Seconds per step.
pub const STEP_S: i64 = 30;
/// Digits per code.
pub const DIGITS: u32 = 6;

/// SHA-1 of `data` (FIPS 180-4).
#[must_use]
#[expect(
    clippy::many_single_char_names,
    reason = "the standard's own names: a-e, f, k, w"
)]
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for block in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = t;
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (chunk, x) in out.as_chunks_mut::<4>().0.iter_mut().zip(h) {
        chunk.copy_from_slice(&x.to_be_bytes());
    }
    out
}

/// HMAC-SHA-1 (RFC 2104).
#[must_use]
pub fn hmac_sha1(key: &[u8], msg: &[u8]) -> [u8; 20] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..20].copy_from_slice(&sha1(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let pad = |x: u8| k.iter().map(|b| b ^ x).collect::<Vec<u8>>();
    let mut inner = pad(0x36);
    inner.extend_from_slice(msg);
    let mut outer = pad(0x5c);
    outer.extend_from_slice(&sha1(&inner));
    sha1(&outer)
}

/// The HOTP value of `secret` at `counter`, `digits` long (RFC 4226 section 5.3).
#[must_use]
pub fn hotp(secret: &[u8], counter: u64, digits: u32) -> u32 {
    let mac = hmac_sha1(secret, &counter.to_be_bytes());
    let off = usize::from(mac[19] & 0x0f);
    let bin = u32::from_be_bytes([mac[off] & 0x7f, mac[off + 1], mac[off + 2], mac[off + 3]]);
    bin % 10u32.pow(digits)
}

/// The time step of `now_ms` (Unix milliseconds).
#[must_use]
pub fn step_of(now_ms: i64) -> i64 {
    now_ms.div_euclid(1000).div_euclid(STEP_S)
}

/// The 6-digit code of `secret` at `step`, zero-padded.
#[must_use]
pub fn code_at(secret: &[u8], step: i64) -> String {
    let counter = u64::try_from(step).unwrap_or(0);
    format!("{:06}", hotp(secret, counter, DIGITS))
}

/// The step `code` matches, among the steps before, at and after `now_ms`, that is later
/// than `last_step` (the last one used: a step is never accepted twice). `None` when it
/// matches none of them. The comparison is constant time per step.
#[must_use]
pub fn verify(secret: &[u8], code: &str, now_ms: i64, last_step: i64) -> Option<i64> {
    let code = normalize(code)?;
    let now = step_of(now_ms);
    let mut found = None;
    for step in [now - 1, now, now + 1] {
        let ok = crate::constant_time_eq(code_at(secret, step).as_bytes(), code.as_bytes());
        if ok && step > last_step && found.is_none() {
            found = Some(step);
        }
    }
    found
}

/// A typed code without the spaces apps show in the middle; `None` unless 6 digits remain.
fn normalize(code: &str) -> Option<String> {
    let digits: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    (digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_digit())).then_some(digits)
}

const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// RFC 4648 base32 without padding, as authenticator apps take a secret.
#[must_use]
pub fn base32(bytes: &[u8]) -> String {
    let mut out = String::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for &b in bytes {
        buf = (buf << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(B32[((buf >> bits) & 31) as usize]));
        }
    }
    if bits > 0 {
        out.push(char::from(B32[((buf << (5 - bits)) & 31) as usize]));
    }
    out
}

/// The `otpauth://` link an authenticator app reads from the QR code: `issuer` is the site's
/// host, `account` the login. Both are percent-encoded.
#[must_use]
pub fn otpauth_uri(issuer: &str, account: &str, secret: &[u8]) -> String {
    let enc = |s: &str| {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    char::from(b).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect::<String>()
    };
    format!(
        "otpauth://totp/{}:{}?secret={}&issuer={}&algorithm=SHA1&digits=6&period=30",
        enc(issuer),
        enc(account),
        base32(secret),
        enc(issuer)
    )
}

/// A secret of [`SECRET_LEN`] bytes, or an internal error for any other length (a damaged
/// row must not verify codes against a short key).
///
/// # Errors
///
/// `Internal` when `bytes` is not [`SECRET_LEN`] long.
pub fn secret(bytes: &[u8]) -> Result<[u8; SECRET_LEN]> {
    bytes
        .try_into()
        .map_err(|_| Error::new(ErrorCode::Internal, "two-step secret has the wrong length"))
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::base64url::hex;

    #[test]
    fn sha1_matches_fips_vectors() {
        assert_eq!(
            hex(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            hex(&sha1(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        assert_eq!(
            hex(&sha1(&vec![b'a'; 1_000_000])),
            "34aa973cd4c4daa4f61eeb2bdbad27316534016f"
        );
    }

    #[test]
    fn hmac_sha1_matches_rfc_2202() {
        assert_eq!(
            hex(&hmac_sha1(&[0x0b; 20], b"Hi There")),
            "b617318655057264e28bc0b6fb378c8ef146be00"
        );
        assert_eq!(
            hex(&hmac_sha1(b"Jefe", b"what do ya want for nothing?")),
            "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79"
        );
        assert_eq!(
            hex(&hmac_sha1(
                &[0xaa; 80],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "aa4ae5e15272d00e95705637ce8a3b55ed402112"
        );
    }

    #[test]
    fn hotp_matches_rfc_4226_appendix_d() {
        let want = [
            755_224, 287_082, 359_152, 969_429, 338_314, 254_676, 287_922, 162_583, 399_871,
            520_489,
        ];
        for (c, w) in want.iter().enumerate() {
            assert_eq!(hotp(b"12345678901234567890", c as u64, 6), *w);
        }
    }

    #[test]
    fn totp_matches_rfc_6238_appendix_b_sha1() {
        // (Unix seconds, 8-digit code) from the RFC's SHA-1 column; our 6 digits are its last 6.
        for (t, code) in [
            (59_i64, "94287082"),
            (1_111_111_109, "07081804"),
            (1_111_111_111, "14050471"),
            (1_234_567_890, "89005924"),
            (2_000_000_000, "69279037"),
            (20_000_000_000, "65353130"),
        ] {
            let step = step_of(t * 1000);
            assert_eq!(
                format!(
                    "{:08}",
                    hotp(b"12345678901234567890", step.cast_unsigned(), 8)
                ),
                code
            );
            assert_eq!(code_at(b"12345678901234567890", step), code[2..]);
        }
    }

    #[test]
    fn verify_takes_one_step_of_drift_and_never_a_used_step() {
        let s = b"12345678901234567890";
        let now = 1_234_567_890_000;
        let at = step_of(now);
        assert_eq!(verify(s, &code_at(s, at), now, 0), Some(at));
        assert_eq!(verify(s, &code_at(s, at - 1), now, 0), Some(at - 1));
        assert_eq!(verify(s, &code_at(s, at + 1), now, 0), Some(at + 1));
        assert_eq!(verify(s, &code_at(s, at - 2), now, 0), None);
        assert_eq!(verify(s, &code_at(s, at + 2), now, 0), None);
        // Replay: the step just used, or any before it, is refused.
        assert_eq!(verify(s, &code_at(s, at), now, at), None);
        assert_eq!(verify(s, &code_at(s, at - 1), now, at - 1), None);
        // Spaces as apps show them are fine; anything but 6 digits is not.
        let c = code_at(s, at);
        assert_eq!(
            verify(s, &format!("{} {}", &c[..3], &c[3..]), now, 0),
            Some(at)
        );
        assert_eq!(verify(s, "12345", now, 0), None);
        assert_eq!(verify(s, "12345a", now, 0), None);
        assert_eq!(verify(s, "1234567", now, 0), None);
    }

    #[test]
    fn base32_and_uri() {
        // RFC 4648 section 10, without padding.
        assert_eq!(base32(b"foobar"), "MZXW6YTBOI");
        assert_eq!(base32(b"f"), "MY");
        assert_eq!(
            base32(b"12345678901234567890"),
            "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"
        );
        assert_eq!(
            otpauth_uri("blog.test", "ann b", b"12345678901234567890"),
            "otpauth://totp/blog.test:ann%20b?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=blog.test&algorithm=SHA1&digits=6&period=30"
        );
    }
}
