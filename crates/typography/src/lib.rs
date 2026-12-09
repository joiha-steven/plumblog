//! The typography engine: one code path from a theme's declaration and a page language to
//! the CSS variable block, the `@font-face` rules with the preload list, a profile (plain data
//! for the admin editor) and the readability-floor findings. No I/O: the data is embedded from
//! `typography/` at build time. Design: docs/ARCHITECTURE.md, "Typography engine".

mod declaration;
mod faces;
mod floor;
mod profile;
mod set;
mod tokens;

pub use declaration::{Declaration, ENGINE_VERSION};
pub use faces::Scope;
pub use floor::{Finding, measure_chars};
pub use profile::{Families, Profile, ProfileFace, Track, Weights};
pub use set::{Metrics, set_json, set_label, set_names};
pub use tokens::{Token, admin_map_ts, tokens};

use std::fmt::{self, Write as _};

/// What the core `text` sheet uses when nothing overrides it (`typography/sheets/text.css`);
/// the variable block leaves out a value equal to it, so a set that agrees adds no bytes.
const CORE_SIZE_PX: [f64; 2] = [17.0, 19.0];
const CORE_LEADING: f64 = 1.7;
const CORE_MEASURE_EM: f64 = 32.0;
const CORE_TRACK: &str = "0em";
const CORE_STRONG: u32 = 600;
const CORE_HEAD: u32 = 650;
const CORE_MONO: &str = "ui-monospace, Menlo, Consolas, monospace";
const CORE_FONT: &str = "system-ui, sans-serif";
/// The viewports the two `size` values belong to.
const VIEW_MIN: f64 = 375.0;
const VIEW_MAX: f64 = 1440.0;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// `font_set` names a set this core does not ship.
    UnknownSet(String),
    /// `engine` is newer than [`ENGINE_VERSION`].
    UnsupportedEngine(u32),
    /// The engine is on but `font_set` is missing.
    NoSet,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSet(s) => write!(f, "font set {s:?} is not shipped by this core"),
            Self::UnsupportedEngine(v) => {
                write!(
                    f,
                    "typography engine {v} is newer than this core's {ENGINE_VERSION}"
                )
            }
            Self::NoSet => f.write_str("`engine` is set but `font_set` is not"),
        }
    }
}

impl std::error::Error for Error {}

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
/// `lang` is the page language; `also` the languages the page shows text in besides it (a list
/// that carries other languages' titles). `fonts_base` is the public URL of the set's font
/// folder, without a trailing slash.
///
/// # Errors
/// An unknown set, a newer engine than this core, or an engine with no set.
pub fn resolve(
    decl: &Declaration,
    lang: &str,
    also: &[&str],
    fonts_base: &str,
    scope: Scope<'_>,
) -> Result<Resolved, Error> {
    match decl.engine {
        None => Ok(level0(decl, lang)),
        Some(v) if v > ENGINE_VERSION => Err(Error::UnsupportedEngine(v)),
        Some(_) => with_set(decl, lang, also, fonts_base, scope),
    }
}

fn level0(decl: &Declaration, lang: &str) -> Resolved {
    let font = decl.font.clone().unwrap_or_else(|| CORE_FONT.to_owned());
    let profile = Profile {
        level: 0,
        font_set: None,
        families: Families {
            text: font.clone(),
            head: font,
            mono: CORE_MONO.to_owned(),
        },
        size_px: decl.size.unwrap_or(CORE_SIZE_PX),
        leading: decl.leading.unwrap_or(CORE_LEADING),
        measure_em: decl.measure.unwrap_or(CORE_MEASURE_EM),
        track: Track {
            body: CORE_TRACK.to_owned(),
            h2: CORE_TRACK.to_owned(),
            h3: CORE_TRACK.to_owned(),
        },
        weights: Weights {
            strong: CORE_STRONG,
            head: CORE_HEAD,
        },
        faces: Vec::new(),
        metrics: None,
    };
    let rec = set::Recommend {
        size_px: [16.0, 21.0],
        leading: [1.5, 1.9],
        measure_chars: [45.0, 80.0],
    };
    let mut findings = floor::check(&profile, &rec, &[], lang, false, false, false);
    let missing: Vec<&str> = [
        ("font", decl.font.is_none()),
        ("size", decl.size.is_none()),
        ("leading", decl.leading.is_none()),
        ("measure", decl.measure.is_none()),
    ]
    .iter()
    .filter(|(_, m)| *m)
    .map(|(n, _)| *n)
    .collect();
    if !missing.is_empty() {
        findings.push(Finding {
            code: "level0_incomplete",
            detail: format!("not declared: {}", missing.join(", ")),
            fix: "declare font, size, leading and measure under [typography] so the editor matches the theme",
        });
    }
    Resolved {
        vars_css: String::new(),
        faces_css: String::new(),
        preload: Vec::new(),
        profile,
        findings,
    }
}

