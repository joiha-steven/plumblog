//! The stateless links of reply subscriptions (docs/architecture/mail.md): `t=<row id>.<mac>`,
//! the MAC an HMAC-SHA-256 (hex) over `kind|id|email|created_at` under the Worker's mail-link key.
//! No address is in the link; the MAC covers it, so a link only works for the row and address it
//! was made for, and stops working once the row is gone. The Worker computes the MAC (`WebCrypto`);
//! this module owns the text that is signed, the link's shape and the comparison.

/// What a link does. The kind is signed, so a confirm link cannot unsubscribe and back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Confirm,
    Unsubscribe,
}

impl Kind {
    const fn letter(self) -> char {
        match self {
            Self::Confirm => 'c',
            Self::Unsubscribe => 'u',
        }
    }
}

/// Hex characters of a MAC (SHA-256).
const MAC_HEX: usize = 64;

/// The text the MAC is taken over. `|` cannot occur in a stored address (`valid_address`).
#[must_use]
pub fn signed_text(kind: Kind, id: i64, email: &str, created_at: i64) -> String {
    format!("{}|{id}|{email}|{created_at}", kind.letter())
}

/// The link's `t` value.
#[must_use]
pub fn token(id: i64, mac_hex: &str) -> String {
    format!("{id}.{mac_hex}")
}

/// `(row id, mac)` of a well-shaped `t`: a positive id of at most 18 digits, a dot, 64 lower-case
/// hex characters. Anything else is `None` and costs no database read.
#[must_use]
pub fn parse(t: &str) -> Option<(i64, &str)> {
    let (id, mac) = t.split_once('.')?;
    let ok_id = !id.is_empty() && id.len() <= 18 && id.bytes().all(|b| b.is_ascii_digit());
    let ok_mac =
        mac.len() == MAC_HEX && mac.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if !ok_id || !ok_mac {
        return None;
    }
    let id = id.parse::<i64>().ok().filter(|n| *n > 0)?;
    Some((id, mac))
}

/// Equal MACs, compared in time that does not depend on where they differ.
#[must_use]
pub fn same_mac(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.bytes()
        .zip(b.bytes())
        .fold(0u8, |acc, (x, y)| acc | (x ^ y))
        == 0
}

#[cfg(test)]
mod tests {
    use super::{Kind, parse, same_mac, signed_text, token};

    #[test]
    fn the_signed_text_binds_kind_row_address_and_time() {
        assert_eq!(signed_text(Kind::Confirm, 7, "a@b.c", 99), "c|7|a@b.c|99");
        assert_eq!(
            signed_text(Kind::Unsubscribe, 7, "a@b.c", 99),
            "u|7|a@b.c|99"
        );
    }

    #[test]
    fn only_a_well_shaped_token_parses() {
        let mac = "ab".repeat(32);
        assert_eq!(parse(&token(42, &mac)), Some((42, mac.as_str())));
        for bad in [
            String::new(),
            mac.clone(),
            format!("0.{mac}"),
            format!("-1.{mac}"),
            format!("1.{}", "AB".repeat(32)),
            format!("1.{}", "ab".repeat(31)),
            format!("1.{mac}a"),
            format!("{}.{mac}", "9".repeat(19)),
            format!("1 .{mac}"),
            format!("1.{mac}.2"),
        ] {
            assert_eq!(parse(&bad), None, "{bad}");
        }
    }

    #[test]
    fn macs_compare_exactly() {
        let a = "ab".repeat(32);
        assert!(same_mac(&a, &a.clone()));
        assert!(!same_mac(&a, &format!("{}ac", "ab".repeat(31))));
        assert!(!same_mac(&a, &a[..62]));
    }
}
