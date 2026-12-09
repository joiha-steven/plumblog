//! Loading a theme and rendering pages with it.

use crate::data::{
    Alternate, Body, CommentItem, CommentItemData, Comments, CommentsData, EntryData, IndexItem,
    LangLabel, LanguageLink, LinkData, PageInfo, Post, PostData, RelatedData, Site, YearItem,
    cut_words, toc_tree,
};
use crate::date::{Calendar, DateStyle};
use crate::keys;
use crate::options::{self, FieldType, Format, Group, OptionDecl, Owner, Schema};
use crate::plugin::Plugin;
pub use crate::problem::ThemeError;
use crate::problem::{Problem, ProblemKind};
use crate::theme_css::{VALUE, load_css};
use crate::{PageKind, SLOTS, seo};
use minijinja::value::{Kwargs, Serde, Value};
use minijinja::{Environment, State};
use plumblog_i18n::{Catalog, Key, MissingKeys};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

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
struct Fonts {
    faces: Option<String>,
    /// The typography engine's output for the theme's `[typography]`, written into the JSON
    /// when `theme.toml` was converted (`crate::convert`): the Worker never runs the engine.
    /// The font rules (`{{fonts}}` for the URLs) and the variable block; the engine also fills
    /// `preload` and `preload_by_lang` here.
    #[serde(default)]
    faces_css: Option<String>,
    #[serde(default)]
    vars_css: Option<String>,
    /// The variables (all of them, script rules included) the admin's editor reads, whatever the
    /// level: the reader's own CSS stays as it was.
    #[serde(default)]
    editor_css: Option<String>,
    /// The editor already has this set's font files (the admin ships the writer set): its CSS
    /// leaves the rules out, so the files load once.
    #[serde(default)]
    editor_baked: bool,
    #[serde(default)]
    preload: Vec<String>,
    #[serde(default)]
    preload_by_lang: BTreeMap<String, Vec<String>>,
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
}

/// One site's option values applied to the theme.
#[derive(Clone)]
struct Look {
    css: String,
    /// A chosen value's `sizes`, replacing the theme's `image_sizes`.
    sizes: Option<String>,
    colors: Colors,
    /// What templates read as `theme.options` (see `options::template_values`).
    options: BTreeMap<String, Json>,
    /// Option values as stored or defaulted, for Rust lookups.
    values: BTreeMap<String, Json>,
    js: Vec<String>,
    plugins: Vec<ActivePlugin>,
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
}

/// A loaded theme with one set of option values. [`Theme::load`] applies the defaults;
/// [`Theme::with_options`] gives a copy with a site's stored values.
#[derive(Clone)]
pub struct Theme {
    pub(crate) shared: Arc<Shared>,
    look: Look,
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

impl Theme {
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
        let editor_css = editor_css(&manifest.fonts, &format!("{assets_url}/fonts"));
        // The engine's variables: after the core sheets (which hold the defaults), before the
        // theme's own rules, which read them.
        style_css.insert_str(0, manifest.fonts.vars_css.as_deref().unwrap_or_default());
        // In front, so the theme's own rules and tokens win.
        style_css.insert_str(0, &crate::core_css::load(&manifest.core_css));

        let mut env = Environment::new();
        env.set_formatter(html_formatter);
        // The core's own partials, under `core/`: a theme includes one or ships its own file.
        env.add_template("core/comments.html", include_str!("../core/comments.html"))?;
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
        let mut preload: Vec<&str> = self.shared.preload.iter().map(String::as_str).collect();
        if let Some(extra) = self.shared.preload_by_lang.get(lang) {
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
            for href in self.shared.preload_by_lang.get(other).into_iter().flatten() {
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
                js: &self.look.js,
                preload,
                colors: &self.look.colors,
                options: &self.look.options,
                image_sizes: self.image_sizes(),
            },
        };
        self.run(kind, ser(&ctx), data)
    }

    /// The language's own name from the `lang.<code>` locale key (read in `page_lang`'s
    /// catalog), else the code: a site may use a language the theme has no name for.
    fn language_name(&self, page_lang: &str, code: &str) -> String {
        let key = format!("lang.{code}");
        let name =
            self.shared
                .catalogs
                .get(page_lang)
                .t_template(&key, &[], &MissingKeys::default());
        if name == key { code.to_owned() } else { name }
    }

