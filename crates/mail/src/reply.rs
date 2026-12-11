//! The mail a subscriber gets when someone answers their comment (docs/architecture/mail.md).
//! The reply is already public (approved), so its author's name and a short excerpt go in; the
//! subscriber's address never does.

use plumblog_i18n::{Catalog, Key};

use crate::digest::{Digest, one_line};
use crate::keys;

/// Builds the notice of a reply by `name` on the post titled `post_title`: `excerpt` is plain text
/// already (`plumblog_comments::excerpt`), `reply_url` the reply on its page, `unsubscribe_url`
/// the one-click link. The words come from `cat`, in the site's language.
#[must_use]
pub fn build_reply_notice(
    cat: &Catalog,
    site: &str,
    post_title: &str,
    name: &str,
    excerpt: &str,
    reply_url: &str,
    unsubscribe_url: &str,
) -> Digest {
    let t = |k: Key, args: &[(&str, String)]| cat.t(k, args);
    let args = [
        ("site", one_line(site)),
        ("post", one_line(post_title)),
        ("name", one_line(name)),
    ];
    let lines = [
        t(keys::REPLY_INTRO, &args),
        String::new(),
        one_line(excerpt),
        String::new(),
        t(keys::REPLY_READ, &[("url", one_line(reply_url))]),
        String::new(),
        t(keys::REPLY_STOP, &[("url", one_line(unsubscribe_url))]),
    ];
    Digest {
        subject: t(keys::REPLY_SUBJECT, &args),
        text: lines.join("\n") + "\n",
    }
}

#[cfg(test)]
mod tests {
    use super::build_reply_notice;
    use plumblog_i18n::Catalog;
    use std::collections::HashMap;

    fn cat() -> Catalog {
        let m: HashMap<String, String> = [
            ("mail.reply.subject", "[{site}] {name} replied on {post}"),
            (
                "mail.reply.intro",
                "{name} replied to your comment on {post}:",
            ),
            ("mail.reply.read", "Read it: {url}"),
            ("mail.reply.stop", "Stop: {url}"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        Catalog::new(m.clone(), m)
    }

    #[test]
    fn the_notice_names_the_replier_quotes_the_reply_and_links_both_ways() {
        let m = build_reply_notice(
            &cat(),
            "My\r\nBlog",
            "Hello",
            "Mia\nBcc: x@y.z",
            "Nice post\r\nBcc: a@b.c",
            "https://b.example/hello#c7",
            "https://b.example/u?t=1.cd",
        );
        assert_eq!(m.subject, "[My Blog] Mia Bcc: x@y.z replied on Hello");
        assert_eq!(
            m.text,
            "Mia Bcc: x@y.z replied to your comment on Hello:\n\nNice post Bcc: a@b.c\n\n\
             Read it: https://b.example/hello#c7\n\nStop: https://b.example/u?t=1.cd\n"
        );
        assert!(!m.subject.contains('\n') && !m.subject.contains('\r'));
    }
}
