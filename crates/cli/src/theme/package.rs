//! The package contract of `theme.toml` / `plugin.toml`: `id`, `version`, `api`, `update_url`
//! (rules in `plumblog_model::package`). The loader stays lenient so older pushed themes still
//! load; this is where a package is held to the contract.

use super::finding::{Finding, Kind, Level};
use plumblog_i18n::{Key, key};
use plumblog_model::package::{ApiRange, PackageId, Reason, Version, check_update_url};
use plumblog_render::{API, Theme, ThemeFiles, check_hosts, core_css_names, undeclared_hosts};

/// The plain sentence for a refused value; `field` is the manifest key.
fn sentence(field: &str, r: Reason) -> Key {
    match (field, r) {
        ("id", Reason::Slash) => key!("cli.finding.package.id_slash"),
        ("id", _) => key!("cli.finding.package.id_part"),
        ("version", Reason::Identifier) => key!("cli.finding.package.version_identifier"),
        ("version", _) => key!("cli.finding.package.version_numbers"),
        ("api", Reason::Bound) => key!("cli.finding.package.api_bound"),
        ("api", Reason::Order) => key!("cli.finding.package.api_order"),
        ("api", _) => key!("cli.finding.package.api_shape"),
        (_, Reason::Scheme) => key!("cli.finding.package.update_url_scheme"),
        (_, Reason::Host) => key!("cli.finding.package.update_url_host"),
        (_, Reason::Port) => key!("cli.finding.package.update_url_port"),
        (_, Reason::NotPublic) => key!("cli.finding.package.update_url_not_public"),
        (_, Reason::Userinfo) => key!("cli.finding.package.update_url_userinfo"),
        (_, Reason::Control) => key!("cli.finding.package.update_url_control"),
        (_, Reason::Fragment) => key!("cli.finding.package.update_url_fragment"),
        (_, _) => key!("cli.finding.package.update_url_length"),
    }
}

/// Whether a manifest takes a field.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Use {
    No,
    Optional,
    Required,
}

/// Every top-level key of `theme.toml` and `plugin.toml`: `(key, theme, plugin, meaning)`.
/// The contract page prints it; a test keeps the bundled manifests inside it.
pub const FIELDS: &[(&str, Use, Use, &str)] = &[
    (
        "name",
        Use::Required,
        Use::Required,
        "The folder name: lowercase letters, digits and `-`.",
    ),
    (
        "id",
        Use::Required,
        Use::Required,
        "`<author>/<name>`: each part 1 to 40 characters of `a-z0-9-` starting with a letter or digit; the name part equals `name`.",
    ),
    (
        "version",
        Use::Required,
        Use::Required,
        "Semantic version `MAJOR.MINOR.PATCH` (optional `-prerelease`, `+build`), no leading zeros.",
    ),
    (
        "api",
        Use::Required,
        Use::Required,
        "`{ min = N, max = N }`: the core API numbers (whole, from 1) the package runs on; must include this blog's.",
    ),
    (
        "update_url",
        Use::Optional,
        Use::Optional,
        "Where a newer version is published: `https://`, a public host (not localhost or a private address), no user name, no spaces, no `#fragment`, at most 512 characters. Without it the package is never checked for updates.",
    ),
    (
        "author",
        Use::Optional,
        Use::Optional,
        "Shown in the installed list.",
    ),
    (
        "slots",
        Use::Optional,
        Use::Optional,
        "Theme: the plugin slots its templates fill with `slot()`. Plugin: the slots its partials fill.",
    ),
    (
        "colors",
        Use::Required,
        Use::No,
        "`[colors.light]` and `[colors.dark]` with the same tokens.",
    ),
    ("fonts", Use::Optional, Use::No, "Font faces and preloads."),
    (
        "typography",
        Use::Optional,
        Use::No,
        "Type, one of two ways: `engine = 1` with a `font_set` (the engine writes fonts, sizes and fallbacks; `size`, `leading`, `measure` override), or `level0 = 1` with your own `font`, `size`, `leading`, `measure` (no files written). `blog theme check` warns under the readability floor.",
    ),
    (
        "font_license",
        Use::Optional,
        Use::No,
        "Where the bundled fonts' license text is.",
    ),
    (
        "image_sizes",
        Use::Optional,
        Use::No,
        "The `sizes` attribute of body images and the post cover.",
    ),
    (
        "core_css",
        Use::Optional,
        Use::No,
        "Stylesheets that ship with the core, inlined before `style.css` so the theme can override them. Today: `motion` and `text`.",
    ),
    (
        "js",
        Use::Optional,
        Use::Optional,
        "Theme: `[js] files = [...]`. Plugin: a list of files in `assets/`.",
    ),
    (
        "css",
        Use::No,
        Use::Optional,
        "Files in `assets/` added to the page style.",
    ),
    (
        "requires",
        Use::No,
        Use::Optional,
        "Worker binding names (`STATS`) the plugin needs; without one it is inactive.",
    ),
    (
        "capabilities",
        Use::Optional,
        Use::Optional,
        "`[capabilities] inline_scripts = N`: how many inline `<script>` elements its templates print; more than declared is refused. A plugin also lists `hosts = [\"api.example.com\"]`, the outside hosts it loads from or sends to; a host named in its files but not listed is refused. Iframes its scripts create: `frames = [{ host = \"player.example.com\", when = \"toggle_key\" }]` (`when` optional) opens `frame-src` for them; `frames_any = true` is for owner-code fields; `embed_pages = true` limits script, partials and frames to posts with an embed.",
    ),
    (
        "groups",
        Use::Optional,
        Use::Optional,
        "`[groups.*]`: sections of the options page (`blog guide options`).",
    ),
    (
        "options",
        Use::Optional,
        Use::Optional,
        "`[options.*]`: settings the site owner can change (`blog guide options`).",
    ),
];

