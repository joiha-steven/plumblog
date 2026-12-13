//! The reader pages' script policy (docs/decisions/2026-12-10-reader-script-policy.md): a
//! `script-src` built from the markup the theme, the plugins and core printed, so a script that
//! is not in it does not run. Inline scripts are allowed by hash, external ones by origin
//! (`'self'` for the site's own files), plus the hosts the enabled plugins declare and the
//! Turnstile script when the comment form uses it. Text from authors and readers (a post's
//! body, a comment) arrives between the renderer's `UNTRUSTED` marks and is never read for
//! scripts. The policy always applies: an inline handler, a `javascript:` URL or a script in an
//! `<svg>` simply does not run, and the caller logs a note so the owner can see why.
//!
//! A `frame-src` rides along (docs/decisions/2026-12-13-embeds-plugin.md): the site's own
//! pages, the origins of `<iframe src>` the trusted markup prints, the frame hosts the enabled
//! plugins declare for the options they have on, and Turnstile's when the comment form uses
//! it. An enabled plugin holding the owner's own code (`frames_any`) may frame anything, so its
//! pages get no `frame-src`, as before. Pure.

use plumblog_auth::{base64url, sha256::sha256};
use plumblog_render::{UNTRUSTED_CLOSE, UNTRUSTED_OPEN};
use std::fmt::Write as _;

/// Written by the renderer at the very end of a page when enabled plugins declare hosts
/// (`<!--pb-script-hosts:a.example,b.example|f.example-->`: script hosts, then frame hosts or
/// `*` for any); [`take_hosts`] removes it before anything is served or stored.
pub const HOSTS_MARK: &str = plumblog_render::SCRIPT_HOSTS_MARK;
/// The header that carries the policy (`script-src`, then any `frame-src`) from the render to
/// entry.mjs (and through the Cache API and the R2 copy); entry.mjs adds it to the
/// Content-Security-Policy and never sends it. The name predates `frame-src`; copies stored
/// before it carry `script-src` alone, which leaves frames open as they were.
pub const HEADER: &str = "x-plumblog-script-src";
/// R2 keeps 2 KiB of custom metadata per object: a page whose policy is longer is kept in the
/// Cache API (headers) and rendered again on an R2 miss, but gets no R2 copy ([`too_long_for_r2`]).
const MAX_LEN: usize = 1200;

/// Whether the page's policy cannot ride in an R2 copy's metadata, so it gets no R2 copy.
pub fn too_long_for_r2(policy: Option<&String>) -> bool {
    policy.is_some_and(|p| p.len() > MAX_LEN)
}

/// What the policy came to.
#[derive(Debug, PartialEq, Eq)]
pub enum Policy {
    /// The directive to add to the page's CSP, and what in the page will not run under it (for
    /// the log).
    Set(String, Vec<String>),
}

/// What Turnstile's widget loads on a comment form that uses it (core's `comments.js`).
const TURNSTILE: &str = "https://challenges.cloudflare.com";

/// The frames a page may hold beyond its own markup's.
#[derive(Debug, PartialEq, Eq)]
pub enum Frames {
    /// These hosts (plus the markup's iframes, the site and Turnstile).
    Hosts(Vec<String>),
    /// Anything: no `frame-src` at all.
    Any,
}

/// What the renderer's hosts comment declared.
#[derive(Debug, PartialEq, Eq)]
pub struct Declared {
    pub scripts: Vec<String>,
    pub frames: Frames,
}

impl Default for Declared {
    fn default() -> Self {
        Self {
            scripts: Vec::new(),
            frames: Frames::Hosts(Vec::new()),
        }
    }
}

fn host_list(l: &str) -> Vec<String> {
    l.split(',')
        .filter(|h| valid_host(h))
        .map(str::to_owned)
        .collect()
}

/// `html` without the trailing hosts comment, and the hosts it named.
pub fn take_hosts(mut html: String) -> (String, Declared) {
    let Some(at) = html.rfind(HOSTS_MARK) else {
        return (html, Declared::default());
    };
    let Some(list) = html[at + HOSTS_MARK.len()..].strip_suffix("-->") else {
        // Not the renderer's comment (nothing follows it like that): leave the page whole.
        return (html, Declared::default());
    };
    let (scripts, frames) = list.split_once('|').unwrap_or((list, ""));
    let declared = Declared {
        scripts: host_list(scripts),
        frames: if frames == "*" {
            Frames::Any
        } else {
            Frames::Hosts(host_list(frames))
        },
    };
    html.truncate(at);
    (html, declared)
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
    let (body, declared) = take_hosts(body);
    if !content_type.starts_with("text/html") {
        return Ok((body, None));
    }
    match policy(&body, &declared.scripts, &declared.frames) {
        Policy::Set(p, notes) => {
            for n in notes {
                worker::console_warn!("reader.script_policy_blocked path={path} what={n}");
            }
            h.set(HEADER, &p)?;
            Ok((body, Some(p)))
        }
    }
}

