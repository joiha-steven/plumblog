//! `[capabilities] hosts` of a plugin: the outside hosts it loads from or sends to. A
//! declaration that install and `blog plugin check` verify by reading the files; it is not a
//! runtime sandbox (a plugin can still build a URL at run time).

use super::Plugin;
use crate::theme::ThemeFiles;

/// At most this many hosts per plugin.
pub const MAX_HOSTS: usize = 16;

/// Why `host` is not a valid entry of `hosts`: a lowercase DNS name with at least one dot, no
/// scheme, path, port, wildcard, IP literal or credentials.
///
/// # Errors
/// A plain reason naming the host.
pub fn check_host(host: &str) -> Result<(), String> {
    let bad = |why: &str| Err(format!("host {host:?} {why}"));
    if host.len() > 253 {
        return bad("is longer than 253 characters");
    }
    if !host
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
    {
        return bad(
            "must be a bare lowercase name (letters, digits, - and dots: no scheme, path, port, wildcard or credentials)",
        );
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels.len() < 2 {
        return bad("needs at least one dot, like api.example.com");
    }
    if labels
        .iter()
        .any(|l| l.is_empty() || l.starts_with('-') || l.ends_with('-'))
    {
        return bad("has an empty part or a part starting or ending with -");
    }
    if labels
        .last()
        .is_some_and(|l| l.bytes().all(|b| b.is_ascii_digit()))
    {
        return bad("looks like an IP address; use a domain name");
    }
    Ok(())
}

/// Checks the whole list: valid entries, each once, at most [`MAX_HOSTS`].
///
/// # Errors
/// A plain reason naming the first bad host.
pub fn check_hosts(hosts: &[String]) -> Result<(), String> {
    if hosts.len() > MAX_HOSTS {
        return Err(format!(
            "capabilities.hosts lists {} hosts; at most {MAX_HOSTS}",
            hosts.len()
        ));
    }
    for (i, h) in hosts.iter().enumerate() {
        check_host(h)?;
        if hosts[..i].contains(h) {
            return Err(format!("host {h:?} is listed twice"));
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

/// Hosts named in `text`, in order of appearance (repeats allowed).
fn hosts_in(text: &str) -> Vec<String> {
    let lower = slashes(&text.to_ascii_lowercase());
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(off) = lower[from..].find("//") {
        let at = from + off;
        from = at + 2;
        let before = &lower[..at];
        if let Some(head) = before.strip_suffix(':') {
            let word = head
                .rsplit(|c: char| !c.is_ascii_alphanumeric())
                .next()
                .unwrap_or_default();
            if !matches!(word, "http" | "https" | "ws" | "wss") {
                continue;
            }
            if lower[at - word.len() - 1..].starts_with(NAMESPACE_PREFIX) {
                continue;
            }
        } else if !url_may_start_after(before) {
            continue;
        }
        if let Some(h) = host_of(&lower[at + 2..]) {
            out.push(h);
        }
    }
    out
}

/// `text` with the escaped slashes a browser or script turns back into `/` (`\\/` in JS
/// strings, `\\u002f`, and the HTML references `&#47;`, `&#x2f;`, `&sol;` in attributes),
/// so `https:&#47;&#47;host` is seen as the URL it loads. `text` is already lowercase.
fn slashes(text: &str) -> String {
    let mut s = text.to_owned();
    for from in ["\\u002f", "\\/", "&#x2f;", "&#47;", "&#047;", "&sol;"] {
        s = s.replace(from, "/");
    }
    s
}

/// A protocol-relative URL starts after a quote, bracket, `=`, `,` or space; after a letter
/// (`a//b`) it is a path.
fn url_may_start_after(before: &str) -> bool {
    before
        .chars()
        .next_back()
        .is_none_or(|c| matches!(c, '"' | '\'' | '(' | '=' | ',' | '`') || c.is_whitespace())
}

/// The host at the start of `s` (after `//`), lowercased, without credentials or port. None
/// when it is not name-shaped (a template expression, a comment, a bare word).
fn host_of(s: &str) -> Option<String> {
    let end = s
        .find(|c: char| {
            matches!(
                c,
                '/' | '?' | '#' | '"' | '\'' | ')' | '\\' | '<' | '>' | '`'
            ) || c.is_whitespace()
        })
        .unwrap_or(s.len());
    let auth = &s[..end];
    let auth = auth.rsplit('@').next().unwrap_or(auth);
    let host = if auth.starts_with('[') {
        auth.split(']').next().map(|h| format!("{h}]"))?
    } else {
        auth.split(':').next()?.to_owned()
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let first = host.chars().next()?;
    if !(first.is_ascii_alphanumeric() || first == '[') {
        return None;
    }
    // `//word` with no dot is a comment; an IP literal has dots or brackets.
    (host.contains('.') || host.starts_with('[')).then_some(host)
}

/// Why `plugin` (whose files are `files`) cannot install from a package; empty when it can.
/// `bundled` is the names of the plugins that ship inside the blog.
#[must_use]
pub fn package_problems(plugin: &Plugin, files: &dyn ThemeFiles, bundled: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    if !plugin.requires().is_empty() {
        out.push(format!(
            "needs Worker bindings ({}), which means server code; ship it bundled",
            plugin.requires().join(", ")
        ));
    }
    for (path, host) in undeclared_hosts(files, plugin.hosts()) {
        out.push(format!(
            "{path}: names the host {host}, which is not in [capabilities] hosts of plugin.toml"
        ));
    }
    if bundled.contains(&plugin.name()) {
        out.push(format!(
            "the name {:?} belongs to a bundled plugin; choose another name",
            plugin.name()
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
                r#"<a href="https://{{ site.url }}/x">y</a><svg xmlns="http://www.w3.org/2000/svg"></svg>"#,
            ),
            ("README.md", "https://ignored.example.com"),
        ];
        assert_eq!(hosts(&f, &[]), Vec::new());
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
        assert!(check_hosts(&twice).unwrap_err().contains("twice"));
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
        assert!(package_problems(&p, &f, &[])[0].contains("cdn.a.b"));
        let ok = load(
            &format!(r#"{{{BASE},"capabilities":{{"hosts":["cdn.a.b"]}}}}"#),
            &[HEAD],
        )
        .unwrap();
        assert!(package_problems(&ok, &f, &[]).is_empty());
        assert!(package_problems(&ok, &f, &["demo"])[0].contains("bundled plugin"));
        let req = load(
            &format!(r#"{{{BASE},"requires":["STATS"],"capabilities":{{"hosts":["cdn.a.b"]}}}}"#),
            &[HEAD],
        )
        .unwrap();
        let got = package_problems(&req, &f, &[]);
        assert!(
            got.len() == 1 && got[0].contains("Worker bindings"),
            "{got:?}"
        );
    }
}