/// Line of a top-level key, or of its `[table]` header when it is written as a table.
fn line_of(src: &str, key: &str) -> Option<usize> {
    let mut top = true;
    for (n, l) in src.lines().enumerate() {
        let t = l.trim();
        if t.starts_with('[') {
            if t.trim_start_matches('[').trim_end_matches(']').trim() == key {
                return Some(n + 1);
            }
            top = false;
        } else if top && t.split(['=', ' ']).next() == Some(key) {
            return Some(n + 1);
        }
    }
    None
}

fn shown(v: &toml::Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_owned)
}

/// A finding for `key` of the manifest, saying `what`.
fn found(kind: Kind, file: &str, src: &str, key: &str, what: Key) -> Finding {
    Finding::new(Level::Error, kind, file, line_of(src, key)).what(what)
}

/// The finding for `api`, if it is missing, malformed or leaves out `current_api`.
fn api_finding(m: &toml::Table, file: &str, src: &str, current_api: u32) -> Option<Finding> {
    let at = |what: Key| {
        found(Kind::PackageApi, file, src, "api", what).arg("api", current_api.to_string())
    };
    let Some(v) = m.get("api") else {
        return Some(at(key!("cli.finding.package.api_missing")));
    };
    let shape = || at(key!("cli.finding.package.api_shape")).arg("got", v.to_string());
    let bound = |k: &str| {
        v.as_table()
            .and_then(|t| t.get(k))
            .and_then(toml::Value::as_integer)
    };
    let only_keys = v
        .as_table()
        .is_some_and(|t| t.keys().all(|k| k == "min" || k == "max"));
    // Negative or non-integer bounds are a shape problem; a bound of 0 is a `Bound` one.
    let (Some(min), Some(max), true) = (bound("min"), bound("max"), only_keys) else {
        return Some(shape());
    };
    let (Ok(lo), Ok(hi)) = (u32::try_from(min), u32::try_from(max)) else {
        return Some(shape());
    };
    let args = |f: Finding| f.arg("min", min.to_string()).arg("max", max.to_string());
    match ApiRange::new(lo, hi) {
        Err(r) => Some(args(at(sentence("api", r)).arg("got", v.to_string()))),
        Ok(range) if !range.contains(current_api) => {
            Some(args(at(key!("cli.finding.package.api_range"))))
        }
        Ok(_) => None,
    }
}

