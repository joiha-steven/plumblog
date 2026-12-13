//! `[capabilities] hosts` of a plugin: the outside hosts it loads from or sends to. A
//! declaration that install and `blog plugin check` verify by reading the files; it is not a
//! runtime sandbox (a plugin can still build a URL at run time).

use super::Plugin;
use crate::problem::{Problem, ProblemKind};
use crate::theme::ThemeFiles;

/// At most this many hosts per plugin.
pub const MAX_HOSTS: usize = 16;

/// Why `host` is not a valid entry of `hosts`: a lowercase DNS name with at least one dot, no
/// scheme, path, port, wildcard, IP literal or credentials.
///
/// # Errors
/// The problem, naming the host.
pub fn check_host(host: &str) -> Result<(), Problem> {
    let bad = |kind| Err(Problem::new(kind, &[("host", host)]));
    if host.len() > 253 {
        return bad(ProblemKind::HostTooLong);
    }
    if !host
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
    {
        return bad(ProblemKind::HostNotBare);
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return bad(ProblemKind::HostNoDot);
    }
    if labels
        .iter()
        .any(|l| l.is_empty() || l.starts_with('-') || l.ends_with('-'))
    {
        return bad(ProblemKind::HostBadLabel);
    }
    if labels
        .last()
        .is_some_and(|l| l.bytes().all(|b| b.is_ascii_digit()))
    {
        return bad(ProblemKind::HostLooksLikeIp);
    }
    Ok(())
}

/// Checks the whole list: valid entries, each once, at most [`MAX_HOSTS`].
///
/// # Errors
/// The problem with the first bad host.
pub fn check_hosts(hosts: &[String]) -> Result<(), Problem> {
    if hosts.len() > MAX_HOSTS {
        return Err(Problem::new(
            ProblemKind::HostsTooMany,
            &[
                ("count", &hosts.len().to_string()),
                ("max", &MAX_HOSTS.to_string()),
            ],
        ));
    }
    for (i, h) in hosts.iter().enumerate() {
        check_host(h)?;
        if hosts[..i].contains(h) {
            return Err(Problem::new(ProblemKind::HostTwice, &[("host", h)]));
        }
    }
    Ok(())
}

/// An XML namespace such as `xmlns="http://www.w3.org/2000/svg"` names a vocabulary and is
/// never requested, so it is not a host the plugin reaches.
const NAMESPACE_PREFIX: &str = "http://www.w3.org/";

/// Every `(path, host)` where a text file of the plugin (`partials/`, `assets/`, `locales/`)
/// names an absolute URL (`http:`, `https:`, `ws:`, `wss:`) or a protocol-relative `//host`
/// whose host is not in `declared`. Hosts are lowercased and lose port and credentials; a host
/// matches only exactly (`example.com` does not cover `a.example.com`). Conservative: any
/// URL-shaped text counts, a link as well as a script, so the author declares it or removes it.
#[must_use]
pub fn undeclared_hosts(files: &dyn ThemeFiles, declared: &[String]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut paths = files.paths();
    paths.sort_unstable();
    for path in paths {
        let top = path.split('/').next().unwrap_or_default();
        if !matches!(top, "partials" | "assets" | "locales") {
            continue;
        }
        let Some(text) = files.read(path) else {
            continue;
        };
        for host in hosts_in(text) {
            let pair = (path.to_owned(), host);
            if !declared.contains(&pair.1) && !out.contains(&pair) {
                out.push(pair);
            }
        }
    }
    out
}

/// Special schemes: after one, the URL parser takes any run of `/` and `\` (even none:
/// `https:evil.com`) as the start of the host (WHATWG URL, "special authority" states).
const SCHEMES: &[&str] = &["http:", "https:", "ws:", "wss:"];

