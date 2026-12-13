//! Embed recognition: a provider link alone on a line. Core only recognises it and writes
//! neutral markup (`<div class="embed" data-provider data-id>` around a plain link to the
//! canonical URL); showing the provider's player is the `embeds` plugin's job, and without it
//! (or without JS) the reader gets the link. Ids end up in markup and in iframe URLs, so every
//! rule accepts only a fixed alphabet and length; anything else stays an ordinary link.

/// A recognised provider link.
#[derive(Debug, PartialEq, Eq)]
pub struct Embed {
    pub provider: &'static str,
    pub id: String,
    /// Canonical page URL: what the markup links to before (and without) JS.
    pub url: String,
}

/// The parts of a URL the rows read. The host is lowercased; path segments are non-empty.
struct Parts<'a> {
    host: String,
    path: Vec<&'a str>,
    query: &'a str,
}

/// One provider: the hosts it is served from (`www.` and `m.` are dropped first) and the rule
/// turning the path and query into `(id, canonical URL)`.
struct Row {
    provider: &'static str,
    hosts: &'static [&'static str],
    parse: fn(&Parts<'_>) -> Option<(String, String)>,
}

const ROWS: &[Row] = &[
    // watch?v=ID, youtu.be/ID, shorts/ID, embed/ID, live/ID; ID is 11 of [A-Za-z0-9_-].
    Row {
        provider: "youtube",
        hosts: &["youtube.com", "youtu.be"],
        parse: youtube,
    },
    // vimeo.com/DIGITS, player.vimeo.com/video/DIGITS; 1-12 digits.
    Row {
        provider: "vimeo",
        hosts: &["vimeo.com", "player.vimeo.com"],
        parse: vimeo,
    },
    // (twitter|x).com/USER/status/DIGITS; USER 1-15 of [A-Za-z0-9_], 1-20 digits.
    Row {
        provider: "x",
        hosts: &["x.com", "twitter.com", "mobile.twitter.com"],
        parse: x,
    },
    // instagram.com/(p|reel)/CODE, also behind a /USER/ prefix; CODE 5-40 of [A-Za-z0-9_-].
    Row {
        provider: "instagram",
        hosts: &["instagram.com"],
        parse: instagram,
    },
    // tiktok.com/@USER/video/DIGITS; USER 1-24 of [A-Za-z0-9_.], 1-20 digits.
    Row {
        provider: "tiktok",
        hosts: &["tiktok.com"],
        parse: tiktok,
    },
    // facebook.com/PAGE/(posts|videos)/ID, watch/?v=DIGITS, reel/DIGITS.
    Row {
        provider: "facebook",
        hosts: &["facebook.com"],
        parse: facebook,
    },
    // open.spotify.com/(intl-xx/)?(track|album|playlist|episode)/ID; ID 22 base62.
    Row {
        provider: "spotify",
        hosts: &["open.spotify.com"],
        parse: spotify,
    },
];

/// The embed a URL alone on a line stands for, if any.
pub fn embed(url: &str) -> Option<Embed> {
    let p = parts(url)?;
    let row = ROWS.iter().find(|r| r.hosts.contains(&p.host.as_str()))?;
    let (id, url) = (row.parse)(&p)?;
    Some(Embed {
        provider: row.provider,
        id,
        url,
    })
}

fn parts(url: &str) -> Option<Parts<'_>> {
    let rest = strip_ci(url, "https://").or_else(|| strip_ci(url, "http://"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = rest[..end].to_ascii_lowercase();
    // A user, a port or anything but a plain DNS name is not a provider link.
    if !host
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return None;
    }
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let host = host.strip_prefix("m.").unwrap_or(host).to_owned();
    let rest = &rest[end..];
    let rest = rest.split('#').next().unwrap_or("");
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let path = path.split('/').filter(|s| !s.is_empty()).collect();
    Some(Parts { host, path, query })
}

fn strip_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

fn query<'a>(p: &Parts<'a>, key: &str) -> Option<&'a str> {
    p.query
        .split('&')
        .find_map(|kv| kv.strip_prefix(key)?.strip_prefix('='))
}

fn word(s: &str, len: std::ops::RangeInclusive<usize>, extra: &[u8]) -> bool {
    len.contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
}

