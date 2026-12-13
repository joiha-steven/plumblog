//! The package contract rules of `blog theme check` and `blog plugin check`: one fixture per
//! rule, and the manifest fields.

use plumblog_cli::text::Text;
use plumblog_cli::theme::check::{check_plugin, check_theme};
use plumblog_cli::theme::files::DirFiles;
use plumblog_cli::theme::finding::{Finding, Kind, Level};
use plumblog_cli::theme::{self};
use std::fmt::Write as _;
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
            "plumblog-package-test-{}-{}",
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

fn fresh_theme(name: &str) -> (Temp, PathBuf) {
    let t = Temp::new();
    let dir = t.0.join(name);
    theme::new(&en(), &dir, None).unwrap();
    (t, dir)
}

fn findings(dir: &Path) -> Vec<Finding> {
    check_theme(&DirFiles::read(dir).unwrap())
}

fn plugin_findings(dir: &Path) -> Vec<Finding> {
    let name = dir.file_name().unwrap().to_string_lossy().into_owned();
    check_plugin(&DirFiles::read(dir).unwrap(), &name)
}

fn edit(dir: &Path, rel: &str, f: impl FnOnce(String) -> String) {
    let p = dir.join(rel);
    let old = std::fs::read_to_string(&p).unwrap();
    std::fs::write(p, f(old)).unwrap();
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

/// Findings of `kind` in `f`, as `(line, why)`.
fn package(f: &[Finding], kind: Kind) -> Vec<(Option<usize>, String)> {
    f.iter()
        .filter(|x| x.kind == kind)
        .map(|x| {
            let what = x.what.map_or("", |k| k.as_str());
            (
                x.line,
                what.rsplit('.').next().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

fn line_with(dir: &Path, rel: &str, start: &str) -> Option<usize> {
    let s = std::fs::read_to_string(dir.join(rel)).unwrap();
    s.lines().position(|l| l.starts_with(start)).map(|n| n + 1)
}

#[test]
fn package_fields_pass_on_a_valid_theme_and_plugin() {
    let (_t, dir) = fresh_theme("t");
    let f = findings(&dir);
    assert!(
        f.iter().all(|x| !x.kind.id().starts_with("package.")),
        "{f:?}"
    );
    let (_t, dir) = hello();
    let f = plugin_findings(&dir);
    assert!(
        f.iter().all(|x| !x.kind.id().starts_with("package.")),
        "{f:?}"
    );
}

#[test]
fn package_id_is_required_well_formed_and_matches_the_name() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "theme.toml", |s| {
        s.replace("id = \"your-name/t\"\n", "")
    });
    assert_eq!(
        package(&findings(&dir), Kind::PackageId),
        [(None, "id_missing".into())]
    );
    for (id, why) in [
        ("t", "id_slash"),
        ("Me/t", "id_part"),
        ("me/other", "id_name"),
        ("me/t/x", "id_part"),
    ] {
        let (_t, dir) = fresh_theme("t");
        edit(&dir, "theme.toml", |s| s.replace("your-name/t", id));
        let line = line_with(&dir, "theme.toml", "id = ");
        assert_eq!(
            package(&findings(&dir), Kind::PackageId),
            [(line, why.into())],
            "{id}"
        );
    }
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "theme.toml", |s| s.replace("\"your-name/t\"", "3"));
    assert_eq!(package(&findings(&dir), Kind::PackageId)[0].1, "id_type");
}

#[test]
fn package_version_is_required_and_strict_semver() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "theme.toml", |s| {
        s.replace("version = \"0.2.0\"\n", "")
    });
    assert_eq!(
        package(&findings(&dir), Kind::PackageVersion),
        [(None, "version_missing".into())]
    );
    for v in ["1.0", "v1.0.0", "01.0.0", "1.0.0-"] {
        let (_t, dir) = fresh_theme("t");
        edit(&dir, "theme.toml", |s| {
            s.replace("\"0.2.0\"", &format!("{v:?}"))
        });
        let line = line_with(&dir, "theme.toml", "version = ");
        let got = package(&findings(&dir), Kind::PackageVersion);
        assert_eq!(got.len(), 1, "{v}");
        assert_eq!(got[0].0, line, "{v}");
    }
}

