//! Which theme renders: a theme pushed as static assets (`PLUMBLOG_THEME` names it, its text
//! files are one `/_theme/<name>/theme.json`), else the embedded default. Both load once per
//! isolate. A pushed theme that is missing or broken never breaks the site: the default
//! renders and the log says why, once per isolate.
//!
//! A binding value is fixed for a Worker version, and a new version starts new isolates, so
//! the first request's choice holds for the isolate's life. A theme installed into R2 and
//! activated (`crate::theme_package`) comes before both, chosen per request.

use crate::pages::source;
use crate::pages::{THEME_ASSETS_URL, plugin_assets_url};
use crate::reader_locales::{self, ReaderLocales};
use plumblog_render::pushed::MAX_DOCUMENT;
use plumblog_render::{Plugin, PushedTheme, Theme, ThemeError, core_css_names};
use std::cell::RefCell;
use std::ops::Deref;
use std::rc::Rc;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU8;
use worker::Env;

/// Plain-text binding: the active pushed theme's name. Absent or empty: the embedded default.
pub const THEME_VAR: &str = "PLUMBLOG_THEME";
/// Static assets binding (`blog deploy` binds it; tools/wrangler.dev.toml too).
const ASSETS_BINDING: &str = "ASSETS";

/// A pushed theme that loaded, with its page cache tag.
struct Pushed {
    theme: Theme,
    tag: String,
    /// Built while the reader asset was not in: its fallback files and plugins then lack the
    /// other languages' text, so its pages in them are never cached ([`choose`]) until
    /// [`upgrade`] rebuilds it from `source` once the asset is in.
    partial: bool,
    /// Its document: what a rebuild starts from, once the asset is in or when installed
    /// plugins join it ([`with_plugins`]).
    source: PushedTheme,
}

/// The isolate's pushed theme, apart from the statics so a test can wire its own.
struct Slots {
    /// Set once by [`prepare`]: `None` means the embedded default.
    pushed: OnceLock<Option<Pushed>>,
    /// `pushed` rebuilt with every language, when it was built without the reader asset and
    /// the asset came in later ([`Slots::upgrade`]); `None` when that rebuild failed (logged).
    full: OnceLock<Option<Pushed>>,
}

static SLOTS: Slots = Slots::new();
static PUSHED: &OnceLock<Option<Pushed>> = &SLOTS.pushed;

/// The pushed theme in use: the rebuilt one once there is one.
fn active() -> Option<&'static Pushed> {
    SLOTS.active()
}

/// Whether rebuilding the pushed theme with the reader asset failed: its pages beyond the
/// embedded languages stay uncached until the next deploy.
pub fn rebuild_failed() -> bool {
    matches!(SLOTS.full.get(), Some(None))
}

/// The bundled plugins that loaded, with their locale files of the languages beyond the
/// embedded ones when `extra` (the reader asset) is in.
fn plugins(extra: Option<&'static ReaderLocales>) -> Vec<Plugin> {
    source::PLUGIN_FILES
        .iter()
        .filter_map(|(name, files)| {
            let url = plugin_assets_url(name);
            let mut all = files.to_vec();
            if let Some(r) = extra {
                r.add_files(&format!("plugin/{name}/"), &mut all);
            }
            Plugin::load(name, &all.as_slice(), &url)
                .map_err(|e| log(&format!("plugin.broken name={name} detail={e}")))
                .ok()
        })
        .collect()
}

/// The default theme's files: the embedded ones plus `extra`'s locale files.
pub(crate) fn default_files(
    extra: Option<&'static ReaderLocales>,
) -> Vec<(&'static str, &'static str)> {
    let mut all = source::THEME_FILES.to_vec();
    if let Some(r) = extra {
        r.add_files("theme/", &mut all);
    }
    all
}

/// The default theme with the bundled plugins that loaded, in the languages `extra` adds.
pub(crate) fn build(extra: Option<&'static ReaderLocales>) -> Result<Theme, ThemeError> {
    let files = default_files(extra);
    Theme::load(&files.as_slice(), None, plugins(extra), THEME_ASSETS_URL)
}

