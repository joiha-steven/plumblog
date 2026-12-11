//! Option declarations shared by themes (`theme.toml`) and plugins (`plugin.toml`): the
//! schema, its checks at load, and the checks every stored value passes before a template
//! sees it (docs/ARCHITECTURE.md, Plugins and options). Stored values are JSON
//! (`extension_options.value_json`); a value that fails its declaration falls back to the
//! default and is reported, never breaking a page.

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

/// The admin's fixed field types. Unknown types fail to parse, so a theme or plugin with one
/// fails to load instead of rendering half its options.
#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum FieldType {
    ShortText,
    LongText,
    Number,
    Toggle,
    Choice,
    Color,
    Image,
    List,
}

/// What a plugin's `long_text` holds when its value reaches the page unescaped: the only way
/// a partial outputs raw markup, since `| safe` is refused. Only the owner writes plugin
/// options, so the value is the owner's own code (docs/ARCHITECTURE.md, Plugins and options).
#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    /// Output inside `<style>`; any `</style` in it is neutralised ([`style_text`]).
    Css,
    /// Output as-is, scripts included; left out of the admin's draft preview.
    Html,
}

impl Format {
    pub const ALL: [Self; 2] = [Self::Css, Self::Html];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Css => "css",
            Self::Html => "html",
        }
    }
}

/// Cap and default `max_len` of a `long_text` with a `format`, in characters: room for a real
/// stylesheet or snippet. The option route's body cap (`plumblog_model::api::MAX_CODE_OPTION_BODY`)
/// is sized so any value this long fits, whatever its characters.
pub const CODE_MAX: usize = 65_536;

/// CSS made safe to place inside `<style>...</style>`: the element ends at the first `</style`
/// in any case, so each one becomes `<\/style`, which CSS reads as the same characters.
#[must_use]
pub fn style_text(css: &str) -> String {
    const END: &[u8] = b"</style";
    let bytes = css.as_bytes();
    let mut out = String::with_capacity(css.len());
    let mut at = 0;
    let mut i = 0;
    while i + END.len() <= bytes.len() {
        if bytes[i..i + END.len()].eq_ignore_ascii_case(END) {
            out.push_str(&css[at..=i]);
            out.push('\\');
            at = i + 1;
            i += END.len();
        } else {
            i += 1;
        }
    }
    out.push_str(&css[at..]);
    out
}

/// Defaults for limits a declaration may leave out.
const SHORT_TEXT_MAX: usize = 200;
const LONG_TEXT_MAX: usize = 5000;
const LIST_MAX_ITEMS: usize = 20;

impl FieldType {
    pub const ALL: [Self; 8] = [
        Self::ShortText,
        Self::LongText,
        Self::Number,
        Self::Toggle,
        Self::Choice,
        Self::Color,
        Self::Image,
        Self::List,
    ];

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::ShortText => "short_text",
            Self::LongText => "long_text",
            Self::Number => "number",
            Self::Toggle => "toggle",
            Self::Choice => "choice",
            Self::Color => "color",
            Self::Image => "image",
            Self::List => "list",
        }
    }

    /// The stored JSON value and what templates read, for the generated reference.
    #[must_use]
    pub fn value_doc(self) -> String {
        match self {
            Self::ShortText => format!(
                "a string without line breaks, at most `max_len` characters ({SHORT_TEXT_MAX})"
            ),
            Self::LongText => format!("a string, at most `max_len` characters ({LONG_TEXT_MAX})"),
            Self::Number => {
                "a number within `min`..`max`, on the `step` grid from `min`; whole unless `min`, `max` or `step` has a fraction. In a theme, `css` (a stylesheet path) and `sizes` (an image `sizes` string) both use `{value}` for the number: when it is not the default, the sheet is shipped after the chosen styles and `sizes` replaces `image_sizes`. Either needs whole `min`, `max` and `step`".into()
            }
            Self::Toggle => "`true` or `false`. In a theme, `css` names a stylesheet shipped after the chosen styles only while the toggle is on, and `reads` lists the theme's bounded numbers and its colors that sheet uses: each goes in front of it as `--<key>` (`_` as `-`; a number unitless, a color as `light-dark()`), and a color it reads replaces no token".into(),
            Self::Choice => "the `value` of one choice that is not a draft".into(),
            Self::Color => "`{ light = \"#rrggbb\", dark = \"#rrggbb\" }` (3, 4, 6 or 8 hex digits); a theme color replaces its `token`".into(),
            Self::Image => "a media id (integer) or `\"\"` for none; templates read `.id` (`theme.options.<key>.id`), empty when none".into(),
            Self::List => format!(
                "an array of strings without line breaks, at most `max_items` ({LIST_MAX_ITEMS}), each at most `max_len` characters ({SHORT_TEXT_MAX})"
            ),
        }
    }

    /// Declaration keys this type accepts besides the common ones.
    #[must_use]
    pub const fn extra_keys(self) -> &'static [&'static str] {
        match self {
            Self::ShortText => &["max_len"],
            Self::LongText => &["max_len", "format"],
            Self::Number => &["min", "max", "step", "css", "sizes"],
            Self::Toggle => &["css", "reads"],
            Self::Image => &[],
            Self::Choice => &["choices"],
            Self::Color => &["token"],
            Self::List => &["max_items", "max_len"],
        }
    }
}