#[test]
fn package_api_is_required_wellformed_and_must_include_this_blogs() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "theme.toml", |s| {
        s.replace("api = { min = 1, max = 1 }\n", "")
    });
    assert_eq!(
        package(&findings(&dir), Kind::PackageApi),
        [(None, "api_missing".into())]
    );
    for (api, why) in [
        ("{ min = 2 }", "api_shape"),
        ("{ min = 2, max = 2, x = 1 }", "api_shape"),
        ("2", "api_shape"),
        ("{ min = 0, max = 2 }", "api_bound"),
        ("{ min = 3, max = 2 }", "api_order"),
        ("{ min = 2, max = 2 }", "api_range"),
        ("{ min = 3, max = 4 }", "api_range"),
    ] {
        let (_t, dir) = fresh_theme("t");
        edit(&dir, "theme.toml", |s| {
            s.replace("{ min = 1, max = 1 }", api)
        });
        let line = line_with(&dir, "theme.toml", "api = ");
        assert_eq!(
            package(&findings(&dir), Kind::PackageApi),
            [(line, why.into())],
            "{api}"
        );
    }
    // The finding names both the range and this blog's API.
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "theme.toml", |s| {
        s.replace("{ min = 1, max = 1 }", "{ min = 2, max = 2 }")
    });
    let f = findings(&dir);
    let text = f
        .iter()
        .find(|x| x.kind == Kind::PackageApi)
        .unwrap()
        .render(&en());
    assert!(
        text.contains("covers 2 to 2") && text.contains("runs API 1"),
        "{text}"
    );
}

#[test]
fn package_update_url_is_optional_but_must_be_a_plain_https_address() {
    let (_t, dir) = fresh_theme("t");
    edit(&dir, "theme.toml", |s| {
        s.replace(
            "api = { min = 1, max = 1 }\n",
            "api = { min = 1, max = 1 }\nupdate_url = \"https://example.com/t.json\"\n",
        )
    });
    assert!(package(&findings(&dir), Kind::PackageUpdateUrl).is_empty());
    for (url, why) in [
        ("http://x", "update_url_scheme"),
        ("https://u@example.com/", "update_url_userinfo"),
        ("https://example.com/#a", "update_url_fragment"),
        ("https://example.com/a b", "update_url_control"),
    ] {
        let (_t, dir) = fresh_theme("t");
        edit(&dir, "theme.toml", |s| {
            s.replace(
                "api = { min = 1, max = 1 }\n",
                &format!("api = {{ min = 1, max = 1 }}\nupdate_url = {url:?}\n"),
            )
        });
        let line = line_with(&dir, "theme.toml", "update_url");
        assert_eq!(
            package(&findings(&dir), Kind::PackageUpdateUrl),
            [(line, why.into())],
            "{url}"
        );
    }
}

#[test]
fn plugin_package_fields_are_checked_against_the_plugin_api() {
    let (_t, dir) = hello();
    edit(&dir, "plugin.toml", |s| {
        s.replace("api = { min = 1, max = 1 }\n", "")
    });
    assert_eq!(
        package(&plugin_findings(&dir), Kind::PackageApi),
        [(None, "api_missing".into())]
    );
    let (_t, dir) = hello();
    edit(&dir, "plugin.toml", |s| {
        s.replace("{ min = 1, max = 1 }", "{ min = 2, max = 2 }")
    });
    assert_eq!(
        package(&plugin_findings(&dir), Kind::PackageApi)[0].1,
        "api_range"
    );
    let (_t, dir) = hello();
    edit(&dir, "plugin.toml", |s| {
        s.replace("test-author/hello", "test-author/nope")
    });
    assert_eq!(
        package(&plugin_findings(&dir), Kind::PackageId)[0].1,
        "id_name"
    );
    let (_t, dir) = hello();
    edit(&dir, "plugin.toml", |s| {
        s.replace("version = \"0.1.0\"", "version = \"1\"")
    });
    assert_eq!(
        package(&plugin_findings(&dir), Kind::PackageVersion).len(),
        1
    );
}