/// The embedded default theme with the bundled plugins that loaded. Parsing manifests,
/// locales and templates costs more than rendering a page, so it happens once per isolate:
/// the full one (every language) once [`reader_locales::load`] has the reader asset, the
/// embedded languages' only until then (pages must not be cached then, `locales_ready`).
pub fn embedded() -> Result<&'static Theme, &'static ThemeError> {
    static BASE: OnceLock<Result<Theme, ThemeError>> = OnceLock::new();
    static FULL: OnceLock<Result<Theme, ThemeError>> = OnceLock::new();
    match reader_locales::loaded() {
        Some(extra) => FULL.get_or_init(|| build(Some(extra))),
        None => BASE.get_or_init(|| build(None)),
    }
    .as_ref()
}

/// The theme a page renders with: one that lives as long as the isolate, or an installed one,
/// shared so that a later request choosing another never frees it mid-render.
#[derive(Clone)]
pub enum ActiveTheme {
    Static(&'static Theme),
    Package(Rc<crate::theme_package::Loaded>),
}

impl Deref for ActiveTheme {
    type Target = Theme;
    fn deref(&self) -> &Theme {
        match self {
            Self::Static(t) => t,
            Self::Package(p) => &p.theme,
        }
    }
}

/// The theme pages render with: the installed one this request selected, else the pushed one
/// when [`prepare`] loaded it, else the default.
pub fn current() -> Result<ActiveTheme, &'static ThemeError> {
    if let Some(p) = crate::theme_package::selected() {
        return Ok(ActiveTheme::Package(p));
    }
    match active() {
        Some(p) => Ok(ActiveTheme::Static(&p.theme)),
        None => embedded().map(ActiveTheme::Static),
    }
}

/// What one request renders with, read at one moment (no await between the reads), so the
/// theme, the page key and whether the page may be cached all describe the same render. A
/// request that picked the English-only base theme must never cache under a later request's
/// loaded asset or pushed theme.
#[derive(Clone)]
pub struct Choice {
    pub theme: Result<ActiveTheme, &'static ThemeError>,
    /// Every language's text was in the theme (`reader_locales::locales_ready`).
    pub ready: bool,
    /// The theme's part of [`cache_tag`].
    pub tag: &'static str,
    /// The caller's `pages::year::tag_at`: the year's part of the key ([`Self::key_tag`]).
    pub year: &'static str,
    /// False while an installed plugin or the pushed theme under it failed to read
    /// (`theme_package::Loaded::incomplete`): the page lacks part of the set its key names, so
    /// it is never cached, in any language.
    pub complete: bool,
}

impl Choice {
    /// What names the theme this choice renders with (`served_of`), for [`served_header`].
    pub fn served(&self) -> Option<&'static str> {
        served_of(self.tag)
    }

    /// What the render takes from this choice: the asset's readiness and the year tag.
    pub fn fixed(&self) -> crate::pages::Fixed {
        crate::pages::Fixed {
            ready: self.ready,
            year: self.year,
        }
    }

    /// The page key's and `ETag`'s tag: the theme's, then the year's (`pages::year`).
    pub fn key_tag(&self) -> String {
        format!("{}{}", self.tag, self.year)
    }
}

/// The theme, readiness and tag for a request. Readiness is read first: the asset only ever
/// gets loaded, so a default theme read after a true `ready` has every language; a pushed one
/// has them only when built with the asset ([`Pushed::partial`]), an installed one likewise
/// (`theme_package::Loaded::partial`).
///
/// `year`: the request's `pages::year::tag_at`, from the site row it read.
pub fn choose(year: &'static str) -> Choice {
    let ready = reader_locales::locales_ready();
    if let Some(p) = crate::theme_package::selected() {
        return Choice {
            ready: ready && !p.partial,
            tag: p.tag,
            year,
            complete: !p.incomplete,
            theme: Ok(ActiveTheme::Package(p)),
        };
    }
    match active() {
        Some(p) => Choice {
            theme: Ok(ActiveTheme::Static(&p.theme)),
            ready: ready_with(p, ready),
            tag: &p.tag,
            year,
            complete: true,
        },
        None => Choice {
            theme: embedded().map(ActiveTheme::Static),
            ready,
            tag: "",
            year,
            complete: true,
        },
    }
}