/// Keys every declaration has, for the generated reference.
pub const COMMON_KEYS: &[(&str, &str)] = &[
    ("type", "one of the field types below (required)"),
    ("label", "locale key of the field name (required)"),
    ("help", "locale key of a one-line explanation"),
    (
        "group",
        "key of a `[groups.<key>]` table (`label`, `icon`, `help`: a line shown above its fields) the field is shown in",
    ),
    ("icon", "name from the admin icon set"),
    (
        "was",
        "old key (or list of up to 8) this option replaced; an owner's value under it is read until the new key is saved",
    ),
    (
        "default",
        "value used until the owner changes it; must pass the same checks as a stored value (required)",
    ),
];

/// `[options.<key>]`. Serialised for the admin's generated forms ([`Schema::declarations`]):
/// locale keys go out as `*_key` beside their text, and the fields whose effective value
/// differs from the declared one (default, limits, choices) are written by the view instead.
#[derive(Deserialize, Serialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct OptionDecl {
    #[serde(rename = "type")]
    pub kind: FieldType,
    #[serde(rename(serialize = "label_key"))]
    pub label: String,
    #[serde(rename(serialize = "help_key"))]
    pub help: Option<String>,
    pub group: Option<String>,
    pub icon: Option<String>,
    #[serde(skip_serializing)]
    pub default: Json,
    /// `color` in a theme: the token it overrides (the option key when absent).
    pub token: Option<String>,
    /// Old key(s) this option replaced; read-time only ([`crate::option_was`]).
    pub was: Option<crate::option_was::Was>,
    #[serde(default, skip_serializing)]
    pub choices: Vec<Choice>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    /// Theme `number`: a stylesheet whose `{value}` is the number, shipped when it is not
    /// the default. Theme `toggle`: a stylesheet shipped while it is on (`option_sheet`).
    #[serde(skip_serializing)]
    pub css: Option<String>,
    /// Theme `toggle`: the options its `css` reads (`option_sheet`).
    #[serde(default, skip_serializing)]
    pub reads: Vec<String>,
    /// Theme `number`: the images' `sizes` with `{value}` filled in, replacing `image_sizes`.
    #[serde(skip_serializing)]
    pub sizes: Option<String>,
    #[serde(skip_serializing)]
    pub max_len: Option<usize>,
    #[serde(skip_serializing)]
    pub max_items: Option<usize>,
    /// `long_text` in a plugin: its value is output unescaped as this ([`Format`]).
    pub format: Option<Format>,
}

#[derive(Deserialize, Serialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Choice {
    pub value: String,
    #[serde(rename(serialize = "label_key"))]
    pub label: String,
    /// Theme styles: one stylesheet shipped after `style.css` when this value is chosen.
    #[serde(skip_serializing)]
    pub css: Option<String>,
    /// Not offered to owners; a stored draft value falls back to the default.
    #[serde(default, skip_serializing)]
    pub draft: bool,
}

/// `[groups.<key>]`.
#[derive(Deserialize, Serialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Group {
    #[serde(rename(serialize = "label_key"))]
    pub label: String,
    /// Locale key of a line shown under the group's heading, above its fields.
    #[serde(rename(serialize = "help_key"))]
    pub help: Option<String>,
    pub icon: Option<String>,
}

/// Declarations with their defaults as JSON, checked once at load.
#[derive(Debug, Default)]
pub(crate) struct Schema {
    pub decls: BTreeMap<String, OptionDecl>,
    groups: BTreeMap<String, Group>,
    defaults: BTreeMap<String, Json>,
}

/// What `GET /api/v1/{themes,plugins}/<name>/declarations` answers (shape
/// `option_declarations` in `crates/model`): every key always present, `null` when it does
/// not apply, so the admin's shape check holds the Worker to it key for key.
#[derive(Serialize)]
struct DeclarationsView<'a> {
    name: &'a str,
    version: Option<&'a str>,
    lang: &'a str,
    groups: Vec<GroupView<'a>>,
    options: Vec<OptionView<'a>>,
}

#[derive(Serialize)]
struct GroupView<'a> {
    key: &'a str,
    label: String,
    help: Option<String>,
    #[serde(flatten)]
    group: &'a Group,
}

