//! Standard base64 with padding (RFC 4648 section 4): minisign files and the asset upload
//! API use it. Built on the strict base64url codec, so one value has one spelling.

use plumblog_auth::base64url;

#[must_use]
pub fn encode(bytes: &[u8]) -> String {
    let mut out: String = base64url::encode(bytes)
        .chars()
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            c => c,
        })
        .collect();
    while !out.len().is_multiple_of(4) {
        out.push('=');
    }
    out
}

/// Surrounding whitespace is ignored; anything else non-canonical is `None`.
#[must_use]
pub fn decode(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if s.is_empty() || !s.len().is_multiple_of(4) {
        return None;
    }
    let body = s.trim_end_matches('=');
    if s.len() - body.len() > 2 || body.contains(['-', '_']) {
        return None;
    }
    base64url::decode(&body.replace('+', "-").replace('/', "_"))
}

/// Length of [`encode`]'s output for `n` bytes.
#[must_use]
pub const fn encoded_len(n: u64) -> u64 {
    n.div_ceil(3) * 4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_with_padding() {
        for (raw, enc) in [
            (&b""[..], ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"\xfb\xff", "+/8="),
        ] {
            assert_eq!(encode(raw), enc);
            assert_eq!(encoded_len(raw.len() as u64), enc.len() as u64);
            if !enc.is_empty() {
                assert_eq!(decode(enc).unwrap(), raw);
            }
        }
        assert_eq!(decode("Zg="), None);
        assert_eq!(decode("Zh=="), None, "non-zero trailing bits");
        assert_eq!(decode("-_8="), None);
        assert_eq!(decode("Z==="), None);
    }
}
