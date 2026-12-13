//! Declarative plugins (`plugins/<name>/`): options, HTML partials for slots the theme
//! declares, browser CSS/JS and locales. Partials are templates in the same
//! sandbox as theme templates (autoescape on), and they only fill slots.
//!
//! ```text
//! README.md            for people; allowed, ignored by the loader, not embedded
//! plugin.toml          name, version, id, api, slots, css, js, requires, [server], [capabilities], [groups.*], [options.*]
//! partials/<slot>.html one per declared slot
//! server/              the server part's code, only with a `[server]` table (see `server`)
//! assets/              served at <assets_url>/<path in assets/>
//! locales/<lang>.toml  the plugin's own text; partials call t("section.key")
//! ```
//!
//! The loader reads the TOML files as JSON under `<name>.json` (`plugin.toml.json`, ...):
//! see [`crate::convert`].

use crate::SLOTS;
use crate::css;
use crate::options::{Group, OptionDecl, Owner, Schema, safe_path};
use crate::problem::{Problem, ProblemKind};
use crate::theme::{Catalogs, Descriptions, ThemeError, ThemeFiles, catalogs, locale_strings};
use plumblog_model::plugin_server::ServerManifest;
use serde::Deserialize;
use serde::de::IgnoredAny;
use std::collections::BTreeMap;

mod frames;
mod hosts;
mod server;
pub(crate) use frames::{Frame, frames_on};
pub use hosts::{MAX_HOSTS, check_host, check_hosts, package_problems, undeclared_hosts};
pub(crate) use server::Server;

/// The manifest as the loader reads it (`plugin.toml` converted to JSON).
pub(crate) const MANIFEST: &str = "plugin.toml.json";

/// The one other root file a plugin folder may hold: docs for people, never loaded or shipped.
pub(crate) const README: &str = "README.md";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    name: String,
    version: String,
    /// Package contract fields. The loader checks `api` only (a missing one passes, so plugins
    /// from before the contract still load); `blog plugin check` enforces the rest.
    #[serde(default, rename = "id")]
    _id: Option<IgnoredAny>,
    #[serde(default)]
    api: Option<serde_json::Value>,
    #[serde(default, rename = "update_url")]
    _update_url: Option<IgnoredAny>,
    /// Who made the plugin; shown in the installed list.
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    slots: Vec<String>,
    #[serde(default)]
    css: Vec<String>,
    #[serde(default)]
    js: Vec<String>,
    /// Worker binding names (`STATS`) the plugin needs; without one it counts as not active.
    #[serde(default)]
    requires: Vec<String>,
    /// What the plugin reaches outside the site (see `hosts`).
    #[serde(default)]
    capabilities: Option<Capabilities>,
    /// The server part, read by `server` so that nothing wrong in it refuses the whole file.
    #[serde(default)]
    server: Option<serde_json::Value>,
    #[serde(default)]
    groups: BTreeMap<String, Group>,
    #[serde(default)]
    options: BTreeMap<String, OptionDecl>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Capabilities {
    #[serde(default)]
    hosts: Vec<String>,
    /// Hosts its scripts frame (see `frames`).
    #[serde(default)]
    frames: Vec<Frame>,
    #[serde(default)]
    frames_any: bool,
    /// Its scripts, partials and frame hosts are only for a page whose post holds embed markup.
    #[serde(default)]
    embed_pages: bool,
    /// How many inline scripts its partials write: read by `crate::inline_scripts` at install,
    /// any value here, so a wrong one never stops an installed plugin from loading.
    #[serde(default, rename = "inline_scripts")]
    _inline_scripts: serde_json::Value,
}

/// A plugin that passed every load check. Whether it is enabled is the site's choice
/// ([`crate::Theme::with_options`]).
pub struct Plugin {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) author: Option<String>,
    pub(crate) descriptions: Descriptions,
    pub(crate) schema: Schema,
    /// `(slot, template source)`.
    pub(crate) partials: Vec<(String, String)>,
    /// Minified, inlined after the theme's CSS when enabled.
    pub(crate) css: String,
    /// Public URLs, loaded deferred when enabled.
    pub(crate) js: Vec<String>,
    pub(crate) requires: Vec<String>,
    pub(crate) hosts: Vec<String>,
    pub(crate) frames: Vec<Frame>,
    pub(crate) frames_any: bool,
    pub(crate) embed_pages: bool,
    pub(crate) catalogs: Catalogs,
    pub(crate) server: server::Server,
}