#[derive(Clone, Copy)]
enum Target {
    Theme,
    Plugin,
}

/// Distinct rules, so the text does not compress away.
fn noise(bytes: usize) -> String {
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut css = String::new();
    while css.len() < bytes {
        x = x
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        writeln!(css, ".c{x:x}{{margin:{}px {}px}}", x % 97, (x >> 8) % 89).unwrap();
    }
    css
}

/// Kinds a package folder cannot trigger on its own, and why.
const EXEMPT: &[(Kind, &str)] = &[
    (
        Kind::ThemePushed,
        "the push document is built from a folder the loader already accepted, so it fails only when the loader itself changes",
    ),
    (
        Kind::ThemePageProblem,
        "a theme is checked without plugins, and a plugin partial that fails inside a page is the only source",
    ),
];

type Build = fn(&Path);
type Fixture = (Kind, Target, Build);

fn theme_fixtures() -> Vec<Fixture> {
    vec![
        (Kind::ThemeLoad, Target::Theme, |d| {
            edit(d, "theme.toml", |s| format!("{s}\nbroken = =\n"));
        }),
        (Kind::ThemeTextMetric, Target::Theme, |d| {
            edit(d, "style.css", |s| {
                format!("{s}\nu {{ text-underline-offset: 1px; }}\n")
            });
        }),
        (Kind::ThemeCoreCss, Target::Theme, |d| {
            edit(d, "theme.toml", |s| s.replace("\"comments\"]", "\"nope\"]"));
        }),
        (Kind::ThemeMotion, Target::Theme, |d| {
            edit(d, "style.css", |s| {
                format!("{s}\na {{ transition: color 1s; }}\n")
            });
        }),
        (Kind::ThemeTemplate, Target::Theme, |d| {
            edit(d, "templates/home.html", |s| {
                format!("{s}\n{{% for x in %}}\n")
            });
        }),
        (Kind::ThemeTemplateDefault, Target::Theme, |d| {
            std::fs::remove_file(d.join("templates/series.html")).unwrap();
        }),
        (Kind::ThemeDarkToken, Target::Theme, |d| {
            edit(d, "theme.toml", |s| {
                let (head, dark) = s.split_once("[colors.dark]").unwrap();
                let dark: Vec<_> = dark
                    .lines()
                    .filter(|l| !l.starts_with("syn-punct"))
                    .collect();
                format!("{head}[colors.dark]{}", dark.join("\n"))
            });
        }),
        (Kind::ThemeContrast, Target::Theme, |d| {
            // Dark `text-2` set to the dark background: 1:1 whatever the palette is today.
            edit(d, "theme.toml", |s| {
                let (head, dark) = s.split_once("[colors.dark]").unwrap();
                let bg = dark
                    .lines()
                    .find_map(|l| l.strip_prefix("bg = \""))
                    .and_then(|v| v.split('"').next())
                    .unwrap()
                    .to_owned();
                let dark: Vec<String> = dark
                    .lines()
                    .map(|l| {
                        if l.starts_with("text-2 =") {
                            format!("text-2 = \"{bg}\"")
                        } else {
                            l.to_owned()
                        }
                    })
                    .collect();
                format!("{head}[colors.dark]{}", dark.join("\n"))
            });
        }),
        (Kind::ThemeCssSize, Target::Theme, |d| {
            edit(d, "style.css", |s| format!("{s}\n{}", noise(120_000)));
        }),
        (Kind::ThemeJsSize, Target::Theme, |d| {
            std::fs::write(d.join("assets/big.js"), noise(60_000)).unwrap();
            edit(d, "theme.toml", |s| {
                s.replace(
                    "files = [\"assets/spring.js\"]",
                    "files = [\"assets/spring.js\", \"assets/big.js\"]",
                )
            });
        }),
        (Kind::ThemeHardColor, Target::Theme, |d| {
            edit(d, "style.css", |s| {
                format!("{s}\nbody.x {{ color: #123456; }}\n")
            });
        }),
        (Kind::ThemeIdName, Target::Theme, |d| {
            edit(d, "templates/404.html", |s| {
                format!("{s}\n<div id=\"notes\"></div>\n")
            });
        }),
        (Kind::ThemeLocaleKey, Target::Theme, |d| {
            edit(d, "templates/404.html", |s| {
                format!("{s}\n{{{{ t(\"nope.missing\") }}}}\n")
            });
        }),
        (Kind::ThemeAssetMissing, Target::Theme, |d| {
            edit(d, "templates/404.html", |s| {
                format!("{s}\n{{{{ asset(\"nope.js\") }}}}\n")
            });
        }),
        (Kind::ThemeTooLarge, Target::Theme, |d| {
            std::fs::write(d.join("locales/big.toml"), "").unwrap();
            edit(d, "templates/404.html", |s| {
                format!("{s}\n{{# {} #}}\n", noise(300_000))
            });
        }),
    ]
}

