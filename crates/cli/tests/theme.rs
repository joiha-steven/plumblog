//! `blog theme new | check | dev` and `blog plugin check` against real folders in a temp dir.

use plumblog_cli::text::{Code, Text};
use plumblog_cli::theme::check::{check_plugin, check_theme};
use plumblog_cli::theme::files::DirFiles;
use plumblog_cli::theme::finding::{Finding, Kind, Level};
use plumblog_cli::theme::{self, dev};
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

fn en() -> Text {
    Text::new("en")
}

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!(
            "plumblog-theme-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A fresh copy of the default theme in a temp folder, made by `blog theme new`.
fn fresh_theme(name: &str) -> (Temp, PathBuf) {
    let t = Temp::new();
    let dir = t.0.join(name);
    theme::new(&en(), &dir, None).unwrap();
    (t, dir)
}

fn findings(dir: &Path) -> Vec<Finding> {
    check_theme(&DirFiles::read(dir).unwrap())
}

fn has(f: &[Finding], kind: Kind, file: &str, line: Option<usize>) -> bool {
    f.iter()
        .any(|x| x.kind == kind && x.file == file && (line.is_none() || x.line == line))
}

/// The 1-based line of `rel` that starts with `start`.
fn line_with(dir: &Path, rel: &str, start: &str) -> Option<usize> {
    let s = std::fs::read_to_string(dir.join(rel)).unwrap();
    s.lines().position(|l| l.starts_with(start)).map(|n| n + 1)
}

fn edit(dir: &Path, rel: &str, f: impl FnOnce(String) -> String) {
    let p = dir.join(rel);
    let old = std::fs::read_to_string(&p).unwrap();
    std::fs::write(p, f(old)).unwrap();
}

#[test]
fn new_copies_a_loadable_theme() {
    let (_t, dir) = fresh_theme("my-theme");
    let manifest = std::fs::read_to_string(dir.join("theme.toml")).unwrap();
    assert!(manifest.contains("name = \"my-theme\""), "{manifest}");
    assert!(dir.join("assets/fonts/inter-latin.woff2").is_file());
    // Same bytes as the repo's theme, apart from theme.toml.
    for rel in [
        "style.css",
        "templates/base.html",
        "assets/fonts/inter-latin.woff2",
    ] {
        assert_eq!(
            std::fs::read(dir.join(rel)).unwrap(),
            std::fs::read(repo().join("themes/spring").join(rel)).unwrap(),
            "{rel}"
        );
    }
    let out = theme::check_theme(&en(), &dir).unwrap();
    assert!(out.contains("No problems found"), "{out}");
    assert!(findings(&dir).is_empty());
}

#[test]
fn new_uses_the_name_flag_and_refuses_bad_names() {
    let t = Temp::new();
    theme::new(&en(), &t.0.join("a"), Some("other-name")).unwrap();
    let m = std::fs::read_to_string(t.0.join("a/theme.toml")).unwrap();
    assert!(m.contains("name = \"other-name\""));
    let (code, _) = theme::new(&en(), &t.0.join("b"), Some("Bad Name")).unwrap_err();
    assert_eq!(code, Code::ThemeNameInvalid);
    assert!(!t.0.join("b").exists());
}

#[test]
fn new_refuses_a_folder_that_is_not_empty() {
    let t = Temp::new();
    std::fs::write(t.0.join("keep.txt"), "mine").unwrap();
    let (code, msg) = theme::new(&en(), &t.0, Some("x")).unwrap_err();
    assert_eq!(code, Code::ThemeDirNotEmpty, "{msg}");
    assert_eq!(
        std::fs::read_to_string(t.0.join("keep.txt")).unwrap(),
        "mine"
    );
    // An empty folder is fine.
    let empty = t.0.join("empty");
    std::fs::create_dir(&empty).unwrap();
    theme::new(&en(), &empty, Some("x")).unwrap();
}

#[test]
fn new_refuses_a_folder_inside_the_plumblog_checkout() {
    let t = Temp::new();
    // A stand-in for a checkout: the two files that mark the workspace.
    for f in ["crates/cli/Cargo.toml", "themes/spring/theme.toml"] {
        let p = t.0.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "").unwrap();
    }
    for dir in [t.0.join("themes/mine"), t.0.join("deep/er/mine")] {
        let (code, _) = theme::new(&en(), &dir, Some("mine")).unwrap_err();
        assert_eq!(code, Code::ThemeDirTracked, "{}", dir.display());
        assert!(!dir.exists());
    }
    // The real checkout too, reached through `..`.
    let (code, _) =
        theme::new(&en(), &repo().join("themes/../zz-never-made"), Some("x")).unwrap_err();
    assert_eq!(code, Code::ThemeDirTracked);
}

#[test]
fn check_passes_the_default_theme() {
    let out = theme::check_theme(&en(), &repo().join("themes/spring")).unwrap();
    assert!(out.contains("No problems found"), "{out}");
}

#[test]
fn check_warns_when_series_html_is_missing_and_still_passes() {
    let (_t, dir) = fresh_theme("t");
    std::fs::remove_file(dir.join("templates/series.html")).unwrap();
    let f = findings(&dir);
    assert!(
        has(
            &f,
            Kind::ThemeTemplateDefault,
            "templates/series.html",
            None
        ),
        "{f:?}"
    );
    let out = theme::check_theme(&en(), &dir).unwrap();
    assert!(
        out.contains("series.html"),
        "a warning, not a failure: {out}"
    );
}

#[test]
fn check_flags_a_template_error_with_file_and_line() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "templates/home.html", |s| {
        format!("{s}\n{{% for x in %}}\n")
    });
    let f = findings(&dir);
    let line = std::fs::read_to_string(dir.join("templates/home.html"))
        .unwrap()
        .lines()
        .position(|l| l.contains("for x in"))
        .unwrap()
        + 1;
    assert!(
        has(&f, Kind::ThemeTemplate, "templates/home.html", Some(line)),
        "{f:?}"
    );
    let (code, msg) = theme::check_theme(&en(), &dir).unwrap_err();
    assert_eq!(code, Code::ThemeCheckFailed);
    assert!(
        msg.contains(&format!("templates/home.html:{line}")),
        "{msg}"
    );
    assert!(msg.contains("Fix:"), "{msg}");
}

