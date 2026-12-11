//! The confirmation a reader gets after ticking "Email me about replies": the double opt-in of
//! reply subscriptions (docs/architecture/mail.md). It names only the site and the post, never
//! the comment, so an address typed by someone else learns nothing but that a form was sent.

use plumblog_i18n::{Catalog, Key};

use crate::digest::{Digest, one_line};
use crate::keys;

/// Builds the confirmation for a subscription on the post titled `post_title`. The words come
/// from `cat`, in the site's language; every value is flattened to one line.
#[must_use]
pub fn build_confirmation(
    cat: &Catalog,
    site: &str,
    post_title: &str,
    confirm_url: &str,
    unsubscribe_url: &str,
) -> Digest {
    let t = |k: Key, args: &[(&str, String)]| cat.t(k, args);
    let args = [("site", one_line(site)), ("post", one_line(post_title))];
    let lines = [
        t(keys::SUB_INTRO, &args),
        String::new(),
        t(keys::SUB_CONFIRM, &[]),
        one_line(confirm_url),
        String::new(),
        t(keys::SUB_IGNORE, &[]),
        String::new(),
        t(keys::SUB_STOP, &[("url", one_line(unsubscribe_url))]),
    ];
    Digest {
        subject: t(keys::SUB_SUBJECT, &args),
        text: lines.join("\n") + "\n",
    }
}

#[cfg(test)]
mod tests {
    use super::build_confirmation;
    use plumblog_i18n::Catalog;
    use std::collections::HashMap;

    fn cat() -> Catalog {
        let m: HashMap<String, String> = [
            ("mail.subscription.subject", "[{site}] Confirm"),
            ("mail.subscription.intro", "Asked on {site} about {post}."),
            ("mail.subscription.confirm", "Confirm here:"),
            ("mail.subscription.ignore", "Ignore it and nothing happens."),
            ("mail.subscription.stop", "Stop: {url}"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        Catalog::new(m.clone(), m)
    }

    #[test]
    fn the_confirmation_names_site_and_post_and_both_links() {
        let m = build_confirmation(
            &cat(),
            "My\r\nBlog",
            "Hello\nBcc: x@y.z",
            "https://b.example/c?t=1.ab",
            "https://b.example/u?t=1.cd",
        );
        assert_eq!(m.subject, "[My Blog] Confirm");
        assert_eq!(
            m.text,
            "Asked on My Blog about Hello Bcc: x@y.z.\n\nConfirm here:\nhttps://b.example/c?t=1.ab\n\n\
             Ignore it and nothing happens.\n\nStop: https://b.example/u?t=1.cd\n"
        );
    }
}
