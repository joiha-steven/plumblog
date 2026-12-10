//! The reader pages' script policy (docs/decisions/2026-12-10-reader-script-policy.md): a
//! `script-src` built from the page's own markup, so a script that is not in what the theme and
//! plugins printed does not run. Inline scripts are allowed by hash, external ones by origin
//! (`'self'` for the site's own files), plus the hosts the enabled plugins declare, for a
//! script such a plugin loads at run time. A page with an inline event handler or a
//! `javascript:` URL cannot be covered: it gets no policy and the caller logs why, so the page
//! never breaks. Pure: the Worker sets the header and logs.

use plumblog_auth::{base64url, sha256::sha256};
use std::fmt::Write as _;

/// Written by the renderer at the very end of a page when enabled plugins declare hosts
/// (`<!--pb-script-hosts:a.example,b.example-->`); [`take_hosts`] removes it before anything
/// is served or stored.
pub const HOSTS_MARK: &str = plumblog_render::SCRIPT_HOSTS_MARK;
/// The header that carries the policy from the render to entry.mjs (and through the Cache API
/// and the R2 copy); entry.mjs adds it to the Content-Security-Policy and never sends it.
pub const HEADER: &str = "x-plumblog-script-src";
/// R2 keeps 2 KiB of custom metadata per object: a longer policy is not carried.
const MAX_LEN: usize = 1200;

/// What the policy came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Policy {
    /// The directive to add to the page's CSP.
    Set(String),
    /// No policy for this page, and why (for the log).
    Skip(String),
}

/// `html` without the trailing hosts comment, and the hosts it named.
pub fn take_hosts(mut html: String) -> (String, Vec<String>) {
    let Some(at) = html.rfind(HOSTS_MARK) else {
        return (html, Vec::new());
    };
    let list = html[at + HOSTS_MARK.len()..].strip_suffix("-->").map(|l| {
        l.split(',')
            .filter(|h| valid_host(h))
            .map(str::to_owned)
            .collect()
    });
    match list {
        Some(hosts) => {
            html.truncate(at);
            (html, hosts)
        }
        // Not the renderer's comment (nothing follows it like that): leave the page whole.
        None => (html, Vec::new()),
    }
}

/// Lowercase DNS name characters only: whatever the comment holds ends up in a header.
fn valid_host(h: &str) -> bool {
    !h.is_empty()
        && h.contains('.')
        && h.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
}

/// A rendered page ready to serve: its `content-type` and, for an HTML page, the directive its
/// [`policy`] came to set on `h` (the reason, logged, when there is none), and the body with the
/// renderer's hosts comment taken off. Also returns the directive, for the R2 copy.
pub fn prepare(
    path: &str,
    content_type: &str,
    body: String,
    h: &worker::Headers,
) -> worker::Result<(String, Option<String>)> {
    h.set("content-type", content_type)?;
    let (body, hosts) = take_hosts(body);
    if !content_type.starts_with("text/html") {
        return Ok((body, None));
    }
    match policy(&body, &hosts) {
        Policy::Set(p) => {
            h.set(HEADER, &p)?;
            Ok((body, Some(p)))
        }
        Policy::Skip(why) => {
            worker::console_warn!("reader.script_policy_skipped path={path} why={why}");
            Ok((body, None))
        }
    }
}

/// The policy for a rendered page.
pub fn policy(html: &str, declared: &[String]) -> Policy {
    let mut hashes: Vec<String> = Vec::new();
    let mut origins: Vec<String> = Vec::new();
    let mut speculation = false;
    let b = html.as_bytes();
    let mut i = 0;
    while let Some(at) = html[i..].find('<').map(|p| p + i) {
        i = at + 1;
        if html[at..].starts_with("<!--") {
            i = html[at..].find("-->").map_or(b.len(), |p| at + p + 3);
            continue;
        }
        let Some(tag) = Tag::parse(html, at) else {
            continue;
        };
        i = tag.end;
        if tag.is("script") {
            let close = find_ci(html, "</script", tag.end).unwrap_or(b.len());
            match script(&tag, &html[tag.end..close]) {
                Script::Inline(code) => hashes.push(hash(code)),
                Script::External(src) => {
                    if let Some(o) = origin(src) {
                        origins.push(o);
                    }
                }
                Script::Speculation(code) => {
                    // Chrome wants the keyword and a hash: a bare keyword still blocks the rules.
                    speculation = true;
                    hashes.push(hash(code));
                }
                Script::Data => {}
            }
            i = close;
        } else if tag.is("style") {
            i = find_ci(html, "</style", tag.end).unwrap_or(b.len());
        } else if let Some(what) = tag.runs_script() {
            return Policy::Skip(format!("{what} in <{}>", tag.name));
        }
    }
    origins.extend(declared.iter().map(|h| format!("https://{h}")));
    hashes.sort();
    hashes.dedup();
    origins.sort();
    origins.dedup();
    let mut p = String::from("script-src 'self'");
    if speculation {
        p.push_str(" 'inline-speculation-rules'");
    }
    for h in &hashes {
        let _ = write!(p, " 'sha256-{h}'");
    }
    for o in &origins {
        p.push(' ');
        p.push_str(o);
    }
    if p.len() > MAX_LEN {
        return Policy::Skip(format!("policy of {} bytes is over {MAX_LEN}", p.len()));
    }
    Policy::Set(p)
}