#[test]
fn check_flags_an_error_that_only_shows_when_a_page_renders() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "templates/404.html", |s| {
        format!("{s}\n{{{{ nothing_here() }}}}\n")
    });
    let f = findings(&dir);
    assert!(
        f.iter()
            .any(|x| x.kind == Kind::ThemeTemplate && x.level == Level::Error),
        "{f:?}"
    );
}

/// A static page takes branches of its own, on its page and as a search row: both render.
#[test]
fn check_renders_a_static_page() {
    for (file, before) in [
        ("templates/post.html", "{{ slot(\"before_post\") }}"),
        ("templates/entry.html", "<p class=\"meta\">"),
    ] {
        let (_t, dir) = fresh_theme("t");
        edit(&dir, file, |s| {
            assert!(s.contains(before), "{file}");
            let broken = "{% if post.is_page %}{{ nothing_here() }}{% endif %}";
            s.replacen(before, &format!("{before}{broken}"), 1)
        });
        let f = findings(&dir);
        assert!(
            f.iter()
                .any(|x| x.kind == Kind::ThemeTemplate && x.level == Level::Error),
            "{file}: {f:?}"
        );
    }
}

#[test]
fn check_flags_a_missing_dark_token() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "theme.toml", |s| {
        let (head, dark) = s.split_once("[colors.dark]").unwrap();
        let dark = dark
            .lines()
            .filter(|l| !l.starts_with("syn-punct"))
            .collect::<Vec<_>>()
            .join(
                "
",
            );
        format!("{head}[colors.dark]{dark}")
    });
    let f = findings(&dir);
    let want = std::fs::read_to_string(dir.join("theme.toml"))
        .unwrap()
        .lines()
        .position(|l| l.starts_with("syn-punct"))
        .unwrap()
        + 1;
    assert!(
        has(&f, Kind::ThemeDarkToken, "theme.toml", Some(want)),
        "{f:?}"
    );
}

#[test]
fn check_flags_low_contrast_in_either_mode() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "theme.toml", |s| {
        let (head, dark) = s.split_once("[colors.dark]").unwrap();
        format!(
            "{head}[colors.dark]{}",
            dark.replacen("text-2 = \"#a3999f\"", "text-2 = \"#3a3338\"", 1)
        )
    });
    let f = findings(&dir);
    let hit = f
        .iter()
        .find(|x| x.kind == Kind::ThemeContrast)
        .unwrap_or_else(|| panic!("{f:?}"));
    assert_eq!(hit.file, "theme.toml");
    assert!(
        hit.args.contains(&("mode", "dark".to_owned()))
            && hit.args.contains(&("fg", "text-2".to_owned()))
    );
    assert!(hit.line.is_some());

    // The owner-changeable accent is checked at its default too.
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "theme.toml", |s| {
        s.replace(
            "default = { light = \"#8a2d6f\"",
            "default = { light = \"#f0c0e0\"",
        )
    });
    let f = findings(&dir);
    assert!(f.iter().any(|x| x.kind == Kind::ThemeContrast && x.args.contains(&("fg", "accent".to_owned()))), "{f:?}");
}

#[test]
fn check_flags_a_style_palette_below_aa() {
    // Book names its own paper and ink in styles/book.css; a muted ink too pale to read on
    // its paper is reported at that sheet's line, in the mode that fails.
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "styles/book.css", |s| {
        s.replacen(
            "--c-text-2: light-dark(#6b5a46,",
            "--c-text-2: light-dark(#b8a68e,",
            1,
        )
    });
    let f = findings(&dir);
    let hit = f
        .iter()
        .find(|x| {
            x.kind == Kind::ThemeStyleContrast && x.args.contains(&("fg", "text-2".to_owned()))
        })
        .unwrap_or_else(|| panic!("{f:?}"));
    assert_eq!(hit.file, "styles/book.css");
    assert_eq!(hit.line, Some(14));
    assert!(hit.args.contains(&("mode", "light".to_owned())), "{hit:?}");
    assert!(
        !f.iter()
            .any(|x| x.kind == Kind::ThemeStyleContrast
                && x.args.contains(&("mode", "dark".to_owned()))),
        "{f:?}"
    );

    // A palette color the check cannot read is a warning, not a silent pass.
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "styles/book.css", |s| {
        s.replacen(
            "--c-accent: light-dark(#8c2f1b, #e2a58a);",
            "--c-accent: color-mix(in srgb, red, blue);",
            1,
        )
    });
    let f = findings(&dir);
    assert!(
        f.iter().any(|x| x.kind == Kind::ThemeStyleColor
            && x.level == Level::Warning
            && x.args.contains(&("name", "accent".to_owned()))),
        "{f:?}"
    );
}

#[test]
fn check_flags_a_callout_color_that_cannot_be_read_on_surface() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "theme.toml", |s| {
        let (head, dark) = s.split_once("[colors.dark]").unwrap();
        format!(
            "{head}[colors.dark]{}",
            dark.replacen(
                "callout-caution = \"#f4a39b\"",
                "callout-caution = \"#5a2020\"",
                1
            )
        )
    });
    let f = findings(&dir);
    assert!(
        f.iter().any(|x| x.kind == Kind::ThemeContrast
            && x.args.contains(&("fg", "callout-caution".to_owned()))
            && x.args.contains(&("bg", "surface".to_owned()))),
        "{f:?}"
    );
}

#[test]
fn check_flags_a_highlighter_color_text_cannot_be_read_on() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "theme.toml", |s| {
        let (head, dark) = s.split_once("[colors.dark]").unwrap();
        format!(
            "{head}[colors.dark]{}",
            dark.replacen("mark-pink = \"#5a2448\"", "mark-pink = \"#e8b0d0\"", 1)
        )
    });
    let f = findings(&dir);
    let want = std::fs::read_to_string(dir.join("theme.toml"))
        .unwrap()
        .lines()
        .position(|l| l.starts_with("mark-pink = \"#e8b0d0\""))
        .unwrap()
        + 1;
    let hit = f
        .iter()
        .find(|x| x.kind == Kind::ThemeContrast)
        .unwrap_or_else(|| panic!("{f:?}"));
    assert!(
        hit.args.contains(&("bg", "mark-pink".to_owned())),
        "{hit:?}"
    );
    assert_eq!(hit.line, Some(want));
    // The accent on a highlighter color too: this yellow keeps text readable (5.78:1) but
    // not the default dark accent (3.82:1).
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "theme.toml", |s| {
        let (head, dark) = s.split_once("[colors.dark]").unwrap();
        format!(
            "{head}[colors.dark]{}",
            dark.replacen("mark-yellow = \"#4f3608\"", "mark-yellow = \"#5a4a12\"", 1)
        )
    });
    let f = findings(&dir);
    let on_yellow = |fg: &str| {
        f.iter().any(|x| {
            x.kind == Kind::ThemeContrast
                && x.args.contains(&("fg", fg.to_owned()))
                && x.args.contains(&("bg", "mark-yellow".to_owned()))
        })
    };
    assert!(on_yellow("accent"), "{f:?}");
    assert!(!on_yellow("text"), "{f:?}");
}

