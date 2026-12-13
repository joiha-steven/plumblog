//! The server parts switched on: every loaded plugin (bundled or installed as a package) whose
//! `[server]` table is usable (`Plugin::server`) and whose row in `plugins` is enabled. Read only
//! by the cron run and the save path, never by a reader page.

use std::sync::OnceLock;

use plumblog_model::Result;
use plumblog_model::plugin_server::ServerManifest;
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

/// Every loaded server part (switched on or not), the site row and the R2 reads it took.
async fn loaded(env: &Env, store: &D1Store) -> Result<(Vec<Found>, i64, u32)> {
    let head = store.site_head().await?;
    let reads = head.plugin_packages.as_deref().map_or(0, |v| {
        u32::try_from(v.split(',').count()).unwrap_or(u32::MAX)
    });
    let mut all: Vec<Found> = bundled().to_vec();
    all.extend(packages(env, head.plugin_packages.as_deref()).await);
    Ok((all, head.content_version, reads))
}

fn part((name, version, manifest): Found) -> Part {
    Part {
        name,
        version,
        manifest,
    }
}

/// The switched-on server parts, the content version they were read at, and the calls the
/// read made: 2 queries (the site row, the plugin switches) plus one R2 read per installed plugin.
pub async fn switched_on(env: &Env, store: &D1Store) -> Result<(Vec<Part>, i64, u32)> {
    let on: Vec<String> = store
        .list_plugins()
        .await?
        .into_iter()
        .filter(|p| p.enabled)
        .map(|p| p.id)
        .collect();
    let (all, version, reads) = loaded(env, store).await?;
    let parts = all
        .into_iter()
        .filter(|(name, _, _)| on.contains(name))
        .map(part)
        .collect();
    Ok((parts, version, 2 + reads))
}

/// The server part of plugin `name`, switched on or not (uninstall comes after switching off).
pub async fn named(env: &Env, store: &D1Store, name: &str) -> Result<Option<Part>> {
    let (all, _, _) = loaded(env, store).await?;
    Ok(all.into_iter().find(|(n, _, _)| n == name).map(part))
}