    /// `page.languages`: every site language, each linking to this page's version in it, else
    /// that language's home; a post page lists only the languages the post has (no link in
    /// place of a missing translation). Empty when the site has one language or the page's own
    /// is not one of them.
    fn language_links(
        &self,
        site: &Site,
        lang: &str,
        body: &Body<'_>,
        home_alternates: &[Alternate],
    ) -> Vec<LanguageLink> {
        if site.languages.len() < 2 || !site.languages.iter().any(|l| l.lang == lang) {
            return Vec::new();
        }
        let mut versions: Vec<Alternate> = Vec::new();
        let mut notice_langs: Vec<&str> = Vec::new();
        match body {
            Body::Post { post, .. } => {
                versions.push(Alternate {
                    lang: post.lang.clone(),
                    url: post.url.clone(),
                });
                versions.extend(post.translations.iter().cloned());
                versions.extend(post.notices.iter().cloned());
                notice_langs.extend(post.notices.iter().map(|n| n.lang.as_str()));
            }
            Body::Home { .. } | Body::Tag { .. } | Body::Series { .. } => {
                versions.extend(home_alternates.iter().cloned());
            }
            _ => {}
        }
        let only_versions = matches!(body, Body::Post { .. });
        site.languages
            .iter()
            .filter(|l| !only_versions || versions.iter().any(|a| a.lang == l.lang))
            .map(|l| LanguageLink {
                lang: l.lang.clone(),
                name: self.language_name(lang, &l.lang),
                url: versions
                    .iter()
                    .find(|a| a.lang == l.lang)
                    .map_or_else(|| l.home_url.clone(), |a| a.url.clone()),
                current: l.lang == lang,
                notice: notice_langs.contains(&l.lang.as_str()),
            })
            .collect()
    }