/// A style sheet's own palette (`styles/*.css`).
fn style_fixtures() -> Vec<Fixture> {
    vec![
        (Kind::ThemeStyleContrast, Target::Theme, |d| {
            // A style's muted ink equal to its paper: 1:1 in both modes.
            edit(d, "styles/book.css", |s| {
                format!("{s}\n:root {{ --c-bg: #777777; --c-text-2: #777777; }}\n")
            });
        }),
        (Kind::ThemeStyleColor, Target::Theme, |d| {
            edit(d, "styles/book.css", |s| {
                format!("{s}\n:root {{ --c-text-2: var(--c-text); }}\n")
            });
        }),
        (Kind::ThemeReadability, Target::Theme, |d| {
            // Book's body shrunk under the 16 px floor.
            edit(d, "theme.toml", |s| {
                s.replacen("size = [18, 20]", "size = [14, 15]", 1)
            });
        }),
    ]
}

fn file_fixtures() -> Vec<Fixture> {
    vec![
        (Kind::FileSecretName, Target::Theme, |d| {
            std::fs::write(d.join(".env"), "x").unwrap();
        }),
        (Kind::FileSecretContent, Target::Theme, |d| {
            edit(d, "style.css", |s| {
                format!("{s}\n/* ghp_0123456789abcdefghijklmnopqrstuvwxyz */\n")
            });
        }),
        (Kind::FileStray, Target::Theme, |d| {
            std::fs::write(d.join("NOTES.md"), "x").unwrap();
        }),
        (Kind::FileSymlink, Target::Theme, |d| {
            #[cfg(unix)]
            std::os::unix::fs::symlink("/etc/hosts", d.join("assets/link")).unwrap();
            #[cfg(windows)]
            std::os::windows::fs::symlink_file("C:\\Windows\\win.ini", d.join("assets/link"))
                .unwrap();
        }),
        (Kind::FileAdmin, Target::Theme, |d| {
            std::fs::write(d.join("assets/admin.js"), "x").unwrap();
        }),
        (Kind::FileTooMany, Target::Theme, |d| {
            for n in 0..2_001 {
                std::fs::write(d.join(format!("assets/f{n}.txt")), "x").unwrap();
            }
        }),
        (Kind::FileAssetName, Target::Theme, |d| {
            std::fs::write(d.join("assets/a b.png"), "x").unwrap();
        }),
        (Kind::FileTooLarge, Target::Theme, |d| {
            std::fs::write(d.join("locales/huge.txt"), vec![b'a'; 4 * 1024 * 1024 + 1]).unwrap();
        }),
        (Kind::FileNotText, Target::Theme, |d| {
            std::fs::write(d.join("templates/x.bin"), [0xff, 0xfe, 0x00]).unwrap();
        }),
        (Kind::TextHard, Target::Theme, |d| {
            edit(d, "templates/404.html", |s| {
                format!("{s}\n<p>Sorry about that</p>\n")
            });
        }),
    ]
}

