//! The typography engine: one code path from a theme's declaration and a page language to
//! the CSS variable block, the `@font-face` rules with the preload list, a profile (plain data
//! for the admin editor) and the readability-floor findings. No I/O: the data is embedded from
//! `typography/` at build time. No user-facing text either: errors and findings are locale keys
//! and values. Design: docs/ARCHITECTURE.md, "Typography engine".

mod core;
mod declaration;
mod elements;
mod error;
mod faces;
mod floor;
mod lang;
mod profile;
mod set;
mod size;
mod tokens;
mod vars;

pub use core::core_profile;
pub use declaration::{Declaration, ENGINE_VERSION, LEVEL0_VERSION};

/// The font set whose files the admin ships, so its editor does not load them twice.
pub const ADMIN_SET: &str = "writer";

/// The column width (in body sizes) the admin's editor shows: a declared measure outside it is
/// brought to the nearest end there, so a theme never silently loses its width in the editor.
/// The Worker's sheet check (`crates/render/src/editor_css.rs`) accepts exactly this range; a
/// test holds the two together.
pub const EDITOR_MEASURE_EM: (f64, f64) = (10.0, 100.0);
pub use error::Error;
pub use faces::Scope;
pub use floor::{Finding, FindingCode, MIN_BODY_PX, measure_chars};
pub use lang::normalize_lang;
pub use profile::{Families, Profile, ProfileFace, Track, Weights};
pub use set::{Metrics, set_files, set_json, set_label, set_names};
pub use size::Ramp;

pub use tokens::{Token, tokens};

use lang::{Coverage, coverage};

/// Everything the engine makes for one theme and page language.
#[derive(Debug)]
pub struct Resolved {
    /// `:root{...}` with only the `--ty-*` values that differ from the text sheet; empty at
    /// level 0. Goes after the core sheets and before the theme's own CSS.
    pub vars_css: String,
    /// Minified `@font-face` rules, font URLs under the `fonts_base` given.
    pub faces_css: String,
    /// Absolute font URLs to preload for the page.
    pub preload: Vec<String>,
    pub profile: Profile,
    pub findings: Vec<Finding>,
}

/// Resolve a declaration once for a page; see [`Prepared`] to do the set-up once and answer
/// many pages (the Worker does).
///
/// `lang` is the page language and `also` the languages the page shows text in besides it (a
/// list that carries other languages' titles); tags are normalised ([`normalize_lang`]).
/// `fonts_base` is the public URL of the set's font folder, without a trailing slash.
///
/// # Errors
/// A declaration [`Declaration::validate`] refuses, an unknown set, or a size that cannot be
/// drawn.
pub fn resolve(
    decl: &Declaration,
    lang: &str,
    also: &[&str],
    fonts_base: &str,
    scope: Scope<'_>,
) -> Result<Resolved, Error> {
    Ok(Prepared::new(decl, fonts_base)?.resolve(lang, also, scope))
}

/// A declaration checked and resolved once: the set parsed, the profile and the variable block
/// built. What changes per page (preload, findings) is answered from it without parsing again.
#[derive(Debug)]
pub struct Prepared {
    decl: Declaration,
    fonts_base: String,
    set: Option<set::Set>,
    profile: Profile,
    vars_css: String,
}

impl Prepared {
    /// # Errors
    /// A declaration [`Declaration::validate`] refuses, an unknown set, or a size that cannot
    /// be drawn.
    pub fn new(decl: &Declaration, fonts_base: &str) -> Result<Self, Error> {
        decl.validate()?;
        let mut profile = core_profile();
        apply_overrides(&mut profile, decl)?;
        let mut prepared = Self {
            decl: decl.clone(),
            fonts_base: fonts_base.to_owned(),
            set: None,
            profile,
            vars_css: String::new(),
        };
        if decl.engine.is_some() {
            let name = decl.font_set.as_deref().ok_or(Error::NoSet)?;
            let set = set::load(name).ok_or_else(|| Error::UnknownSet(name.to_owned()))?;
            apply_set(&mut prepared.profile, decl, name, &set);
            elements::apply(&mut prepared.profile, decl, &set)?;
            prepared.vars_css = format!(
                "{}{}{}",
                vars::vars_css(&prepared.profile, &core_profile()),
                vars::label_css(&set),
                vars::script_css(&set)
            );
            prepared.set = Some(set);
        }
        Ok(prepared)
    }