    /// Template kind, meta description and template data for one body.
    fn body_data<'b>(&self, site: &Site, body: &Body<'b>, lang: &str) -> (PageKind, String, Value) {
        let zone = self.calendar(site);
        let entries = |posts: &[&'b Post]| self.entries(posts, lang, zone);
        match body {
            Body::Home {
                posts,
                older_url,
                newer_url,
            } => plain(
                PageKind::Home,
                site,
                HomeData {
                    posts: entries(posts),
                    older_url: older_url.as_deref(),
                    newer_url: newer_url.as_deref(),
                },
            ),
            Body::Post {
                post,
                prev,
                next,
                comments,
            } => self.post_data(post, *prev, *next, *comments, lang, zone),
            Body::Tag {
                tag,
                posts,
                older_url,
                newer_url,
            } => plain(
                PageKind::Tag,
                site,
                TagData {
                    tag,
                    posts: entries(posts),
                    older_url: older_url.as_deref(),
                    newer_url: newer_url.as_deref(),
                },
            ),
            Body::Author {
                author,
                posts,
                older_url,
                newer_url,
            } => plain(
                PageKind::Author,
                site,
                AuthorData {
                    author,
                    posts: entries(posts),
                    older_url: older_url.as_deref(),
                    newer_url: newer_url.as_deref(),
                },
            ),
            Body::Series {
                series,
                description,
                posts,
                prev_url,
                next_url,
            } => series_data(
                site,
                series,
                description,
                entries(posts),
                prev_url.as_deref(),
                next_url.as_deref(),
            ),
            Body::Archive {
                year,
                posts,
                years,
                older_url,
                newer_url,
            } => archive_data(
                site,
                *year,
                entries(posts),
                years,
                older_url.as_deref(),
                newer_url.as_deref(),
            ),
            Body::TagIndex { items } => plain(PageKind::TagIndex, site, IndexData { items }),
            Body::SeriesIndex { items } => plain(PageKind::SeriesIndex, site, IndexData { items }),
            Body::ArchiveIndex { years } => {
                plain(PageKind::ArchiveIndex, site, YearsData { years })
            }
            Body::NotFound { recent } => plain(
                PageKind::NotFound,
                site,
                NotFoundData {
                    posts: entries(recent),
                },
            ),
            Body::Search { query, posts, more } => plain(
                PageKind::Search,
                site,
                self.search_data(query, posts, *more, lang, zone),
            ),
        }
    }

    /// The search page's template data.
    fn search_data<'a>(
        &self,
        query: &'a str,
        posts: &[&'a Post],
        more: bool,
        lang: &str,
        zone: Calendar,
    ) -> SearchData<'a> {
        SearchData {
            query,
            results: self.entries(posts, lang, zone),
            more,
        }
    }

    /// The post page's template data and meta description.
    fn post_data(
        &self,
        post: &Post,
        prev: Option<&Post>,
        next: Option<&Post>,
        comments: Option<&Comments>,
        chrome: &str,
        zone: Calendar,
    ) -> (PageKind, String, Value) {
        // The page's chrome language dates the post too: on a not-translated page the body is
        // the original's, but every string around it is the page's.
        let entry = self.entry_in(post, chrome, zone);
        let description = entry.excerpt.clone();
        let html = crate::body::html(
            &post.body.html,
            &post.media,
            self.image_sizes(),
            post.cover.is_some(),
        );
        let (toc, toc_entries) = toc_tree(&post.body.toc);
        let data = PostData {
            standfirst: post
                .excerpt
                .as_deref()
                .map(str::trim)
                .filter(|e| !e.is_empty()),
            entry,
            html: &html,
            has_code: post.body.has_code,
            has_math: post.body.has_math,
            has_embed: post.body.has_embed,
            toc,
            toc_entries,
            tags: &post.tags,
            series: post.series.as_ref(),
            author: post.author.as_ref(),
            prev: LinkData::of(prev),
            next: LinkData::of(next),
            related: post
                .related
                .iter()
                .map(|r| {
                    let date = zone.civil(r.published_at);
                    RelatedData {
                        title: &r.title,
                        url: &r.url,
                        lang: &r.lang,
                        date_iso: format!("{:04}-{:02}-{:02}", date.0, date.1, date.2),
                        date_display: self.date_display(chrome, date, zone),
                    }
                })
                .collect(),
        };
        let comments = comments.map(|c| self.comments(chrome, c, zone));
        (
            PageKind::Post,
            description,
            ser(PostPage {
                post: data,
                comments,
            }),
        )
    }

    /// Renders `kind`'s template with a fresh missing-key collector for this render only.
    fn run(&self, kind: PageKind, ctx: Value, data: Value) -> Result<Report, ThemeError> {
        let missing = Arc::new(RenderMissing::default());
        let problems = Arc::new(RenderProblems::default());
        let ctx = minijinja::context! {
            ..minijinja::context! {
                __i18n_missing => Value::from_dyn_object(Arc::clone(&missing)),
                __render_problems => Value::from_dyn_object(Arc::clone(&problems)),
                __plugins => ser(&self.look.plugins),
            },
            ..ctx,
            ..data
        };
        let html = self.shared.env.get_template(kind.template())?.render(ctx)?;
        let problems = std::mem::take(
            &mut *problems
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        Ok(Report {
            html,
            missing: missing.0.take(),
            problems,
        })
    }

    /// The visible title of a tag or archive page, for its social and JSON-LD name.
    fn list_title(&self, lang: &str, body: &Body<'_>) -> Option<String> {
        match body {
            Body::Tag { tag, .. } => {
                Some(self.text(lang, keys::TAG_TITLE, &[("name", tag.name.clone())]))
            }
            Body::Series { series, .. } => Some(series.name.clone()),
            Body::Author { author, .. } => Some(author.name.clone()),
            Body::Archive { year, .. } => {
                Some(self.text(lang, keys::ARCHIVE_TITLE, &[("year", year.to_string())]))
            }
            Body::TagIndex { .. } => Some(self.text(lang, keys::BROWSE_TAGS, &[])),
            Body::SeriesIndex { .. } => Some(self.text(lang, keys::BROWSE_SERIES, &[])),
            Body::ArchiveIndex { .. } => Some(self.text(lang, keys::BROWSE_ARCHIVE, &[])),
            _ => None,
        }
    }

    /// Rows dated in the page's language `lang`: a row in another language (an untranslated
    /// original) keeps its own words, but its date sits in the page's meta line.
    fn entries<'a>(&self, posts: &[&'a Post], lang: &str, zone: Calendar) -> Vec<EntryData<'a>> {
        posts.iter().map(|p| self.entry_in(p, lang, zone)).collect()
    }

    fn date_display(&self, lang: &str, date: (i32, u32, u32), cal: Calendar) -> String {
        let style = DateStyle::of(self.look.values.get(crate::date::OPTION));
        crate::date::display(|k, a| self.text(lang, k, a), style, date, cal.hide_year)
    }

    fn calendar(&self, site: &Site) -> Calendar {
        let on = self
            .look
            .values
            .get(crate::date::HIDE_YEAR)
            .and_then(Json::as_bool);
        let hide_year = site.this_year.filter(|_| on == Some(true));
        Calendar {
            zone: site.zone,
            hide_year,
        }
    }

    fn comment_item<'a>(
        &self,
        lang: &str,
        i: &'a CommentItem,
        zone: Calendar,
    ) -> CommentItemData<'a> {
        let (year, month, day) = zone.civil(i.created_at);
        CommentItemData {
            id: i.id,
            author: &i.author,
            owner: i.owner,
            date_iso: format!("{year:04}-{month:02}-{day:02}"),
            date_display: self.date_display(lang, (year, month, day), zone),
            html: &i.html,
            edited: i.edited,
            reply_to: &i.reply_to,
            replies: i
                .replies
                .iter()
                .map(|r| self.comment_item(lang, r, zone))
                .collect(),
        }
    }

    fn comments<'a>(&self, lang: &str, c: &'a Comments, zone: Calendar) -> CommentsData<'a> {
        CommentsData {
            open: c.open,
            items: c
                .items
                .iter()
                .map(|i| self.comment_item(lang, i, zone))
                .collect(),
            count: c.count,
            action_url: &c.action_url,
            turnstile_key: &c.turnstile_key,
            max_length: c.max_length,
            name_max_length: c.name_max_length,
            max_links: c.max_links,
            more: c.more,
        }
    }

    /// One post row, its date written in `date_lang`.
    fn entry_in<'a>(&self, post: &'a Post, date_lang: &str, zone: Calendar) -> EntryData<'a> {
        let (year, month, day) = zone.civil(post.published_at);
        let excerpt_words = self
            .look
            .values
            .get("excerpt_words")
            .and_then(Json::as_u64)
            .map_or(55, |n| usize::try_from(n).unwrap_or(0));
        let excerpt = match &post.excerpt {
            Some(e) if !e.trim().is_empty() => e.trim().to_owned(),
            _ => cut_words(&post.body.excerpt, excerpt_words),
        };
        // Computed on save by the markdown crate; reading never counts words.
        let minutes = post.body.reading_minutes;
        let date_display = self.date_display(date_lang, (year, month, day), zone);
        EntryData {
            title: &post.title,
            url: &post.url,
            lang: &post.lang,
            pinned: post.pinned,
            excerpt,
            date_iso: format!("{year:04}-{month:02}-{day:02}"),
            date_display,
            year,
            reading_minutes: minutes,
            cover: post.cover.as_ref(),
            thumb: post.thumb.as_ref(),
            initial: crate::data::initial(&post.title),
            versions: self.lang_labels(post, date_lang),
        }
    }

    /// `post`'s versions for the labels, by language code; none when it has no translation.
    fn lang_labels(&self, post: &Post, page_lang: &str) -> Vec<LangLabel> {
        if post.translations.is_empty() {
            return Vec::new();
        }
        let mut all = vec![(post.lang.as_str(), post.url.as_str(), true)];
        all.extend(
            post.translations
                .iter()
                .map(|t| (t.lang.as_str(), t.url.as_str(), false)),
        );
        all.sort_by_key(|v| v.0);
        all.into_iter()
            .map(|(lang, url, current)| LangLabel {
                lang: lang.to_owned(),
                name: self.language_name(page_lang, lang),
                url: url.to_owned(),
                current,
            })
            .collect()
    }
}