/// A sound `[server]` table with its entry, and `source` written to `path`.
fn server_part(d: &Path, path: &str, source: &str) {
    edit(d, "plugin.toml", |s| {
        s + "\n[server]\nentry = \"server/jobs.mjs\"\napi = { min = 1, max = 1 }\n"
    });
    std::fs::create_dir_all(d.join("server")).unwrap();
    std::fs::write(d.join("server/jobs.mjs"), "export default {};\n").unwrap();
    std::fs::write(d.join(path), source).unwrap();
}

fn plugin_and_package_fixtures() -> Vec<Fixture> {
    vec![
        (Kind::PluginLoad, Target::Plugin, |d| {
            edit(d, "plugin.toml", |s| {
                s.replace("type = \"short_text\"", "type = \"banana\"")
            });
        }),
        (Kind::PluginBroken, Target::Plugin, |d| {
            std::fs::write(d.join("partials/footer.html"), "{{ nothing_here() }}").unwrap();
        }),
        (Kind::PluginCssSize, Target::Plugin, |d| {
            std::fs::write(d.join("assets/hello.css"), noise(120_000)).unwrap();
        }),
        (Kind::PackageId, Target::Theme, |d| {
            edit(d, "theme.toml", |s| s.replace("your-name/t", "t"));
        }),
        (Kind::PackageVersion, Target::Theme, |d| {
            edit(d, "theme.toml", |s| s.replacen("\"0.2.0\"", "\"1.0\"", 1));
        }),
        (Kind::PackageApi, Target::Theme, |d| {
            edit(d, "theme.toml", |s| {
                s.replace("{ min = 1, max = 1 }", "{ min = 3, max = 3 }")
            });
        }),
        (Kind::PackageHost, Target::Plugin, |d| {
            std::fs::write(
                d.join("partials/footer.html"),
                "<img src=\"https://img.example.com/x.png\" alt=\"\">",
            )
            .unwrap();
        }),
        (Kind::PackageInlineScript, Target::Plugin, |d| {
            std::fs::write(d.join("partials/footer.html"), "<script>go()</script>").unwrap();
        }),
        (Kind::PackageRequires, Target::Plugin, |d| {
            edit(d, "plugin.toml", |s| {
                s.replacen("slots = ", "requires = [\"STATS\"]\nslots = ", 1)
            });
        }),
        (Kind::PluginServer, Target::Plugin, |d| {
            // No server/jobs.mjs beside the table.
            edit(d, "plugin.toml", |s| {
                s + "\n[server]\nentry = \"server/jobs.mjs\"\napi = { min = 1, max = 1 }\n"
            });
        }),
        (Kind::PluginServerFile, Target::Plugin, |d| {
            server_part(d, "server/helper.js", "");
        }),
        (Kind::PluginServerImport, Target::Plugin, |d| {
            server_part(d, "server/jobs.mjs", "import \"../x.mjs\";\n");
        }),
        (Kind::PluginServerImportComputed, Target::Plugin, |d| {
            server_part(d, "server/jobs.mjs", "export default (n) => import(n);\n");
        }),
        (Kind::PackageUpdateUrl, Target::Theme, |d| {
            edit(d, "theme.toml", |s| {
                s.replacen("api = ", "update_url = \"http://x\"\napi = ", 1)
            });
        }),
    ]
}