/// Whether pages `p` renders may be cached, given [`reader_locales::locales_ready`]: never in
/// the asset's languages while `p` was built without it.
fn ready_with(p: &Pushed, ready: bool) -> bool {
    ready && !p.partial
}

/// Part of the page cache key and `ETag`: empty for the embedded default (so keys stay what
/// they were), `-t<hash prefix>` for a pushed theme, `-p<hash prefix>` for an installed one
/// (`plumblog_model::package_store::package_tag`). A push, an activation or a rollback changes
/// it, so a page rendered with the other theme is never served. Then the year's part
/// (`pages::year`), as in [`Choice::key_tag`].
pub fn cache_tag(year: &str) -> String {
    let theme = match crate::theme_package::selected() {
        Some(p) => p.tag,
        None => active().map_or("", |p| &p.tag),
    };
    format!("{theme}{year}")
}

/// The pushed theme, when [`prepare`] loaded one.
pub fn pushed() -> Option<&'static Theme> {
    active().map(|p| &p.theme)
}

/// The theme name `PLUMBLOG_THEME` binds, trimmed; empty for the embedded default.
pub fn bound(env: &Env) -> String {
    env.var(THEME_VAR)
        .map(|v| v.to_string().trim().to_owned())
        .unwrap_or_default()
}

/// The binding names `name` as the pushed theme, but it did not load (missing, invalid, too
/// large, or not fetched yet): its option declarations are unknown. Call after [`prepare`].
pub fn unavailable(env: &Env, name: &str) -> bool {
    bound(env) == name && pushed().is_none_or(|t| t.name() != name)
}

/// What names the theme that rendered a page, from its cache tag: the pushed theme's hash
/// prefix, `p` and the installed theme's, `None` for the default. [`served_header`] turns it
/// into a header.
fn served_of(tag: &'static str) -> Option<&'static str> {
    tag.strip_prefix("-t")
        .or_else(|| tag.strip_prefix('-').filter(|t| t.starts_with('p')))
}

/// Sets the [`served_header`] of `served` on a page's headers; nothing for the default.
pub fn set_served(h: &worker::Headers, served: Option<&str>) -> worker::Result<()> {
    match served.map(served_header) {
        Some((name, value)) => h.set(name, value),
        None => Ok(()),
    }
}

/// The header for a [`Choice::served`] value: `x-plumblog-theme` for a pushed theme (what `blog deploy`
/// checks), `x-plumblog-package` for an installed one. Hash prefixes are hex, so never `p...`.
pub fn served_header(served: &str) -> (&'static str, &str) {
    match served.strip_prefix('p') {
        Some(h) => (plumblog_model::package_store::PACKAGE_HEADER, h),
        None => (plumblog_render::pushed::THEME_HEADER, served),
    }
}

/// What a pushed-theme log line is about. Each kind is logged once per isolate, so a page
/// view never writes a log line per request, yet one kind never hides another.
#[derive(Clone, Copy)]
pub(crate) enum LogKind {
    Missing,
    Invalid,
    TooLarge,
    FetchFailed,
    RenderFailed,
    PackageFetchFailed,
    UnknownCoreCss,
    ReaderLocales,
}

/// Logs `line` unless a line of `kind` was logged in this isolate; true when it logged.
pub(crate) fn log_once(kind: LogKind, line: &str) -> bool {
    static LOGGED: AtomicU8 = AtomicU8::new(0);
    log_once_in(&LOGGED, kind, line)
}

fn log_once_in(logged: &AtomicU8, kind: LogKind, line: &str) -> bool {
    let bit = 1u8 << (kind as u8);
    if logged.fetch_or(bit, std::sync::atomic::Ordering::Relaxed) & bit != 0 {
        return false;
    }
    log(line);
    true
}

/// The theme to render with after the active theme's templates failed on `path` (an error
/// that only real data shows; storage errors never come here): the embedded default when a
/// pushed theme is active, so readers get a page instead of a 500. The caller must not cache
/// the page. `None` when no pushed theme is active: nothing to fall back to.
pub fn fallback(path: &str, detail: &str) -> Option<&'static Theme> {
    if let Some(p) = crate::theme_package::selected() {
        return fallback_from(p.theme.name(), path, detail);
    }
    fallback_from(active()?.theme.name(), path, detail)
}