/// Hosts named in `text`, in order of appearance (repeats allowed). Fails closed: after a
/// special scheme, whatever stands where the host goes is reported (a dotless or hex IP, an
/// IPv6 literal, a template expression), so only an exact declared name passes.
fn hosts_in(text: &str) -> Vec<String> {
    let s = normalize(text);
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if i > 0 && b[i - 1].is_ascii_alphanumeric() {
            i += 1;
            continue;
        }
        if let Some(p) = SCHEMES.iter().find(|p| b[i..].starts_with(p.as_bytes())) {
            if !s[i..].starts_with(NAMESPACE_PREFIX) {
                out.extend(host_of(s[i + p.len()..].trim_start_matches('/')));
            }
            i += p.len();
            continue;
        }
        if b[i..].starts_with(b"//") && url_may_start_after(&s[..i]) {
            out.extend(host_of(&s[i + 2..]).filter(|h| host_shaped(h)));
            i += 2;
            continue;
        }
        i += 1;
    }
    out
}

/// `text` lowercased and decoded the way a browser or script would before the URL parser
/// sees it: HTML character references (`&#47;`, `&#x2f;`, `&#104;`, `&sol;`, `&colon;`,
/// `&tab;`, `&newline;`, `&period;`) and JS escapes (`\/`, `\xhh`, `\uhhhh`, `\u{h}`); tabs
/// and line breaks dropped (the URL parser strips them); a backslash read as `/` (as after
/// a special scheme). Best effort: a script can still build a URL at run time.
fn normalize(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(lower.len());
    let mut rest = lower.as_str();
    while let Some(c) = rest.chars().next() {
        let (ch, used) = escape_at(rest).unwrap_or((c, c.len_utf8()));
        match ch.to_ascii_lowercase() {
            '\t' | '\n' | '\r' => {}
            '\\' => out.push('/'),
            ch => out.push(ch),
        }
        rest = &rest[used..];
    }
    out
}

/// The character an escape at the start of `s` stands for, and the bytes it takes.
fn escape_at(s: &str) -> Option<(char, usize)> {
    const NAMED: &[(&str, char)] = &[
        ("&sol;", '/'),
        ("&colon;", ':'),
        ("&tab;", '\t'),
        ("&newline;", '\n'),
        ("&period;", '.'),
    ];
    if let Some((n, c)) = NAMED.iter().find(|(n, _)| s.starts_with(n)) {
        return Some((*c, n.len()));
    }
    if s.starts_with("\\/") {
        return Some(('/', 2));
    }
    let (digits, radix, skip, close) = if let Some(r) = s.strip_prefix("&#x") {
        (r, 16, 3, Some(';'))
    } else if let Some(r) = s.strip_prefix("&#") {
        (r, 10, 2, Some(';'))
    } else if let Some(r) = s.strip_prefix("\\u{") {
        (r, 16, 3, Some('}'))
    } else if let Some(r) = s.strip_prefix("\\u") {
        (r.get(..4).unwrap_or(r), 16, 2, None)
    } else {
        let r = s.strip_prefix("\\x")?;
        (r.get(..2).unwrap_or(r), 16, 2, None)
    };
    let digit = if radix == 10 {
        u8::is_ascii_digit
    } else {
        u8::is_ascii_hexdigit
    };
    let n = digits.bytes().take_while(digit).count();
    let fixed = matches!(skip, 2) && close.is_none();
    if n == 0 || n > 8 || (fixed && n != digits.len()) {
        return None;
    }
    let c = char::from_u32(u32::from_str_radix(&digits[..n], radix).ok()?)?;
    let closed = close.is_some_and(|x| digits[n..].starts_with(x));
    if close == Some('}') && !closed {
        return None;
    }
    Some((c, skip + n + usize::from(closed)))
}

/// A protocol-relative URL starts after a quote, bracket, `=`, `,` or space; after a letter
/// (`a//b`) it is a path.
fn url_may_start_after(before: &str) -> bool {
    before
        .chars()
        .next_back()
        .is_none_or(|c| matches!(c, '"' | '\'' | '(' | '=' | ',' | '`') || c.is_whitespace())
}

