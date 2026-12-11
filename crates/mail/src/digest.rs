//! The owner's digest: one plain-text mail for every comment that arrived since the last one.

use plumblog_i18n::{Catalog, Key};

use crate::keys;

/// Comments a digest lists by name; the rest are only counted, so a flood is still one short mail.
pub const DIGEST_ITEMS: usize = 5;

/// One waiting comment. `name` and `excerpt` are plain text already (`plumblog_comments::excerpt`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DigestItem {
    pub name: String,
    pub excerpt: String,
    pub post_title: String,
    pub post_url: String,
}

/// What goes to the mail service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Digest {
    pub subject: String,
    pub text: String,
}

/// Header-injection guard: no line break or control character may reach a header, whatever the
/// reader typed in a name or a post title.
pub(crate) fn one_line(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Builds the digest of `new` (oldest first, at least one) with `waiting` comments in the queue
/// in all. The words come from `cat`, in the site's language.
#[must_use]
pub fn build_digest(
    cat: &Catalog,
    site: &str,
    new: &[DigestItem],
    waiting: u32,
    review_url: &str,
) -> Digest {
    let t = |k: Key, args: &[(&str, String)]| cat.t(k, args);
    let site = one_line(site);
    let count = new.len().to_string();
    let args = [("count", count.clone()), ("site", site.clone())];
    let mut lines = vec![t(keys::INTRO, &args), String::new()];
    for i in new.iter().take(DIGEST_ITEMS) {
        let head = t(
            keys::ITEM,
            &[
                ("name", one_line(&i.name)),
                ("post", one_line(&i.post_title)),
            ],
        );
        lines.push(head);
        lines.push(format!("  {}", one_line(&i.excerpt)));
        lines.push(format!("  {}", one_line(&i.post_url)));
        lines.push(String::new());
    }
    if new.len() > DIGEST_ITEMS {
        let more = (new.len() - DIGEST_ITEMS).to_string();
        lines.push(t(keys::MORE, &[("count", more)]));
        lines.push(String::new());
    }
    lines.push(t(
        keys::REVIEW,
        &[
            ("url", one_line(review_url)),
            ("waiting", waiting.to_string()),
        ],
    ));
    lines.push(String::new());
    lines.push(t(keys::FOOTER, &[]));
    Digest {
        subject: t(keys::SUBJECT, &args),
        text: lines.join("\n") + "\n",
    }
}

/// A plain address: one `@`, a dotted domain, no space, quote, angle bracket, comma or control
/// character, at most 254 characters. Deliberately stricter than the RFC: it must be safe to put in
/// a header and to hand to the mail service, not a full parser.
#[must_use]
pub fn valid_address(s: &str) -> bool {
    let Some((local, domain)) = s.split_once('@') else {
        return false;
    };
    let bad = |c: char| {
        c.is_control() || c.is_whitespace() || "<>(),;:\\\"[]@".contains(c) || !c.is_ascii()
    };
    s.len() <= 254
        && !local.is_empty()
        && local.len() <= 64
        && !local.chars().any(bad)
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains("..")
        && !domain.chars().any(bad)
}

#[cfg(test)]
mod tests {
    use super::{DIGEST_ITEMS, DigestItem, build_digest, valid_address};
    use plumblog_i18n::Catalog;
    use std::collections::HashMap;

    fn cat() -> Catalog {
        let m: HashMap<String, String> = [
            ("mail.comments.subject", "[{site}] {count} comments"),
            ("mail.comments.intro", "{count} new at {site}"),
            ("mail.comments.item", "{name} on {post}"),
            ("mail.comments.more", "and {count} more"),
            ("mail.comments.review", "{waiting} wait: {url}"),
            ("mail.comments.footer", "Stop in Settings."),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        Catalog::new(m.clone(), m)
    }

    fn item(n: usize) -> DigestItem {
        DigestItem {
            name: format!("Reader {n}"),
            excerpt: format!("Text {n}"),
            post_title: "Hello".into(),
            post_url: "https://b.example/hello".into(),
        }
    }

    #[test]
    fn a_burst_is_one_short_mail_with_the_rest_counted() {
        let items: Vec<_> = (1..=30).map(item).collect();
        let d = build_digest(
            &cat(),
            "Plum",
            &items,
            41,
            "https://b.example/admin/comments",
        );
        assert_eq!(d.subject, "[Plum] 30 comments");
        assert_eq!(d.text.matches("Reader ").count(), DIGEST_ITEMS);
        assert!(d.text.contains("and 25 more"));
        assert!(d.text.contains("41 wait: https://b.example/admin/comments"));
        assert!(d.text.ends_with("Stop in Settings.\n"));
    }

    #[test]
    fn a_name_or_title_cannot_add_a_header_or_a_line() {
        let mut i = item(1);
        i.name = "Eve\r\nBcc: x@y.z".into();
        let d = build_digest(&cat(), "Plum\nBcc: a@b.c", &[i], 1, "u");
        assert!(!d.subject.contains('\n') && !d.subject.contains('\r'));
        assert!(d.text.contains("Eve Bcc: x@y.z on Hello"));
    }

    #[test]
    fn addresses_are_plain_or_refused() {
        for ok in ["me@example.com", "a.b+c@sub.example.org"] {
            assert!(valid_address(ok), "{ok}");
        }
        for bad in [
            "",
            "me",
            "me@",
            "@x.com",
            "me@x",
            "a b@x.com",
            "a@x.com,b@y.com",
            "<a@x.com>",
            "a@x.com\r\nBcc: b@y.com",
            "a@@x.com",
            "a@x..com",
            "\u{e9}@x.com",
        ] {
            assert!(!valid_address(bad), "{bad:?}");
        }
    }
}
