//! Reader pages: home (paged), post, tag, yearly archive and 404, rendered by the theme and
//! kept in the Cache API under a key that includes the site content version.

mod cache;
mod cover;
mod ctx;
mod db;
mod docs;
mod due;
mod entry;
mod folders;
mod home_post;
mod icons;
mod index_pages;
pub(crate) mod menu;
mod newest;
mod plugin_results;
mod prerender;
mod preview;
pub mod preview_boot;
pub(crate) mod reader_db;
mod readiness;
pub(crate) mod routes;
mod routing;
#[cfg(any(test, feature = "contract-tests"))]
pub mod sample;
mod script_policy;
mod search;
mod search_limit;
mod sections;
mod serving;
mod site_data;
pub mod source;
mod stored;
mod stored_toc;
mod system;
mod taxon;
pub(crate) mod year;
#[cfg(test)]
use preview::PREVIEW_MARK;
pub use preview::{editor_type_css, preview};

use crate::d1::D1Store;
#[cfg(test)]
use cache::redirect_cache_control;
use db::{Db, ExtSource};
#[cfg(test)]
use entry::render_with_ready;
use plumblog_render::{Body, PageInfo, Site, Theme, ThemeError};
#[cfg(test)]
use serving::{redirect_allowed, redirect_target};
use source::{IndexPresence, ReaderSource, Settings, StoredPost};
use std::cell::{Cell, RefCell};
use stored::render_stored;
use worker::{Env, Request, Result};

pub use entry::Draft;
pub use entry::Fixed;
pub(crate) use entry::core_text;
pub(crate) use entry::db_source;
use entry::failure;
use entry::live;
use entry::live_search_query;
#[cfg(test)]
pub use entry::render;
pub use entry::render_in;
use entry::render_or_default;
#[cfg(test)]
pub use entry::render_with;
pub use icons::ICON_HASH_META;
use icons::icon_answer;
pub use icons::icon_png_key;
pub use icons::icon_status;
// The jobs list (`jobs.rs` tests) names the cleanup job too.
#[cfg(test)]
pub(crate) use prerender::CLEANUP_JOB;
pub(crate) use prerender::{PRERENDER_JOB, cron as store_cron};
use routing::Choice;
use routing::HTML;
use routing::INDEX_MAX;
use routing::Step;
use routing::doc;
use routing::fold;
use routing::lang_choice;
use routing::route;
use routing::search_redirect;
pub(crate) use search_limit::refusal_lang;
use serving::etag;
use serving::policy_for;
pub use serving::respelled;
pub use serving::serve;
use site_data::home_alternates;
use site_data::site;
use site_data::taxon_alternates;
use site_data::to_render;
pub(crate) use system::{Words as SubscriptionWords, subscription as subscription_page};

/// Where the default theme's `assets/` folder is served (Workers static assets).
/// The stamp in the path (build.rs: a hash of the bundled assets) lets them be cached for a
/// year (`_headers`, scripts/assemble-assets): a changed file has a new path, so during a deploy
/// an old page never gets a new file nor a new page an old one.
pub const THEME_ASSETS_URL: &str = concat!("/theme/spring/", env!("PLUMBLOG_ASSET_STAMP"));

/// Where bundled plugin `name`'s `assets/` folder is served: `/plugin/<name>/<stamp>/...`.
pub fn plugin_assets_url(name: &str) -> String {
    format!("/plugin/{name}/{}", env!("PLUMBLOG_ASSET_STAMP"))
}

/// Posts suggested on the 404 page.
const NOT_FOUND_SUGGESTIONS: usize = 5;

/// What a request ends as, before it becomes a `Response`.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Page {
        status: u16,
        content_type: &'static str,
        body: String,
        /// False when part of the page fell back after a failed store read: serve it, but
        /// never let a cache keep it (see `cache_policy`).
        cacheable: bool,
    },
    /// A deterministic redirect (the default language's prefixed URL to its root, a page-1
    /// URL...): the same until the content version changes. The edge keeps it only when the
    /// target renders a page, so random URLs of these shapes cannot fill the cache.
    Redirect(String),
    /// A redirect an owner or a rename stored in `redirects`. Not kept by the edge, and the
    /// browser may keep it for an hour only: a post may later take the old address back.
    Stored(String),
    /// `/favicon.ico` only: a 302 browsers may keep for an hour, since the target follows the
    /// `site_icon` setting and a permanent redirect would pin the old icon.
    TempRedirect(String),
    /// The favicon's 302 to the owner's off-site `site_icon`, the only redirect that leaves the
    /// site. Built by [`favicon`] alone: never from anything in the request.
    ExternalRedirect(String),
}