/// Whether a `//word` host is a host and not a comment: a dotted name, an IPv6 literal, or
/// a dotless decimal or hex IPv4 (`3232235777`, `0xc0a80001`).
fn host_shaped(h: &str) -> bool {
    let hex = h
        .strip_prefix("0x")
        .is_some_and(|x| !x.is_empty() && x.bytes().all(|b| b.is_ascii_hexdigit()));
    h.contains('.') || h.starts_with('[') || hex || h.bytes().all(|b| b.is_ascii_digit())
}

/// The host at the start of `s` (normalized text, where the host goes), without credentials
/// or port. None only when nothing stands there.
fn host_of(s: &str) -> Option<String> {
    let end = s
        .find(|c: char| {
            matches!(c, '/' | '?' | '#' | '"' | '\'' | ')' | '<' | '>' | '`') || c.is_whitespace()
        })
        .unwrap_or(s.len());
    let auth = &s[..end];
    let auth = auth.rsplit('@').next().unwrap_or(auth);
    let host = match auth.strip_prefix('[') {
        Some(v6) => format!("[{}]", v6.split(']').next().unwrap_or_default()),
        None => auth.split(':').next().unwrap_or_default().to_owned(),
    };
    let host = host.trim_end_matches('.');
    (!host.is_empty()).then(|| host.to_owned())
}