/// Locale files: a key the default theme renamed, still set under its old name.
fn locale_fixtures() -> Vec<Fixture> {
    vec![
        (Kind::ThemeRenamedKey, Target::Theme, |d| {
            std::fs::write(
                d.join("locales/fr.toml"),
                "[date]\nshort = \"{day} {month} {year}\"\n",
            )
            .unwrap();
        }),
        // Roots only since C3a: a loop over `items` with no `replies` anywhere drops replies.
        (Kind::ThemeCommentsReplies, Target::Theme, |d| {
            std::fs::write(
                d.join("templates/post.html"),
                "<h1>{{ post.title }}</h1>{{ post.html }}\n{% if comments %}{% for c in comments.items %}<p>{{ c.html }}</p>{% endfor %}{% endif %}",
            )
            .unwrap();
        }),
        (Kind::ThemeCommentsField, Target::Theme, |d| {
            std::fs::write(
                d.join("templates/post.html"),
                "<h1>{{ post.title }}</h1>{{ post.html }}\n{% if comments %}{{ comments.bogus }}{% endif %}",
            )
            .unwrap();
        }),
    ]
}

#[test]
fn every_rule_has_a_fixture_that_triggers_it() {
    let mut fixtures = theme_fixtures();
    fixtures.extend(style_fixtures());
    fixtures.extend(file_fixtures());
    fixtures.extend(plugin_and_package_fixtures());
    fixtures.extend(locale_fixtures());
    for kind in Kind::ALL {
        let fixture = fixtures.iter().filter(|f| f.0 == kind).count();
        let exempt = EXEMPT.iter().filter(|e| e.0 == kind).count();
        assert_eq!(
            fixture + exempt,
            1,
            "{kind:?} needs exactly one fixture, or an entry in EXEMPT with the reason"
        );
    }
    for (kind, target, build) in fixtures {
        let (_t, dir) = match target {
            Target::Theme => fresh_theme("t"),
            Target::Plugin => hello(),
        };
        build(&dir);
        let f = match target {
            Target::Theme => findings(&dir),
            Target::Plugin => plugin_findings(&dir),
        };
        let hit = f.iter().find(|x| x.kind == kind);
        let hit = hit.unwrap_or_else(|| {
            panic!(
                "{kind:?} not reported; got {:?}",
                f.iter().map(|x| x.kind).collect::<Vec<_>>()
            )
        });
        assert_eq!(hit.level, kind.level(), "{kind:?}");
        // Every finding renders with a plain sentence, no raw placeholders left over.
        let shown = hit.render(&en());
        let open = shown
            .match_indices('{')
            .any(|(i, _)| shown[i + 1..].starts_with(|c: char| c.is_ascii_lowercase()));
        assert!(!open, "{kind:?}: {shown}");
    }
}

#[test]
fn bundled_manifests_use_only_documented_fields() {
    use plumblog_cli::theme::package::{FIELDS, Use};
    let known = |plugin: bool, key: &str| {
        FIELDS
            .iter()
            .any(|f| f.0 == key && (if plugin { f.2 } else { f.1 }) != Use::No)
    };
    let mut manifests = vec![(false, repo().join("themes/spring/theme.toml"))];
    for e in std::fs::read_dir(repo().join("plugins")).unwrap() {
        let path = e.unwrap().path();
        if path.is_dir() {
            manifests.push((true, path.join("plugin.toml")));
        }
    }
    for (plugin, path) in manifests {
        let m: toml::Table = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        for key in m.keys() {
            assert!(
                known(plugin, key),
                "{}: `{key}` is not in FIELDS",
                path.display()
            );
        }
    }
}

fn hosts_line(dir: &Path, hosts: &str) {
    edit(dir, "plugin.toml", |s| {
        format!("{s}\n[capabilities]\nhosts = {hosts}\n")
    });
}

fn host_findings(dir: &Path) -> Vec<Finding> {
    plugin_findings(dir)
        .into_iter()
        .filter(|f| f.kind == Kind::PackageHost)
        .collect()
}