    /// Every variable the admin editor reads, with the per-script `:lang()` rules of a set;
    /// empty at level 0 with nothing declared. Whole, not a difference from the core: the
    /// editor's own defaults are not the core's.
    #[must_use]
    pub fn editor_vars(&self) -> String {
        let mut profile = self.profile.clone();
        let core = core_profile();
        profile.measure_em = profile
            .measure_em
            .clamp(EDITOR_MEASURE_EM.0, EDITOR_MEASURE_EM.1);
        // A level 0 theme writes its font as free text; the Worker rebuilds the editor's sheet
        // from checked values only (render's editor_css), and this keeps an odd stack out early.
        let safe = |f: &str| {
            f.chars()
                .all(|c| c.is_alphanumeric() || " ,'\"._-".contains(c))
        };
        if !safe(&profile.families.text) {
            profile.families.text.clone_from(&core.families.text);
        }
        if !safe(&profile.families.head) {
            profile.families.head.clone_from(&core.families.head);
        }
        match &self.set {
            Some(set) => format!(
                "{}{}{}",
                vars::vars_all(&profile),
                vars::label_css(set),
                vars::script_css(set)
            ),
            None if vars::vars_css(&profile, &core) == ":root{}" => String::new(),
            None => vars::vars_all(&profile),
        }
    }

    /// The `:root{...}` block and the per-script `:lang()` rules; empty at level 0. Goes after
    /// the core sheets and before the theme's own CSS.
    #[must_use]
    pub fn vars_css(&self) -> &str {
        &self.vars_css
    }

    #[must_use]
    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// The `@font-face` rules; empty at level 0.
    #[must_use]
    pub fn faces_css(&self, scope: Scope<'_>) -> String {
        self.set.as_ref().map_or_else(String::new, |s| {
            faces::faces_css(s, &self.fonts_base, scope)
        })
    }

    /// The languages the set preloads extra subsets for (`by_lang`), normalised.
    #[must_use]
    pub fn languages(&self) -> Vec<String> {
        self.set
            .as_ref()
            .map_or_else(Vec::new, |s| s.scripts.by_lang.keys().cloned().collect())
    }

    /// Font URLs to preload for a page in `lang`, also showing text in `also`.
    #[must_use]
    pub fn preload(&self, lang: &str, also: &[&str]) -> Vec<String> {
        self.set.as_ref().map_or_else(Vec::new, |s| {
            faces::preload(s, &self.fonts_base, &langs_of(lang, also))
        })
    }

    /// Everything for one page.
    #[must_use]
    pub fn resolve(&self, lang: &str, also: &[&str], scope: Scope<'_>) -> Resolved {
        let lang = normalize_lang(lang);
        let Some(set) = &self.set else {
            return level0(&self.decl, self.profile.clone(), &lang);
        };
        let missing_subset = match coverage(set, &lang) {
            Coverage::Subsets(need) => need.into_iter().find(|s| !set.scripts.covers.contains(s)),
            Coverage::System | Coverage::Latin => None,
        };
        let text_family = set.stack.text_family.as_deref();
        let text = set
            .generated
            .families
            .iter()
            .find(|f| Some(f.name.as_str()) == text_family);
        let no_fallback = floor::families_without_fallback(set);
        let findings = floor::check(
            &self.profile,
            &floor::Facts {
                rec: &set.recommend,
                lang: &lang,
                missing_subset: missing_subset.as_deref(),
                no_fallback: &no_fallback,
                avg_width: text.map(|f| f.avg_width),
            },
        );
        Resolved {
            vars_css: self.vars_css.clone(),
            faces_css: self.faces_css(scope),
            preload: self.preload(&lang, also),
            profile: self.profile.clone(),
            findings,
        }
    }
}

