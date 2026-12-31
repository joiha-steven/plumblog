//! The `/api/v1` table, joined from the per-area files in `table/` in the order the router
//! tries them (the first route whose path matches wins).

use super::Route;
use super::backup::BACKUP_STATUS_ROUTE;
use super::packages::{
    PACKAGE_BLOB_PUT_ROUTE, PACKAGE_LIST_ROUTE, PACKAGE_PLUGIN_ACTIVATE_ROUTE,
    PACKAGE_PLUGIN_REMOVE_ALL_ROUTE, PACKAGE_PLUGIN_REMOVE_ROUTE,
    PACKAGE_PLUGIN_REMOVE_WITH_TOKEN_ROUTE, PACKAGE_THEME_ACTIVATE_ROUTE,
    PACKAGE_THEME_INSTALL_ROUTE, PACKAGE_THEME_REMOVE_ROUTE, PACKAGE_UPDATE_INSTALL_ROUTE,
    PACKAGE_ZIP_INSTALL_ROUTE, PLUGIN_JOBS_DEPLOY_ROUTE,
};
use super::update::{
    UPDATE_PROBE_ROUTE, UPDATE_RUN_ROUTE, UPDATE_STATUS_ROUTE, UPDATE_TOKEN_ROUTE,
    UPDATE_TOKEN_VIEW_ROUTE, UPDATE_TURNSTILE_ROUTE,
};

mod admin;
mod comments;
mod content;
mod extensions;
mod media;

/// Update, backup and package routes, each defined beside its feature.
const FEATURES: &[Route] = &[
    UPDATE_STATUS_ROUTE,
    UPDATE_TOKEN_ROUTE,
    UPDATE_TOKEN_VIEW_ROUTE,
    UPDATE_TURNSTILE_ROUTE,
    UPDATE_RUN_ROUTE,
    UPDATE_PROBE_ROUTE,
    BACKUP_STATUS_ROUTE,
    PACKAGE_LIST_ROUTE,
    PACKAGE_BLOB_PUT_ROUTE,
    PACKAGE_THEME_INSTALL_ROUTE,
    PACKAGE_ZIP_INSTALL_ROUTE,
    PACKAGE_UPDATE_INSTALL_ROUTE,
    PACKAGE_THEME_ACTIVATE_ROUTE,
    PACKAGE_PLUGIN_ACTIVATE_ROUTE,
    PACKAGE_THEME_REMOVE_ROUTE,
    PACKAGE_PLUGIN_REMOVE_ROUTE,
    PACKAGE_PLUGIN_REMOVE_ALL_ROUTE,
    PACKAGE_PLUGIN_REMOVE_WITH_TOKEN_ROUTE,
    PLUGIN_JOBS_DEPLOY_ROUTE,
];

const PARTS: &[&[Route]] = &[
    content::ROUTES,
    media::ROUTES,
    comments::ROUTES,
    admin::ROUTES,
    extensions::ROUTES,
    FEATURES,
];

const fn total(parts: &[&[Route]]) -> usize {
    let (mut n, mut i) = (0, 0);
    while i < parts.len() {
        n += parts[i].len();
        i += 1;
    }
    n
}

const COUNT: usize = total(PARTS);

const fn join(parts: &[&[Route]]) -> [Route; COUNT] {
    let mut out = [parts[0][0]; COUNT];
    let (mut at, mut i) = (0, 0);
    while i < parts.len() {
        let mut j = 0;
        while j < parts[i].len() {
            out[at] = parts[i][j];
            at += 1;
            j += 1;
        }
        i += 1;
    }
    out
}

const JOINED: [Route; COUNT] = join(PARTS);

/// The whole `/api/v1` surface.
pub const ROUTES: &[Route] = &JOINED;