#[derive(Serialize)]
struct Context<'a> {
    site: &'a Site,
    page: PageData<'a>,
    theme: ThemeData<'a>,
}

#[derive(Serialize)]
struct PageData<'a> {
    kind: &'static str,
    lang: &'a str,
    /// The page language's own name.
    language_name: String,
    /// The language switcher; empty when the site has one language.
    languages: Vec<LanguageLink>,
    dir: &'static str,
    description: &'a str,
    canonical: &'a str,
    /// `page.seo.title`, `og_type`, `image`, `published`, `alternates`, `json_ld`.
    seo: crate::seo::Seo,
}

#[derive(Serialize)]
struct ThemeData<'a> {
    css: &'a str,
    js: &'a [String],
    preload: Vec<&'a str>,
    colors: &'a Colors,
    options: &'a BTreeMap<String, Json>,
    /// The theme's `image_sizes`: the `sizes` of its images.
    image_sizes: &'a str,
}

/// One render and what the Worker should log about it.
#[derive(Debug)]
pub struct Report {
    pub html: String,
    /// `(lang, key)` asked for and found in no locale, each once (`i18n.missing_key`).
    pub missing: Vec<(String, String)>,
    /// Plugin partials left out of this page, one line each (`plugin.broken ...`).
    pub problems: Vec<String>,
}

#[derive(Serialize)]
struct HomeData<'a> {
    posts: Vec<EntryData<'a>>,
    older_url: Option<&'a str>,
    newer_url: Option<&'a str>,
}

#[derive(Serialize)]
struct PostPage<'a> {
    post: PostData<'a>,
    /// Absent (not null) when comments are off, so `{% if comments %}` reads naturally.
    #[serde(skip_serializing_if = "Option::is_none")]
    comments: Option<CommentsData<'a>>,
}

#[derive(Serialize)]
struct TagData<'a> {
    tag: &'a crate::Link,
    posts: Vec<EntryData<'a>>,
    older_url: Option<&'a str>,
    newer_url: Option<&'a str>,
}

/// A series page's template data; its own description is the page's, else the site's.
fn series_data<'a>(
    site: &Site,
    series: &'a crate::Link,
    description: &'a str,
    posts: Vec<EntryData<'a>>,
    prev_url: Option<&'a str>,
    next_url: Option<&'a str>,
) -> (PageKind, String, Value) {
    let meta = if description.trim().is_empty() {
        site.description.clone()
    } else {
        description.to_owned()
    };
    let data = SeriesData {
        series,
        series_description: description,
        posts,
        prev_url,
        next_url,
    };
    (PageKind::Series, meta, ser(data))
}

#[derive(Serialize)]
struct AuthorData<'a> {
    author: &'a crate::Link,
    posts: Vec<EntryData<'a>>,
    older_url: Option<&'a str>,
    newer_url: Option<&'a str>,
}

#[derive(Serialize)]
struct SeriesData<'a> {
    series: &'a crate::Link,
    /// Not `description`: base.html sets that name to the meta text, which falls back to the
    /// site tagline.
    series_description: &'a str,
    posts: Vec<EntryData<'a>>,
    prev_url: Option<&'a str>,
    next_url: Option<&'a str>,
}