/// Why a page could not be rendered: the theme's templates failed (a pushed theme may then
/// fall back to the default), or anything else (storage, the theme failing to load), which
/// takes the plain error path.
#[derive(Debug, PartialEq, Eq)]
pub enum RenderError {
    Theme(String),
    Other(String),
}

impl RenderError {
    #[must_use]
    pub fn detail(&self) -> &str {
        match self {
            Self::Theme(d) | Self::Other(d) => d,
        }
    }
}

/// The theme pages render with (pushed or embedded default; see `crate::theme_runtime`).
fn theme() -> std::result::Result<crate::theme_runtime::ActiveTheme, &'static ThemeError> {
    crate::theme_runtime::current()
}

/// The theme with this site's stored options and enabled plugins, and whether both were
/// read. Reading them may fail (D1 hiccup): the page then uses defaults rather than failing,
/// the log says why, and the caller must not let it be cached.
async fn configured(
    base: &Theme,
    ext: &impl ExtSource,
) -> std::result::Result<(Theme, bool), String> {
    // One read feeds both, so one failure drops theme and plugin options to defaults together
    // (`complete = false`, both log lines).
    let mut complete = true;
    let bundled = base.plugin_names();
    let (stored, plugins) = match ext.render_options(base.name(), &bundled).await {
        Ok(v) => v,
        Err(e) => {
            warn(&format!(
                "option.read_failed owner=theme:{} detail={e}",
                base.name()
            ));
            if !bundled.is_empty() {
                warn(&format!("plugin.read_failed detail={e}"));
            }
            complete = false;
            (Vec::new(), Vec::new())
        }
    };
    // A plugin whose Worker bindings are missing (plugin.toml `requires`) is not active, so
    // none of its partials render; the admin's plugin list says why.
    let plugins: Vec<_> = plugins
        .into_iter()
        .filter(|(id, _)| crate::theme_runtime::missing(base.plugin_requires(id)).is_empty())
        .collect();
    let (theme, problems) = base.with_options(&stored, &plugins);
    for p in problems {
        warn(&p);
    }
    Ok((theme, complete))
}

pub(crate) use plumblog_cache::{CROSSED_ICON_CACHE, SEARCH_CACHE_CONTROL};
#[cfg(test)]
use plumblog_cache::{FILE_CACHE_CONTROL, cache_policy};

/// Public URLs when the site has no configured origin: fixed, so every host serves the same
/// ids, and plainly not the real site, so the warning below gets noticed.
pub const UNSET_ORIGIN: &str = plumblog_render::UNSET_ORIGIN;

/// Posts' public URLs for webhook payloads, by the same origin and language rules as reader
/// pages. What [`PostUrls::url`] needs: the origin and default language, or `None` when the
/// settings could not be read (logged once, by [`post_urls`]).
#[derive(Clone)]
pub struct PostUrls(Option<(String, String)>);

/// Reads the settings post URLs need, once: a cron run publishing many posts makes one
/// query for all of them, not one each (`webhooks::PUBLISH_FIXED`). 1 query.
pub async fn post_urls(store: &D1Store) -> PostUrls {
    match try_post_urls(store).await {
        Ok(urls) => urls,
        Err(e) => {
            warn(&format!(
                "webhook.post_url: settings unreadable ({e}); using {UNSET_ORIGIN}"
            ));
            PostUrls(None)
        }
    }
}

/// The reader settings (1 query): the stats rollup matches paths to posts by them.
///
/// # Errors
/// The settings read.
pub(crate) async fn settings(store: &D1Store) -> plumblog_model::Result<source::Settings> {
    Db(store).settings().await
}

/// [`post_urls`] for a caller that must not show placeholder links: the settings read's
/// error, for the caller to log and answer. 1 query.
///
/// # Errors
/// The settings read.
pub async fn try_post_urls(store: &D1Store) -> plumblog_model::Result<PostUrls> {
    let s = Db(store).settings().await?;
    Ok(PostUrls(Some((
        public_origin(&s).to_owned(),
        s.lang.clone(),
    ))))
}

impl PostUrls {
    /// The public origin and the site's default language, or `None` when unread.
    #[must_use]
    pub fn site(&self) -> Option<(&str, &str)> {
        self.0.as_ref().map(|(o, l)| (o.as_str(), l.as_str()))
    }