/// The page language first, then the others a page shows, each once, normalised.
fn langs_of(lang: &str, also: &[&str]) -> Vec<String> {
    let mut langs = vec![normalize_lang(lang)];
    for l in also.iter().map(|l| normalize_lang(l)) {
        if !langs.contains(&l) {
            langs.push(l);
        }
    }
    langs
}

/// What a font set gives the profile: families, tracking, weights, faces, metrics.
fn apply_set(profile: &mut Profile, decl: &Declaration, name: &str, set: &set::Set) {
    profile.level = 1;
    profile.font_set = Some(name.to_owned());
    profile.families = Families {
        text: set.stack.text.clone(),
        head: set.stack.display.clone(),
        mono: set.stack.mono.clone(),
    };
    let pick = |own: &Option<String>, set: &str| own.clone().unwrap_or_else(|| set.to_owned());
    profile.track = Track {
        body: pick(&decl.track, &set.tokens.track),
        h2: pick(&decl.h2_track, &set.tokens.h2_track),
        h3: pick(&decl.h3_track, &set.tokens.h3_track),
    };
    profile.weights = Weights {
        strong: decl.strong.unwrap_or(set.tokens.strong),
        head: decl.head.unwrap_or(set.tokens.head),
    };
    profile.faces = set
        .generated
        .files
        .iter()
        .map(|f| ProfileFace {
            family: f.family.clone(),
            style: f.style.clone(),
            weight: f.weight.clone(),
            file: f.name.clone(),
            ranges: f.ranges.clone(),
        })
        .collect();
    profile.metrics = set
        .generated
        .families
        .iter()
        .map(|f| (f.name.clone(), f.metrics()))
        .collect();
    profile.script_fonts = set.scripts.system.clone();
}

/// The values both levels read: size, ramp, leading, measure, and the level 0 font.
fn apply_overrides(p: &mut Profile, d: &Declaration) -> Result<(), Error> {
    let [min_px, max_px] = d.size.unwrap_or([p.size.min_px, p.size.max_px]);
    let [min_at, max_at] = d.size_ramp.unwrap_or([p.size.min_at, p.size.max_at]);
    let ramp = Ramp {
        min_px,
        max_px,
        min_at,
        max_at,
    };
    if !ramp.is_valid() {
        return Err(Error::BadSize);
    }
    p.size = ramp;
    p.leading = d.leading.unwrap_or(p.leading);
    p.measure_em = d.measure.unwrap_or(p.measure_em);
    if let Some(font) = &d.font {
        p.families.text.clone_from(font);
        p.families.head.clone_from(font);
    }
    Ok(())
}

fn level0(d: &Declaration, profile: Profile, lang: &str) -> Resolved {
    let rec = set::Recommend {
        size_px: [16.0, 21.0],
        leading: [1.5, 1.9],
        measure_chars: [45.0, 80.0],
    };
    let mut findings = floor::check(
        &profile,
        &floor::Facts {
            rec: &rec,
            lang,
            missing_subset: None,
            no_fallback: &[],
            avg_width: None,
        },
    );
    let missing: Vec<&str> = [
        ("font", d.font.is_none()),
        ("size", d.size.is_none()),
        ("leading", d.leading.is_none()),
        ("measure", d.measure.is_none()),
    ]
    .iter()
    .filter(|(_, m)| *m)
    .map(|(n, _)| *n)
    .collect();
    if !missing.is_empty() {
        findings.extend(floor::level0_incomplete(
            &missing,
            missing.len() < 4 || d.level0.is_some(),
        ));
    }
    Resolved {
        vars_css: String::new(),
        faces_css: String::new(),
        preload: Vec::new(),
        profile,
        findings,
    }
}