#[derive(Serialize)]
struct IndexData<'a> {
    items: &'a [IndexItem],
}

#[derive(Serialize)]
struct YearsData<'a> {
    years: &'a [YearItem],
}

#[derive(Serialize)]
struct ArchiveData<'a> {
    year: i32,
    posts: Vec<EntryData<'a>>,
    years: &'a [crate::Link],
    older_url: Option<&'a str>,
    newer_url: Option<&'a str>,
}

#[derive(Serialize)]
struct NotFoundData<'a> {
    posts: Vec<EntryData<'a>>,
}

#[derive(Serialize)]
struct SearchData<'a> {
    query: &'a str,
    results: Vec<EntryData<'a>>,
    more: bool,
}

/// minijinja's HTML escaping also escapes `/`, which turns every URL into `&#x2f;` noise and
/// adds bytes to each page. Escaping `& < > " '` is what HTML needs (same as `MarkupSafe`).
fn html_formatter(
    out: &mut minijinja::Output,
    state: &mut State,
    value: &Value,
) -> Result<(), minijinja::Error> {
    let text = match value.as_str() {
        Some(s) if !value.is_safe() && *state.auto_escape() == minijinja::AutoEscape::Html => s,
        _ => return minijinja::escape_formatter(out, state, value),
    };
    let mut start = 0;
    for (i, b) in text.bytes().enumerate() {
        let rep = match b {
            b'&' => "&amp;",
            b'<' => "&lt;",
            b'>' => "&gt;",
            b'"' => "&quot;",
            b'\'' => "&#39;",
            _ => continue,
        };
        out.write_str(&text[start..i]).map_err(write_error)?;
        out.write_str(rep).map_err(write_error)?;
        start = i + 1;
    }
    out.write_str(&text[start..]).map_err(write_error)
}

fn write_error(e: std::fmt::Error) -> minijinja::Error {
    minijinja::Error::new(minijinja::ErrorKind::WriteFailure, e.to_string())
}

/// The year archive page's template data.
fn archive_data<'a>(
    site: &Site,
    year: i32,
    posts: Vec<EntryData<'a>>,
    years: &'a [crate::Link],
    older_url: Option<&'a str>,
    newer_url: Option<&'a str>,
) -> (PageKind, String, Value) {
    plain(
        PageKind::Archive,
        site,
        ArchiveData {
            year,
            posts,
            years,
            older_url,
            newer_url,
        },
    )
}

/// The posts a list page shows as rows; none for a post or an index page.
fn listed<'a>(body: &Body<'a>) -> &'a [&'a Post] {
    match body {
        Body::Home { posts, .. }
        | Body::Tag { posts, .. }
        | Body::Author { posts, .. }
        | Body::Series { posts, .. }
        | Body::Archive { posts, .. }
        | Body::Search { posts, .. }
        | Body::NotFound { recent: posts } => posts,
        Body::Post { .. }
        | Body::TagIndex { .. }
        | Body::SeriesIndex { .. }
        | Body::ArchiveIndex { .. } => &[],
    }
}

/// A page with the site's description and no other meta of its own.
fn plain(kind: PageKind, site: &Site, data: impl Serialize) -> (PageKind, String, Value) {
    (kind, site.description.clone(), ser(data))
}

fn ser<T: Serialize>(v: T) -> Value {
    Value::from(Serde(v))
}

/// `civil` months are 1-12; clamp so a bad timestamp can never index out of bounds.
fn page_lang(state: &State) -> String {
    state
        .lookup("page")
        .and_then(|p| p.get_attr("lang").ok())
        .and_then(|l| l.as_str().map(str::to_owned))
        .unwrap_or_else(|| FALLBACK_LANG.to_owned())
}

fn kwargs_strings(kwargs: &Kwargs) -> Result<Vec<(String, String)>, minijinja::Error> {
    kwargs
        .args()
        .map(|k| Ok((k.to_owned(), kwargs.get::<Value>(k)?.to_string())))
        .collect()
}

/// Whether pages in `lang` read right to left (`dir="rtl"`).
#[must_use]
pub fn is_rtl(lang: &str) -> bool {
    matches!(
        lang.split('-').next().unwrap_or(lang),
        "ar" | "he" | "fa" | "ur" | "ps" | "yi"
    )
}

fn add_templates(
    env: &mut Environment<'static>,
    files: &dyn ThemeFiles,
    include: impl Fn(&str) -> bool,
) -> Result<(), ThemeError> {
    for path in files.paths() {
        let Some(name) = path.strip_prefix("templates/") else {
            continue;
        };
        if !include(path) {
            continue;
        }
        let src = files.read(path).unwrap_or_default();
        env.add_template_owned(name.to_owned(), src.to_owned())?;
    }
    Ok(())
}