#[derive(Serialize)]
struct OptionView<'a> {
    key: &'a str,
    label: String,
    help: Option<String>,
    #[serde(flatten)]
    decl: &'a OptionDecl,
    /// As checked at load (a whole number declared as `10.0` is `10`).
    default: &'a Json,
    /// Offered choices only: a draft is refused on write, so the admin never shows it.
    choices: Vec<ChoiceView<'a>>,
    /// The limits [`check_value`] applies, declared or not.
    max_len: Option<usize>,
    max_items: Option<usize>,
}

#[derive(Serialize)]
struct ChoiceView<'a> {
    label: String,
    #[serde(flatten)]
    choice: &'a Choice,
}

/// Who declares the options, for messages and the rules that differ.
#[derive(Clone, Copy)]
pub(crate) enum Owner<'a> {
    /// The theme's color token names.
    Theme(&'a BTreeSet<String>),
    Plugin,
}

/// The text a number's `css` and `sizes` stand in for.
pub(crate) const VALUE_PLACEHOLDER: &str = "{value}";

/// A number's `css` and `sizes`: theme-only, and the value must be a whole number in a
/// closed range, because it is written into CSS (nothing else can reach the stylesheet).
fn check_number_text(d: &OptionDecl, plugin: bool) -> Result<(), String> {
    if d.css.is_none() && d.sizes.is_none() {
        return Ok(());
    }
    if plugin {
        return Err("plugin numbers cannot set css or sizes".to_owned());
    }
    if let Some(css) = &d.css {
        safe_path(css)?;
    }
    if let Some(s) = &d.sizes {
        if s.trim().is_empty() {
            return Err("empty sizes".to_owned());
        }
        if !s.contains(VALUE_PLACEHOLDER) {
            return Err(format!("sizes must contain {VALUE_PLACEHOLDER}"));
        }
    }
    let whole = |v: Option<f64>| v.is_none_or(|v| v.fract() == 0.0);
    if d.min.is_none() || d.max.is_none() {
        return Err("css and sizes need both min and max".to_owned());
    }
    if !(whole(d.min) && whole(d.max) && whole(d.step)) {
        return Err("css and sizes need whole min, max and step".to_owned());
    }
    Ok(())
}

/// A color's palette token: a theme color replaces one it has (the key when `token` is
/// absent); a plugin color replaces none. Errors start with the separator after `at`.
fn color_token(key: &str, d: &OptionDecl, owner: Owner<'_>) -> Result<(), String> {
    match (owner, &d.token) {
        (Owner::Plugin, Some(_)) => Err(": only theme colors replace a token".to_owned()),
        (Owner::Theme(tokens), token) => {
            let token = token.as_deref().unwrap_or(key);
            if tokens.contains(token) {
                Ok(())
            } else {
                Err(format!(" overrides unknown color token {token:?}"))
            }
        }
        (Owner::Plugin, None) => Ok(()),
    }
}

