//! The typography engine: one code path from a theme's declaration and a page language to
//! the CSS variable block, the `@font-face` rules with the preload list, a profile (plain data
//! for the admin editor) and the readability-floor findings. No I/O: the data is embedded from
//! `typography/` at build time. No user-facing text either: errors and findings are locale keys
//! and values. Design: docs/ARCHITECTURE.md, "Typography engine".

mod core;
mod declaration;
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
pub use error::Error;
pub use faces::Scope;
pub use floor::{Finding, FindingCode, MIN_BODY_PX, measure_chars};
pub use lang::normalize_lang;
pub use profile::{Families, Profile, ProfileFace, Track, Weights};
pub use set::{Metrics, set_json, set_label, set_names};
pub use size::Ramp;
pub use tokens::{Token, admin_map_ts, tokens};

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

/// Resolve a declaration.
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
    decl.validate()?;
    let lang = normalize_lang(lang);
    let mut langs = vec![lang.clone()];
    for l in also.iter().map(|l| normalize_lang(l)) {
        if !langs.contains(&l) {
            langs.push(l);
        }
    }
    let mut profile = core_profile();
    apply_overrides(&mut profile, decl)?;
    if decl.engine.is_none() {
        return Ok(level0(decl, profile, &lang));
    }
    let name = decl.font_set.as_deref().ok_or(Error::NoSet)?;
    let set = set::load(name).ok_or_else(|| Error::UnknownSet(name.to_owned()))?;
    profile.level = 1;
    profile.font_set = Some(name.to_owned());
    profile.families = Families {
        text: set.stack.text.clone(),
        head: set.stack.display.clone(),
        mono: set.stack.mono.clone(),
    };
    profile.track = Track {
        body: decl
            .track
            .clone()
            .unwrap_or_else(|| set.tokens.track.clone()),
        h2: decl
            .h2_track
            .clone()
            .unwrap_or_else(|| set.tokens.h2_track.clone()),
        h3: decl
            .h3_track
            .clone()
            .unwrap_or_else(|| set.tokens.h3_track.clone()),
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

    let missing_subset = match coverage(&set, &lang) {
        Coverage::Subsets(need) => need.into_iter().find(|s| !set.scripts.covers.contains(s)),
        Coverage::System | Coverage::Latin => None,
    };
    let text_family = set.stack.text_family.as_deref();
    let text = set
        .generated
        .families
        .iter()
        .find(|f| Some(f.name.as_str()) == text_family);
    let no_fallback = match (set.generated.files.is_empty(), text, text_family) {
        (true, _, _) => None,
        (false, Some(f), _) if f.fallback.is_some() => None,
        (false, _, family) => Some(family.unwrap_or("text")),
    };
    let findings = floor::check(
        &profile,
        &floor::Facts {
            rec: &set.recommend,
            lang: &lang,
            missing_subset: missing_subset.as_deref(),
            no_fallback,
            avg_width: text.map(|f| f.avg_width),
        },
    );
    Ok(Resolved {
        vars_css: vars::vars_css(&profile, &core_profile()),
        faces_css: faces::faces_css(&set, fonts_base, scope),
        preload: faces::preload(&set, fonts_base, &langs),
        profile,
        findings,
    })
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
            no_fallback: None,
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
        findings.push(floor::level0_incomplete(&missing));
    }
    Resolved {
        vars_css: String::new(),
        faces_css: String::new(),
        preload: Vec::new(),
        profile,
        findings,
    }
}