pub(crate) fn fallback_from(name: &str, path: &str, detail: &str) -> Option<&'static Theme> {
    log_once(
        LogKind::RenderFailed,
        &format!(
            "theme.pushed_render_failed name={name} path={path} detail={detail}; \
             served with the default theme, not cached"
        ),
    );
    embedded().ok()
}

/// What fetching `theme.json` gave.
pub(crate) enum Fetched {
    Body(String),
    /// 404: the binding names a theme that was never pushed (or was removed).
    Missing,
    /// Over [`MAX_DOCUMENT`] (declared or read): never parsed.
    TooLarge(usize),
    /// Not UTF-8: the same bytes come back on every fetch, so never worth asking again.
    NotText,
    /// Anything else: worth trying again on a later request.
    Failed(String),
}

/// What to do with a fetch result: `Ok(Some)` use it, `Ok(None)` use the default for the
/// isolate's life (logged here), `Err` use the default for this request only.
fn decide(name: &str, fetched: Fetched) -> Result<Option<Pushed>, String> {
    let json = match fetched {
        Fetched::Body(b) => b,
        Fetched::Missing => {
            log_once(
                LogKind::Missing,
                &format!(
                    "theme.pushed_missing name={name} detail=/_theme/{name}/theme.json not \
                     found; using the default theme"
                ),
            );
            return Ok(None);
        }
        Fetched::TooLarge(n) => {
            log_once(
                LogKind::TooLarge,
                &format!(
                    "theme.pushed_invalid name={name} detail=theme.json is {n} bytes, over \
                     {MAX_DOCUMENT}; using the default theme"
                ),
            );
            return Ok(None);
        }
        Fetched::NotText => {
            log_once(
                LogKind::Invalid,
                &format!(
                    "theme.pushed_invalid name={name} detail=theme.json is not UTF-8; using the \
                     default theme"
                ),
            );
            return Ok(None);
        }
        Fetched::Failed(e) => return Err(e),
    };
    match load(name, &json) {
        Ok(p) => Ok(Some(p)),
        Err(e) => {
            log_once(
                LogKind::Invalid,
                &format!("theme.pushed_invalid name={name} detail={e}; using the default theme"),
            );
            Ok(None)
        }
    }
}

/// Parses and loads a pushed theme.
fn load(name: &str, json: &str) -> Result<Pushed, String> {
    load_parsed(name, PushedTheme::parse(json, name)?)
}

/// Loads a parsed push; templates it lacks come from the default theme.
fn load_parsed(name: &str, pushed: PushedTheme) -> Result<Pushed, String> {
    let (theme, partial) = load_theme(name, &pushed, &format!("/_theme/{name}/assets"))?;
    Ok(Pushed {
        theme,
        tag: format!("-t{}", &pushed.hash[..16]),
        partial,
        source: pushed,
    })
}

/// Loads a theme document (pushed or installed) whose `assets/` are served at `assets_url`,
/// with the bundled plugins; templates and locales it lacks come from the default theme. The
/// contract `api` range is checked here (`Theme::load`), so a theme the core cannot run never
/// loads. True beside it when it was built without the reader asset while one is needed: its
/// fallback files and plugins then lack those languages, so its pages in them must not be
/// cached.
pub(crate) fn load_theme(
    name: &str,
    pushed: &PushedTheme,
    assets_url: &str,
) -> Result<(Theme, bool), String> {
    load_theme_with(name, pushed, assets_url, Vec::new())
}

