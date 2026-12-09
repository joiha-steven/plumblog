//! `@font-face` rules and the preload list, from a set's generated file list.

use crate::set::Set;
use std::fmt::Write as _;

/// Which subsets to declare. A theme's CSS is one string for every page, so the Worker asks for
/// [`Scope::All`]; the browser still fetches only the files a page's characters need.
/// [`Scope::Langs`] narrows it to the subsets those languages need (the preview and the
/// specimen use it).
#[derive(Clone, Copy, Debug)]
pub enum Scope<'a> {
    All,
    Langs(&'a [&'a str]),
}

/// Subsets a page language needs: latin, the language's own, and latin-ext when the set
/// does not name the language.
pub(crate) fn subsets_for(set: &Set, lang: &str) -> Vec<String> {
    let mut out = vec!["latin".to_owned()];
    match set.scripts.by_lang.get(lang) {
        Some(extra) => out.extend(extra.iter().cloned()),
        None => out.push("latin-ext".to_owned()),
    }
    out
}

fn wanted(set: &Set, scope: Scope<'_>, subset: &str) -> bool {
    match scope {
        Scope::All => true,
        Scope::Langs(langs) => langs
            .iter()
            .any(|l| subsets_for(set, l).iter().any(|s| s == subset)),
    }
}

fn preloaded(set: &Set, file: &str) -> bool {
    set.preload.base.iter().any(|f| f == file)
        || set.preload.by_lang.values().flatten().any(|f| f == file)
}

/// The rules, minified, with font URLs under `base` (no trailing slash).
pub(crate) fn faces_css(set: &Set, base: &str, scope: Scope<'_>) -> String {
    let mut out = String::new();
    for f in set
        .generated
        .files
        .iter()
        .filter(|f| wanted(set, scope, &f.subset))
    {
        // swap for the faces a page's first paint needs (preloaded): `optional` would keep a
        // slow phone in the fallback for good. optional for the rest (italic, latin-ext,
        // scripts a page rarely uses): a late one is skipped instead of reflowing the page.
        let display = if preloaded(set, &f.name) {
            "swap"
        } else {
            "optional"
        };
        let _ = write!(
            out,
            "@font-face{{font-family:\"{}\";font-style:{};font-weight:{};font-display:{display};src:url(\"{base}/{}\") format(\"woff2\");unicode-range:{}}}",
            f.family, f.style, f.weight, f.name, f.ranges
        );
    }
    if let (Some(fb), Some(family)) = (&set.generated.fallback, &set.stack.fallback_family) {
        let local: Vec<String> = fb.local.iter().map(|n| format!("local(\"{n}\")")).collect();
        let _ = write!(
            out,
            "@font-face{{font-family:{family};src:{};size-adjust:{};ascent-override:{};descent-override:{};line-gap-override:{}}}",
            local.join(","),
            fb.size_adjust,
            fb.ascent_override,
            fb.descent_override,
            fb.line_gap_override
        );
    }
    out
}

/// Files to preload for a page in `lang`, plus those of `also` (languages the page shows
/// text in besides its own), each once, as `base/<file>`.
pub(crate) fn preload(set: &Set, base: &str, lang: &str, also: &[&str]) -> Vec<String> {
    let mut files: Vec<&String> = set.preload.base.iter().collect();
    for l in std::iter::once(&lang).chain(also.iter()) {
        for f in set.preload.by_lang.get(*l).into_iter().flatten() {
            if !files.contains(&f) {
                files.push(f);
            }
        }
    }
    files.into_iter().map(|f| format!("{base}/{f}")).collect()
}