/// The type the admin editor takes from the theme: the declared values as variables (and the
/// font rules, unless the admin already has the set's files), rebuilt by `editor_css::sanitize`
/// so that nothing of the manifest reaches the admin as CSS. Only the manifest's own inline
/// engine output is read: never a file of the theme. Empty for a theme with no `[typography]`
/// or one converted by an older `blog`: the editor keeps the admin's own type.
fn editor_css(fonts: &Fonts, fonts_url: &str) -> String {
    let Some(vars) = &fonts.editor_css else {
        return String::new();
    };
    let faces = match (&fonts.faces_css, fonts.editor_baked) {
        (Some(css), false) => css.replace("{{fonts}}", fonts_url),
        _ => String::new(),
    };
    crate::editor_css::sanitize(&format!("{faces}{vars}"), &format!("{fonts_url}/"))
}

/// Filters whose output is marked safe, so a partial could print stored text unescaped
/// (`tojson` is safe for `<`, `>` and `&` but not inside an attribute).
const UNSAFE_FILTERS: &[&str] = &["safe", "tojson"];

/// `t("section.key", name=value)` against `catalogs` in the page language, recording keys
/// that exist nowhere.
fn translate(
    state: &State,
    catalogs: &Catalogs,
    key: &str,
    kwargs: &Kwargs,
) -> Result<String, minijinja::Error> {
    let lang = page_lang(state);
    let args = kwargs_strings(kwargs)?;
    let args: Vec<(&str, String)> = args.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    let fallback = MissingKeys::default();
    let missing = state.lookup(MISSING_VAR);
    let missing = missing
        .as_ref()
        .and_then(|v| v.downcast_object_ref::<RenderMissing>())
        .map_or(&fallback, |m| &m.0);
    Ok(catalogs.get(&lang).t_template(key, &args, missing))
}

/// Every `locales/<lang>.toml` of `files`, flattened, on top of `default`'s (templates that
/// fall back to the default theme still find their keys).
pub(crate) fn locale_strings(
    files: &dyn ThemeFiles,
    default: Option<&dyn ThemeFiles>,
) -> Result<BTreeMap<String, HashMap<String, String>>, ThemeError> {
    let mut merged: BTreeMap<String, HashMap<String, String>> = BTreeMap::new();
    for files in default.into_iter().chain([files]) {
        for path in files.paths() {
            let Some(lang) = path
                .strip_prefix("locales/")
                .and_then(|f| f.strip_suffix(LOCALE_SUFFIX))
            else {
                continue;
            };
            let strings = plumblog_i18n::parse(files.read(path).unwrap_or_default())
                .map_err(|e| ThemeError::parsed(format!("{path}: {}", e.detail)))?;
            merged.entry(lang.to_owned()).or_default().extend(strings);
        }
    }
    Ok(merged)
}

/// Catalogs per language, each falling back to English.
pub(crate) fn catalogs(merged: BTreeMap<String, HashMap<String, String>>) -> Catalogs {
    let english_strings = merged.get(FALLBACK_LANG).cloned().unwrap_or_default();
    let by_lang = merged
        .into_iter()
        .map(|(lang, strings)| {
            let fallback = english_strings.clone();
            let catalog = Catalog::new(strings, fallback).with_lang(&lang);
            (lang, catalog)
        })
        .collect();
    Catalogs {
        by_lang,
        english: Catalog::new(english_strings, HashMap::new()),
    }
}

/// Partials get their own environment: same escaping, but without the filters that mark
/// text safe, and without `slot()` (a partial cannot open another slot).
fn partial_env(
    plugins: Vec<Plugin>,
) -> Result<(Environment<'static>, Vec<PluginInfo>), ThemeError> {
    let mut partials = Environment::new();
    partials.set_formatter(html_formatter);
    for f in UNSAFE_FILTERS {
        partials.remove_filter(f);
    }
    let mut plugin_catalogs = HashMap::new();
    let mut infos = Vec::new();
    for p in plugins {
        for (slot, src) in &p.partials {
            partials.add_template_owned(p.template_name(slot), src.clone())?;
        }
        let catalogs = Arc::new(p.catalogs);
        infos.push(PluginInfo {
            slots: p.partials.iter().map(|(s, _)| s.clone()).collect(),
            name: p.name.clone(),
            version: p.version,
            author: p.author,
            descriptions: p.descriptions,
            schema: p.schema,
            catalogs: Arc::clone(&catalogs),
            css: p.css,
            js: p.js,
            requires: p.requires,
        });
        plugin_catalogs.insert(p.name, catalogs);
    }

    partials.add_function(
        "t",
        move |state: &State, key: &str, kwargs: Kwargs| -> Result<String, minijinja::Error> {
            let name = state.lookup(PLUGIN_VAR);
            match name
                .as_ref()
                .and_then(Value::as_str)
                .and_then(|n| plugin_catalogs.get(n))
            {
                Some(c) => translate(state, c, key, &kwargs),
                None => Err(minijinja::Error::new(
                    minijinja::ErrorKind::InvalidOperation,
                    "t() outside a plugin partial",
                )),
            }
        },
    );
    Ok((partials, infos))
}