/// Why `plugin` (whose files are `files`) cannot install from a package; empty when it can.
/// `bundled` is the names of the plugins that ship inside the blog.
#[must_use]
pub fn package_problems(plugin: &Plugin, files: &dyn ThemeFiles, bundled: &[&str]) -> Vec<Problem> {
    let mut out = Vec::new();
    if !plugin.requires().is_empty() {
        let list = plugin.requires().join(", ");
        out.push(Problem::new(
            ProblemKind::NeedsBindings,
            &[("bindings", &list)],
        ));
    }
    for (path, host) in undeclared_hosts(files, &plugin.outside_hosts()) {
        out.push(Problem::new(
            ProblemKind::HostUndeclared,
            &[("path", &path), ("host", &host)],
        ));
    }
    out.extend(crate::inline_scripts::problems(
        files,
        super::MANIFEST,
        "partials",
    ));
    if bundled.contains(&plugin.name()) {
        out.push(Problem::new(
            ProblemKind::NameBundled,
            &[("name", plugin.name())],
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hosts(files: &[(&str, &str)], declared: &[&str]) -> Vec<(String, String)> {
        let f: &[(&str, &str)] = files;
        let d: Vec<String> = declared.iter().map(|s| (*s).to_owned()).collect();
        undeclared_hosts(&f, &d)
    }

    fn pair(p: &str, h: &str) -> (String, String) {
        (p.to_owned(), h.to_owned())
    }

    #[test]
    fn finds_absolute_and_protocol_relative() {
        let f = [
            (
                "partials/head.html",
                r#"<script src="HTTPS://CDN.Example.COM:8443/a.js"></script>"#,
            ),
            (
                "assets/a.css",
                "a{background:url(//img.x.y/z.png)}\n@import 'http://fonts.a.b/c';",
            ),
            (
                "assets/a.js",
                r#"const u = "https://a.b"; new WebSocket('wss://sock.a.b/x')"#,
            ),
        ];
        let got = hosts(&f, &[]);
        for want in [
            pair("partials/head.html", "cdn.example.com"),
            pair("assets/a.css", "img.x.y"),
            pair("assets/a.css", "fonts.a.b"),
            pair("assets/a.js", "a.b"),
            pair("assets/a.js", "sock.a.b"),
        ] {
            assert!(got.contains(&want), "{want:?} in {got:?}");
        }
    }

    #[test]
    fn escaped_slashes_count_as_slashes() {
        let f = [
            (
                "partials/a.html",
                r#"<img src="https:&#47;&#47;e1.a.b/x"><img src="https:&#x2F;&#x2F;e2.a.b">"#,
            ),
            (
                "assets/a.js",
                r#"fetch("https:\/\/e3.a.b/"); fetch("\u002F\u002Fe4.a.b")"#,
            ),
        ];
        let got = hosts(&f, &[]);
        for (p, h) in [
            ("partials/a.html", "e1.a.b"),
            ("partials/a.html", "e2.a.b"),
            ("assets/a.js", "e3.a.b"),
            ("assets/a.js", "e4.a.b"),
        ] {
            assert!(got.contains(&pair(p, h)), "{h} in {got:?}");
        }
    }

    #[test]
    fn declared_matches_exactly_only() {
        let f = [(
            "partials/head.html",
            r#"<a href="https://example.com/x"></a><a href="https://a.example.com"></a><a href="https://evil-example.com"></a>"#,
        )];
        let got = hosts(&f, &["example.com"]);
        assert_eq!(
            got,
            vec![
                pair("partials/head.html", "a.example.com"),
                pair("partials/head.html", "evil-example.com")
            ]
        );
    }

    #[test]
    fn ignores_comments_paths_templates_and_namespaces() {
        let f = [
            (
                "assets/a.js",
                "// a comment\nlet x = a//b;\nlet r = 'x://y.z';",
            ),
            (
                "partials/head.html",
                r#"<a href="/x">y</a><svg xmlns="http://www.w3.org/2000/svg"></svg>"#,
            ),
            (
                "locales/en.toml.json",
                r#"{"a":"Use http: or https: here"}"#,
            ),
            ("README.md", "https://ignored.example.com"),
        ];
        assert_eq!(hosts(&f, &[]), Vec::new());
    }

    /// What the WHATWG URL parser reads as a host after a special scheme, however few or
    /// odd the slashes, and hosts that are not names: each is reported (fail closed).
    #[test]
    fn hosts_the_url_parser_reads_are_reported() {
        let cases = [
            (r#"<script src="https:/e1.a.b/x.js">"#, "e1.a.b"),
            (r#"<script src="https:\\e2.a.b/x.js">"#, "e2.a.b"),
            (r#"<script src="https:e3.a.b/x.js">"#, "e3.a.b"),
            (r#"<script src="https:/\e4.a.b/x.js">"#, "e4.a.b"),
            (r#"<img src="https://3232235777/x.png">"#, "3232235777"),
            (r#"<img src="//3232235777/x.png">"#, "3232235777"),
            (r#"<img src="//0xc0a80001/x.png">"#, "0xc0a80001"),
            (r#"<img src="https://[::1]:8080/x">"#, "[::1]"),
            (r#"<a href="https://{{ site.url }}/x">"#, "{{"),
            (r#"<img src="ht&#9;tps://e5.a.b/x">"#, "e5.a.b"),
            (r#"<img src="&#104;ttps://e6.a.b/x">"#, "e6.a.b"),
            (r#"<img src="https&colon;//e7.a.b/x">"#, "e7.a.b"),
            (r#"fetch("\u0068ttps://e8.a.b/")"#, "e8.a.b"),
            (r#"fetch("\x68ttps://e9.a.b/")"#, "e9.a.b"),
            (r#"fetch("\\e10.a.b/x")"#, "e10.a.b"),
        ];
        for (text, host) in cases {
            let got = hosts(&[("partials/a.html", text)], &[]);
            assert_eq!(got, vec![pair("partials/a.html", host)], "{text}");
        }
        // Text that only looks escaped, or cut short, does not panic and finds nothing.
        for text in [
            "\\u00",
            "\\u{zz}",
            "&#",
            "&#x;",
            "\\x",
            "\u{e9}\\u\u{e9}\u{e9}",
        ] {
            assert!(
                hosts(&[("partials/a.html", text)], &[]).is_empty(),
                "{text}"
            );
        }
    }

    #[test]
    fn drops_credentials_and_port() {
        let f = [(
            "locales/en.toml",
            "x = \"see https://user:pw@Host.Example:81/p\"",
        )];
        assert_eq!(
            hosts(&f, &[]),
            vec![pair("locales/en.toml", "host.example")]
        );
    }

    #[test]
    fn host_entries() {
        for ok in ["api.example.com", "a-b.c1.io", "x.y"] {
            assert!(check_host(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "localhost",
            "Example.com",
            "https://a.b",
            "a.b/c",
            "a.b:80",
            "*.a.b",
            "1.2.3.4",
            "a..b",
            "-a.b",
            "a-.b",
            "user@a.b",
            "[::1]",
        ] {
            assert!(check_host(bad).is_err(), "{bad}");
        }
        assert!(check_host(&format!("{}.com", "a".repeat(250))).is_err());
        let many: Vec<String> = (0..17).map(|i| format!("h{i}.example.com")).collect();
        assert!(check_hosts(&many[..16]).is_ok());
        assert!(check_hosts(&many).is_err());
        let twice = vec!["a.b".to_owned(), "a.b".to_owned()];
        assert_eq!(
            check_hosts(&twice).unwrap_err().kind,
            ProblemKind::HostTwice
        );
        assert_eq!(
            check_hosts(&many).unwrap_err().kind,
            ProblemKind::HostsTooMany
        );
    }

    fn load(manifest: &str, extra: &[(&str, &str)]) -> Result<Plugin, String> {
        let mut files = vec![("plugin.toml.json", manifest)];
        files.extend_from_slice(extra);
        let f: &[(&str, &str)] = &files;
        Plugin::load("demo", &f, "/p").map_err(|e| e.detail)
    }

    const BASE: &str = r#""name":"demo","version":"1.0.0","slots":["head"]"#;
    const HEAD: (&str, &str) = (
        "partials/head.html",
        "<script src=\"https://cdn.a.b/x.js\"></script>",
    );

    #[test]
    fn manifest_hosts_load_and_validate() {
        let p = load(
            &format!(r#"{{{BASE},"capabilities":{{"hosts":["cdn.a.b"]}}}}"#),
            &[HEAD],
        )
        .unwrap();
        assert_eq!(p.hosts(), ["cdn.a.b"]);
        assert!(
            load(&format!("{{{BASE}}}"), &[HEAD])
                .unwrap()
                .hosts()
                .is_empty()
        );
        let err = load(
            &format!(r#"{{{BASE},"capabilities":{{"hosts":["https://x.y"]}}}}"#),
            &[HEAD],
        )
        .err()
        .unwrap();
        assert!(err.contains("https://x.y"), "{err}");
        let err = load(
            &format!(r#"{{{BASE},"capabilities":{{"hostz":[]}}}}"#),
            &[HEAD],
        )
        .err()
        .unwrap();
        assert!(err.contains("hostz"), "{err}");
    }

    #[test]
    fn package_problems_lists_each_rule() {
        let f: &[(&str, &str)] = &[HEAD];
        let p = load(&format!("{{{BASE}}}"), &[HEAD]).unwrap();
        assert_eq!(package_problems(&p, &f, &[]).len(), 1);
        let first = &package_problems(&p, &f, &[])[0];
        assert_eq!(first.kind, ProblemKind::HostUndeclared);
        assert_eq!(first.arg("host"), Some("cdn.a.b"));
        let ok = load(
            &format!(r#"{{{BASE},"capabilities":{{"hosts":["cdn.a.b"]}}}}"#),
            &[HEAD],
        )
        .unwrap();
        assert!(package_problems(&ok, &f, &[]).is_empty());
        assert_eq!(
            package_problems(&ok, &f, &["demo"])[0].kind,
            ProblemKind::NameBundled
        );
        let req = load(
            &format!(r#"{{{BASE},"requires":["STATS"],"capabilities":{{"hosts":["cdn.a.b"]}}}}"#),
            &[HEAD],
        )
        .unwrap();
        let got = package_problems(&req, &f, &[]);
        assert!(
            got.len() == 1 && got[0].kind == ProblemKind::NeedsBindings,
            "{got:?}"
        );
    }
}
