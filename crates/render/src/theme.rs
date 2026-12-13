//! Loading a theme and rendering pages with it.

use crate::data::{
    Alternate, Body, CommentItem, CommentItemData, Comments, CommentsData, EntryData, IndexItem,
    LangLabel, LanguageLink, LinkData, PageData, PageInfo, Post, PostData, PrimaryTagData,
    RelatedData, SectionLink, Site, TagData, YearItem, cut_words, toc_tree,
};
use crate::date::{Calendar, DateStyle};
use crate::keys;
use crate::options::{self, FieldType, Format, Group, OptionDecl, Owner, Schema};
use crate::plugin::Plugin;
pub use crate::problem::ThemeError;
use crate::problem::{Problem, ProblemKind};
use crate::theme_css::{VALUE, load_css};
use crate::theme_fonts::{Fonts, faces_of, split_key, vars_of};
use crate::{PageKind, SLOTS, seo};
use minijinja::value::{Kwargs, Serde, Value};
use minijinja::{Environment, State};
use plumblog_i18n::{Catalog, Key, MissingKeys};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

mod data;
mod env;
mod pages;
use data::{
    Context, IndexData, NotFoundData, PostPage, SearchData, ThemeData, YearsData, archive_data,
    author_data, home_data, html_formatter, kwargs_strings, listed, page_lang, plain, ser,
    series_data, subscription_data, tag_data,
};
pub use data::{Report, SCRIPT_HOSTS_MARK, UNTRUSTED_CLOSE, UNTRUSTED_OPEN};
pub(crate) use env::*;

/// Read-only access to one theme folder (paths relative to it, `/`-separated).
pub trait ThemeFiles {
    fn read(&self, path: &str) -> Option<&str>;
    /// Every file path, so templates and locales can be discovered.
    fn paths(&self) -> Vec<&str>;
}

/// `(path, text)` pairs, e.g. files embedded with `include_str!`.
impl ThemeFiles for &[(&str, &str)] {
    fn read(&self, path: &str) -> Option<&str> {
        self.iter().find(|(p, _)| *p == path).map(|(_, s)| *s)
    }
    fn paths(&self) -> Vec<&str> {
        self.iter().map(|(p, _)| *p).collect()
    }
}

/// The manifest as the loader reads it: `theme.toml` converted to JSON, because the Worker
/// links no TOML parser. Locale files follow the same rule ([`LOCALE_SUFFIX`]).
pub(crate) const MANIFEST: &str = "theme.toml.json";
/// A locale file is `locales/<lang>` + this.
pub(crate) const LOCALE_SUFFIX: &str = ".toml.json";

#[derive(Deserialize)]
pub(crate) struct Manifest {
    name: String,
    #[serde(default)]
    version: Option<String>,
    /// Who made the theme; shown in the installed list.
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    fonts: Fonts,
    /// Only whether the theme asks for the engine: the engine's output is written into
    /// `fonts` when the manifest is converted, so a theme pushed by an older `blog` has none.
    #[serde(default)]
    typography: Option<EngineAsked>,
    #[serde(default)]
    js: Js,
    /// Plugin slots this theme's templates fill with `slot()`; a plugin partial for any
    /// other slot is not shown.
    #[serde(default)]
    slots: Vec<String>,
    /// The `sizes` attribute of body images: how wide the theme draws them.
    #[serde(default)]
    image_sizes: Option<String>,
    /// Sheets of [`crate::core_css`] to inline; an older core ignores the key and still loads.
    #[serde(default)]
    core_css: Vec<String>,
    #[serde(default)]
    groups: BTreeMap<String, Group>,
    #[serde(default)]
    options: BTreeMap<String, OptionDecl>,
    colors: Colors,
}

#[derive(Deserialize)]
struct EngineAsked {
    engine: Option<u32>,
}

#[derive(Default, Deserialize)]
struct Js {
    #[serde(default)]
    files: Vec<String>,
}

#[derive(Deserialize, Serialize, Clone)]
struct Colors {
    light: BTreeMap<String, String>,
    dark: BTreeMap<String, String>,
}