/// Template tags a partial may not use: it fills a slot, it never takes over the page.
/// `autoescape` could switch escaping off; escaping filters are removed from the partial
/// environment instead (see `theme::UNSAFE_FILTERS`).
const FORBIDDEN_TAGS: &[&str] = &[
    "extends",
    "block",
    "include",
    "import",
    "from",
    "autoescape",
];

impl Plugin {
    /// Loads the plugin in folder `folder`. `assets_url` is where its `assets/` folder is
    /// served, without a trailing slash.
    ///
    /// # Errors
    /// Anything wrong with the folder, naming the file, so `blog plugin check` and the log
    /// say exactly what to fix.
    pub fn load(
        folder: &str,
        files: &dyn ThemeFiles,
        assets_url: &str,
    ) -> Result<Self, ThemeError> {
        let err = |p: Problem| ThemeError::new(p.in_plugin(folder));
        let file = |kind, path: &str| err(Problem::new(kind, &[("path", path)]));
        if !is_name(folder) {
            return Err(err(Problem::new(ProblemKind::PluginNameInvalid, &[])));
        }
        let src = files
            .read(MANIFEST)
            .ok_or_else(|| file(ProblemKind::FileMissing, MANIFEST))?;
        let m: Manifest = serde_json::from_str(src)
            .map_err(|e| err(Problem::detail(format!("{MANIFEST}: {e}"))))?;
        crate::contract::check_api(m.api.as_ref(), "plugin.toml").map_err(err)?;
        if m.name != folder {
            return Err(err(Problem::new(
                ProblemKind::PluginNameMismatch,
                &[("name", &m.name)],
            )));
        }
        let (hosts, frames, frames_any, embed_pages) = m
            .capabilities
            .map(|c| (c.hosts, c.frames, c.frames_any, c.embed_pages))
            .unwrap_or_default();
        check_slots(&m.slots)
            .and_then(|()| check_hosts(&hosts))
            .and_then(|()| frames::check_frames(&frames, &m.options))
            .and_then(|()| check_requires(&m.requires))
            .map_err(err)?;
        check_layout(files, &m.slots, m.server.is_some()).map_err(err)?;
        let mut partials = Vec::new();
        for slot in &m.slots {
            if partials.iter().any(|(s, _): &(String, String)| s == slot) {
                return Err(err(Problem::new(ProblemKind::SlotTwice, &[("slot", slot)])));
            }
            let path = format!("partials/{slot}.html");
            let src = files
                .read(&path)
                .ok_or_else(|| file(ProblemKind::FileMissing, &path))?;
            if let Some(tag) = forbidden_tag(src) {
                let tag = format!("{{% {tag} %}}");
                return Err(err(Problem::new(
                    ProblemKind::TagForbidden,
                    &[("path", &path), ("tag", &tag)],
                )));
            }
            if let Some(f) = unsafe_filter(src) {
                return Err(err(Problem::new(
                    ProblemKind::FilterUnsafe,
                    &[("path", &path), ("filter", f)],
                )));
            }
            // Compile once here so a syntax error is a load error, not a broken page.
            let mut env = minijinja::Environment::new();
            env.add_template("partial", src)
                .map_err(|e| err(Problem::detail(format!("{path}: {e:#}"))))?;
            partials.push((slot.clone(), src.to_owned()));
        }
        let asset = |list: &[String]| -> Result<Vec<String>, ThemeError> {
            list.iter()
                .map(|p| {
                    let path = |kind| Problem::new(kind, &[("path", p)]);
                    safe_path(p).map_err(|_| err(path(ProblemKind::PathOutside)))?;
                    let rest = p
                        .strip_prefix("assets/")
                        .ok_or_else(|| err(path(ProblemKind::AssetNotInAssets)))?;
                    if files.read(p).is_none() {
                        return Err(file(ProblemKind::FileMissing, p));
                    }
                    Ok(rest.to_owned())
                })
                .collect()
        };
        let mut css_src = String::new();
        for p in asset(&m.css)? {
            css_src.push_str(files.read(&format!("assets/{p}")).unwrap_or_default());
            css_src.push('\n');
        }
        let js = asset(&m.js)?
            .into_iter()
            .map(|p| format!("{assets_url}/{p}"))
            .collect();
        let strings = locale_strings(files, None).map_err(|e| err(e.problem))?;
        let english = strings.get("en").cloned().unwrap_or_default();
        let schema = Schema::check("plugin.toml", m.options, m.groups, &english, Owner::Plugin)
            .map_err(|e| err(Problem::detail(e)))?;
        Ok(Self {
            name: m.name,
            version: m.version,
            author: m.author,
            descriptions: Descriptions::from_strings(&strings),
            schema,
            partials,
            css: css::minify(&css_src),
            js,
            requires: m.requires,
            hosts,
            frames,
            frames_any,
            embed_pages,
            catalogs: catalogs(strings),
            server: server::Server::read(m.server, files),
        })
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Worker bindings it needs (`requires` in plugin.toml); one missing makes it inactive.
    #[must_use]
    pub fn requires(&self) -> &[String] {
        &self.requires
    }

    /// Outside hosts it declares in `[capabilities] hosts`; none when absent.
    #[must_use]
    pub fn hosts(&self) -> &[String] {
        &self.hosts
    }

    /// Every outside host it declares: `hosts` and `frames` (the host scan and an update's
    /// new-host consent read this).
    #[must_use]
    pub fn outside_hosts(&self) -> Vec<String> {
        let mut all = self.hosts.clone();
        all.extend(self.frames.iter().map(|f| f.host.clone()));
        all.sort_unstable();
        all.dedup();
        all
    }

    /// The server part the plugin Worker runs: `None` without a `[server]` table, or when the
    /// table has a fatal problem.
    #[must_use]
    pub fn server(&self) -> Option<&ServerManifest> {
        self.server.usable()
    }

    /// The `[server]` table as far as it reads, fatal problems and all, for checks and the admin.
    #[must_use]
    pub fn declared_server(&self) -> Option<&ServerManifest> {
        self.server.declared()
    }

    /// Why the table cannot be used when its own `problems()` do not say: unreadable, or a bad host.
    #[must_use]
    pub fn server_fault(&self) -> Option<&Problem> {
        self.server.fault()
    }

    /// Everything wrong with the `[server]` table; empty without one.
    #[must_use]
    pub fn server_problems(&self) -> Vec<Problem> {
        self.server.problems()
    }

    #[must_use]
    pub fn author(&self) -> Option<&str> {
        self.author.as_deref()
    }

    /// The plugin's `meta.description` in `lang`, English as fallback.
    #[must_use]
    pub fn description(&self, lang: &str) -> Option<String> {
        self.descriptions.get(lang)
    }

    /// The plugin's `meta.name` (human name) in `lang`, English as fallback.
    #[must_use]
    pub fn title(&self, lang: &str) -> Option<String> {
        self.descriptions.name(lang)
    }

    /// Bytes this plugin adds to the inlined stylesheet when enabled (size budget).
    #[must_use]
    pub fn css_len(&self) -> usize {
        self.css.len()
    }

    pub(crate) fn template_name(&self, slot: &str) -> String {
        format!("@plugin/{}/{slot}.html", self.name)
    }
}

/// Filters that would print stored text unescaped (also removed from the partial
/// environment, so this only makes the mistake a clear load error).
const UNSAFE_FILTERS: &[&str] = &["safe", "tojson"];

/// The first `| safe` or `| tojson` in `src`, if any.
fn unsafe_filter(src: &str) -> Option<&'static str> {
    src.match_indices('|').find_map(|(i, _)| {
        let rest = src[i + 1..].trim_start();
        UNSAFE_FILTERS.iter().copied().find(|f| {
            rest.strip_prefix(f)
                .is_some_and(|after| !after.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        })
    })
}

fn is_name(n: &str) -> bool {
    n.starts_with(|c: char| c.is_ascii_lowercase())
        && n.len() <= 64
        && n.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Only a plugin's own files, and a partial only for a slot the manifest lists.
fn check_layout(files: &dyn ThemeFiles, slots: &[String], server: bool) -> Result<(), Problem> {
    for path in files.paths() {
        let top = path.split('/').next().unwrap_or_default();
        let kind = if !(path == MANIFEST
            || path == README
            || matches!(top, "partials" | "assets" | "locales")
            || (server && top == "server"))
        {
            ProblemKind::FileForeign
        } else if top == "partials" && !slots.iter().any(|s| path == format!("partials/{s}.html")) {
            ProblemKind::PartialNoSlot
        } else {
            continue;
        };
        return Err(Problem::new(kind, &[("path", path)]));
    }
    Ok(())
}

/// `slots`: each one a theme can offer.
fn check_slots(slots: &[String]) -> Result<(), Problem> {
    match slots.iter().find(|s| !SLOTS.contains(&s.as_str())) {
        Some(slot) => Err(unknown_slot("plugin.toml", slot)),
        None => Ok(()),
    }
}

/// `slot` is not a slot a theme offers, in the manifest `file`.
pub(crate) fn unknown_slot(file: &str, slot: &str) -> Problem {
    Problem::new(
        ProblemKind::SlotUnknown,
        &[("file", file), ("slot", slot), ("known", &SLOTS.join(", "))],
    )
}

/// `requires`: Worker binding names, each once.
fn check_requires(list: &[String]) -> Result<(), Problem> {
    for (i, b) in list.iter().enumerate() {
        if !is_binding(b) {
            return Err(Problem::new(ProblemKind::RequiresInvalid, &[("name", b)]));
        }
        if list[..i].contains(b) {
            return Err(Problem::new(ProblemKind::RequiresTwice, &[("name", b)]));
        }
    }
    Ok(())
}

/// A Worker binding name as `blog deploy` writes them: `STATS`, `MEDIA`.
fn is_binding(n: &str) -> bool {
    n.starts_with(|c: char| c.is_ascii_uppercase())
        && n.len() <= 64
        && n.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// The first forbidden tag in `src`, if any (`{%`, optional `-`/`+`, spaces, then the word).
fn forbidden_tag(src: &str) -> Option<&'static str> {
    src.match_indices("{%").find_map(|(i, _)| {
        let rest = src[i + 2..].trim_start_matches(['-', '+']).trim_start();
        FORBIDDEN_TAGS.iter().copied().find(|t| {
            rest.strip_prefix(t)
                .is_some_and(|after| !after.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{forbidden_tag, is_binding, is_name, unsafe_filter};

    #[test]
    fn names_and_tags() {
        assert!(is_name("reading-time"));
        assert!(is_name("a2"));
        for ok in ["STATS", "MEDIA", "A1_B"] {
            assert!(is_binding(ok), "{ok}");
        }
        for bad in ["", "stats", "1A", "_A", "A-B", "A B", &"A".repeat(65)] {
            assert!(!is_binding(bad), "{bad}");
        }
        for bad in ["", "Reading", "-x", "x_y", "x/y", "..", "x.y"] {
            assert!(!is_name(bad), "{bad}");
        }
        assert_eq!(
            forbidden_tag("{% extends \"base.html\" %}"),
            Some("extends")
        );
        assert_eq!(forbidden_tag("{%- block main %}"), Some("block"));
        assert_eq!(forbidden_tag("{%+include 'x' %}"), Some("include"));
        assert_eq!(forbidden_tag("{% if blocked %}{% endif %}"), None);
        assert_eq!(forbidden_tag("{% for x in imports %}{% endfor %}"), None);
        assert_eq!(
            forbidden_tag("{% autoescape false %}x{% endautoescape %}"),
            Some("autoescape")
        );
        assert_eq!(unsafe_filter("{{ x|safe }}"), Some("safe"));
        assert_eq!(unsafe_filter("{{ x | tojson }}"), Some("tojson"));
        assert_eq!(unsafe_filter("{{ x | safely_named }}"), None);
        assert_eq!(unsafe_filter("{{ a or b }}"), None);
    }
}
