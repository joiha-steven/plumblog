//! The server parts switched on: every loaded plugin (bundled or installed as a package) whose
//! `[server]` table is usable (`Plugin::server`) and whose row in `plugins` is enabled. Read only
//! by the cron run and the save path, never by a reader page.

use std::sync::OnceLock;

use plumblog_model::Result;
use plumblog_model::plugin_server::{
    PluginPlan, RuntimeInfo, SERVER_API, SERVER_API_MIN, ServerApi, ServerManifest,
};
use plumblog_render::Plugin;
use plumblog_store::{SettingsStore, SiteStore};
use worker::Env;

use super::plan::Part;
use crate::d1::D1Store;
use crate::pages::source;
use plumblog_model::package_store::PackageRef;

type Found = (String, String, ServerManifest);

fn server_of(p: &Plugin) -> Option<Found> {
    p.server()
        .map(|s| (p.name().to_owned(), p.version().to_owned(), s.clone()))
}

/// The bundled plugins' server parts, parsed once per isolate.
fn bundled() -> &'static [Found] {
    static ALL: OnceLock<Vec<Found>> = OnceLock::new();
    ALL.get_or_init(|| {
        source::PLUGIN_FILES
            .iter()
            .filter_map(|(name, files)| {
                let url = crate::pages::plugin_assets_url(name);
                Plugin::load(name, &files.to_vec().as_slice(), &url).ok()
            })
            .filter_map(|p| server_of(&p))
            .collect()
    })
}

/// The installed plugins' server parts (`site.plugin_packages`), one R2 read each.
async fn packages(env: &Env, value: Option<&str>) -> Vec<Found> {
    if value.is_none() {
        return Vec::new();
    }
    let env = env.clone();
    let read = move |r: PackageRef| -> std::pin::Pin<Box<dyn Future<Output = _>>> {
        let env = env.clone();
        Box::pin(async move { crate::theme_package::fetch(&env, &r).await })
    };
    crate::plugin_package::read(value, &read, true)
        .await
        .plugins()
        .iter()
        .filter_map(server_of)
        .collect()
}

/// Every loaded server part (switched on or not), the site row's packages and the R2 reads it took.
async fn loaded(env: &Env, store: &D1Store) -> Result<(Vec<Found>, Option<String>, u32)> {
    let head = store.site_head().await?;
    let reads = head.plugin_packages.as_deref().map_or(0, |v| {
        u32::try_from(v.split(',').count()).unwrap_or(u32::MAX)
    });
    let mut all: Vec<Found> = bundled().to_vec();
    all.extend(packages(env, head.plugin_packages.as_deref()).await);
    Ok((all, head.plugin_packages, reads))
}

fn part((name, version, manifest): Found) -> Part {
    Part {
        name,
        version,
        manifest,
    }
}

/// The switched-on server parts, the plugin set's key they were read at ([`key`]), and the calls
/// the read made: 2 queries (the site row, the plugin switches) plus one R2 read per installed
/// plugin.
pub async fn switched_on(env: &Env, store: &D1Store) -> Result<(Vec<Part>, String, u32)> {
    let (all, packages, reads) = loaded(env, store).await?;
    let rows = store.list_plugins().await?;
    let set = key(
        packages.as_deref(),
        rows.iter().map(|p| (p.id.as_str(), p.enabled)),
    );
    let on: Vec<String> = rows
        .into_iter()
        .filter(|p| p.enabled)
        .map(|p| p.id)
        .collect();
    let parts = all
        .into_iter()
        .filter(|(name, _, _)| on.contains(name))
        .map(part)
        .collect();
    Ok((parts, set, 2 + reads))
}

/// Whether `name` is a plugin bundled in this build, server part or not.
pub fn is_bundled(name: &str) -> bool {
    source::PLUGIN_FILES.iter().any(|(n, _)| *n == name)
}

/// The part named `name` as the plugin Worker has it installed (carried, or `stale`: its code
/// gone, its tables left), when the blog has
/// no manifest for it any more: spoken to at the newest contract both sides know.
pub fn carried(info: &RuntimeInfo, name: &str) -> Option<Part> {
    // After a `deploy_jobs` without its code, an installed part is listed in `stale` only.
    let version = info
        .plugins
        .iter()
        .find(|b| b.name == name)
        .and_then(|b| b.installed.clone())
        .or_else(|| {
            info.stale
                .iter()
                .find(|s| s.name == name)
                .map(|s| s.installed.clone())
        })?;
    // Built in place: deserializing a json! value pulls in ~5.6 KB of serde for this one use.
    let manifest = ServerManifest {
        entry: "server/index.mjs".to_owned(),
        api: ServerApi {
            min: SERVER_API_MIN,
            max: info.api.min(SERVER_API),
        },
        plan: PluginPlan::default(),
        events: Vec::new(),
        permissions: Vec::new(),
        hosts: Vec::new(),
        unknown: std::collections::BTreeMap::new(),
    };
    Some(Part {
        name: name.to_owned(),
        version,
        manifest,
    })
}

/// The server part of the stored plugin package `value` (`<id>@<version>#<hash>`), switched
/// on or not; one R2 read.
pub async fn of_package(env: &Env, value: &str) -> Option<Part> {
    packages(env, Some(value))
        .await
        .into_iter()
        .next()
        .map(part)
}

/// The plugin set as the cron gate (entry.mjs `PLUGINS_DUE`) builds it in SQL:
/// `<plugin_packages>|<id>:<0|1>,...` over the `plugins` rows in id order. It changes when a
/// plugin is installed, updated or switched, never on a post or comment write. `plugins` comes
/// in id order, as `list_plugins` reads them (`ORDER BY id`, SQLite's byte order, as here).
pub fn key<'a>(packages: Option<&str>, plugins: impl Iterator<Item = (&'a str, bool)>) -> String {
    let list: Vec<String> = plugins
        .map(|(id, on)| format!("{id}:{}", u8::from(on)))
        .collect();
    format!("{}|{}", packages.unwrap_or_default(), list.join(","))
}