/// Everything loaded once per Worker isolate: parsing and compiling cost far more than a
/// render, so per-request work is [`Theme::with_options`] (cheap) and the template render.
pub(crate) struct Shared {
    name: String,
    version: Option<String>,
    author: Option<String>,
    descriptions: Descriptions,
    env: Environment<'static>,
    schema: Schema,
    slots: Vec<String>,
    pub(crate) core_css: Vec<String>,
    /// `[typography] engine` is declared but the manifest carries no engine output.
    pub(crate) engine_output_missing: bool,
    image_sizes: String,
    colors: Colors,
    /// Minified `faces.css` (font URLs filled in) and `style.css`, the latter with the
    /// theme's core sheets in front of it.
    faces_css: String,
    /// The type the admin editor takes from this theme ([`Theme::editor_css`]).
    pub(crate) editor_css: String,
    style_css: String,
    /// Minified stylesheet of each style choice, by path.
    styles: BTreeMap<String, String>,
    preload: Vec<String>,
    preload_by_lang: BTreeMap<String, Vec<String>>,
    /// A style choice's own type (`[typography.styles]`), by `option:value`.
    pub(crate) style_fonts: BTreeMap<String, Fonts>,
    js: Vec<String>,
    catalogs: Arc<Catalogs>,
    plugins: Vec<PluginInfo>,
}

/// What rendering needs of a loaded plugin (its templates and locales live in `env` and the
/// `t` function).
struct PluginInfo {
    name: String,
    version: String,
    author: Option<String>,
    descriptions: Descriptions,
    schema: Schema,
    /// Shared with the partials' `t()`, for the option labels the admin shows.
    catalogs: Arc<Catalogs>,
    slots: Vec<String>,
    css: String,
    js: Vec<String>,
    requires: Vec<String>,
    /// `[capabilities] hosts`: where its scripts may load from at run time (`SCRIPT_HOSTS_MARK`).
    hosts: Vec<String>,
    /// `[capabilities] frames` and `frames_any`: what its scripts may frame.
    frames: Vec<crate::plugin::Frame>,
    frames_any: bool,
    embed_pages: bool,
}

/// One site's option values applied to the theme.
#[derive(Clone)]
pub(crate) struct Look {
    css: String,
    /// A chosen value's `sizes`, replacing the theme's `image_sizes`.
    sizes: Option<String>,
    colors: Colors,
    /// What templates read as `theme.options` (see `options::template_values`).
    options: BTreeMap<String, Json>,
    /// Option values as stored or defaulted, for Rust lookups.
    values: BTreeMap<String, Json>,
    js: Vec<String>,
    /// Scripts of the `embed_pages` plugins, added on a page whose post holds embed markup.
    embed_js: Vec<String>,
    plugins: Vec<ActivePlugin>,
    /// The picked style choice's key in `Shared::style_fonts`, when it has its own type.
    pub(crate) fonts: Option<String>,
}

/// An enabled plugin as its partials see it (`plugin.name`, `plugin.options`).
#[derive(Clone, Serialize)]
struct ActivePlugin {
    name: String,
    options: BTreeMap<String, Json>,
    slots: Vec<String>,
    /// Options with a `format`, ready to output unescaped: [`fill_slot`] hands them to the
    /// partial in `plugin.options` as safe strings, so a partial never needs `| safe`.
    raw: BTreeMap<String, String>,
    /// `plugin.preview_hidden`: the draft preview left out non-empty `html` options.
    preview_hidden: bool,
    /// Left out of pages without embed markup (`PluginInfo::embed_pages`).
    embed_pages: bool,
}

/// A loaded theme with one set of option values. [`Theme::load`] applies the defaults;
/// [`Theme::with_options`] gives a copy with a site's stored values.
#[derive(Clone)]
pub struct Theme {
    pub(crate) shared: Arc<Shared>,
    pub(crate) look: Look,
}

/// Keys one render asked for that exist nowhere, passed to the template `t` function through
/// the render context (`Theme` is shared across requests, so it must not hold them).
#[derive(Debug, Default)]
struct RenderMissing(MissingKeys);