/// [`load_theme`] with `installed` (`crate::plugin_package`) after the bundled plugins.
pub(crate) fn load_theme_with(
    name: &str,
    pushed: &PushedTheme,
    assets_url: &str,
    installed: Vec<Plugin>,
) -> Result<(Theme, bool), String> {
    let extra = reader_locales::loaded();
    let partial = extra.is_none() && !reader_locales::locales_ready();
    let default = default_files(extra);
    let mut all = plugins(extra);
    all.extend(installed);
    let theme =
        Theme::load(pushed, Some(&default.as_slice()), all, assets_url).map_err(|e| e.detail)?;
    if theme.name() != name {
        return Err(format!(
            "theme name {:?} is not the active theme {name:?}",
            theme.name()
        ));
    }
    let unknown = theme.unknown_core_css();
    if !unknown.is_empty() {
        log_once(
            LogKind::UnknownCoreCss,
            &format!(
                "theme.unknown_core_css name={name} asked={} known={}; loaded without them",
                unknown.join(","),
                core_css_names().join(",")
            ),
        );
    }
    Ok((theme, partial))
}

/// `p` rebuilt with every language, once the reader asset is in; `None` while it is not, or
/// when `p` had them already.
fn rebuilt(p: &Pushed) -> Option<Result<Pushed, String>> {
    if !p.partial {
        return None;
    }
    reader_locales::loaded()?;
    Some(load_parsed(p.theme.name(), p.source.clone()))
}

/// The theme pages render with when installed plugins join the bundled ones and no installed
/// theme renders: the pushed theme rebuilt from its document, else the default; with whether
/// it was built without the reader asset, and its cache tag (the base's own, so keys stay
/// what entry.mjs builds).
pub(crate) fn with_plugins(installed: Vec<Plugin>) -> Result<(Theme, bool, &'static str), String> {
    if let Some(p) = active() {
        let name = p.theme.name();
        let assets = format!("/_theme/{name}/assets");
        let (theme, partial) = load_theme_with(name, &p.source, &assets, installed)?;
        return Ok((theme, partial, &p.tag));
    }
    let extra = reader_locales::loaded();
    let partial = extra.is_none() && !reader_locales::locales_ready();
    let mut all = plugins(extra);
    all.extend(installed);
    let files = default_files(extra);
    let theme =
        Theme::load(&files.as_slice(), None, all, THEME_ASSETS_URL).map_err(|e| e.detail)?;
    Ok((theme, partial, ""))
}

/// The pushed theme is bound but this isolate has not loaded it yet (its fetch failed this
/// request): a theme built now on the default would be the wrong base.
pub(crate) fn pushed_pending() -> bool {
    env().is_some_and(|env| !bound(&env).is_empty()) && PUSHED.get().is_none()
}

impl Slots {
    const fn new() -> Self {
        Self {
            pushed: OnceLock::new(),
            full: OnceLock::new(),
        }
    }

    fn active(&self) -> Option<&Pushed> {
        match (self.pushed.get(), self.full.get()) {
            (Some(Some(_)), Some(Some(full))) => Some(full),
            (Some(Some(p)), _) => Some(p),
            _ => None,
        }
    }

    /// Records the first request's choice (two may race through the await; the first stands),
    /// then [`Slots::upgrade`]s it: the asset may be in by now.
    fn settle(&self, choice: Option<Pushed>) {
        let _ = self.pushed.set(choice);
        self.upgrade();
    }

    /// A later request: the asset step (a retried failure may succeed now), then
    /// [`Slots::upgrade`].
    async fn after_asset(&self, asset: impl Future<Output = bool>) {
        let _ = asset.await;
        self.upgrade();
    }

    /// Rebuilds a pushed theme that was built without the reader asset, once per isolate, as
    /// soon as the asset is in, so its pages in those languages become cacheable with their
    /// own text.
    fn upgrade(&self) {
        let Some(Some(p)) = self.pushed.get() else {
            return;
        };
        if self.full.get().is_some() {
            return;
        }
        match rebuilt(p) {
            None => {}
            Some(Ok(full)) => {
                let _ = self.full.set(Some(full));
            }
            Some(Err(e)) => {
                log_once(
                    LogKind::Invalid,
                    &format!(
                        "theme.pushed_invalid name={} detail={e}; rebuilding with every \
                         language failed, its pages beyond the embedded languages stay \
                         uncached",
                        p.theme.name()
                    ),
                );
                let _ = self.full.set(None);
            }
        }
    }
}