fn with_set(
    decl: &Declaration,
    lang: &str,
    also: &[&str],
    fonts_base: &str,
    scope: Scope<'_>,
) -> Result<Resolved, Error> {
    let name = decl.font_set.as_deref().ok_or(Error::NoSet)?;
    let set = set::load(name).ok_or_else(|| Error::UnknownSet(name.to_owned()))?;
    let track = |own: &Option<String>, set: &str| own.clone().unwrap_or_else(|| set.to_owned());
    let profile = Profile {
        level: 1,
        font_set: Some(name.to_owned()),
        families: Families {
            text: set.stack.text.clone(),
            head: set.stack.display.clone(),
            mono: set.stack.mono.clone(),
        },
        size_px: decl.size.unwrap_or(CORE_SIZE_PX),
        leading: decl.leading.unwrap_or(CORE_LEADING),
        measure_em: decl.measure.unwrap_or(CORE_MEASURE_EM),
        track: Track {
            body: track(&decl.track, &set.tokens.track),
            h2: track(&decl.h2_track, &set.tokens.h2_track),
            h3: track(&decl.h3_track, &set.tokens.h3_track),
        },
        weights: Weights {
            strong: decl.strong.unwrap_or(set.tokens.strong),
            head: decl.head.unwrap_or(set.tokens.head),
        },
        faces: set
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
            .collect(),
        metrics: set.generated.metrics.clone(),
    };
    let needs_vi = lang == "vi" || also.contains(&"vi");
    let findings = floor::check(
        &profile,
        &set.recommend,
        &set.scripts.covers,
        lang,
        needs_vi,
        set.generated.fallback.is_some(),
        !set.generated.files.is_empty(),
    );
    Ok(Resolved {
        vars_css: vars_css(&profile),
        faces_css: faces::faces_css(&set, fonts_base, scope),
        preload: faces::preload(&set, fonts_base, lang, also),
        profile,
        findings,
    })
}

/// Trailing zeros dropped: the reader inlines this under a hard byte cap.
fn num(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The fluid body size: `min` px at a 375 px viewport, `max` px at 1440 px, clamped between.
fn size_value(size: [f64; 2]) -> String {
    let [lo, hi] = size;
    if (hi - lo).abs() < f64::EPSILON {
        return format!("{}rem", num(lo / 16.0));
    }
    let slope = (hi - lo) / (VIEW_MAX - VIEW_MIN) * 100.0;
    let base = lo - slope * VIEW_MIN / 100.0;
    format!(
        "clamp({}rem,calc({}rem + {}vw),{}rem)",
        num(lo / 16.0),
        num(base / 16.0),
        num(slope),
        num(hi / 16.0)
    )
}

fn vars_css(p: &Profile) -> String {
    let mut v = String::new();
    let mut put = |name: &str, value: &str| {
        // Writing to a String cannot fail.
        let _ = write!(v, "{name}:{value};");
    };
    put("--ty-font", &p.families.text);
    put("--ty-head-font", &p.families.head);
    put("--ty-mono", &p.families.mono);
    if p.size_px != CORE_SIZE_PX {
        put("--ty-size", &size_value(p.size_px));
    }
    if (p.leading - CORE_LEADING).abs() > f64::EPSILON {
        put("--ty-lh", &num(p.leading));
    }
    if (p.measure_em - CORE_MEASURE_EM).abs() > f64::EPSILON {
        put(
            "--ty-measure",
            &format!("calc({} * var(--ty-size))", num(p.measure_em)),
        );
    }
    for (name, value) in [
        ("--ty-track", &p.track.body),
        ("--ty-h2-track", &p.track.h2),
        ("--ty-h3-track", &p.track.h3),
    ] {
        if value != CORE_TRACK {
            put(name, value);
        }
    }
    if p.weights.strong != CORE_STRONG {
        put("--ty-strong", &p.weights.strong.to_string());
    }
    if p.weights.head != CORE_HEAD {
        put("--ty-head", &p.weights.head.to_string());
    }
    format!(":root{{{v}}}")
}