impl minijinja::value::Object for RenderMissing {}

/// Context variable holding the render's [`RenderMissing`].
const MISSING_VAR: &str = "__i18n_missing";

/// Plugin partials that failed during one render; the page is served without them.
#[derive(Debug, Default)]
struct RenderProblems(Mutex<Vec<String>>);

impl minijinja::value::Object for RenderProblems {}

impl RenderProblems {
    fn push(&self, p: String) {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(p);
    }
}

const PROBLEMS_VAR: &str = "__render_problems";
/// The enabled plugins, for `slot()`.
const PLUGINS_VAR: &str = "__plugins";
/// Set while a plugin partial renders, so `t()` reads that plugin's locales.
const PLUGIN_VAR: &str = "__plugin";

pub(crate) struct Catalogs {
    by_lang: HashMap<String, Catalog>,
    english: Catalog,
}

impl Catalogs {
    fn get(&self, lang: &str) -> &Catalog {
        self.resolve(lang).1
    }

    /// The catalog for `lang` and the language it is: the nearest of ours (`vi-VN` -> `vi`,
    /// `zh-TW` -> `zh-hant`, `plumblog_i18n::best_match`), else English.
    fn resolve<'a>(&'a self, lang: &str) -> (&'a str, &'a Catalog) {
        if let Some((l, c)) = self.by_lang.get_key_value(lang) {
            return (l, c); // the usual case: a page's language is one of ours
        }
        plumblog_i18n::best_match_by(lang, &|c| self.by_lang.contains_key(c))
            .and_then(|l| self.by_lang.get_key_value(&l))
            .map_or((FALLBACK_LANG, &self.english), |(l, c)| (l.as_str(), c))
    }
}

const FALLBACK_LANG: &str = "en";

/// Locale key holding a theme's or plugin's one-line description (not a manifest field, so
/// it is translated like any other text).
pub(crate) const DESCRIPTION_KEY: &str = "meta.description";
/// A theme's or plugin's human name in its own locales (the folder name is its id).
pub(crate) const NAME_KEY: &str = "meta.name";

/// `meta.description` per language, from the extension's own locale files only (a theme that
/// borrows the default theme's keys does not borrow its description).
#[derive(Default)]
pub(crate) struct Descriptions {
    description: BTreeMap<String, String>,
    name: BTreeMap<String, String>,
}

impl Descriptions {
    pub(crate) fn from_strings(strings: &BTreeMap<String, HashMap<String, String>>) -> Self {
        let pick = |key: &str| {
            strings
                .iter()
                .filter_map(|(l, s)| Some((l.clone(), s.get(key)?.clone())))
                .collect()
        };
        Self {
            description: pick(DESCRIPTION_KEY),
            name: pick(NAME_KEY),
        }
    }

    /// `meta.description` in `lang` (`vi_VN`, `vi-vn`: then `vi`), else English, else `None`.
    pub(crate) fn get(&self, lang: &str) -> Option<String> {
        in_lang(&self.description, lang)
    }

    /// `meta.name`, the human name, with the same fallbacks.
    pub(crate) fn name(&self, lang: &str) -> Option<String> {
        in_lang(&self.name, lang)
    }
}

fn in_lang(map: &BTreeMap<String, String>, lang: &str) -> Option<String> {
    plumblog_i18n::best_match_by(lang, &|c| map.contains_key(c))
        .as_deref()
        .and_then(|l| map.get(l))
        .or_else(|| map.get(FALLBACK_LANG))
        .cloned()
}

/// What the installed list shows of a bundled plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginMeta {
    pub name: String,
    /// `meta.name` in the asked language; `None` when the plugin has none.
    pub title: Option<String>,
    pub version: String,
    pub description: Option<String>,
    pub author: Option<String>,
}

impl Shared {
    /// `option:value` when that style choice has its own type.
    fn style_fonts_key(&self, option: &str, value: &str) -> Option<String> {
        let key = format!("{option}:{value}");
        self.style_fonts.contains_key(&key).then_some(key)
    }
}