#[test]
fn undeclared_host_is_an_error_naming_file_and_host_until_declared() {
    let (_t, dir) = hello();
    std::fs::write(
        dir.join("partials/footer.html"),
        "<script src=\"//CDN.Example.com:81/a.js\"></script>",
    )
    .unwrap();
    let f = host_findings(&dir);
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].level, Level::Error);
    assert_eq!(f[0].file, "partials/footer.html");
    assert!(f[0].args.contains(&("host", "cdn.example.com".to_owned())));
    let shown = f[0].render(&en());
    assert!(
        shown.contains("cdn.example.com") && shown.contains("[capabilities]"),
        "{shown}"
    );
    hosts_line(&dir, "[\"cdn.example.com\"]");
    assert!(host_findings(&dir).is_empty());
    // A parent domain does not cover a subdomain.
    let (_t, dir) = hello();
    std::fs::write(
        dir.join("partials/footer.html"),
        "<a href=\"https://a.example.com\">x</a>",
    )
    .unwrap();
    hosts_line(&dir, "[\"example.com\"]");
    assert_eq!(host_findings(&dir).len(), 1);
}

#[test]
fn invalid_host_entry_is_an_error() {
    for bad in [
        "[\"https://a.b\"]",
        "[\"A.b\"]",
        "[\"*.a.b\"]",
        "[\"a.b\", \"a.b\"]",
    ] {
        let (_t, dir) = hello();
        hosts_line(&dir, bad);
        let got = host_findings(&dir);
        assert!(
            got.iter()
                .any(|f| f.what.is_some_and(|k| k.as_str().ends_with("host_invalid"))),
            "{bad}: {got:?}"
        );
        assert!(got.iter().all(|f| f.level == Level::Error));
    }
}

#[test]
fn requires_warns_that_the_plugin_cannot_be_a_package() {
    let (_t, dir) = hello();
    edit(&dir, "plugin.toml", |s| {
        s.replacen("slots = ", "requires = [\"STATS\"]\nslots = ", 1)
    });
    let f = plugin_findings(&dir);
    let hit: Vec<_> = f
        .iter()
        .filter(|f| f.kind == Kind::PackageRequires)
        .collect();
    assert_eq!(hit.len(), 1);
    assert_eq!(hit[0].level, Level::Warning);
    assert!(hit[0].render(&en()).contains("bundled"));
    assert!(!f.iter().any(|f| f.level == Level::Error), "{f:?}");
}

fn inline_findings(dir: &Path) -> Vec<Finding> {
    plugin_findings(dir)
        .into_iter()
        .filter(|f| f.kind == Kind::PackageInlineScript)
        .collect()
}

#[test]
fn an_inline_script_is_an_error_until_the_manifest_declares_the_count() {
    let (_t, dir) = hello();
    assert!(inline_findings(&dir).is_empty(), "the sample prints none");
    std::fs::write(
        dir.join("partials/footer.html"),
        "<script>a()</script><script src=\"/x.js\"></script><script type=\"application/ld+json\">{}</script>",
    )
    .unwrap();
    let got = inline_findings(&dir);
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].file, "partials/footer.html");
    edit(&dir, "plugin.toml", |s| {
        format!("{s}\n[capabilities]\ninline_scripts = 1\n")
    });
    assert!(inline_findings(&dir).is_empty(), "declared: fine");
    std::fs::write(
        dir.join("partials/footer.html"),
        "<script>a()</script><script>b()</script>",
    )
    .unwrap();
    assert_eq!(
        inline_findings(&dir).len(),
        1,
        "two are more than the one declared"
    );
}

#[test]
fn a_wrong_typed_declaration_is_its_own_error_not_zero() {
    for bad in ["\"1\"", "1.0", "-1", "4294967296", "true"] {
        let (_t, dir) = hello();
        edit(&dir, "plugin.toml", |s| {
            format!("{s}\n[capabilities]\ninline_scripts = {bad}\n")
        });
        let got = inline_findings(&dir);
        assert_eq!(got.len(), 1, "{bad}: {got:?}");
        assert_eq!(got[0].file, "plugin.toml", "{bad}");
    }
}