enum Script<'a> {
    Inline(&'a str),
    External(&'a str),
    Speculation(&'a str),
    /// JSON-LD and other blocks the browser never runs.
    Data,
}

fn script<'a>(tag: &Tag<'a>, code: &'a str) -> Script<'a> {
    if let Some(t) = tag.attr("type") {
        let t = t.trim().to_ascii_lowercase();
        if t == "speculationrules" {
            return Script::Speculation(code);
        }
        if !(t.is_empty() || t == "module" || t.contains("javascript") || t.contains("ecmascript"))
        {
            return Script::Data;
        }
    }
    match tag.attr("src") {
        Some(src) => Script::External(src),
        None => Script::Inline(code),
    }
}

/// `'sha256-<base64>'`'s base64 (standard alphabet, padded) of the script text as printed.
fn hash(code: &str) -> String {
    let url = base64url::encode(&sha256(code.as_bytes()));
    let mut s: String = url
        .chars()
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            c => c,
        })
        .collect();
    while !s.len().is_multiple_of(4) {
        s.push('=');
    }
    s
}

/// The origin a script URL loads from, `None` for the site's own files (covered by `'self'`).
fn origin(src: &str) -> Option<String> {
    let s = src.trim();
    let rest = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .or_else(|| s.strip_prefix("//"))?;
    let scheme = if s.starts_with("http://") {
        "http"
    } else {
        "https"
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let ok = !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'));
    ok.then(|| format!("{scheme}://{}", host.to_ascii_lowercase()))
}

/// Case-insensitive `find` of an ASCII needle from `from`.
fn find_ci(h: &str, needle: &str, from: usize) -> Option<usize> {
    let hb = h.as_bytes();
    let n = needle.as_bytes();
    (from..hb.len().saturating_sub(n.len() - 1))
        .find(|&i| hb[i..i + n.len()].eq_ignore_ascii_case(n))
}

/// One start tag: its name, its attributes and where it ends.
struct Tag<'a> {
    name: String,
    attrs: Vec<(String, &'a str)>,
    end: usize,
}

impl<'a> Tag<'a> {
    /// The start tag at `at` (the `<`), or `None` for anything else (`</x>`, `<3`, no `>`).
    fn parse(html: &'a str, at: usize) -> Option<Self> {
        let b = html.as_bytes();
        let mut i = at + 1;
        if !b.get(i)?.is_ascii_alphabetic() {
            return None;
        }
        let start = i;
        while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'-') {
            i += 1;
        }
        let name = html[start..i].to_ascii_lowercase();
        let mut attrs = Vec::new();
        loop {
            while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b'/') {
                i += 1;
            }
            if *b.get(i)? == b'>' {
                return Some(Self {
                    name,
                    attrs,
                    end: i + 1,
                });
            }
            let ns = i;
            while i < b.len() && !b[i].is_ascii_whitespace() && !matches!(b[i], b'=' | b'>' | b'/')
            {
                i += 1;
            }
            let key = html[ns..i].to_ascii_lowercase();
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            let mut value = "";
            if b.get(i) == Some(&b'=') {
                i += 1;
                while i < b.len() && b[i].is_ascii_whitespace() {
                    i += 1;
                }
                let quote = *b.get(i)?;
                if quote == b'"' || quote == b'\'' {
                    let vs = i + 1;
                    let len = html[vs..].find(quote as char)?;
                    value = &html[vs..vs + len];
                    i = vs + len + 1;
                } else {
                    let vs = i;
                    while i < b.len() && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                        i += 1;
                    }
                    value = &html[vs..i];
                }
            }
            if key.is_empty() {
                i += 1;
                continue;
            }
            attrs.push((key, value));
        }
    }

    fn is(&self, name: &str) -> bool {
        self.name == name
    }

    fn attr(&self, name: &str) -> Option<&'a str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| *v)
    }

    /// What in this tag would run script without a `<script>` element: an `on...` handler or
    /// a `javascript:` URL.
    fn runs_script(&self) -> Option<&'static str> {
        for (k, v) in &self.attrs {
            if k.len() > 2 && k.starts_with("on") && k[2..].bytes().all(|b| b.is_ascii_lowercase())
            {
                return Some("an inline event handler");
            }
            if matches!(
                k.as_str(),
                "href" | "src" | "action" | "formaction" | "data"
            ) && v
                .trim_start()
                .to_ascii_lowercase()
                .starts_with("javascript:")
            {
                return Some("a javascript: URL");
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(html: &str, hosts: &[&str]) -> String {
        let hosts: Vec<String> = hosts.iter().map(|h| (*h).to_owned()).collect();
        match policy(html, &hosts) {
            Policy::Set(p) => p,
            Policy::Skip(why) => panic!("skipped: {why}"),
        }
    }

    #[test]
    fn a_page_without_scripts_keeps_only_its_own_files() {
        assert_eq!(
            set("<html><p>hi <b>there</b></p></html>", &[]),
            "script-src 'self'"
        );
    }

    #[test]
    fn an_inline_script_is_allowed_by_its_hash() {
        // sha256("alert(1)") in standard base64.
        let p = set("<script>alert(1)</script><p>x</p>", &[]);
        assert_eq!(
            p,
            "script-src 'self' 'sha256-bhHHL3z2vDgxUt0W3dWQOrprscmda2Y5pLsLg4GF+pI='"
        );
    }

    #[test]
    fn external_scripts_allow_their_origin_and_own_files_need_nothing() {
        let p = set(
            r#"<script src="/theme/a.js" defer></script><script src='https://CDN.example.com:8443/x.js'></script><script src=//t.example/y.js></script>"#,
            &[],
        );
        assert_eq!(
            p,
            "script-src 'self' https://cdn.example.com:8443 https://t.example"
        );
    }

    #[test]
    fn declared_plugin_hosts_are_allowed_for_scripts_loaded_at_run_time() {
        assert_eq!(
            set("<p>x</p>", &["cdn.plugin.example"]),
            "script-src 'self' https://cdn.plugin.example"
        );
    }

    #[test]
    fn speculation_rules_get_the_keyword_and_a_hash_and_json_ld_neither() {
        let p = set(
            r#"<script type="speculationrules">{"prerender":[]}</script><script type="application/ld+json">{"a":1}</script>"#,
            &[],
        );
        assert!(
            p.starts_with("script-src 'self' 'inline-speculation-rules' 'sha256-"),
            "{p}"
        );
        assert_eq!(p.matches("sha256-").count(), 1, "{p}");
    }

    #[test]
    fn markup_text_is_not_a_script() {
        // Escaped text in a post, a comment and a style block never counts.
        let p = set(
            "<!-- <script>x</script> --><p>&lt;script&gt;x&lt;/script&gt; onclick=1</p><style>a{content:'<script>'}</style>",
            &[],
        );
        assert_eq!(p, "script-src 'self'");
    }

    #[test]
    fn an_event_handler_or_javascript_url_skips_the_page() {
        for html in [
            r#"<button onclick="go()">x</button>"#,
            r#"<a href="javascript:void(0)">x</a>"#,
            "<img src=x onerror=alert(1)>",
            "<div ONMOUSEOVER = 'x'>",
        ] {
            assert!(matches!(policy(html, &[]), Policy::Skip(_)), "{html}");
        }
        // Attributes that merely start with "on" and are not handlers.
        assert!(matches!(
            policy(r#"<a data-one="x" content="y">x</a>"#, &[]),
            Policy::Set(_)
        ));
    }

    #[test]
    fn the_same_script_twice_is_one_hash_and_a_huge_policy_is_skipped() {
        let two = set("<script>a()</script><script>a()</script>", &[]);
        assert_eq!(two.matches("sha256-").count(), 1);
        let mut many = String::new();
        for i in 0..40 {
            let _ = write!(many, "<script>x{i}()</script>");
        }
        assert!(matches!(policy(&many, &[]), Policy::Skip(_)));
    }

    #[test]
    fn the_hosts_comment_is_taken_off_the_end_and_only_there() {
        let page = format!("<p>x</p>{HOSTS_MARK}a.example,B_bad,b.example-->");
        let (html, hosts) = take_hosts(page);
        assert_eq!(html, "<p>x</p>");
        assert_eq!(hosts, ["a.example", "b.example"]);
        let (same, none) = take_hosts(format!("{HOSTS_MARK}a.example--> tail"));
        assert!(none.is_empty());
        assert!(same.ends_with("tail"));
    }
}