#[test]
fn check_flags_css_over_the_budget() {
    let (_t, dir) = fresh_theme("t");
    // Distinct rules, so it does not compress away.
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut css = String::new();
    while css.len() < 120_000 {
        x = x
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        writeln!(
            css,
            ".c{x:x}{{margin:{}px {}px;padding:{}px}}\n",
            x % 97,
            (x >> 8) % 89,
            (x >> 16) % 83
        )
        .unwrap();
    }
    edit(&dir, "style.css", |s| format!("{s}\n{css}"));
    let f = findings(&dir);
    assert!(
        has(&f, Kind::ThemeCssSize, "style.css", None),
        "{:?}",
        f.iter().map(|x| x.kind).collect::<Vec<_>>()
    );
}

#[test]
fn check_refuses_secrets_and_stray_files() {
    let (_t, dir) = fresh_theme("t");
    std::fs::write(dir.join(".env"), "CLOUDFLARE_API_TOKEN=x\n").unwrap();
    std::fs::write(dir.join("assets/deploy.pem"), "x").unwrap();
    std::fs::write(dir.join("assets/my-secret.js"), "x").unwrap();
    std::fs::write(dir.join("notes.txt"), "todo").unwrap();
    std::fs::write(dir.join("assets/admin.css"), "body{}").unwrap();
    edit(&dir, "style.css", |s| {
        format!("{s}\n/* old token: Ab1Cd2Ef3Gh4Ij5Kl6Mn7Op8Qr9St0UvWxYz1234 */\n")
    });
    edit(&dir, "assets/spring.js", |s| {
        format!("{s}\n// -----BEGIN RSA PRIVATE KEY-----\n")
    });
    let f = findings(&dir);
    for file in [".env", "assets/deploy.pem", "assets/my-secret.js"] {
        assert!(has(&f, Kind::FileSecretName, file, None), "{file}: {f:?}");
    }
    assert!(has(&f, Kind::FileStray, "notes.txt", None), "{f:?}");
    assert!(has(&f, Kind::FileAdmin, "assets/admin.css", None), "{f:?}");
    let css_lines = std::fs::read_to_string(dir.join("style.css"))
        .unwrap()
        .lines()
        .count();
    assert!(
        has(&f, Kind::FileSecretContent, "style.css", Some(css_lines)),
        "{f:?}"
    );
    assert!(
        f.iter()
            .any(|x| x.kind == Kind::FileSecretContent && x.file == "assets/spring.js")
    );
    // Each is an error and the command fails, naming the file in the output.
    let (code, msg) = theme::check_theme(&en(), &dir).unwrap_err();
    assert_eq!(code, Code::ThemeCheckFailed);
    assert!(
        msg.contains("file.secret_name") && msg.contains(".env"),
        "{msg}"
    );
}

#[test]
fn check_warns_without_failing_for_hard_coded_text_and_colors() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "templates/404.html", |s| {
        format!("{s}\n<p>Sorry about that</p>\n")
    });
    edit(&dir, "style.css", |s| {
        format!("{s}\nbody.x {{ color: #123456; }}\n")
    });
    let f = findings(&dir);
    assert!(
        f.iter().any(|x| x.kind == Kind::TextHard
            && x.level == Level::Warning
            && x.file == "templates/404.html"),
        "{f:?}"
    );
    assert!(
        f.iter().any(|x| x.kind == Kind::ThemeHardColor
            && x.level == Level::Warning
            && x.file == "style.css"),
        "{f:?}"
    );
    let out = theme::check_theme(&en(), &dir).unwrap();
    assert!(
        out.contains("warning [text.hard_coded] templates/404.html:"),
        "{out}"
    );
}

#[test]
fn check_fails_a_template_id_without_an_underscore() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "templates/404.html", |s| {
        format!(
            "{s}\n<div id=\"notes\"></div><div id=\"ok_id\"></div><div id=\"row_{{{{ 1 }}}}\"></div>\n"
        )
    });
    let f = findings(&dir);
    let hits: Vec<_> = f.iter().filter(|x| x.kind == Kind::ThemeIdName).collect();
    assert_eq!(hits.len(), 1, "{f:?}");
    assert_eq!(hits[0].level, Level::Error);
    assert_eq!(hits[0].file, "templates/404.html");
    assert!(hits[0].line.is_some());
    let out = theme::check_theme(&en(), &dir).unwrap_err().1; // a failing check
    assert!(
        out.contains("[theme.id_underscore] templates/404.html:"),
        "{out}"
    );
    assert!(out.contains("\"notes\""), "{out}");
}

#[test]
fn core_anchors_need_no_underscore_but_lookalikes_do() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "templates/404.html", |s| {
        format!(
            "{s}\n<section id=\"comments\"></section><li id=\"c12\"></li><li id=\"c{{{{ 1 }}}}\"></li>\n\
             <p id=\"comment\"></p><p id=\"c12x\"></p><p id=\"comments-1\"></p>\n"
        )
    });
    let f = findings(&dir);
    let bad: Vec<_> = f
        .iter()
        .filter(|x| x.kind == Kind::ThemeIdName)
        .map(|x| x.args[0].1.clone())
        .collect();
    assert_eq!(bad, ["comment", "c12x", "comments-1"], "{f:?}");
}

#[test]
fn the_default_theme_has_no_id_without_an_underscore() {
    let (_t, dir) = fresh_theme("t");
    let f = findings(&dir);
    assert!(f.iter().all(|x| x.kind != Kind::ThemeIdName), "{f:?}");
}