/// `t`, `asset` and `slot`, the functions every template may call.
/// `s` as a quoted CSS string, safe inside `<style>` (filter `css_string`): text a template
/// puts in CSS, such as a translated label for `content`. HTML escaping is wrong there (the
/// entities show as written), so quotes and backslashes get CSS escapes, and `<`, `>` and `&`
/// hex escapes, so no `</style>` can close the element early.
pub(crate) fn css_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '<' | '>' | '&' => hex_escape(&mut out, c),
            c if c.is_control() => hex_escape(&mut out, c),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A CSS hex escape, `\3c ` for `<`; the space ends it, so a following hex digit stays text.
fn hex_escape(out: &mut String, c: char) {
    use std::fmt::Write as _;
    let _ = write!(out, "\\{:x} ", c as u32);
}

fn add_functions(
    env: &mut Environment<'static>,
    theme_catalogs: Arc<Catalogs>,
    partials: Arc<Environment<'static>>,
    assets_url: &str,
    slots: Vec<String>,
) {
    env.add_function(
        "t",
        move |state: &State, key: &str, kwargs: Kwargs| -> Result<String, minijinja::Error> {
            translate(state, &theme_catalogs, key, &kwargs)
        },
    );
    env.add_filter("cloud", crate::cloud::cloud);
    env.add_filter("css_string", |s: &str| {
        Value::from_safe_string(css_string(s))
    });
    crate::asset::add(env, assets_url);
    env.add_function(
        "slot",
        move |state: &State, name: &str| -> Result<Value, minijinja::Error> {
            if !slots.iter().any(|s| s == name) {
                let (kind, list) = if SLOTS.contains(&name) {
                    (ProblemKind::SlotNotDeclared, slots.join(", "))
                } else {
                    (ProblemKind::SlotNotKnown, SLOTS.join(", "))
                };
                let key = if kind == ProblemKind::SlotNotKnown {
                    "known"
                } else {
                    "declared"
                };
                let problem = Problem::new(kind, &[("slot", name), (key, &list)]);
                return Err(minijinja::Error::new(
                    minijinja::ErrorKind::InvalidOperation,
                    problem.to_string(),
                )
                .with_source(problem));
            }
            Ok(Value::from_safe_string(fill_slot(state, &partials, name)))
        },
    );
}

/// `plugin` as its partial reads it: `name`, `slots`, `preview_hidden`, and `options` with
/// each `format` option replaced by its safe string from `raw` (autoescape leaves it as is).
fn with_raw_options(plugin: &Value) -> Value {
    let attr = |k: &str| plugin.get_attr(k).unwrap_or_default();
    let raw = attr("raw");
    let options = attr("options");
    let merged: BTreeMap<String, Value> = options
        .try_iter()
        .into_iter()
        .flatten()
        .filter_map(|k| {
            let key = k.as_str()?.to_owned();
            let v = match raw.get_attr(&key).ok().filter(|v| !v.is_undefined()) {
                Some(r) => Value::from_safe_string(r.as_str().unwrap_or_default().to_owned()),
                None => options.get_attr(&key).unwrap_or_default(),
            };
            Some((key, v))
        })
        .collect();
    minijinja::context! {
        name => attr("name"),
        slots => attr("slots"),
        preview_hidden => attr("preview_hidden"),
        options => Value::from_object(merged),
    }
}

/// Every enabled plugin's partial for `slot`, in plugin-name order. A partial that fails is
/// left out and reported; the page still renders.
fn fill_slot(state: &State, partials: &Environment<'static>, slot: &str) -> String {
    let mut out = String::new();
    let Some(plugins) = state.lookup(PLUGINS_VAR) else {
        return out;
    };
    let problems = state.lookup(PROBLEMS_VAR);
    let report = |p: String| {
        if let Some(r) = problems
            .as_ref()
            .and_then(|v| v.downcast_object_ref::<RenderProblems>())
        {
            r.push(p);
        }
    };
    let Ok(iter) = plugins.try_iter() else {
        return out;
    };
    for plugin in iter {
        let name = plugin
            .get_attr("name")
            .ok()
            .and_then(|n| n.as_str().map(str::to_owned))
            .unwrap_or_default();
        let has_slot = plugin
            .get_attr("slots")
            .ok()
            .and_then(|s| s.try_iter().ok())
            .is_some_and(|mut s| s.any(|v| v.as_str() == Some(slot)));
        if !has_slot {
            continue;
        }
        let template = format!("@plugin/{name}/{slot}.html");
        let plugin = with_raw_options(&plugin);
        let rendered = partials.get_template(&template).and_then(|t| {
            t.render(minijinja::context! {
                site => state.lookup("site"),
                page => state.lookup("page"),
                plugin => plugin,
                __plugin => name.clone(),
                __i18n_missing => state.lookup(MISSING_VAR),
            })
        });
        match rendered {
            Ok(html) => out.push_str(&html),
            Err(e) => report(format!(
                "plugin.broken name={name} slot={slot} detail={e:#}"
            )),
        }
    }
    out
}