/// The policy for a rendered page.
pub fn policy(html: &str, declared: &[String], frames: &Frames) -> Policy {
    let mut hashes: Vec<String> = Vec::new();
    let mut origins: Vec<String> = Vec::new();
    let mut frame_origins: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut speculation = false;
    let mut svg = 0usize;
    let b = html.as_bytes();
    let mut i = 0;
    while let Some(at) = html[i..].find('<').map(|p| p + i) {
        i = at + 1;
        if html[at..].starts_with(UNTRUSTED_OPEN) {
            // Authors' and readers' text: nothing in it is read.
            i = html[at..]
                .find(UNTRUSTED_CLOSE)
                .map_or(b.len(), |p| at + p + UNTRUSTED_CLOSE.len());
            continue;
        }
        if html[at..].starts_with("<!--") {
            i = html[at..].find("-->").map_or(b.len(), |p| at + p + 3);
            continue;
        }
        if b[at..]
            .get(..5)
            .is_some_and(|x| x.eq_ignore_ascii_case(b"</svg"))
        {
            svg = svg.saturating_sub(1);
            continue;
        }
        let Some(tag) = Tag::parse(html, at) else {
            continue;
        };
        i = tag.end;
        if tag.is("svg") && !html[..tag.end].ends_with("/>") {
            svg += 1;
        }
        if tag
            .attr("data-turnstile")
            .is_some_and(|k| !k.trim().is_empty())
        {
            origins.push(TURNSTILE.to_owned());
            frame_origins.push(TURNSTILE.to_owned());
        }
        if tag.is("iframe") {
            // The site's own frames are `'self'`; a src that is no http(s) URL adds nothing.
            frame_origins.extend(tag.attr("src").and_then(origin));
        }
        if tag.is("script") {
            let close = find_ci(html, "</script", tag.end).unwrap_or(b.len());
            match script(&tag, &html[tag.end..close]) {
                // An svg script's text is read differently (entities, CDATA): no hash to trust.
                Script::Inline(_) | Script::Speculation(_) if svg > 0 => {
                    notes.push("a script inside <svg>".to_owned());
                }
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
            notes.push(format!("{what} in <{}>", tag.name));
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
    if let Frames::Hosts(hosts) = frames {
        frame_origins.extend(hosts.iter().map(|h| format!("https://{h}")));
        frame_origins.sort();
        frame_origins.dedup();
        p.push_str("; frame-src 'self'");
        for o in &frame_origins {
            p.push(' ');
            p.push_str(o);
        }
    }
    notes.sort();
    notes.dedup();
    Policy::Set(p, notes)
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

/// The origin a script or frame URL loads from, `None` for the site's own files (covered by
/// `'self'`).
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
        match policy(html, &hosts, &Frames::Any) {
            Policy::Set(p, _) => p,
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

    fn notes(html: &str) -> Vec<String> {
        match policy(html, &[], &Frames::Any) {
            Policy::Set(_, n) => n,
        }
    }

    #[test]
    fn an_event_handler_or_javascript_url_is_blocked_and_noted_never_allowed() {
        for html in [
            r#"<button onclick="go()">x</button>"#,
            r#"<a href="javascript:void(0)">x</a>"#,
            "<img src=x onerror=alert(1)>",
            "<div ONMOUSEOVER = 'x'>",
        ] {
            assert_eq!(set(html, &[]), "script-src 'self'", "{html}");
            assert_eq!(notes(html).len(), 1, "{html}");
        }
        // Attributes that merely start with "on" and are not handlers.
        assert!(notes(r#"<a data-one="x" content="y">x</a>"#).is_empty());
    }

    #[test]
    fn nothing_between_the_untrusted_marks_is_read() {
        let page = format!(
            "<p>a</p>{UNTRUSTED_OPEN}<script>evil()</script><img src=x onerror=1><script src=https://evil.example/x.js></script>{UNTRUSTED_CLOSE}<script>ok()</script>"
        );
        let p = set(&page, &[]);
        assert_eq!(p.matches("sha256-").count(), 1, "{p}");
        assert!(!p.contains("evil"), "{p}");
        assert!(notes(&page).is_empty());
        // The mark is matched exactly, the way the renderer defuses it: another case closes nothing.
        let upper = format!(
            "{UNTRUSTED_OPEN}<script>a()</script><!--/PB-U--><script>b()</script>{UNTRUSTED_CLOSE}<script>c()</script>"
        );
        assert_eq!(set(&upper, &[]).matches("sha256-").count(), 1);
        // Never closed: the rest of the page is untrusted too.
        let open = format!("{UNTRUSTED_OPEN}<script>a()</script>");
        assert_eq!(set(&open, &[]), "script-src 'self'");
    }

    #[test]
    fn a_script_inside_svg_is_not_hashed() {
        let page = "<svg><script>a()</script></svg><script>b()</script><svg/><script>c()</script>";
        let p = set(page, &[]);
        assert_eq!(p.matches("sha256-").count(), 2, "{p}");
        assert_eq!(notes(page), ["a script inside <svg>"]);
    }

    #[test]
    fn the_comment_form_with_turnstile_allows_its_script_and_one_without_does_not() {
        let with = r#"<form class="comments-form" data-turnstile="0x4AAA"></form>"#;
        assert_eq!(
            set(with, &[]),
            "script-src 'self' https://challenges.cloudflare.com"
        );
        assert_eq!(
            set(r#"<form data-turnstile=""></form>"#, &[]),
            "script-src 'self'"
        );
    }

    #[test]
    fn the_same_script_twice_is_one_hash_and_a_huge_policy_is_skipped() {
        let two = set("<script>a()</script><script>a()</script>", &[]);
        assert_eq!(two.matches("sha256-").count(), 1);
        let mut many = String::new();
        for i in 0..40 {
            let _ = write!(many, "<script>x{i}()</script>");
        }
        assert!(
            too_long_for_r2(Some(&set(&many, &[]))),
            "over R2's metadata limit, still a policy"
        );
    }

    #[test]
    fn the_hosts_comment_is_taken_off_the_end_and_only_there() {
        let page = format!("<p>x</p>{HOSTS_MARK}a.example,B_bad,b.example-->");
        let (html, hosts) = take_hosts(page);
        assert_eq!(html, "<p>x</p>");
        assert_eq!(hosts.scripts, ["a.example", "b.example"]);
        assert_eq!(hosts.frames, Frames::Hosts(Vec::new()));
        let (same, none) = take_hosts(format!("{HOSTS_MARK}a.example--> tail"));
        assert_eq!(none, Declared::default());
        assert!(same.ends_with("tail"));
        let (_, both) = take_hosts(format!("<p>x</p>{HOSTS_MARK}a.example|f.example,Bad\"-->"));
        assert_eq!(both.scripts, ["a.example"]);
        assert_eq!(both.frames, Frames::Hosts(vec!["f.example".to_owned()]));
        let (_, any) = take_hosts(format!("<p>x</p>{HOSTS_MARK}|*-->"));
        assert_eq!(
            any,
            Declared {
                scripts: Vec::new(),
                frames: Frames::Any
            }
        );
    }

    fn frames(html: &str, hosts: &[&str]) -> String {
        let hosts = Frames::Hosts(hosts.iter().map(|h| (*h).to_owned()).collect());
        match policy(html, &[], &hosts) {
            Policy::Set(p, _) => p
                .split_once("; ")
                .map(|(_, f)| f.to_owned())
                .unwrap_or_default(),
        }
    }

    #[test]
    fn frames_are_the_site_its_markup_and_the_declared_hosts_only() {
        assert_eq!(frames("<p>x</p>", &[]), "frame-src 'self'");
        assert_eq!(
            frames(
                r#"<iframe src="https://Maps.example/x"></iframe><iframe src="/own"></iframe><iframe src="about:blank"></iframe>"#,
                &["www.youtube-nocookie.com"]
            ),
            "frame-src 'self' https://maps.example https://www.youtube-nocookie.com"
        );
        // Text from authors and readers never opens a frame.
        let untrusted = format!(
            "{UNTRUSTED_OPEN}<iframe src=\"https://evil.example/\"></iframe>{UNTRUSTED_CLOSE}"
        );
        assert_eq!(frames(&untrusted, &[]), "frame-src 'self'");
        // Turnstile's widget is a frame on its own host.
        assert_eq!(
            frames(r#"<form data-turnstile="0x4AAA"></form>"#, &[]),
            "frame-src 'self' https://challenges.cloudflare.com"
        );
    }

    #[test]
    fn a_plugin_that_may_frame_anything_leaves_frames_open() {
        let Policy::Set(p, _) = policy(
            "<iframe src=\"https://a.example\"></iframe>",
            &[],
            &Frames::Any,
        );
        assert!(!p.contains("frame-src"), "{p}");
    }
}