fn id_finding(m: &toml::Table, file: &str, src: &str) -> Option<Finding> {
    let at = |what: Key| found(Kind::PackageId, file, src, "id", what);
    let Some(v) = m.get("id") else {
        return Some(at(key!("cli.finding.package.id_missing")));
    };
    let Some(text) = v.as_str() else {
        return Some(at(key!("cli.finding.package.id_type")).arg("got", shown(v)));
    };
    match PackageId::parse(text) {
        Err(r) => Some(at(sentence("id", r)).arg("got", text)),
        Ok(id) => {
            let name = m
                .get("name")
                .and_then(toml::Value::as_str)
                .unwrap_or_default();
            (id.name != name).then(|| {
                at(key!("cli.finding.package.id_name"))
                    .arg("idname", id.name)
                    .arg("name", name)
            })
        }
    }
}

fn version_finding(m: &toml::Table, file: &str, src: &str) -> Option<Finding> {
    let at = |what: Key| found(Kind::PackageVersion, file, src, "version", what);
    let Some(v) = m.get("version") else {
        return Some(at(key!("cli.finding.package.version_missing")));
    };
    let Some(text) = v.as_str() else {
        return Some(at(key!("cli.finding.package.version_type")).arg("got", shown(v)));
    };
    Version::parse(text)
        .err()
        .map(|r| at(sentence("version", r)).arg("got", text))
}

fn update_url_finding(m: &toml::Table, file: &str, src: &str) -> Option<Finding> {
    let at = |what: Key| found(Kind::PackageUpdateUrl, file, src, "update_url", what);
    let v = m.get("update_url")?;
    let Some(text) = v.as_str() else {
        return Some(at(key!("cli.finding.package.update_url_type")).arg("got", shown(v)));
    };
    check_update_url(text)
        .err()
        .map(|r| at(sentence("update_url", r)).arg("got", text))
}

/// Package findings for the theme folder's `theme.toml` (none when it is hidden or unreadable).
#[must_use]
pub fn check_theme(files: &dyn ThemeFiles) -> Vec<Finding> {
    files.read("theme.toml").map_or_else(Vec::new, |src| {
        let mut out = check("theme.toml", src, API);
        out.extend(super::text::check(files, src));
        out.extend(inline_script_findings(
            files,
            ("theme.toml", src),
            "templates",
        ));
        out
    })
}

/// The blog skips a sheet it does not ship, so only this check catches a mistyped name.
pub(super) fn core_css(theme: &Theme, src: &str) -> Vec<Finding> {
    let line = src.lines().position(|l| l.starts_with("core_css"));
    theme
        .unknown_core_css()
        .into_iter()
        .map(|name| {
            let line = line.map(|n| n + 1);
            Finding::new(Level::Error, Kind::ThemeCoreCss, "theme.toml", line)
                .arg("name", name)
                .arg("known", core_css_names().join(", "))
        })
        .collect()
}

/// The same for the plugin folder's `plugin.toml`.
#[must_use]
pub fn check_plugin(files: &dyn ThemeFiles) -> Vec<Finding> {
    files.read("plugin.toml").map_or_else(Vec::new, |src| {
        let mut out = check("plugin.toml", src, API);
        out.extend(capability_findings(files, src));
        out.extend(inline_script_findings(
            files,
            ("plugin.toml", src),
            "partials",
        ));
        out
    })
}

