//! Plugins installed into R2 and made active without a deploy (issue #456 step D;
//! docs/ARCHITECTURE.md, Theme and plugin packages). `site.plugin_packages` names them; the
//! slot in `crate::theme_package` reads them with the theme, once per new value, and builds
//! one theme with the bundled plugins plus these.
//!
//! A plugin that fails anything is left out and logged as `plugin.package_invalid`; the page
//! renders without it, never a 500. A read that failed (a transient R2 error) marks the set
//! incomplete: its pages are not cached, and the next request reads again.

use crate::pages::source;
use crate::theme_runtime::{LogKind, log, log_once};
use plumblog_model::package_store::{PackageKind, PackageRef};
use plumblog_render::{Plugin, PushedPlugin, package_problems};
use std::pin::Pin;

/// Reads a package document from R2: `Ok(None)` when absent. One type, not a generic, so the
/// async reading code is compiled once into the wasm.
pub type Fetch<'a> =
    &'a dyn Fn(PackageRef) -> Pin<Box<dyn Future<Output = Result<Option<String>, String>>>>;

/// Most installed plugins a site loads: each costs one R2 read and a parse on a new value.
pub const MAX_PLUGINS: usize = 16;

/// The installed plugins that passed every check, in the column's order.
#[derive(Default)]
pub struct Set {
    docs: Vec<(PackageRef, PushedPlugin)>,
    /// A read failed: the set lacks a plugin it names.
    pub incomplete: bool,
}

impl Set {
    pub fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }

    /// The plugins, loaded afresh for each build (a build takes them by value).
    pub fn plugins(&self) -> Vec<Plugin> {
        self.docs
            .iter()
            .filter_map(|(r, d)| Plugin::load(&r.id.name, d, &r.assets_url()).ok())
            .collect()
    }

    pub fn len(&self) -> usize {
        self.docs.len()
    }

    /// The plugins at `picked` (indices into the set), loaded afresh like [`Set::plugins`].
    pub fn plugins_at(&self, picked: &[usize]) -> Vec<Plugin> {
        picked
            .iter()
            .filter_map(|&i| self.docs.get(i))
            .filter_map(|(r, d)| Plugin::load(&r.id.name, d, &r.assets_url()).ok())
            .collect()
    }

    /// Each plugin with its document's text files under `dir` (`(path, text)`, path order):
    /// the plugin Worker's assembler takes the `server/` ones.
    pub fn plugins_with_files(&self, dir: &str) -> Vec<(Plugin, Vec<(String, String)>)> {
        self.docs
            .iter()
            .filter_map(|(r, d)| {
                let plugin = Plugin::load(&r.id.name, d, &r.assets_url()).ok()?;
                let files = d
                    .files
                    .iter()
                    .filter(|(path, _)| path.starts_with(dir))
                    .map(|(path, text)| (path.clone(), text.clone()))
                    .collect();
                Some((plugin, files))
            })
            .collect()
    }

    /// The reference of the plugin at `i`, for its log line.
    pub fn ref_at(&self, i: usize) -> String {
        self.docs.get(i).map(|(r, _)| r.value()).unwrap_or_default()
    }
}

/// Reads and checks every plugin `value` (`site.plugin_packages`) names, through `fetch` (one
/// R2 read each). `quiet`: this value was logged already, so refusals are not logged again.
pub async fn read(value: Option<&str>, fetch: Fetch<'_>, quiet: bool) -> Set {
    let mut set = Set::default();
    let Some(value) = value else {
        return set;
    };
    let bundled: Vec<&str> = source::PLUGIN_FILES.iter().map(|(n, _)| *n).collect();
    for (i, raw) in value.split(',').enumerate() {
        let refuse = |detail: &str| {
            if !quiet {
                log(&format!(
                    "plugin.package_invalid package={raw} detail={detail}; pages render \
                     without it"
                ));
            }
        };
        if i >= MAX_PLUGINS {
            refuse(&format!("over {MAX_PLUGINS} installed plugins"));
            continue;
        }
        let Some(r) = PackageRef::parse(PackageKind::Plugin, raw) else {
            refuse("not <author>/<name>@<version>#<hash16>");
            continue;
        };
        if set.docs.iter().any(|(o, _)| o.id.name == r.id.name) {
            refuse("another installed plugin has this name");
            continue;
        }
        match fetch(r.clone()).await {
            Ok(Some(json)) => match check(&r, &json, &bundled) {
                Ok(doc) => set.docs.push((r, doc)),
                Err(e) => refuse(&e),
            },
            Ok(None) => refuse(&format!("{} is missing", r.doc_key())),
            Err(e) => {
                log_once(
                    LogKind::PackageFetchFailed,
                    &format!(
                        "plugin.package_fetch_failed package={raw} detail={e}; pages render \
                         without it, uncached, until it loads"
                    ),
                );
                set.incomplete = true;
            }
        }
    }
    set
}

/// Parses an installed plugin's document and checks it as install did: its hash, its name,
/// the contract `api` range (`Plugin::load`) and `package_problems` (no `requires`, no
/// undeclared host, not a bundled plugin's name).
pub fn check(r: &PackageRef, json: &str, bundled: &[&str]) -> Result<PushedPlugin, String> {
    let doc = PushedPlugin::parse(json, &r.id.name)?;
    check_parsed(r, &doc, bundled)?;
    Ok(doc)
}

/// [`check`] of a document already parsed (install parses it once to hash it).
pub fn check_parsed(r: &PackageRef, doc: &PushedPlugin, bundled: &[&str]) -> Result<(), String> {
    if !doc.hash.starts_with(&r.hash16) {
        return Err(format!("document hash {} is not {}", doc.hash, r.hash16));
    }
    let plugin = Plugin::load(&r.id.name, doc, &r.assets_url()).map_err(|e| e.detail)?;
    let problems = package_problems(&plugin, doc, bundled);
    if !problems.is_empty() {
        let said: Vec<String> = problems.iter().map(ToString::to_string).collect();
        return Err(said.join("; "));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod fixture;
