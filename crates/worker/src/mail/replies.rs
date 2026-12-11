//! The gate of readers' reply subscriptions (docs/architecture/mail.md, subscriptions): what
//! must hold before a reader may subscribe or a confirmation may go out.

use plumblog_mail::valid_address;

use crate::d1::subscriptions::RepliesGate;

/// Why readers cannot subscribe right now, for the admin (`/api/v1/comments/setup`, `replies`).
/// What stands in the way comes before the switch, so the admin can name the reason while the
/// switch is still off.
#[must_use]
pub fn replies_word(g: &RepliesGate, binding: bool) -> &'static str {
    if g.anonymity {
        "anonymity"
    } else if !g.paid {
        "plan"
    } else if !g.from.as_deref().is_some_and(valid_address) {
        "address"
    } else if !binding {
        "binding"
    } else if !g.enabled {
        "off"
    } else {
        "on"
    }
}

#[cfg(test)]
mod tests {
    use super::{RepliesGate, replies_word};

    fn open() -> RepliesGate {
        RepliesGate {
            enabled: true,
            anonymity: false,
            paid: true,
            from: Some("blog@example.com".into()),
        }
    }

    #[test]
    fn the_replies_word_names_the_first_thing_in_the_way() {
        let mut g = open();
        assert_eq!(replies_word(&g, true), "on");
        assert_eq!(replies_word(&g, false), "binding");
        g.enabled = false;
        assert_eq!(replies_word(&g, true), "off");
        assert_eq!(replies_word(&g, false), "binding");
        g.from = Some("not an address".into());
        assert_eq!(replies_word(&g, true), "address");
        g.from = None;
        assert_eq!(replies_word(&g, true), "address");
        g.paid = false;
        assert_eq!(replies_word(&g, true), "plan");
        g.anonymity = true;
        assert_eq!(replies_word(&g, true), "anonymity");
        assert_eq!(replies_word(&RepliesGate::default(), true), "plan");
    }
}