/// A plugin's options with a `format`, ready to output unescaped ([`ActivePlugin::raw`]).
fn raw_values(schema: &Schema, values: &BTreeMap<String, Json>) -> BTreeMap<String, String> {
    schema
        .decls
        .iter()
        .filter_map(|(key, d)| {
            let text = values.get(key)?.as_str()?;
            let out = match d.format? {
                Format::Css => options::style_text(text),
                Format::Html => text.to_owned(),
            };
            Some((key.clone(), out))
        })
        .collect()
}

/// Applies stored values: options, color tokens, the chosen style, enabled plugins.
fn look(
    shared: &Shared,
    stored: &[(String, String)],
    plugins: &[(String, Vec<(String, String)>)],
) -> (Look, Vec<String>) {
    let owner = format!("theme:{}", shared.name);
    let (values, mut problems) = shared.schema.resolve(&owner, stored);

    let (mut colors, s, st) = (shared.colors.clone(), &shared.schema, &shared.styles);
    let mut styles = Vec::new();
    let mut sheets = Vec::new();
    let mut sizes = None;
    for (key, decl) in &shared.schema.decls {
        match decl.kind {
            FieldType::Color if !crate::option_sheet::reads(&s.decls, key) => {
                let token = decl.token.as_deref().unwrap_or(key);
                for (mode, map) in [("light", &mut colors.light), ("dark", &mut colors.dark)] {
                    if let Some(c) = values[key].get(mode).and_then(Json::as_str) {
                        map.insert(token.to_owned(), c.to_owned());
                    }
                }
            }
            FieldType::Choice => {
                let picked = values[key].as_str().unwrap_or_default();
                let chosen = decl.choices.iter().find(|c| c.value == picked);
                if let Some(path) = chosen.and_then(|c| c.css.as_deref()) {
                    styles.push(path);
                }
            }
            FieldType::Toggle => sheets.extend(crate::option_sheet::sheet(s, key, &values, st)),
            FieldType::Number if decl.css.is_some() || decl.sizes.is_some() => {
                // Only a changed value adds anything, so the default page is the theme as
                // written. The value passed `check_value` and the load check required whole
                // bounds, so it is an integer: no other text can reach the CSS.
                let changed = values[key].as_f64() != decl.default.as_f64();
                if let (true, Some(n)) = (changed, values[key].as_i64()) {
                    let n = n.to_string();
                    if let Some(path) = &decl.css {
                        sheets.push(shared.styles[path.as_str()].replace(VALUE, &n));
                    }
                    // Option keys run in alphabetical order, so the later key wins.
                    if let Some(s) = &decl.sizes {
                        sizes = Some(s.replace(VALUE, &n));
                    }
                }
            }
            _ => {}
        }
    }

    let mut active = Vec::new();
    let mut plugin_css = String::new();
    let mut js = shared.js.clone();
    for (name, stored) in plugins {
        let Some(p) = shared.plugins.iter().find(|p| &p.name == name) else {
            problems.push(format!(
                "plugin.unknown name={name}: enabled but not bundled"
            ));
            continue;
        };
        for slot in &p.slots {
            if !shared.slots.contains(slot) {
                problems.push(format!(
                    "plugin.slot_missing name={name} slot={slot}: theme {} has no such slot",
                    shared.name
                ));
            }
        }
        let (values, more) = p.schema.resolve(&format!("plugin:{name}"), stored);
        problems.extend(more);
        let raw = raw_values(&p.schema, &values);
        active.push(ActivePlugin {
            name: name.clone(),
            options: options::template_values(&p.schema, &values),
            slots: p.slots.clone(),
            raw,
            preview_hidden: false,
        });
        plugin_css.push_str(&p.css);
        js.extend(p.js.iter().cloned());
    }
    // Plugin-name order, whatever order the store listed them in.
    active.sort_by(|a, b| a.name.cmp(&b.name));

    // Same order as ever: fonts, one block of tokens (`light-dark()` lets `color-scheme`
    // switch the palette; docs/ARCHITECTURE.md, renderer contract), the theme, its style,
    // then plugins.
    let mut css = shared.faces_css.clone();
    css.push_str(":root{");
    for (k, light) in &colors.light {
        let dark = &colors.dark[k];
        // Writing to a String cannot fail.
        let _ = write!(css, "--c-{k}:light-dark({light},{dark});");
    }
    css.push('}');
    css.push_str(&shared.style_css);
    for path in styles {
        css.push_str(&shared.styles[path]);
    }
    // After the styles: a width must beat the `--measure` a style sets.
    for sheet in &sheets {
        css.push_str(sheet);
    }
    css.push_str(&plugin_css);

    (
        Look {
            css,
            sizes,
            colors,
            options: options::template_values(&shared.schema, &values),
            values,
            js,
            plugins: active,
        },
        problems,
    )
}