/// `[capabilities] hosts` and the rules only a package must meet: a bad entry, a host the
/// files name but the manifest does not declare, and `requires` (server code cannot ship in a
/// package).
fn capability_findings(files: &dyn ThemeFiles, src: &str) -> Vec<Finding> {
    let Ok(m) = toml::from_str::<toml::Table>(src) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let strings = |v: Option<&toml::Value>| -> Vec<String> {
        v.and_then(toml::Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let caps = m.get("capabilities");
    let hosts = strings(caps.and_then(|c| c.get("hosts")));
    // `frames` hosts are declared too (plumblog_render's `plugin/frames.rs`); the loader checks
    // their own list and toggles.
    let frames: Vec<String> = caps
        .and_then(|c| c.get("frames"))
        .and_then(toml::Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|f| {
                    f.get("host")
                        .and_then(toml::Value::as_str)
                        .map(str::to_owned)
                })
                .collect()
        })
        .unwrap_or_default();
    if let Err(problem) = check_hosts(&hosts).and_then(|()| check_hosts(&frames)) {
        out.push(
            Finding::new(
                Level::Error,
                Kind::PackageHost,
                "plugin.toml",
                line_of(src, "capabilities"),
            )
            .what(key!("cli.finding.package.host_invalid"))
            .problem(problem),
        );
    }
    let declared: Vec<String> = hosts.iter().chain(&frames).cloned().collect();
    for (path, host) in undeclared_hosts(files, &declared) {
        out.push(
            Finding::new(Level::Error, Kind::PackageHost, &path, None)
                .arg("file", path.clone())
                .arg("host", host),
        );
    }
    if !strings(m.get("requires")).is_empty() {
        out.push(Finding::new(
            Level::Warning,
            Kind::PackageRequires,
            "plugin.toml",
            line_of(src, "requires"),
        ));
    }
    out
}

/// `[capabilities] inline_scripts` against the `<script>` tags the package's `dir` (`templates`
/// for a theme, `partials` for a plugin) writes: one error per file when it has more than the
/// manifest declares, and one when the declaration is not a whole number. The declaration is a
/// number the author chose, not a list to keep in step. The Worker holds a new install to the
/// same rule (`plumblog_render::inline_scripts`).
fn inline_script_findings(
    files: &dyn ThemeFiles,
    (manifest, src): (&str, &str),
    dir: &str,
) -> Vec<Finding> {
    let found = plumblog_render::inline_scripts(files, &[dir]);
    let total: usize = found.iter().map(|(_, n)| n).sum();
    let table = toml::from_str::<toml::Table>(src).unwrap_or_default();
    let declared = match table
        .get("capabilities")
        .and_then(|c| c.get("inline_scripts"))
    {
        None => Ok(0),
        Some(toml::Value::Integer(n)) => u32::try_from(*n)
            .map(|n| usize::try_from(n).unwrap_or(usize::MAX))
            .map_err(|_| n.to_string()),
        Some(other) => Err(other.to_string()),
    };
    let declared = match declared {
        Ok(n) => n,
        Err(got) => {
            return vec![
                Finding::new(
                    Level::Error,
                    Kind::PackageInlineScript,
                    manifest,
                    line_of(src, "inline_scripts"),
                )
                .what(key!("cli.finding.package.inline_scripts_invalid"))
                .arg("got", got)
                .arg("total", total.to_string())
                .arg("declared", "-".to_owned()),
            ];
        }
    };
    if total <= declared {
        return Vec::new();
    }
    found
        .into_iter()
        .map(|(path, n)| {
            Finding::new(Level::Error, Kind::PackageInlineScript, &path, None)
                .arg("file", path.clone())
                .arg("count", n.to_string())
                .arg("total", total.to_string())
                .arg("declared", declared.to_string())
        })
        .collect()
}

/// Findings for the four package fields of the manifest `src` (`file` is its name).
/// `current_api` is this blog's API for the package kind.
#[must_use]
fn check(file: &str, src: &str, current_api: u32) -> Vec<Finding> {
    let Ok(m) = toml::from_str::<toml::Table>(src) else {
        return Vec::new();
    };
    [
        id_finding(&m, file, src),
        version_finding(&m, file, src),
        api_finding(&m, file, src, current_api),
        update_url_finding(&m, file, src),
    ]
    .into_iter()
    .flatten()
    .collect()
}