/// Theme names are URL path segments: the same shape as option owner names.
fn plain_name(n: &str) -> bool {
    n.len() <= 64
        && n.starts_with(|c: char| c.is_ascii_lowercase())
        && n.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// The reader asset's step, then the pushed theme's: the theme never depends on how the asset
/// went. A failed or final asset only keeps the other languages' pages uncached
/// (`Choice::ready`); the theme's own locale files cover them, and its fallback files include
/// the asset's only when it is in by now (the asset step runs first). Futures, so a test can
/// feed both outcomes.
async fn steps(
    name: &str,
    asset: impl Future<Output = bool>,
    theme: impl Future<Output = Fetched>,
) -> Result<Option<Pushed>, String> {
    let _ = asset.await;
    decide(name, theme.await)
}

/// Chooses the theme for this isolate, fetching the reader locale asset and `theme.json` once (a single request, no
/// per-file fetches). Call before [`current`] or [`cache_tag`] on any request that renders
/// or checks theme options; after the first success it costs nothing.
pub async fn prepare(env: &Env) {
    keep_env(env);
    if PUSHED.get().is_some() {
        // Chosen already; the asset may still be wanted (a retried failure).
        SLOTS.after_asset(reader_locales::load(env)).await;
        return;
    }
    let name = env
        .var(THEME_VAR)
        .map(|v| v.to_string())
        .unwrap_or_default();
    let name = name.trim();
    if name.is_empty() {
        let _ = reader_locales::load(env).await;
        let _ = PUSHED.set(None);
        return;
    }
    if !plain_name(name) {
        let _ = reader_locales::load(env).await;
        log_once(
            LogKind::Invalid,
            &format!(
                "theme.pushed_invalid name={name:?} detail={THEME_VAR} is not a theme name; \
                 using the default theme"
            ),
        );
        let _ = PUSHED.set(None);
        return;
    }
    let times = std::cell::Cell::new((0, 0));
    let theme_fetch = async {
        let started = worker::Date::now().as_millis();
        let fetched = fetch(env, name).await;
        times.set((started, worker::Date::now().as_millis()));
        fetched
    };
    match steps(name, reader_locales::load(env), theme_fetch).await {
        Ok(choice) => {
            if let Some(p) = &choice {
                let (started, fetched_at) = times.get();
                log(&format!(
                    "theme.pushed_loaded name={name} tag={} fetch_ms={} load_ms={}",
                    p.tag,
                    fetched_at.saturating_sub(started),
                    worker::Date::now().as_millis().saturating_sub(fetched_at)
                ));
            }
            // A theme an older `blog` pushed has no font rules: tell the owner (once per
            // theme version, in the system log).
            let unbuilt = choice
                .as_ref()
                .filter(|p| p.theme.engine_output_missing())
                .map(|p| {
                    (
                        p.theme.name().to_owned(),
                        p.theme.version().map(str::to_owned),
                        p.tag.clone(),
                    )
                });
            SLOTS.settle(choice);
            if let Some((n, v, h)) = unbuilt {
                // The cache tag is `-t<hash>`: the log names the bare content hash.
                crate::theme_log::engine_output_missing(
                    env,
                    &n,
                    v.as_deref(),
                    h.trim_start_matches("-t"),
                );
            }
        }
        Err(e) => {
            log_once(
                LogKind::FetchFailed,
                &format!(
                    "theme.pushed_fetch_failed name={name} detail={e}; default theme for this \
                     request"
                ),
            );
        }
    }
}

thread_local! {
    /// This isolate's env, kept by [`prepare`] for [`missing`]. `None` outside a Worker
    /// (native tests): every binding counts as present there unless a test says otherwise.
    static ENV: RefCell<Option<Env>> = const { RefCell::new(None) };
    #[cfg(test)]
    static ABSENT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Keeps `env` for [`missing`] and for reading installed themes from R2 without one.
pub(crate) fn keep_env(env: &Env) {
    ENV.with(|e| *e.borrow_mut() = Some(env.clone()));
}

/// The env [`keep_env`] kept; `None` outside a Worker.
pub(crate) fn env() -> Option<Env> {
    ENV.with(|e| e.borrow().clone())
}

/// Of `required` (a plugin's `requires`, plugin.toml), the Worker bindings this isolate lacks.
/// A plugin with any missing is not active: no partials on pages, and the admin says to
/// redeploy (docs/ARCHITECTURE.md, Plugins). Bindings are fixed per Worker version.
pub fn missing(required: &[String]) -> Vec<String> {
    required
        .iter()
        .filter(|b| !has_binding(b))
        .cloned()
        .collect()
}

fn has_binding(name: &str) -> bool {
    #[cfg(test)]
    if ABSENT.with(|a| a.borrow().iter().any(|x| x == name)) {
        return false;
    }
    ENV.with(|e| {
        e.borrow().as_ref().is_none_or(|env| {
            worker::js_sys::Reflect::get(env, &name.into()).is_ok_and(|v| {
                // `DEMO_MODE` counts only as "1", the value the server's own check reads
                // (`api::demo::enabled`): "0" is off here too.
                if name == "DEMO_MODE" {
                    return v.as_string().is_some_and(|s| s.trim() == "1");
                }
                !v.is_undefined() && !v.is_null()
            })
        })
    })
}

/// Tests: makes [`missing`] report these bindings as absent on this thread.
#[cfg(test)]
pub fn set_absent(names: &[&str]) {
    ABSENT.with(|a| *a.borrow_mut() = names.iter().map(|s| (*s).to_owned()).collect());
}

async fn fetch(env: &Env, name: &str) -> Fetched {
    fetch_asset(env, &format!("/_theme/{name}/theme.json")).await
}

/// One static asset's text through the ASSETS binding, one request, capped at
/// [`MAX_DOCUMENT`].
pub(crate) async fn fetch_asset(env: &Env, path: &str) -> Fetched {
    let assets = match env.assets(ASSETS_BINDING) {
        Ok(a) => a,
        Err(e) => return Fetched::Failed(format!("{ASSETS_BINDING} binding: {e}")),
    };
    // The host is ignored by the assets binding; only the path picks the file.
    let url = format!("https://assets.invalid{path}");
    crate::subrequests::count();
    let mut resp = match assets.fetch(url, None).await {
        Ok(r) => r,
        Err(e) => return Fetched::Failed(format!("fetch: {e}")),
    };
    match resp.status_code() {
        200 => read_capped(&mut resp).await,
        404 => Fetched::Missing,
        s => Fetched::Failed(format!("HTTP {s}")),
    }
}

/// The body, refused unread when `Content-Length` is over [`MAX_DOCUMENT`] and refused as
/// soon as the bytes read pass it (a missing or wrong length cannot get a bigger document
/// parsed): a document too big to load within the request's CPU and memory limits would
/// otherwise end the isolate before it ever falls back.
async fn read_capped(resp: &mut worker::Response) -> Fetched {
    use futures_core::Stream;
    let declared = resp
        .headers()
        .get("content-length")
        .ok()
        .flatten()
        .and_then(|v| v.trim().parse::<usize>().ok());
    if let Some(n) = declared.filter(|n| *n > MAX_DOCUMENT) {
        return Fetched::TooLarge(n);
    }
    let stream = match resp.stream() {
        Ok(s) => s,
        Err(e) => return Fetched::Failed(format!("read: {e}")),
    };
    let mut stream = std::pin::pin!(stream);
    let mut buf = Vec::new();
    while let Some(chunk) = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
        match chunk {
            Ok(c) => buf.extend_from_slice(&c),
            Err(e) => return Fetched::Failed(format!("read: {e}")),
        }
        if buf.len() > MAX_DOCUMENT {
            return Fetched::TooLarge(buf.len());
        }
    }
    String::from_utf8(buf).map_or(Fetched::NotText, Fetched::Body)
}

/// A Worker log warning, as `plugin.broken` always was (`console_warn!` only exists in wasm;
/// host tests print to stderr).
pub(crate) fn log(line: &str) {
    #[cfg(target_arch = "wasm32")]
    worker::console_warn!("{line}");
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{line}");
}

#[cfg(test)]
mod tests;
