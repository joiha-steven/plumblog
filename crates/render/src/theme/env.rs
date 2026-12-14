//! The template environment: translation, partials, functions, slots and look.

use super::*;

/// The core's templates, added first so the theme (or the default one) may replace each: its
/// partials under `core/`, which a theme includes or ships its own of, and the core pages,
/// which speak the core's words.
pub(super) fn add_core_templates(env: &mut Environment<'static>) -> Result<(), ThemeError> {
    env.add_template(
        "core/comments.html",
        include_str!("../../core/comments.html"),
    )?;
    env.add_template(
        PageKind::Subscription.template(),
        include_str!("../../core/subscription.html"),
    )?;
    Ok(())
}

pub(super) fn add_templates(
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

/// Filters whose output is marked safe, so a partial could print stored text unescaped
/// (`tojson` is safe for `<`, `>` and `&` but not inside an attribute).
pub(super) const UNSAFE_FILTERS: &[&str] = &["safe", "tojson"];

/// `t("section.key", name=value)` against `catalogs` in the page language, recording keys
/// that exist nowhere.
pub(super) fn translate(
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
pub(super) fn partial_env(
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
        let server = p.server().is_some();
        let catalogs = Arc::new(p.catalogs);
        infos.push(PluginInfo {
            server,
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
            hosts: p.hosts,
            frames: p.frames,
            frames_any: p.frames_any,
            embed_pages: p.embed_pages,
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
pub(super) fn hex_escape(out: &mut String, c: char) {
    use std::fmt::Write as _;
    let _ = write!(out, "\\{:x} ", c as u32);
}

pub(super) fn add_functions(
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
    crate::core_js::add(env);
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
pub(super) fn with_raw_options(plugin: &Value, results: Value) -> Value {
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
        results => results,
    }
}

/// Every enabled plugin's partial for `slot`, in plugin-name order. A partial that fails is
/// left out and reported; the page still renders.
pub(super) fn fill_slot(state: &State, partials: &Environment<'static>, slot: &str) -> String {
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
        let results = state
            .lookup("plugins")
            .and_then(|p| p.get_attr(&name).ok())
            .filter(|v| !v.is_undefined())
            // A part with nothing stored still gets the map, so `plugin.results.site` is falsy.
            .unwrap_or_else(|| super::data::ser(crate::PluginResult::default()));
        let plugin = with_raw_options(&plugin, results);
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
pub(super) fn raw_values(
    schema: &Schema,
    values: &BTreeMap<String, Json>,
) -> BTreeMap<String, String> {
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

/// A toggle that is on may swap the font set (`system_fonts`): its key, `+toggle:true`, rides
/// after the picked style's.
fn toggled_fonts(
    shared: &Shared,
    fonts: Option<String>,
    values: &BTreeMap<String, Json>,
) -> Option<String> {
    let on = shared
        .schema
        .decls
        .iter()
        .filter(|(k, d)| d.kind == FieldType::Toggle && values[*k].as_bool() == Some(true))
        .map(|(t, _)| format!("+{t}:true"))
        .find(|k| shared.style_fonts.contains_key(k));
    match on {
        Some(k) => Some(format!("{}{k}", fonts.unwrap_or_default())),
        None => fonts,
    }
}

/// The font rules and the variable blocks of a look's type: the picked style's (else the theme's),
/// and a toggle's font tokens after them, which replace the style's font files.
fn type_css(shared: &Shared, key: Option<&str>) -> (String, String) {
    let (style, over) = split_key(key);
    let own = style.and_then(|k| shared.style_fonts.get(k));
    let over = over.and_then(|k| shared.style_fonts.get(k));
    let faces = if over.is_some() {
        ""
    } else {
        faces_of(own, &shared.faces_css)
    };
    (
        faces.to_owned(),
        format!("{}{}", vars_of(own), vars_of(over)),
    )
}

/// What the enabled plugins add to a look.
struct Plugged {
    active: Vec<ActivePlugin>,
    css: String,
    /// The theme's scripts and then the plugins'.
    js: Vec<String>,
    embed_js: Vec<String>,
}

fn plug_in(
    shared: &Shared,
    plugins: &[(String, Vec<(String, String)>)],
    problems: &mut Vec<String>,
) -> Plugged {
    let mut active = Vec::new();
    let mut plugin_css = String::new();
    let mut js = shared.js.clone();
    let mut embed_js = Vec::new();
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
            embed_pages: p.embed_pages,
        });
        plugin_css.push_str(&p.css);
        let list = if p.embed_pages {
            &mut embed_js
        } else {
            &mut js
        };
        list.extend(p.js.iter().cloned());
    }
    // Plugin-name order, whatever order the store listed them in.
    active.sort_by(|a, b| a.name.cmp(&b.name));
    Plugged {
        active,
        css: plugin_css,
        js,
        embed_js,
    }
}

/// Applies stored values: options, color tokens, the chosen style, enabled plugins.
pub(super) fn look(
    shared: &Shared,
    stored: &[(String, String)],
    plugins: &[(String, Vec<(String, String)>)],
) -> (Look, Vec<String>) {
    let owner = format!("theme:{}", shared.name);
    let (values, mut problems) = shared.schema.resolve(&owner, stored);

    let (mut colors, s, st) = (shared.colors.clone(), &shared.schema, &shared.styles);
    let (mut styles, mut sheets) = (Vec::new(), Vec::new());
    let (mut sizes, mut fonts) = (None, None);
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
                fonts = fonts.or_else(|| shared.style_fonts_key(key, picked));
                let chosen = decl.choices.iter().find(|c| c.value == picked);
                styles.extend(chosen.and_then(|c| c.css.as_deref()));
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
    let fonts = toggled_fonts(shared, fonts, &values);

    let Plugged {
        active,
        css: plugin_css,
        js,
        embed_js,
    } = plug_in(shared, plugins, &mut problems);

    // Same order as ever: fonts, one block of tokens (`light-dark()` lets `color-scheme`
    // switch the palette; docs/ARCHITECTURE.md, renderer contract), the theme, its style,
    // then plugins.
    let (faces, vars) = type_css(shared, fonts.as_deref());
    let mut css = faces;
    css.push_str(":root{");
    for (k, light) in &colors.light {
        let dark = &colors.dark[k];
        // Writing to a String cannot fail.
        let _ = write!(css, "--c-{k}:light-dark({light},{dark});");
    }
    css.push('}');
    css.push_str(&shared.style_css);
    css.push_str(&vars);
    for path in styles {
        css.push_str(&shared.styles[path]);
    }
    // After the styles: a width must beat the `--measure` a style sets.
    for sheet in &sheets {
        css.push_str(sheet);
    }
    let mut list_css = crate::css::without_post_only(&css);
    list_css.push_str(&plugin_css);
    let mut css = crate::css::with_post_only(&css);
    css.push_str(&plugin_css);

    (
        Look {
            css,
            list_css,
            sizes,
            colors,
            options: options::template_values(&shared.schema, &values),
            values,
            js,
            embed_js,
            plugins: active,
            fonts,
        },
        problems,
    )
}