#[test]
fn check_speaks_vietnamese_with_the_same_codes() {
    let (_t, dir) = fresh_theme("t");
    std::fs::write(dir.join(".env"), "x").unwrap();
    let (code, msg) = theme::check_theme(&Text::new("vi"), &dir).unwrap_err();
    assert_eq!(code, Code::ThemeCheckFailed);
    assert!(
        msg.contains("l\u{1ed7}i [file.secret_name] .env") && msg.contains("C\u{e1}ch s\u{1eed}a:"),
        "{msg}"
    );
}

fn get(port: u16, path: &str, host: &str) -> (String, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let raw = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    (
        head.lines().next().unwrap_or("").to_owned(),
        body.to_owned(),
    )
}

#[test]
fn dev_serves_pages_over_loopback_and_shows_an_edit_on_the_next_request() {
    let (_t, dir) = fresh_theme("t");
    let listener = dev::bind(0).unwrap();
    let port = listener.local_addr().unwrap().port();
    assert!(listener.local_addr().unwrap().ip().is_loopback());
    let (d, text) = (dir.clone(), en());
    let server = std::thread::spawn(move || dev::serve(&listener, &d, &text, Some(8)).unwrap());
    let host = format!("127.0.0.1:{port}");

    let (status, home) = get(port, "/", &host);
    assert!(status.contains("200"), "{status}");
    assert!(
        home.contains("Plum Notes") && home.contains("<!doctype html>"),
        "{home}"
    );
    assert!(!home.contains("edited-marker"));

    edit(&dir, "style.css", |s| {
        format!("{s}\n.edited-marker {{ margin: 0 }}\n")
    });
    let (_, again) = get(port, "/", &host);
    assert!(
        again.contains("edited-marker"),
        "an edit shows on the next request"
    );

    let (status, article) = get(port, "/first-post", &host);
    assert!(
        status.contains("200") && article.contains("First post"),
        "{status}"
    );
    let (status, _) = get(port, "/tag/life", &host);
    assert!(status.contains("200"), "{status}");
    let (status, _) = get(port, "/archive/2025", &host);
    assert!(status.contains("200"), "{status}");
    let (status, _) = get(port, "/nowhere", &host);
    assert!(status.contains("404"), "{status}");
    // Assets come from the folder, and a stranger's Host header is refused (DNS rebinding).
    let (status, _) = get(port, "/_theme/fonts/inter-latin.woff2", &host);
    assert!(status.contains("200"), "{status}");
    let (status, _) = get(port, "/", "evil.example");
    assert!(status.contains("403"), "{status}");
    server.join().unwrap();
}

#[test]
fn dev_shows_the_findings_for_a_broken_theme_and_recovers() {
    let (_t, dir) = fresh_theme("t");
    let listener = dev::bind(0).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (d, text) = (dir.clone(), en());
    let server = std::thread::spawn(move || dev::serve(&listener, &d, &text, Some(3)).unwrap());
    let host = format!("127.0.0.1:{port}");
    let original = std::fs::read_to_string(dir.join("templates/home.html")).unwrap();
    std::fs::write(
        dir.join("templates/home.html"),
        format!("{original}\n{{% for x in %}}\n"),
    )
    .unwrap();
    let (status, page) = get(port, "/", &host);
    assert!(
        status.contains("500")
            && page.contains("theme.template")
            && page.contains("templates/home.html"),
        "{status} {page}"
    );
    std::fs::write(dir.join("templates/home.html"), original).unwrap();
    let (status, _) = get(port, "/", &host);
    assert!(status.contains("200"));
    // Traversal out of assets/ is refused.
    let (status, _) = get(port, "/_theme/../theme.toml", &host);
    assert!(status.contains("404"), "{status}");
    server.join().unwrap();
}

fn has_id(f: &[Finding], id: &str, file: &str) -> bool {
    f.iter().any(|x| x.kind.id() == id && x.file == file)
}

#[test]
fn check_refuses_asset_names_that_are_not_plain() {
    let (_t, dir) = fresh_theme("t");
    for name in ["a b.png", "x#1.png", "100%.png", "caf\u{e9}.png"] {
        std::fs::write(dir.join("assets").join(name), b"x").unwrap();
    }
    std::fs::create_dir(dir.join("assets/my dir")).unwrap();
    std::fs::write(dir.join("assets/my dir/ok.png"), b"x").unwrap();
    std::fs::write(dir.join("assets/fine-name_1.v2.png"), b"x").unwrap();
    let f = findings(&dir);
    for name in [
        "a b.png",
        "x#1.png",
        "100%.png",
        "caf\u{e9}.png",
        "my dir/ok.png",
    ] {
        assert!(
            has_id(&f, "file.asset_name", &format!("assets/{name}")),
            "{name}: {f:#?}"
        );
    }
    assert!(!has_id(&f, "file.asset_name", "assets/fine-name_1.v2.png"));
    let shown = f
        .iter()
        .find(|x| x.kind.id() == "file.asset_name")
        .unwrap()
        .render(&en());
    assert!(shown.contains("A-Z"), "{shown}");
}

#[test]
fn check_reports_assets_referenced_but_missing() {
    let (_t, dir) = fresh_theme("t");
    assert!(
        !findings(&dir)
            .iter()
            .any(|x| x.kind.id() == "theme.asset_missing")
    );
    // post.html is borrowed from the default theme, which loads asset("highlight.js").
    std::fs::remove_file(dir.join("templates/post.html")).unwrap();
    std::fs::remove_file(dir.join("assets/highlight.js")).unwrap();
    // A font of the theme's font set.
    std::fs::remove_file(dir.join("assets/fonts/inter-latin.woff2")).unwrap();
    // The theme's own template and the theme's script list.
    edit(&dir, "templates/home.html", |s| {
        format!("{s}\n<script src=\"{{{{ asset(\"gone.js\") }}}}\"></script>\n")
    });
    edit(&dir, "theme.toml", |s| {
        s.replace(
            "files = [\"assets/spring.js\"]",
            "files = [\"assets/spring.js\", \"assets/extra.js\"]",
        )
    });
    let f = findings(&dir);
    let missing: Vec<(String, String)> = f
        .iter()
        .filter(|x| x.kind.id() == "theme.asset_missing")
        .map(|x| {
            let a = x
                .args
                .iter()
                .find(|(k, _)| *k == "asset")
                .unwrap()
                .1
                .clone();
            (x.file.clone(), a)
        })
        .collect();
    for want in [
        ("templates/post.html", "assets/highlight.js"),
        ("theme.toml", "assets/fonts/inter-latin.woff2"),
        ("templates/home.html", "assets/gone.js"),
        ("theme.toml", "assets/extra.js"),
    ] {
        assert!(
            missing
                .iter()
                .any(|(file, a)| file == want.0 && a == want.1),
            "{want:?} in {missing:#?}"
        );
    }
    assert!(
        f.iter()
            .any(|x| x.kind.id() == "theme.asset_missing" && x.level == Level::Error)
    );
}