fn digits(s: &str, len: std::ops::RangeInclusive<usize>) -> bool {
    len.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

fn youtube(p: &Parts<'_>) -> Option<(String, String)> {
    let id = match (p.host.as_str(), p.path.as_slice()) {
        ("youtu.be", [id, ..]) | (_, ["shorts" | "embed" | "live", id, ..]) => *id,
        (_, ["watch"]) => query(p, "v")?,
        _ => return None,
    };
    word(id, 11..=11, b"-_").then(|| {
        (
            id.to_owned(),
            format!("https://www.youtube.com/watch?v={id}"),
        )
    })
}

fn vimeo(p: &Parts<'_>) -> Option<(String, String)> {
    let id = match (p.host.as_str(), p.path.as_slice()) {
        ("player.vimeo.com", ["video", id, ..]) | ("vimeo.com", [id, ..]) => *id,
        _ => return None,
    };
    digits(id, 1..=12).then(|| (id.to_owned(), format!("https://vimeo.com/{id}")))
}

fn x(p: &Parts<'_>) -> Option<(String, String)> {
    let [user, "status", id, ..] = p.path.as_slice() else {
        return None;
    };
    (word(user, 1..=15, b"_") && digits(id, 1..=20))
        .then(|| (id.to_string(), format!("https://x.com/{user}/status/{id}")))
}

fn instagram(p: &Parts<'_>) -> Option<(String, String)> {
    let (kind, code) = match p.path.as_slice() {
        [kind @ ("p" | "reel"), code, ..] | [_, kind @ ("p" | "reel"), code, ..] => (*kind, *code),
        _ => return None,
    };
    word(code, 5..=40, b"-_").then(|| {
        (
            code.to_owned(),
            format!("https://www.instagram.com/{kind}/{code}/"),
        )
    })
}

fn tiktok(p: &Parts<'_>) -> Option<(String, String)> {
    let [user, "video", id, ..] = p.path.as_slice() else {
        return None;
    };
    let user = user.strip_prefix('@')?;
    (word(user, 1..=24, b"_.") && digits(id, 1..=20)).then(|| {
        (
            id.to_string(),
            format!("https://www.tiktok.com/@{user}/video/{id}"),
        )
    })
}

fn facebook(p: &Parts<'_>) -> Option<(String, String)> {
    let page_ok = |s: &str| word(s, 1..=50, b".") && !s.starts_with('.');
    let (id, url) = match p.path.as_slice() {
        ["watch"] => {
            let id = query(p, "v")?;
            (id, format!("https://www.facebook.com/watch/?v={id}"))
        }
        ["reel", id] => (*id, format!("https://www.facebook.com/reel/{id}")),
        [page, "videos", id] if page_ok(page) => {
            (*id, format!("https://www.facebook.com/{page}/videos/{id}"))
        }
        [page, "posts", id] if page_ok(page) => {
            // A post id is a number or a `pfbid` token (letters and digits).
            let ok = digits(id, 1..=20) || (id.starts_with("pfbid") && word(id, 20..=80, b""));
            return ok.then(|| {
                (
                    id.to_string(),
                    format!("https://www.facebook.com/{page}/posts/{id}"),
                )
            });
        }
        _ => return None,
    };
    digits(id, 1..=20).then(|| (id.to_owned(), url))
}

fn spotify(p: &Parts<'_>) -> Option<(String, String)> {
    let path = match p.path.as_slice() {
        [intl, rest @ ..] if intl.starts_with("intl-") => rest,
        all => all,
    };
    let [kind @ ("track" | "album" | "playlist" | "episode"), id] = path else {
        return None;
    };
    word(id, 22..=22, b"").then(|| {
        (
            id.to_string(),
            format!("https://open.spotify.com/{kind}/{id}"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::embed;

    fn ok(url: &str, provider: &str, id: &str, canonical: &str) {
        let e = embed(url).unwrap_or_else(|| panic!("{url} should embed"));
        assert_eq!(
            (e.provider, e.id.as_str(), e.url.as_str()),
            (provider, id, canonical),
            "{url}"
        );
    }

    fn no(url: &str) {
        assert_eq!(embed(url), None, "{url} should stay a link");
    }

    #[test]
    fn youtube() {
        let c = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
        for u in [
            "https://youtu.be/dQw4w9WgXcQ?t=1",
            "https://www.youtube.com/watch?list=x&v=dQw4w9WgXcQ",
            "http://m.youtube.com/watch?v=dQw4w9WgXcQ#t=3",
            "https://youtube.com/shorts/dQw4w9WgXcQ",
            "https://www.youtube.com/embed/dQw4w9WgXcQ",
            "https://www.youtube.com/live/dQw4w9WgXcQ?si=a",
            "HTTPS://WWW.YOUTUBE.COM/watch?v=dQw4w9WgXcQ",
        ] {
            ok(u, "youtube", "dQw4w9WgXcQ", c);
        }
        no("https://youtube.com/watch?v=short");
        no("https://youtube.com/watch?v=dQw4w9WgXc\"");
        no("https://youtube.com/watch?xv=dQw4w9WgXcQ");
        no("https://example.com/watch?v=dQw4w9WgXcQ");
        no("https://youtube.com.evil.example/watch?v=dQw4w9WgXcQ");
        no("https://user@youtube.com/watch?v=dQw4w9WgXcQ");
        no("https://youtube.com:8443/watch?v=dQw4w9WgXcQ");
        no("javascript://youtube.com/watch?v=dQw4w9WgXcQ");
    }

    #[test]
    fn vimeo() {
        ok(
            "https://vimeo.com/76979871",
            "vimeo",
            "76979871",
            "https://vimeo.com/76979871",
        );
        ok(
            "https://player.vimeo.com/video/76979871?h=1",
            "vimeo",
            "76979871",
            "https://vimeo.com/76979871",
        );
        no("https://vimeo.com/channels");
        no("https://vimeo.com/1234567890123");
        no("https://player.vimeo.com/76979871");
    }

    #[test]
    fn x() {
        let c = "https://x.com/jack/status/20";
        ok("https://twitter.com/jack/status/20", "x", "20", c);
        ok("https://x.com/jack/status/20?s=46", "x", "20", c);
        ok(
            "https://mobile.twitter.com/jack/status/20/photo/1",
            "x",
            "20",
            c,
        );
        no("https://x.com/jack");
        no("https://x.com/jack/status/12a");
        no("https://x.com/a-very-long-handle-name/status/20");
        no("https://x.com/ja<ck/status/20");
    }

    #[test]
    fn instagram() {
        ok(
            "https://www.instagram.com/p/CxYz_12-ab/",
            "instagram",
            "CxYz_12-ab",
            "https://www.instagram.com/p/CxYz_12-ab/",
        );
        ok(
            "https://instagram.com/reel/CxYz_12-ab?igsh=1",
            "instagram",
            "CxYz_12-ab",
            "https://www.instagram.com/reel/CxYz_12-ab/",
        );
        ok(
            "https://www.instagram.com/someone/p/CxYz_12-ab/",
            "instagram",
            "CxYz_12-ab",
            "https://www.instagram.com/p/CxYz_12-ab/",
        );
        no("https://www.instagram.com/someone/");
        no("https://www.instagram.com/p/ab/");
        no("https://www.instagram.com/stories/someone/123/");
    }

    #[test]
    fn tiktok() {
        let c = "https://www.tiktok.com/@scout2015/video/6718335390845095173";
        ok(
            "https://www.tiktok.com/@scout2015/video/6718335390845095173?lang=en",
            "tiktok",
            "6718335390845095173",
            c,
        );
        no("https://www.tiktok.com/scout2015/video/6718335390845095173");
        no("https://www.tiktok.com/@scout2015/video/67183353908450951739999");
        no("https://vm.tiktok.com/ZMabc/");
    }

    #[test]
    fn facebook() {
        ok(
            "https://www.facebook.com/nasa/videos/1234567890",
            "facebook",
            "1234567890",
            "https://www.facebook.com/nasa/videos/1234567890",
        );
        ok(
            "https://www.facebook.com/watch/?v=1234567890",
            "facebook",
            "1234567890",
            "https://www.facebook.com/watch/?v=1234567890",
        );
        ok(
            "https://m.facebook.com/reel/1234567890",
            "facebook",
            "1234567890",
            "https://www.facebook.com/reel/1234567890",
        );
        let pf = "pfbid0abcDEF123ghiJKL456mnoPQR789";
        ok(
            &format!("https://www.facebook.com/nasa/posts/{pf}"),
            "facebook",
            pf,
            &format!("https://www.facebook.com/nasa/posts/{pf}"),
        );
        ok(
            "https://facebook.com/nasa/posts/987654321",
            "facebook",
            "987654321",
            "https://www.facebook.com/nasa/posts/987654321",
        );
        no("https://www.facebook.com/nasa");
        no("https://www.facebook.com/nasa/posts/hello");
        no("https://www.facebook.com/share/p/abc/");
        no("https://www.facebook.com/watch/?v=12x");
    }

    #[test]
    fn spotify() {
        let id = "4uLU6hMCjMI75M1A2tKUQC";
        for kind in ["track", "album", "playlist", "episode"] {
            let c = format!("https://open.spotify.com/{kind}/{id}");
            ok(&format!("{c}?si=x"), "spotify", id, &c);
        }
        ok(
            &format!("https://open.spotify.com/intl-de/track/{id}"),
            "spotify",
            id,
            &format!("https://open.spotify.com/track/{id}"),
        );
        no(&format!("https://open.spotify.com/artist/{id}"));
        no("https://open.spotify.com/track/short");
        no(&format!("https://spotify.com/track/{id}"));
    }
}