impl Schema {
    /// Checks every declaration: `file` names the manifest in errors, `strings` is the
    /// owner's English locale (labels and help must exist there).
    pub fn check(
        file: &str,
        decls: BTreeMap<String, OptionDecl>,
        groups: BTreeMap<String, Group>,
        strings: &HashMap<String, String>,
        owner: Owner<'_>,
    ) -> Result<Self, String> {
        let key_exists = |what: &str, key: &str| {
            if strings.contains_key(key) {
                Ok(())
            } else {
                Err(format!("{file}: {what} {key:?} is not in locales/en.toml"))
            }
        };
        // Icons are names from the admin icon set; the admin checks the name exists, this
        // only that it is a name.
        let icon_ok = |what: &str, icon: Option<&String>| match icon {
            Some(i) if !is_icon(i) => Err(format!(
                "{file}: {what} {i:?}: icon names are lowercase letters, digits and -"
            )),
            _ => Ok(()),
        };
        for (key, g) in &groups {
            key_exists(&format!("groups.{key}.label"), &g.label)?;
            if let Some(h) = &g.help {
                key_exists(&format!("groups.{key}.help"), h)?;
            }
            icon_ok(&format!("groups.{key}.icon"), g.icon.as_ref())?;
        }
        crate::option_was::check(&decls).map_err(|e| format!("{file}: {e}"))?;
        let mut defaults = BTreeMap::new();
        for (key, d) in &decls {
            let at = format!("options.{key}");
            if !is_key(key) {
                return Err(format!(
                    "{file}: [{at}]: option keys are lowercase letters, digits and _"
                ));
            }
            key_exists(&format!("{at}.label"), &d.label)?;
            icon_ok(&format!("{at}.icon"), d.icon.as_ref())?;
            if let Some(h) = &d.help {
                key_exists(&format!("{at}.help"), h)?;
            }
            if let Some(g) = &d.group
                && !groups.contains_key(g)
            {
                return Err(format!("{file}: {at}.group {g:?} has no [groups.{g}]"));
            }
            check_keys(d).map_err(|e| format!("{file}: {at}: {e}"))?;
            // A theme ships its own CSS and templates; raw owner code is a plugin's job.
            if d.format.is_some() && !matches!(owner, Owner::Plugin) {
                return Err(format!("{file}: {at}: only plugins can set format"));
            }
            crate::option_sheet::check(key, d, &decls, matches!(owner, Owner::Plugin))
                .map_err(|e| format!("{file}: {at}: {e}"))?;
            match d.kind {
                FieldType::Choice => {
                    let mut seen = BTreeSet::new();
                    for c in &d.choices {
                        key_exists(&format!("{at}.choices {:?} label", c.value), &c.label)?;
                        if !seen.insert(c.value.as_str()) {
                            return Err(format!("{file}: {at}: choice {:?} twice", c.value));
                        }
                        if let Some(css) = &c.css {
                            if matches!(owner, Owner::Plugin) {
                                return Err(format!(
                                    "{file}: {at}: plugin choices cannot add stylesheets"
                                ));
                            }
                            safe_path(css).map_err(|e| format!("{file}: {at}: {e}"))?;
                        }
                    }
                    if d.choices.iter().all(|c| c.draft) {
                        return Err(format!("{file}: {at}: a choice needs a non-draft choice"));
                    }
                }
                FieldType::Number => {
                    check_number_text(d, matches!(owner, Owner::Plugin))
                        .map_err(|e| format!("{file}: {at}: {e}"))?;
                    if let (Some(lo), Some(hi)) = (d.min, d.max)
                        && lo > hi
                    {
                        return Err(format!("{file}: {at}: min is above max"));
                    }
                    if d.step.is_some_and(|s| s <= 0.0 || !s.is_finite()) {
                        return Err(format!("{file}: {at}: step must be above 0"));
                    }
                }
                FieldType::Color if !crate::option_sheet::reads(&decls, key) => {
                    color_token(key, d, owner).map_err(|e| format!("{file}: {at}{e}"))?;
                }
                _ => {}
            }
            let default =
                check_value(d, &d.default).map_err(|e| format!("{file}: {at}.default: {e}"))?;
            defaults.insert(key.clone(), default);
        }
        Ok(Self {
            decls,
            groups,
            defaults,
        })
    }

    /// Every group and declaration as JSON for the admin, locale keys turned into text by
    /// `text` (one language, English behind it; `lang` names it). Keys exist in English:
    /// [`Self::check`] made sure at load.
    ///
    /// # Errors
    /// Only if serialising fails, which these types cannot make it do.
    pub fn declarations(
        &self,
        name: &str,
        version: Option<&str>,
        lang: &str,
        text: &dyn Fn(&str) -> String,
    ) -> Result<String, String> {
        let view = DeclarationsView {
            name,
            version,
            lang,
            groups: self
                .groups
                .iter()
                .map(|(key, group)| GroupView {
                    key,
                    label: text(&group.label),
                    help: group.help.as_deref().map(text),
                    group,
                })
                .collect(),
            options: self
                .decls
                .iter()
                .map(|(key, decl)| OptionView {
                    key,
                    label: text(&decl.label),
                    help: decl.help.as_deref().map(text),
                    decl,
                    default: self.defaults.get(key).unwrap_or(&decl.default),
                    choices: decl
                        .choices
                        .iter()
                        .filter(|c| !c.draft)
                        .map(|choice| ChoiceView {
                            label: text(&choice.label),
                            choice,
                        })
                        .collect(),
                    max_len: max_len(decl),
                    max_items: max_items(decl),
                })
                .collect(),
        };
        serde_json::to_string(&view).map_err(|e| format!("declarations of {name}: {e}"))
    }

    /// One value (JSON as stored) against its declaration, the check [`Self::resolve`]
    /// applies; `None` when `key` is not declared.
    pub fn check_one(&self, key: &str, raw: &str) -> Option<Result<(), String>> {
        let decl = self.decls.get(key)?;
        Some(
            serde_json::from_str::<Json>(raw)
                .map_err(|e| format!("not JSON: {e}"))
                .and_then(|v| check_value(decl, &v))
                .map(|_| ()),
        )
    }