#[test]
fn dev_serves_only_the_theme_s_own_assets() {
    let (_t, dir) = fresh_theme("t");
    std::fs::remove_file(dir.join("assets/highlight.js")).unwrap();
    let listener = dev::bind(0).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (d, text) = (dir.clone(), en());
    let server = std::thread::spawn(move || dev::serve(&listener, &d, &text, Some(2)).unwrap());
    let host = format!("127.0.0.1:{port}");
    // The live Worker serves /_theme/<name>/assets/ only: no default theme behind it.
    let (status, _) = get(port, "/_theme/highlight.js", &host);
    assert!(status.contains("404"), "{status}");
    let (status, _) = get(port, "/_theme/spring.js", &host);
    assert!(status.contains("200"), "{status}");
    server.join().unwrap();
}

#[cfg(unix)]
#[test]
fn dev_never_follows_a_symlinked_folder_out_of_assets() {
    let (t, dir) = fresh_theme("t");
    let outside = t.0.join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), "top secret").unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("assets/x")).unwrap();
    std::os::unix::fs::symlink(outside.join("secret.txt"), dir.join("assets/s.txt")).unwrap();
    let listener = dev::bind(0).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (d, text) = (dir.clone(), en());
    let server = std::thread::spawn(move || dev::serve(&listener, &d, &text, Some(3)).unwrap());
    let host = format!("127.0.0.1:{port}");
    for path in ["/_theme/x/secret.txt", "/_theme/s.txt"] {
        let (status, body) = get(port, path, &host);
        assert!(
            status.contains("404") && !body.contains("top secret"),
            "{path}: {status}"
        );
    }
    let (status, _) = get(port, "/_theme/spring.js", &host);
    assert!(status.contains("200"), "{status}");
    server.join().unwrap();
}

const GHP: &str = "ghp_abcdefghijklmnopqrstuvwxyzABCDEFGHIJ";

#[test]
fn check_finds_a_token_in_an_asset_that_is_not_utf8() {
    let (_t, dir) = fresh_theme("t");
    let mut js = b"var s = '\xe9';\n".to_vec();
    js.extend_from_slice(format!("const t = \"{GHP}\";\n").as_bytes());
    std::fs::write(dir.join("assets/app.js"), js).unwrap();
    let f = findings(&dir);
    assert!(has_id(&f, "file.secret_content", "assets/app.js"), "{f:#?}");
}

#[test]
fn check_refuses_an_oversize_text_file_and_still_scans_it() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "locales/en.toml", |s| {
        format!("{s}\n# {}\npad = \"{GHP}\"\n", "x".repeat(5 * 1024 * 1024))
    });
    let f = findings(&dir);
    assert!(has_id(&f, "file.too_large", "locales/en.toml"), "{f:#?}");
    assert!(
        has_id(&f, "file.secret_content", "locales/en.toml"),
        "{f:#?}"
    );
}

#[test]
fn check_and_push_refuse_a_theme_over_the_document_cap() {
    let (_t, dir) = fresh_theme("t");
    let max = plumblog_render::pushed::MAX_DOCUMENT;
    edit(&dir, "locales/en.toml", |s| {
        // Text, not a comment: only values reach the document (a push carries TOML as JSON).
        format!("{s}\n[pad]\nx = \"{}\"\n", "x".repeat(max))
    });
    let f = findings(&dir);
    assert!(
        f.iter()
            .any(|x| x.kind.id() == "theme.too_large" && x.level == Level::Error),
        "{f:#?}"
    );
    let Err((_, why)) = theme::store::build(&dir) else {
        panic!("built a theme over the cap");
    };
    assert!(
        why.words(&en()).contains(&max.to_string()),
        "{}",
        why.words(&en())
    );
}

fn plugin_findings(dir: &Path) -> Vec<Finding> {
    let name = dir.file_name().unwrap().to_string_lossy().into_owned();
    check_plugin(&DirFiles::read(dir).unwrap(), &name)
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}

fn hello() -> (Temp, PathBuf) {
    let t = Temp::new();
    let dir = t.0.join("hello");
    copy_dir(
        &repo().join("crates/render/tests/fixtures/plugins/hello"),
        &dir,
    );
    (t, dir)
}

#[test]
fn plugin_check_passes_the_bundled_plugins_and_the_fixture() {
    let (_t, dir) = hello();
    let out = theme::check_plugin(&en(), &dir).unwrap();
    assert!(out.contains("No problems found"), "{out}");
    for e in std::fs::read_dir(repo().join("plugins")).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            theme::check_plugin(&en(), &p).unwrap_or_else(|e| panic!("{}: {e:?}", p.display()));
        }
    }
}