    /// The public URL of the post `slug` in `lang`.
    #[must_use]
    pub fn url(&self, lang: &str, slug: &str) -> String {
        match &self.0 {
            Some((origin, default)) => format!("{origin}{}", routes::post_in(lang, default, slug)),
            None => format!("{UNSET_ORIGIN}/{lang}{}", routes::post(slug)),
        }
    }

    /// The public origin's address for `path` (an admin screen such as `/admin/comments`).
    #[must_use]
    pub fn at(&self, path: &str) -> String {
        match &self.0 {
            Some((origin, _)) => format!("{origin}{path}"),
            None => format!("{UNSET_ORIGIN}{path}"),
        }
    }
}

fn public_origin(settings: &Settings) -> &str {
    match settings.origin.as_deref().map(|o| o.trim_end_matches('/')) {
        Some(o) if !o.is_empty() => o,
        _ => {
            // Worker log, not the system log: this runs per page view (docs/ARCHITECTURE.md,
            // System log). Rendered pages are cached per content version, so it repeats only
            // once per page per version.
            warn(&format!(
                "settings.origin_missing: public URLs use {UNSET_ORIGIN}; set the site origin (blog setup writes it)"
            ));
            UNSET_ORIGIN
        }
    }
}

/// A Worker log warning. `console_warn!` only exists in wasm, so host tests print to stderr.
fn warn(line: &str) {
    #[cfg(target_arch = "wasm32")]
    worker::console_warn!("{line}");
    #[cfg(not(target_arch = "wasm32"))]
    {
        #[cfg(test)]
        WARNINGS.with(|w| w.borrow_mut().push(line.to_owned()));
        eprintln!("{line}");
    }
}

// The warnings this thread logged, for tests (each test runs on its own thread).
#[cfg(test)]
thread_local! {
    static WARNINGS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// One request's rendering context. Each page method returns `None` for "no such page".
struct Pages<'a, S> {
    src: &'a S,
    theme: Theme,
    /// Site and page facts in the default language; a post in another language swaps both.
    site: Site,
    info: PageInfo,
    per: usize,
    settings: &'a Settings,
    /// Cleared when part of the page fell back after a failed store read (comments).
    complete: Cell<bool>,
    /// Set when the theme's templates failed, so the error is told apart from a store one.
    theme_failed: &'a Cell<bool>,
    /// Which index pages the page's language has, from the settings read (none in a preview).
    footer: Option<IndexPresence>,
    /// The main and footer menus as read for the page's language (`None`: both empty, or not read).
    menu: RefCell<Option<menu::Read>>,
    /// Whether the menu was asked for in this request: it is read at most once, and only by a
    /// page that prints it (`ensure_menu`), so redirects, feeds and 404s pay nothing.
    menu_read: Cell<bool>,
    /// The sections with posts in a language, read with the menu (`ensure_sections`); empty until then.
    sections: RefCell<(String, Vec<source::Tag>)>,
    /// The same for every site language, read on demand by the pages that link other
    /// languages' index pages.
    all_presence: RefCell<Option<Vec<IndexPresence>>>,
    /// What plugins' server parts stored, read once (`ensure_results`); `None` until then.
    results: RefCell<Option<plumblog_render::PluginResults>>,
}

type PageResult = std::result::Result<Option<String>, String>;

#[cfg(test)]
mod author_tests;
#[cfg(test)]
mod comments_paging_tests;
#[cfg(test)]
mod docs_tests;
#[cfg(test)]
mod folder_tests;
#[cfg(test)]
mod footer_menu_tests;
#[cfg(test)]
mod index_tests;
#[cfg(test)]
mod locales_tests;
#[cfg(test)]
mod menu_items_tests;
#[cfg(test)]
mod menu_tests;
#[cfg(test)]
pub(crate) mod off_tests;
#[cfg(test)]
mod options_tests;
#[cfg(test)]
mod package_tests;
#[cfg(test)]
mod reader_tests;
#[cfg(test)]
mod redirect_tests;
#[cfg(test)]
mod search_tests;
#[cfg(test)]
mod sections_tests;
#[cfg(any(test, feature = "contract-tests"))]
pub mod seed;
#[cfg(test)]
mod slug_tests;
#[cfg(test)]
mod switcher_tests;
#[cfg(test)]
mod taxon_tests;
#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
use tests as tests_support;