    /// The value of every declared option: the stored one when it passes its declaration,
    /// else the default. Each fallback and each stored key with no declaration is reported
    /// (`owner` like `theme:spring`), for the Worker log.
    pub fn resolve(
        &self,
        owner: &str,
        stored: &[(String, String)],
    ) -> (BTreeMap<String, Json>, Vec<String>) {
        let mut out = self.defaults.clone();
        let mut problems = Vec::new();
        for (key, raw) in stored {
            let Some(decl) = self.decls.get(key) else {
                if !crate::option_was::claimed(&self.decls, key) {
                    problems.push(format!("option.unknown owner={owner} key={key}"));
                }
                continue;
            };
            let checked = serde_json::from_str::<Json>(raw)
                .map_err(|e| format!("not JSON: {e}"))
                .and_then(|v| check_value(decl, &v));
            match checked {
                Ok(v) => {
                    out.insert(key.clone(), v);
                }
                Err(reason) => problems.push(format!(
                    "option.invalid owner={owner} key={key} reason={reason}; using the default"
                )),
            }
        }
        crate::option_was::carry(&self.decls, owner, stored, &mut out, &mut problems);
        (out, problems)
    }
}

/// What templates read for an option: JSON as stored, except `image`, which becomes an
/// object so a resolved URL and size can be added later without changing templates.
pub(crate) fn template_values(
    schema: &Schema,
    values: &BTreeMap<String, Json>,
) -> BTreeMap<String, Json> {
    values
        .iter()
        .map(|(k, v)| {
            let v = match schema.decls.get(k).map(|d| d.kind) {
                Some(FieldType::Image) => match v.as_i64() {
                    Some(id) => serde_json::json!({ "id": id }),
                    None => Json::Null,
                },
                _ => v.clone(),
            };
            (k.clone(), v)
        })
        .collect()
}