#[test]
fn plugin_check_flags_a_bad_plugin() {
    // An option type the admin does not have.
    let (_t, dir) = hello();
    edit(&dir, "plugin.toml", |s| {
        s.replace("type = \"short_text\"", "type = \"banana\"")
    });
    let f = plugin_findings(&dir);
    assert!(
        f.iter()
            .any(|x| x.kind == Kind::PluginLoad && x.level == Level::Error),
        "{f:?}"
    );
    let (code, msg) = theme::check_plugin(&en(), &dir).unwrap_err();
    assert_eq!(code, Code::PluginCheckFailed);
    assert!(msg.contains("plugin.load"), "{msg}");

    // `requires` names something that is not a Worker binding; a good one passes.
    let (_t, dir) = hello();
    edit(&dir, "plugin.toml", |s| {
        s.replace("version = ", "requires = [\"stats\"]\nversion = ")
    });
    let f = plugin_findings(&dir);
    assert!(
        f.iter()
            .any(|x| x.kind == Kind::PluginLoad
                && x.render(&en()).contains("not a Worker binding name")),
        "{f:?}"
    );
    let (_t, dir) = hello();
    edit(&dir, "plugin.toml", |s| {
        s.replace("version = ", "requires = [\"STATS\"]\nversion = ")
    });
    assert!(theme::check_plugin(&en(), &dir).is_ok());

    // Fixed text in a partial.
    let (_t, dir) = hello();
    edit(&dir, "partials/footer.html", |s| {
        format!("{s}\n<p>Thanks for reading</p>\n")
    });
    let f = plugin_findings(&dir);
    assert!(
        f.iter().any(|x| x.kind == Kind::TextHard
            && x.level == Level::Error
            && x.file == "partials/footer.html"
            && x.line.is_some()),
        "{f:?}"
    );

    // Files that target the admin, secrets, and files outside the layout.
    let (_t, dir) = hello();
    std::fs::write(dir.join("assets/admin.js"), "x").unwrap();
    std::fs::write(dir.join(".env"), "x").unwrap();
    std::fs::write(dir.join("NOTES.md"), "x").unwrap();
    std::fs::write(dir.join("README.md"), "x").unwrap(); // the one root file a plugin may add
    edit(&dir, "assets/hello.js", |s| {
        format!("{s}\n// ghp_0123456789abcdefghijklmnopqrstuvwxyz\n")
    });
    let f = plugin_findings(&dir);
    assert!(has(&f, Kind::FileAdmin, "assets/admin.js", None), "{f:?}");
    assert!(has(&f, Kind::FileSecretName, ".env", None), "{f:?}");
    assert!(has(&f, Kind::FileStray, "NOTES.md", None), "{f:?}");
    assert!(
        !f.iter().any(|x| x.file == "README.md"),
        "README.md is allowed: {f:?}"
    );
    assert!(
        has(&f, Kind::FileSecretContent, "assets/hello.js", None),
        "{f:?}"
    );

    // A partial that is not valid in a slot (`extends`) fails the load.
    let (_t, dir) = hello();
    std::fs::write(
        dir.join("partials/footer.html"),
        "{% extends \"base.html\" %}",
    )
    .unwrap();
    let f = plugin_findings(&dir);
    assert!(
        f.iter()
            .any(|x| x.kind == Kind::PluginLoad && x.file == "partials/footer.html"),
        "{f:?}"
    );
}

/// The Worker loads JSON only; `blog` converts, so a TOML mistake must reach the author here,
/// naming the file and the line, not as a failure on the site.
#[test]
fn check_names_the_toml_file_and_line_that_does_not_convert() {
    let detail = |f: &[Finding], file: &str| {
        f.iter()
            .find(|x| x.file == file && x.level == Level::Error)
            .map(|x| format!("{x:?}"))
            .unwrap_or_default()
    };
    for (file, bad) in [
        ("theme.toml", "name = \"t\"\nbroken = =\n"),
        ("locales/en.toml", "[a]\nbroken = =\n"),
    ] {
        let (_t, dir) = fresh_theme("t");
        edit(&dir, file, |s| format!("{s}\n{bad}"));
        let f = findings(&dir);
        assert!(
            f.iter()
                .any(|x| x.kind == Kind::ThemeLoad && x.file == file && x.line.is_some()),
            "{file}: {f:#?}"
        );
        assert!(detail(&f, file).contains("TOML parse error"), "{file}");
    }
    // A mistyped manifest value is a type error: the TOML position, not a JSON one.
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "theme.toml", |s| {
        s.replacen("slots = [", "slots = 5\n#[", 1)
    });
    let f = findings(&dir);
    let at = line_with(&dir, "theme.toml", "slots = 5");
    assert!(has(&f, Kind::ThemeLoad, "theme.toml", at), "{f:#?}");
    // Plugins too.
    let (_t, dir) = hello();
    edit(&dir, "plugin.toml", |s| format!("{s}\nbroken = =\n"));
    let f = plugin_findings(&dir);
    assert!(
        f.iter()
            .any(|x| x.kind == Kind::PluginLoad && x.file == "plugin.toml" && x.line.is_some()),
        "{f:#?}"
    );
}

/// A push carries TOML as JSON under `<path>.json`, never as TOML text.
#[test]
fn push_builds_the_pooled_document_without_toml_text() {
    let (_t, dir) = fresh_theme("t");
    let built = theme::store::build(&dir).unwrap_or_else(|e| panic!("{e:?}"));
    // A new theme carries the style typography the pool shrinks, so its document is the pooled
    // shape (api 3); one that shares less than 4 KB of font rules stays at 2.
    assert_eq!(built.doc.api, plumblog_render::THEME_API_POOL);
    assert_eq!(built.doc.api, plumblog_render::api_for(&built.doc.files));
    let files = &built.doc.files;
    assert!(files.contains_key("theme.toml.json") && files.contains_key("locales/en.toml.json"));
    assert!(
        !files
            .keys()
            .any(|p| plumblog_render::convert::json_name(p).is_some()),
        "{files:?}"
    );
    assert!(files["locales/en.toml.json"].starts_with('{'));
}

/// Issue #110: a theme made by `blog theme new` must load from the push document exactly as
/// the Worker loads it (the document carries every file the loader reads).
#[test]
fn push_document_of_a_new_theme_loads_like_the_worker_loads_it() {
    let (_t, dir) = fresh_theme("demo-theme");
    let built = theme::store::build(&dir).unwrap_or_else(|e| panic!("{e:?}"));
    let parsed = plumblog_render::PushedTheme::parse(&built.doc.to_json(), "demo-theme").unwrap();
    let default = plumblog_cli::theme::files::Embedded::default_theme();
    let loaded = plumblog_render::Theme::load(&parsed, Some(&default), Vec::new(), "/_theme");
    if let Err(e) = &loaded {
        panic!("Worker loader refused the pushed theme: {}", e.detail);
    }
    assert_eq!(plumblog_render::pushed::theme_tag(&parsed.hash).len(), 16);
}