impl Theme {
    /// The preload lists of the picked style's type, else the theme's.
    fn preload_lists(&self) -> (&[String], &BTreeMap<String, Vec<String>>) {
        let (style, over) = split_key(self.look.fonts.as_deref());
        // A toggle's set ships no font files, so nothing is preloaded.
        if over.is_some() {
            static NONE: BTreeMap<String, Vec<String>> = BTreeMap::new();
            return (&[], &NONE);
        }
        let own = style.and_then(|k| self.shared.style_fonts.get(k));
        own.map_or((&self.shared.preload, &self.shared.preload_by_lang), |f| {
            (&f.preload, &f.preload_by_lang)
        })
    }

    /// Loads `theme`, taking any template or locale key it lacks from `default` (the default
    /// theme; `None` when loading the default theme itself), with every option at its
    /// default. `plugins` are the bundled plugins that loaded; none is enabled until
    /// [`Theme::with_options`] says so. `assets_url` is where the theme's `assets/` folder
    /// is served from, without a trailing slash.
    ///
    /// # Errors
    /// A missing or invalid `theme.toml`, option declaration, locale file, stylesheet or
    /// template.
    pub fn load(
        theme: &dyn ThemeFiles,
        default: Option<&dyn ThemeFiles>,
        plugins: Vec<Plugin>,
        assets_url: &str,
    ) -> Result<Self, ThemeError> {
        let manifest_src = crate::contract::read_manifest(theme)?;
        let manifest: Manifest = serde_json::from_str(manifest_src)
            .map_err(|e| ThemeError::parsed(format!("{MANIFEST}: {e}")))?;
        if manifest.colors.light.keys().ne(manifest.colors.dark.keys()) {
            return Err(ThemeError::new(Problem::new(
                ProblemKind::ColorsDiffer,
                &[],
            )));
        }
        for slot in &manifest.slots {
            if !SLOTS.contains(&slot.as_str()) {
                return Err(ThemeError::new(crate::plugin::unknown_slot(
                    "theme.toml",
                    slot,
                )));
            }
        }
        let strings = locale_strings(theme, default)?;
        let english = strings.get(FALLBACK_LANG).cloned().unwrap_or_default();
        let descriptions = if default.is_some() {
            Descriptions::from_strings(&locale_strings(theme, None)?)
        } else {
            Descriptions::from_strings(&strings)
        };
        let tokens: BTreeSet<String> = manifest.colors.light.keys().cloned().collect();
        let schema = Schema::check(
            "theme.toml",
            manifest.options,
            manifest.groups,
            &english,
            Owner::Theme(&tokens),
        )
        .map_err(ThemeError::parsed)?;

        let asset = |path: &str| -> String {
            path.strip_prefix("assets/")
                .map_or_else(|| path.to_owned(), |p| format!("{assets_url}/{p}"))
        };
        let (faces_css, mut style_css, styles) = load_css(
            theme,
            (
                manifest.fonts.faces.as_deref(),
                manifest.fonts.faces_css.as_deref(),
            ),
            &schema,
            &asset,
        )?;
        let editor_css = manifest.fonts.editor_sheet(&format!("{assets_url}/fonts"));
        // The engine's variables: after the core sheets (which hold the defaults), before the
        // theme's own rules, which read them.
        style_css.insert_str(0, manifest.fonts.vars_css.as_deref().unwrap_or_default());
        // In front, so the theme's own rules and tokens win.
        style_css.insert_str(0, &crate::core_css::load(&manifest.core_css));

        let mut env = Environment::new();
        env.set_formatter(html_formatter);
        add_core_templates(&mut env)?;
        if let Some(fallback) = default {
            add_templates(&mut env, fallback, |p| theme.read(p).is_none())?;
        }
        add_templates(&mut env, theme, |_| true)?;
        let (partials, infos) = partial_env(plugins)?;

        let catalogs = Arc::new(catalogs(strings));
        add_functions(
            &mut env,
            Arc::clone(&catalogs),
            Arc::new(partials),
            assets_url,
            manifest.slots.clone(),
        );

        let shared = Arc::new(Shared {
            name: manifest.name,
            env,
            version: manifest.version,
            author: manifest.author,
            descriptions,
            schema,
            slots: manifest.slots,
            core_css: manifest.core_css,
            engine_output_missing: manifest.typography.is_some_and(|t| t.engine.is_some())
                && manifest.fonts.vars_css.is_none(),
            image_sizes: manifest
                .image_sizes
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| crate::images::DEFAULT_SIZES.to_owned()),
            colors: manifest.colors,
            faces_css,
            editor_css,
            style_css,
            styles,
            preload: manifest.fonts.preload.iter().map(|p| asset(p)).collect(),
            preload_by_lang: manifest
                .fonts
                .preload_by_lang
                .iter()
                .map(|(l, v)| (l.clone(), v.iter().map(|p| asset(p)).collect()))
                .collect(),
            style_fonts: manifest.fonts.for_styles(&asset),
            js: manifest.js.files.iter().map(|p| asset(p)).collect(),
            catalogs,
            plugins: infos,
        });
        let (look, _) = look(&shared, &[], &[]);
        Ok(Self { shared, look })
    }

    /// This theme with a site's stored option values (`(key, value_json)`, as the store
    /// keeps them) and enabled plugins (`(name, stored values)`). Never fails: a value that
    /// does not fit, an unknown plugin or a slot this theme lacks is left out and reported,
    /// one line each, for the Worker log.
    #[must_use]
    pub fn with_options(
        &self,
        stored: &[(String, String)],
        plugins: &[(String, Vec<(String, String)>)],
    ) -> (Self, Vec<String>) {
        let (look, problems) = look(&self.shared, stored, plugins);
        (
            Self {
                shared: Arc::clone(&self.shared),
                look,
            },
            problems,
        )
    }

    /// This theme as the admin's draft preview renders it: every plugin option with
    /// `format = "html"` is emptied, so the owner's scripts and markup never reach a page
    /// framed by the admin; a plugin that had one sees `plugin.preview_hidden` and may say so.
    /// CSS options stay, so the preview keeps the published look.
    #[must_use]
    pub fn for_preview(&self) -> Self {
        let mut look = self.look.clone();
        for active in &mut look.plugins {
            let Some(p) = self.shared.plugins.iter().find(|p| p.name == active.name) else {
                continue;
            };
            for (key, d) in &p.schema.decls {
                if d.format != Some(Format::Html) {
                    continue;
                }
                if let Some(text) = active.raw.get_mut(key) {
                    active.preview_hidden |= !text.is_empty();
                    text.clear();
                }
                if let Some(v) = active.options.get_mut(key) {
                    *v = Json::String(String::new());
                }
            }
        }
        Self {
            shared: Arc::clone(&self.shared),
            look,
        }
    }

    /// Checks one option value (JSON as stored) against this theme's declaration, or bundled
    /// plugin `plugin`'s. `None`: no such plugin or key, so nothing to check against (such
    /// values are kept and simply not read).
    #[must_use]
    pub fn check_option(
        &self,
        plugin: Option<&str>,
        key: &str,
        raw: &str,
    ) -> Option<Result<(), String>> {
        let schema = match plugin {
            None => &self.shared.schema,
            Some(name) => &self.shared.plugins.iter().find(|p| p.name == name)?.schema,
        };
        schema.check_one(key, raw)
    }

    /// The values a renamed option (`was`) takes from its old key, as rows to add to the stored
    /// ones; empty for an unknown plugin or none to carry.
    #[must_use]
    pub fn carried_options(
        &self,
        plugin: Option<&str>,
        stored: &[(String, String)],
    ) -> Vec<(String, String)> {
        let schema = match plugin {
            None => &self.shared.schema,
            Some(name) => match self.shared.plugins.iter().find(|p| p.name == name) {
                Some(p) => &p.schema,
                None => return Vec::new(),
            },
        };
        schema.carried(stored)
    }

    /// The `format` of bundled plugin `plugin`'s option `key`, if it declares one.
    #[must_use]
    pub fn plugin_option_format(&self, plugin: &str, key: &str) -> Option<Format> {
        let p = self.shared.plugins.iter().find(|p| p.name == plugin)?;
        p.schema.decls.get(key)?.format
    }

    /// The Worker bindings bundled plugin `name` requires (plugin.toml `requires`); empty for
    /// none or an unknown name.
    #[must_use]
    pub fn plugin_requires(&self, name: &str) -> &[String] {
        self.shared
            .plugins
            .iter()
            .find(|p| p.name == name)
            .map_or(&[], |p| p.requires.as_slice())
    }

    /// Names of the bundled plugins that loaded, for listing and enabling.
    #[must_use]
    pub fn plugin_names(&self) -> Vec<&str> {
        self.shared
            .plugins
            .iter()
            .map(|p| p.name.as_str())
            .collect()
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.shared.name
    }

    /// `version` from `theme.toml`, when it says one.
    #[must_use]
    pub fn version(&self) -> Option<&str> {
        self.shared.version.as_deref()
    }

    /// `author` from `theme.toml`, when it says one.
    #[must_use]
    pub fn author(&self) -> Option<&str> {
        self.shared.author.as_deref()
    }

    /// The theme's `meta.description` in `lang`, English as fallback.
    #[must_use]
    pub fn description(&self, lang: &str) -> Option<String> {
        self.shared.descriptions.get(lang)
    }

    /// The theme's `meta.name` (human name) in `lang`, English as fallback.
    #[must_use]
    pub fn title(&self, lang: &str) -> Option<String> {
        self.shared.descriptions.name(lang)
    }

    /// Name, version, author and description (in `lang`) of each bundled plugin that loaded,
    /// ordered by name.
    #[must_use]
    pub fn plugin_meta(&self, lang: &str) -> Vec<PluginMeta> {
        let mut all: Vec<PluginMeta> = self
            .shared
            .plugins
            .iter()
            .map(|p| PluginMeta {
                name: p.name.clone(),
                title: p.descriptions.name(lang),
                version: p.version.clone(),
                description: p.descriptions.get(lang),
                author: p.author.clone(),
            })
            .collect();
        all.sort_by(|a, b| a.name.cmp(&b.name));
        all
    }

    /// The option declarations of this theme, or of bundled plugin `plugin`, as the JSON the
    /// admin builds its forms from, with labels and help in `lang` (see
    /// `Catalogs::resolve`). Built from the schema loaded once per isolate: no parsing.
    /// `None`: no such plugin.
    #[must_use]
    pub fn declarations(&self, plugin: Option<&str>, lang: &str) -> Option<Result<String, String>> {
        let (name, version, schema, catalogs) = match plugin {
            None => (
                self.shared.name.as_str(),
                self.shared.version.as_deref(),
                &self.shared.schema,
                &self.shared.catalogs,
            ),
            Some(n) => {
                let p = self.shared.plugins.iter().find(|p| p.name == n)?;
                (
                    p.name.as_str(),
                    Some(p.version.as_str()),
                    &p.schema,
                    &p.catalogs,
                )
            }
        };
        let (lang, catalog) = catalogs.resolve(lang);
        let missing = MissingKeys::default();
        let text = |key: &str| catalog.t_template(key, &[], &missing);
        Some(schema.declarations(name, version, lang, &text))
    }

    /// A color token (`bg`, `accent`, ...) as the theme resolves it, owner's choices included,
    /// in `mode` (`light` or `dark`). Used by the web app manifest and the default site icon.
    #[must_use]
    pub fn color(&self, mode: &str, token: &str) -> Option<&str> {
        let map = match mode {
            "light" => &self.look.colors.light,
            "dark" => &self.look.colors.dark,
            _ => return None,
        };
        map.get(token).map(String::as_str)
    }

    /// The inlined stylesheet, for the size budget.
    #[must_use]
    pub fn css(&self) -> &str {
        &self.look.css
    }

    /// The `sizes` of this site's images: a chosen value's, else the theme's `image_sizes`.
    fn image_sizes(&self) -> &str {
        self.look
            .sizes
            .as_deref()
            .unwrap_or(&self.shared.image_sizes)
    }

    /// Text for `key` in `lang` (theme locale, then English, then the key itself). Rust keys
    /// are checked against the default theme, which every theme's catalog includes.
    #[must_use]
    pub fn text(&self, lang: &str, key: Key, args: &[(&str, String)]) -> String {
        self.shared.catalogs.get(lang).t(key, args)
    }

    /// Renders one reader page.
    ///
    /// # Errors
    /// A template error, with template name and line.
    pub fn render(
        &self,
        site: &Site,
        page: &PageInfo,
        body: &Body<'_>,
    ) -> Result<String, ThemeError> {
        self.render_reporting(site, page, body).map(|r| r.html)
    }

    /// Like [`Theme::render`], also reporting what the Worker should log: locale keys that
    /// exist nowhere and plugin partials that failed (the page is served without them).
    ///
    /// # Errors
    /// A template error, with template name and line.
    pub fn render_reporting(
        &self,
        site: &Site,
        page: &PageInfo,
        body: &Body<'_>,
    ) -> Result<Report, ThemeError> {
        self.render_reporting_with(site, page, body, &[])
    }

    /// [`Theme::render_reporting`] for a home, tag or series page that has language versions:
    /// `home_alternates` (site-relative hreflang set, this page included) go in its head.
    /// A post page takes its own from its translations and ignores it.
    ///
    /// # Errors
    /// A template error, with template name and line.
    pub fn render_reporting_with(
        &self,
        site: &Site,
        page: &PageInfo,
        body: &Body<'_>,
        home_alternates: &[Alternate],
    ) -> Result<Report, ThemeError> {
        let lang = page.lang.as_str();
        let (kind, description, data) = self.body_data(site, body, lang);
        let (base, by_lang) = self.preload_lists();
        let mut preload: Vec<&str> = base.iter().map(String::as_str).collect();
        if let Some(extra) = by_lang.get(lang) {
            preload.extend(extra.iter().map(String::as_str));
        }
        // The not-translated page shows the original's text under another language's chrome:
        // its letters need their subsets up front too, or they swap in late.
        // A list in one language shows another's originals where a group has no translation
        // (the English home listing Vietnamese posts): their titles and excerpts need those
        // subsets as much.
        let other_langs: Vec<&str> = match body {
            Body::Post { post, .. } => vec![post.lang.as_str()],
            _ => listed(body).iter().map(|p| p.lang.as_str()).collect(),
        };
        for other in other_langs.into_iter().filter(|l| *l != lang) {
            for href in by_lang.get(other).into_iter().flatten() {
                if !preload.contains(&href.as_str()) {
                    preload.push(href);
                }
            }
        }
        let list_title = self.list_title(lang, body);
        let seo = seo::build(
            site,
            page,
            body,
            list_title.as_deref(),
            &description,
            home_alternates,
        );
        let languages = self.language_links(site, lang, body, home_alternates);
        let language_name = self.language_name(lang, lang);
        let embeds = matches!(body, Body::Post { post, .. } if post.body.has_embed);
        let mut js = std::borrow::Cow::Borrowed(self.look.js.as_slice());
        if embeds && !self.look.embed_js.is_empty() {
            js.to_mut().extend_from_slice(&self.look.embed_js);
        }
        let ctx = Context {
            site,
            page: PageData {
                kind: kind.as_str(),
                lang,
                language_name,
                languages,
                dir: if is_rtl(lang) { "rtl" } else { "ltr" },
                description: &description,
                canonical: &page.canonical,
                seo,
            },
            theme: ThemeData {
                css: &self.look.css,
                js: &js,
                preload,
                colors: &self.look.colors,
                options: &self.look.options,
                image_sizes: self.image_sizes(),
            },
        };
        self.run(kind, ser(&ctx), data, embeds)
    }
}

/// Whether pages in `lang` read right to left (`dir="rtl"`).
#[must_use]
pub fn is_rtl(lang: &str) -> bool {
    matches!(
        lang.split('-').next().unwrap_or(lang),
        "ar" | "he" | "fa" | "ur" | "ps" | "yi"
    )
}