fn is_icon(i: &str) -> bool {
    !i.is_empty()
        && i.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub(crate) fn is_key(k: &str) -> bool {
    k.starts_with(|c: char| c.is_ascii_lowercase())
        && k.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// A path inside the owner's folder: relative, no `..`, no empty or backslash segments.
pub(crate) fn safe_path(p: &str) -> Result<(), String> {
    if p.is_empty()
        || p.starts_with('/')
        || p.contains('\\')
        || p.contains("//")
        || p.split('/').any(|s| s == ".." || s == ".")
    {
        Err(format!("{p:?} must be a path inside the folder"))
    } else {
        Ok(())
    }
}

/// Keys that belong to another type are a mistake, not something to ignore.
fn check_keys(d: &OptionDecl) -> Result<(), String> {
    let present = [
        ("token", d.token.is_some()),
        ("choices", !d.choices.is_empty()),
        ("min", d.min.is_some()),
        ("max", d.max.is_some()),
        ("step", d.step.is_some()),
        ("css", d.css.is_some()),
        ("sizes", d.sizes.is_some()),
        ("reads", !d.reads.is_empty()),
        ("max_len", d.max_len.is_some()),
        ("max_items", d.max_items.is_some()),
        ("format", d.format.is_some()),
    ];
    let allowed = d.kind.extra_keys();
    for (name, set) in present {
        if set && !allowed.contains(&name) {
            return Err(format!("{name} does not apply to {}", d.kind.name()));
        }
    }
    if d.kind == FieldType::Choice && d.choices.is_empty() {
        return Err("a choice needs choices".to_owned());
    }
    if d.format.is_some() && d.max_len.is_some_and(|n| n > CODE_MAX) {
        return Err(format!(
            "max_len of a field with a format is at most {CODE_MAX}"
        ));
    }
    Ok(())
}

/// Checks one value against its declaration; returns it as kept (an empty image is `""`).
/// The text-length cap `check_value` applies (per item for a list): the declarations show the
/// same function's answer, so the admin's form and the write check cannot drift apart.
fn max_len(d: &OptionDecl) -> Option<usize> {
    match d.kind {
        FieldType::ShortText | FieldType::List => Some(d.max_len.unwrap_or(SHORT_TEXT_MAX)),
        FieldType::LongText if d.format.is_some() => Some(d.max_len.unwrap_or(CODE_MAX)),
        FieldType::LongText => Some(d.max_len.unwrap_or(LONG_TEXT_MAX)),
        _ => None,
    }
}

/// The item cap `check_value` applies to a list; see [`max_len`].
fn max_items(d: &OptionDecl) -> Option<usize> {
    (d.kind == FieldType::List).then(|| d.max_items.unwrap_or(LIST_MAX_ITEMS))
}

pub(crate) fn check_value(d: &OptionDecl, v: &Json) -> Result<Json, String> {
    let line = |s: &str, max: usize| -> Result<(), String> {
        if s.contains(['\n', '\r']) {
            Err("line breaks are not allowed".to_owned())
        } else if s.chars().count() > max {
            Err(format!("longer than {max} characters"))
        } else {
            Ok(())
        }
    };
    match d.kind {
        FieldType::ShortText => {
            let s = v.as_str().ok_or("expected text")?;
            line(s, max_len(d).unwrap_or(SHORT_TEXT_MAX))?;
        }
        FieldType::LongText => {
            let s = v.as_str().ok_or("expected text")?;
            let max = max_len(d).unwrap_or(LONG_TEXT_MAX);
            if s.chars().count() > max {
                return Err(format!("longer than {max} characters"));
            }
        }
        FieldType::Number => {
            let n = v.as_f64().ok_or("expected a number")?;
            if d.min.is_some_and(|lo| n < lo) || d.max.is_some_and(|hi| n > hi) {
                return Err(format!(
                    "{n} is outside {}..{}",
                    d.min.map_or("-".into(), |x| x.to_string()),
                    d.max.map_or("-".into(), |x| x.to_string())
                ));
            }
            if let Some(step) = d.step {
                let steps = (n - d.min.unwrap_or(0.0)) / step;
                if (steps - steps.round()).abs() > 1e-9 {
                    return Err(format!("{n} is not on the step of {step}"));
                }
            }
            // Stored JSON may say 10.0 for 10; templates and core read whole numbers as
            // integers, so keep them as integers. A field whose bounds and step are all
            // whole only takes whole numbers.
            if let Some(i) = whole(n) {
                return Ok(Json::from(i));
            }
            if [d.min, d.max, d.step]
                .iter()
                .all(|x| x.is_none_or(|x| whole(x).is_some()))
            {
                return Err(format!("{n} is not a whole number"));
            }
        }
        FieldType::Toggle => {
            v.as_bool().ok_or("expected true or false")?;
        }
        FieldType::Choice => {
            let s = v.as_str().ok_or("expected text")?;
            if !d.choices.iter().any(|c| c.value == s && !c.draft) {
                return Err(format!("{s:?} is not an offered choice"));
            }
        }
        FieldType::Color => {
            let obj = v.as_object().ok_or("expected { light, dark }")?;
            if obj.len() != 2 {
                return Err("expected exactly light and dark".to_owned());
            }
            for mode in ["light", "dark"] {
                let c = obj
                    .get(mode)
                    .and_then(Json::as_str)
                    .ok_or(format!("{mode} is missing"))?;
                // Colors go into CSS: anything but a hex color could inject rules.
                if !is_hex_color(c) {
                    return Err(format!("{mode} {c:?} is not a #hex color"));
                }
            }
        }
        FieldType::Image => match v {
            Json::String(s) if s.is_empty() => {}
            Json::Number(n) => match n.as_f64().and_then(whole) {
                Some(id) if id > 0 => return Ok(Json::from(id)),
                _ => return Err("expected a media id or \"\"".to_owned()),
            },
            _ => return Err("expected a media id or \"\"".to_owned()),
        },
        FieldType::List => {
            let items = v.as_array().ok_or("expected a list")?;
            let max = max_items(d).unwrap_or(LIST_MAX_ITEMS);
            if items.len() > max {
                return Err(format!("more than {max} items"));
            }
            for item in items {
                line(
                    item.as_str().ok_or("list items are text")?,
                    max_len(d).unwrap_or(SHORT_TEXT_MAX),
                )?;
            }
        }
    }
    Ok(v.clone())
}

/// `n` as an integer when it is one (and exactly representable).
fn whole(n: f64) -> Option<i64> {
    // 2^53: beyond it f64 cannot tell neighbouring integers apart.
    const EXACT: f64 = 9_007_199_254_740_992.0;
    #[allow(clippy::cast_possible_truncation)] // checked: whole and within +-2^53
    (n.fract() == 0.0 && n.abs() <= EXACT).then_some(n as i64)
}

fn is_hex_color(c: &str) -> bool {
    c.strip_prefix('#').is_some_and(|h| {
        matches!(h.len(), 3 | 4 | 6 | 8) && h.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

/// The option schema for people and AI writing themes and plugins, built from the types
/// above (`blog guide options`).
#[must_use]
pub fn reference() -> String {
    let mut o = String::from(
        "# Theme and plugin options\n\n\
         Declared in `theme.toml` or `plugin.toml` as `[options.<key>]` (keys: lowercase letters, \
         digits, `_`). Templates read `theme.options.<key>`; plugin partials read \
         `plugin.options.<key>`. Stored values are JSON; one that fails its declaration is \
         logged and the default is used.\n\n## Every option\n\n",
    );
    for (k, doc) in COMMON_KEYS {
        let _ = writeln!(o, "- `{k}`: {doc}");
    }
    o.push_str("\n## Field types\n");
    for t in FieldType::ALL {
        let _ = write!(o, "\n### `{}`\n\nValue: {}.\n", t.name(), t.value_doc());
        if !t.extra_keys().is_empty() {
            let keys: Vec<String> = t.extra_keys().iter().map(|k| format!("`{k}`")).collect();
            let _ = writeln!(o, "Also: {}.", keys.join(", "));
        }
        if t == FieldType::LongText {
            let _ = writeln!(
                o,
                "In a plugin, `format` (`css` or `html`) prints the value unescaped: `css` inside \
                 `<style>`, every `</style` neutralised; `html` as-is, scripts included, left out \
                 of the admin's draft preview. `max_len` then defaults to and is capped at {CODE_MAX}."
            );
        }
        if t == FieldType::Choice {
            o.push_str(
                "Each choice: `value`, `label` (locale key), `draft` (not offered), and in a \
                 theme `css` (a stylesheet shipped after `style.css` when chosen).\n",
            );
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::{FieldType, OptionDecl, check_value, reference};
    use serde_json::json;

    fn parsed(src: &str) -> Result<OptionDecl, serde_json::Error> {
        serde_json::from_str(&plumblog_i18n::toml_to_json(src).unwrap())
    }

    fn decl(src: &str) -> OptionDecl {
        parsed(src).unwrap()
    }

    #[test]
    fn stored_values_must_fit_their_declaration() {
        let n = decl("type='number'\nlabel='x'\nmin=0\nmax=120\nstep=5\ndefault=55");
        assert!(check_value(&n, &json!(60)).is_ok());
        // Whole floats are kept as integers; fractions fail where bounds and step are whole.
        assert_eq!(check_value(&n, &json!(10.0)), Ok(json!(10)));
        assert!(check_value(&n, &json!(10.0)).unwrap().is_u64());
        let any = decl("type='number'\nlabel='x'\ndefault=1");
        assert_eq!(check_value(&any, &json!(2.0)), Ok(json!(2)));
        assert!(
            check_value(&any, &json!(2.5))
                .unwrap_err()
                .contains("whole")
        );
        let frac = decl("type='number'\nlabel='x'\nmin=0\nmax=1\nstep=0.25\ndefault=0.5");
        assert_eq!(check_value(&frac, &json!(0.75)), Ok(json!(0.75)));
        for bad in [json!(61), json!(-5), json!(125), json!("55"), json!(null)] {
            assert!(check_value(&n, &bad).is_err(), "{bad}");
        }
        let c = decl(
            "type='choice'\nlabel='x'\ndefault='a'\nchoices=[{value='a',label='l'},{value='b',label='l',draft=true}]",
        );
        assert!(check_value(&c, &json!("a")).is_ok());
        assert!(check_value(&c, &json!("b")).is_err(), "draft");
        assert!(check_value(&c, &json!("z")).is_err());
        let col = decl("type='color'\nlabel='x'\ndefault={light='#fff',dark='#000'}");
        assert!(check_value(&col, &json!({"light": "#8a2d6f", "dark": "#e2a3d2ff"})).is_ok());
        for bad in [
            json!({"light": "red", "dark": "#000"}),
            json!({"light": "#fff;}body{display:none", "dark": "#000"}),
            json!({"light": "#fff"}),
            json!({"light": "#fff", "dark": "#000", "x": "#111"}),
        ] {
            assert!(check_value(&col, &bad).is_err(), "{bad}");
        }
        let img = decl("type='image'\nlabel='x'\ndefault=''");
        assert!(check_value(&img, &json!(7)).is_ok());
        assert_eq!(check_value(&img, &json!(7.0)), Ok(json!(7)));
        assert!(check_value(&img, &json!(7.5)).is_err());
        assert!(check_value(&img, &json!("")).is_ok());
        assert!(check_value(&img, &json!(0)).is_err());
        assert!(check_value(&img, &json!("/x.png")).is_err());
        let list = decl("type='list'\nlabel='x'\ndefault=[]\nmax_items=2\nmax_len=3");
        assert!(check_value(&list, &json!(["ab", "cde"])).is_ok());
        for bad in [
            json!(["a", "b", "c"]),
            json!(["abcd"]),
            json!(["a\nb"]),
            json!([1]),
        ] {
            assert!(check_value(&list, &bad).is_err(), "{bad}");
        }
        let text = decl("type='short_text'\nlabel='x'\ndefault=''\nmax_len=3");
        assert!(
            check_value(&text, &json!("\u{0111}\u{0111}\u{0111}")).is_ok(),
            "chars, not bytes"
        );
        assert!(check_value(&text, &json!("abcd")).is_err());
        assert!(check_value(&text, &json!("a\nb")).is_err());
    }

    /// One option of each field type, in key order, with a group and a theme color token.
    const EVERY_TYPE: &str = r##"
[groups.g]
label = "g"
icon = "palette"
[options.a_short]
type = "short_text"
label = "l"
help = "h"
group = "g"
icon = "pen"
default = "hi"
max_len = 40
[options.b_long]
type = "long_text"
label = "l"
default = ""
[options.c_number]
type = "number"
label = "l"
min = 0
max = 1
step = 0.25
default = 1.0
[options.d_toggle]
type = "toggle"
label = "l"
default = true
[options.e_choice]
type = "choice"
label = "l"
default = "a"
choices = [{ value = "a", label = "ca", css = "a.css" }, { value = "b", label = "cb", draft = true }]
[options.f_color]
type = "color"
label = "l"
token = "accent"
default = { light = "#fff", dark = "#000" }
[options.g_image]
type = "image"
label = "l"
default = ""
[options.h_list]
type = "list"
label = "l"
default = ["x"]
max_items = 3
"##;

    /// Every field type goes out with its effective limits (declared or the checker's own),
    /// its checked default and every key present, `null` where it does not apply.
    #[test]
    fn declarations_serialise_every_type_with_its_limits() {
        #[derive(serde::Deserialize)]
        struct Src {
            groups: std::collections::BTreeMap<String, super::Group>,
            options: std::collections::BTreeMap<String, OptionDecl>,
        }
        let src: Src =
            serde_json::from_str(&plumblog_i18n::toml_to_json(EVERY_TYPE).unwrap()).unwrap();
        let strings = ["g", "l", "h", "ca", "cb"]
            .map(|k| (k.to_owned(), String::new()))
            .into_iter()
            .collect();
        let tokens = std::iter::once("accent".to_owned()).collect();
        let schema = super::Schema::check(
            "t",
            src.options,
            src.groups,
            &strings,
            super::Owner::Theme(&tokens),
        )
        .unwrap();
        let out = schema
            .declarations("t", Some("1.0"), "vi", &|k| format!("vi:{k}"))
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            (&v["name"], &v["version"], &v["lang"]),
            (&json!("t"), &json!("1.0"), &json!("vi"))
        );
        assert_eq!(
            v["groups"],
            json!([{"key": "g", "label": "vi:g", "help": null, "label_key": "g", "help_key": null, "icon": "palette"}])
        );
        let opts = v["options"].as_array().unwrap();
        let types: Vec<_> = opts.iter().map(|o| o["type"].as_str().unwrap()).collect();
        let all: Vec<_> = FieldType::ALL.iter().map(|t| t.name()).collect();
        assert_eq!(types, all, "one option per type, in key order");
        // The wire order is the struct order (`Value` sorts keys): the admin's shape check
        // holds the Worker to it, so pin it here too.
        assert!(
            out.starts_with(
                r#"{"name":"t","version":"1.0","lang":"vi","groups":[{"key":"g","label":"vi:g","help":null,"label_key":"g","help_key":null,"icon":"palette"}],"options":[{"key":"a_short","label":"vi:l","help":"vi:h","type":"short_text","label_key":"l","help_key":"h","group":"g","icon":"pen","token":null,"was":null,"min":null,"max":null,"step":null,"format":null,"default":"hi","choices":[],"max_len":40,"max_items":null},"#
            ),
            "{out}"
        );
        assert!(opts.iter().all(|o| o.as_object().unwrap().len() == 18));
        assert_eq!(
            opts[0],
            json!({"key": "a_short", "label": "vi:l", "help": "vi:h", "type": "short_text",
                "label_key": "l", "help_key": "h", "group": "g", "icon": "pen", "token": null, "was": null,
                "min": null, "max": null, "step": null, "format": null, "default": "hi", "choices": [],
                "max_len": 40, "max_items": null})
        );
        assert_eq!(opts[1]["max_len"], 5000, "long text: the checker's own cap");
        assert_eq!(opts[1]["help"], json!(null));
        assert_eq!(
            (&opts[2]["min"], &opts[2]["max"], &opts[2]["step"]),
            (&json!(0.0), &json!(1.0), &json!(0.25))
        );
        assert_eq!(opts[2]["default"], json!(1), "the default as checked");
        assert_eq!(opts[3]["default"], json!(true));
        assert_eq!(
            opts[4]["choices"],
            json!([{"label": "vi:ca", "value": "a", "label_key": "ca"}]),
            "drafts and stylesheets stay out"
        );
        assert_eq!(opts[5]["token"], "accent");
        assert_eq!(opts[5]["default"], json!({"light": "#fff", "dark": "#000"}));
        assert_eq!(opts[6]["default"], "");
        assert_eq!(
            (&opts[7]["max_items"], &opts[7]["max_len"]),
            (&json!(3), &json!(200))
        );
        assert!(
            opts.iter()
                .all(|o| o.get("css").is_none() && o.get("draft").is_none())
        );
    }

    #[test]
    fn unknown_types_and_stray_keys_do_not_parse() {
        assert!(parsed("type='slider'\nlabel='x'\ndefault=1").is_err());
        assert!(parsed("type='toggle'\nlabel='x'\ndefault=true\ncolour=1").is_err());
    }

    #[test]
    fn the_reference_covers_every_type() {
        let r = reference();
        for t in FieldType::ALL {
            assert!(r.contains(&format!("### `{}`", t.name())), "{}", t.name());
        }
    }
}