/// `check` and `push` carry the same files, so check speaks for what the Worker will load.
#[test]
fn check_document_and_push_document_carry_the_same_files() {
    let (_t, dir) = fresh_theme("demo-theme");
    let built = theme::store::build(&dir).unwrap();
    let listed = DirFiles::read(&dir).unwrap();
    let doc = listed.document();
    assert_eq!(
        doc.keys().copied().collect::<Vec<_>>(),
        built
            .doc
            .files
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>()
    );
    // The font files come from the font set; no font stylesheet is carried.
    assert!(!doc.keys().any(|p| p.starts_with("assets/")));
    assert!(!doc.keys().any(|p| p.contains("woff2")));
}

/// A stylesheet the loader reads from assets/ is not carried: the folder loads, the push
/// document would not, and check must say so.
#[test]
fn check_fails_on_a_file_the_push_document_lacks() {
    let (_t, dir) = fresh_theme("demo-theme");
    std::fs::write(dir.join("assets/book.css"), "body { margin: 0 }\n").unwrap();
    edit(&dir, "theme.toml", |s| {
        s.replace("styles/writer.css", "assets/book.css")
    });
    let f = findings(&dir);
    let hit = f
        .iter()
        .find(|x| x.kind.id() == "theme.push_document")
        .unwrap_or_else(|| panic!("{f:#?}"));
    assert_eq!(hit.level, Level::Error);
    let words = hit.render(&en());
    assert!(words.contains("assets/book.css is missing"), "{words}");
    // In Vietnamese it names the file and no longer says it in English.
    let vi = hit.render(&Text::new("vi"));
    assert!(
        vi.contains("assets/book.css") && !vi.contains("is missing"),
        "{vi}"
    );
}

/// Push refuses a carried file that is not UTF-8; check must say so too.
#[test]
fn check_fails_on_a_carried_file_that_is_not_utf8() {
    let (_t, dir) = fresh_theme("demo-theme");
    std::fs::write(dir.join("style.css"), b"a{}\xff").unwrap();
    assert!(theme::store::build(&dir).is_err());
    let f = findings(&dir);
    let hit = f
        .iter()
        .find(|x| x.kind.id() == "file.not_text" && x.file == "style.css")
        .unwrap_or_else(|| panic!("{f:#?}"));
    assert_eq!(hit.level, Level::Error);
    for text in [en(), Text::new("vi")] {
        assert!(!hit.render(&text).is_empty());
    }
}

/// Rewrites the `core_css` line the copy of the default theme comes with.
fn set_core_css(dir: &Path, value: &str) {
    edit(dir, "theme.toml", |s| {
        let line = "core_css = [\"motion\", \"text\", \"layout\", \"gallery\", \"comments\"]\n";
        assert!(s.contains(line), "{s}");
        s.replacen(line, &format!("core_css = {value}\n"), 1)
    });
}

/// The blog skips the name; the check refuses it, so a typo never ships unnoticed.
#[test]
fn check_fails_on_an_unknown_core_sheet_and_names_the_known_ones() {
    let (_t, dir) = fresh_theme("t");
    set_core_css(&dir, "[\"motion\", \"nope\"]");
    let f = findings(&dir);
    let hit = f.iter().find(|x| x.kind == Kind::ThemeCoreCss);
    let hit = hit.unwrap_or_else(|| panic!("{f:#?}"));
    assert_eq!(hit.level, Level::Error);
    let shown = hit.render(&en());
    assert!(
        shown.contains("`nope`") && shown.contains("motion"),
        "{shown}"
    );
    assert!(!f.iter().any(|x| x.kind == Kind::ThemeLoad), "{f:#?}");
}

/// The sheet is added at load, so the pushed document only has to carry the manifest key.
#[test]
fn a_pushed_theme_that_asks_for_motion_gets_the_sheet() {
    let (_t, dir) = fresh_theme("demo-theme");
    set_core_css(&dir, "[\"motion\"]");
    let built = theme::store::build(&dir).unwrap_or_else(|e| panic!("{e:?}"));
    let parsed = plumblog_render::PushedTheme::parse(&built.doc.to_json(), "demo-theme").unwrap();
    let default = plumblog_cli::theme::files::Embedded::default_theme();
    let loaded = plumblog_render::Theme::load(&parsed, Some(&default), Vec::new(), "/_theme")
        .unwrap_or_else(|e| panic!("{}", e.detail));
    assert!(loaded.css().contains("--dur-1:120ms"), "{}", loaded.css());
}

#[test]
fn literal_motion_is_an_error_only_for_a_theme_with_the_core_sheet() {
    let (_t, dir) = fresh_theme("t");
    // The copy of the default theme is clean as it comes.
    let f = findings(&dir);
    assert!(!f.iter().any(|x| x.kind == Kind::ThemeMotion), "{f:#?}");
    std::fs::write(
        dir.join("styles/zz.css"),
        ":root { --dur-1: 90ms; --ease: linear; --state: 1s ease; }\na {\n  transition: color 1s;\n}\n",
    )
    .unwrap();
    let only = |dir: &Path| {
        let mut hits = findings(dir);
        hits.retain(|x| x.kind == Kind::ThemeMotion);
        assert_eq!(hits.len(), 1, "{hits:#?}");
        assert_eq!(
            (hits[0].file.as_str(), hits[0].line),
            ("styles/zz.css", Some(3))
        );
        hits[0].level
    };
    assert_eq!(only(&dir), Level::Error);
    let (code, out) = theme::check_theme(&en(), &dir).unwrap_err();
    assert_eq!(code, Code::ThemeCheckFailed);
    assert!(
        out.contains("error [theme.motion] styles/zz.css:3: Fixed motion value 1s"),
        "{out}"
    );
    edit(&dir, "theme.toml", |s| {
        s.replace(
            "core_css = [\"motion\", \"text\", \"layout\", \"gallery\", \"comments\"]\n",
            "",
        )
    });
    assert_eq!(only(&dir), Level::Warning);
}

#[test]
fn check_says_a_refused_typography_in_the_owners_language_not_as_a_raw_key() {
    let (_t, dir) = fresh_theme("bad-typography");
    edit(&dir, "theme.toml", |s| {
        s.replace("font_set = \"writer\"", "font_set = \"nope\"")
    });
    let err = theme::check_theme(&en(), &dir).unwrap_err();
    let msg = format!("{err:?}");
    assert!(
        msg.contains("is not a font set this version ships"),
        "{msg}"
    );
    assert!(!msg.contains("typography.error."), "{msg}");
}

#[test]
fn dev_says_a_refused_typography_in_the_owners_language_not_as_a_raw_key() {
    let (_t, dir) = fresh_theme("bad-typography-dev");
    edit(&dir, "theme.toml", |s| {
        s.replace("font_set = \"writer\"", "font_set = \"nope\"")
    });
    let listener = dev::bind(0).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (d, text) = (dir.clone(), en());
    let server = std::thread::spawn(move || dev::serve(&listener, &d, &text, Some(1)).unwrap());
    let (status, page) = get(port, "/", &format!("127.0.0.1:{port}"));
    assert!(status.contains("500"), "{status}");
    assert!(
        page.contains("is not a font set this version ships"),
        "{page}"
    );
    assert!(!page.contains("typography.error."), "{page}");
    server.join().unwrap();
}

/// A style that brings its own font set (writer's, over a theme on the system set) needs those
/// files in `assets/fonts` like the theme's own set does.
#[test]
fn a_style_s_font_files_must_exist() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "theme.toml", |s| {
        let s = s.replacen("font_set = \"writer\"", "font_set = \"system\"", 1);
        // Spring's own Magazine table points at its set: point it at writer's instead.
        s.replacen(
            "[typography.styles.style.magazine]\nfont_set = \"magazine\"",
            "[typography.styles.style.magazine]\nfont_set = \"writer\"",
            1,
        )
        // Writer has no label face, so Magazine's label-font caption becomes a text-font one.
        .replacen("caption_font = \"label\"", "caption_font = \"text\"", 1)
    });
    assert!(
        !findings(&dir)
            .iter()
            .any(|x| x.kind.id() == "theme.asset_missing"),
        "all present"
    );
    std::fs::remove_file(dir.join("assets/fonts/inter-latin.woff2")).unwrap();
    let f = findings(&dir);
    let gone = f
        .iter()
        .find(|x| x.kind.id() == "theme.asset_missing" && x.file == "theme.toml")
        .unwrap_or_else(|| panic!("{f:#?}"));
    assert_eq!(gone.level, Level::Error);
    let shown = gone.render(&en());
    assert!(shown.contains("inter-latin.woff2"), "{shown}");
}

/// Both kinds of refusal are listed, each in the owner's language, and none is dropped.
#[test]
fn every_style_table_error_is_listed_in_the_owners_language() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "theme.toml", |s| {
        format!(
            "{s}\n[typography.styles.style.nope]\nfont_set = \"writer\"\n\n[typography.styles.excerpt_words.9]\nfont_set = \"writer\"\n"
        )
    });
    let mut files = DirFiles::read(&dir).unwrap();
    files.localize_convert_errors(&Text::new("en"));
    let all: Vec<&str> = files
        .convert_errors
        .iter()
        .filter(|(p, _)| p == "theme.toml")
        .map(|(_, m)| m.as_str())
        .collect();
    assert!(
        all.iter()
            .any(|m| m.contains("not a choice of any option") && m.contains("style:nope")),
        "{all:?}"
    );
    assert!(
        all.iter()
            .any(|m| m.contains("Only one option can carry style type")),
        "{all:?}"
    );
    assert!(
        all.iter().all(|m| !m.contains("typography.error.")),
        "said in words: {all:?}"
    );
}

/// A style sheet's own palette (`--c-*` role tokens) is not a hard-coded color; the same hex in
/// a rule still is.
#[test]
fn check_exempts_a_palette_of_role_tokens_but_not_a_color_in_a_rule() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "styles/book.css", |s| {
        format!(
            "{s}\n:root {{ --c-bg: light-dark(#f5edda, #12151c); }}\n.x {{ color: #abcdef; }}\n"
        )
    });
    let f = findings(&dir);
    let hard: Vec<_> = f
        .iter()
        .filter(|x| x.kind.id() == "theme.hard_color" && x.file == "styles/book.css")
        .collect();
    assert_eq!(hard.len(), 1, "{f:#?}");
    assert!(hard[0].args.iter().any(|(_, v)| v == "#abcdef"));
}

/// The exemption is for `styles/*.css` only: the same palette line in the theme's own style.css
/// is a hard color.
#[test]
fn check_does_not_exempt_a_role_token_palette_outside_a_style_sheet() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "style.css", |s| {
        format!("{s}\n:root {{ --c-bg: light-dark(#f5edda, #12151c); }}\n")
    });
    let f = findings(&dir);
    let n = f
        .iter()
        .filter(|x| x.kind.id() == "theme.hard_color" && x.file == "style.css")
        .count();
    assert_eq!(n, 1, "{f:#?}");
}

#[test]
fn check_flags_a_style_whose_type_is_under_the_readability_floor() {
    let (_t, dir) = fresh_theme("t");
    assert!(
        !findings(&dir)
            .iter()
            .any(|x| x.kind == Kind::ThemeReadability),
        "the bundled styles meet the floor"
    );
    edit(&dir, "theme.toml", |s| {
        s.replacen("leading = 1.65", "leading = 1.2", 1).replacen(
            "size = [18, 20]",
            "size = [13, 14]",
            1,
        )
    });
    let f = findings(&dir);
    let hits: Vec<_> = f
        .iter()
        .filter(|x| x.kind == Kind::ThemeReadability)
        .collect();
    assert!(
        hits.len() >= 2
            && hits.iter().all(|x| x.level == Level::Warning
                && x.args.contains(&("style", "style:book".to_owned()))),
        "{f:?}"
    );
}

#[test]
fn check_flags_a_level_0_theme_under_the_readability_floor() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "theme.toml", |s| {
        let start = s.find("[typography]").unwrap();
        let end = s[start..].find("\n[js]").unwrap() + start;
        format!(
            "{}[typography]\nlevel0 = 1\nfont = \"serif\"\nsize = [12, 13]\nleading = 1.1\nmeasure = 30\n{}",
            &s[..start],
            &s[end..]
        )
    });
    let f = findings(&dir);
    assert!(
        f.iter()
            .filter(|x| x.kind == Kind::ThemeReadability)
            .count()
            >= 2,
        "{f:?}"
    );
}
