//! `@font-face` rules and the preload list, from a set's generated file list.

use crate::lang::{Coverage, coverage};
use crate::set::Set;
use std::fmt::Write as _;

/// Which subsets to declare. A theme's CSS is one string for every page, so the Worker asks for
/// [`Scope::All`]; the browser still fetches only the files a page's characters need.
/// [`Scope::Langs`] narrows it to the subsets those (normalised) languages need; the preview and
/// the specimen use it.
#[derive(Clone, Copy, Debug)]
pub enum Scope<'a> {
    All,
    Langs(&'a [&'a str]),
}

/// Subsets a page language needs: latin, then the language's own, or latin-ext for a Latin
/// language; a script the reader's system fonts carry needs only latin.
pub(crate) fn subsets_for(set: &Set, lang: &str) -> Vec<String> {
    let mut out = vec!["latin".to_owned()];
    match coverage(set, lang) {
        Coverage::Subsets(own) => out.extend(own),
        Coverage::Latin => out.push("latin-ext".to_owned()),
        Coverage::System => {}
    }
    out
}

fn wanted(set: &Set, scope: Scope<'_>, subset: &str) -> bool {
    match scope {
        Scope::All => true,
        Scope::Langs(langs) => langs.iter().any(|l| {
            subsets_for(set, &crate::lang::normalize_lang(l))
                .iter()
                .any(|s| s == subset)
        }),
    }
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
        let display = if f.preload { "swap" } else { "optional" };
        // Writing to a String cannot fail.
        let _ = write!(
            out,
            "@font-face{{font-family:\"{}\";font-style:{};font-weight:{};font-display:{display};src:url(\"{base}/{}\") format(\"woff2\");unicode-range:{}}}",
            f.family, f.style, f.weight, f.name, f.ranges
        );
    }
    for fam in &set.generated.families {
        let (Some(name), Some(adjust), Some(asc), Some(desc), Some(gap)) = (
            &fam.fallback,
            &fam.size_adjust,
            &fam.ascent_override,
            &fam.descent_override,
            &fam.line_gap_override,
        ) else {
            continue;
        };
        // Only what the family's own files cover: a local Arial also has Arabic, Hebrew and more,
        // and would shadow the system font a script's `:lang()` rule names.
        let mut ranges: Vec<&str> = Vec::new();
        for f in set.generated.files.iter().filter(|f| f.family == fam.name) {
            if !ranges.contains(&f.ranges.as_str()) {
                ranges.push(&f.ranges);
            }
        }
        let symbols = set
            .fallback
            .iter()
            .find(|d| d.name == *name)
            .map(|d| d.symbols.as_str())
            .filter(|s| !s.is_empty());
        ranges.extend(symbols);
        let local: Vec<String> = fam
            .local
            .iter()
            .map(|n| format!("local(\"{n}\")"))
            .collect();
        let _ = write!(
            out,
            "@font-face{{font-family:{name};src:{};size-adjust:{adjust};ascent-override:{asc};descent-override:{desc};line-gap-override:{gap};unicode-range:{}}}",
            local.join(","),
            ranges.join(",")
        );
    }
    out
}

/// Files to preload for a page: the preloaded latin faces, then the preloaded faces of the
/// subsets each language in `langs` needs (the page's own first, then those of other
/// languages the page shows), each once, as `base/<file>`.
pub(crate) fn preload(set: &Set, base: &str, langs: &[String]) -> Vec<String> {
    let preloaded = || set.generated.files.iter().filter(|f| f.preload);
    let mut files: Vec<&str> = preloaded()
        .filter(|f| f.subset == "latin")
        .map(|f| f.name.as_str())
        .collect();
    for lang in langs {
        let wanted = subsets_for(set, lang);
        for f in preloaded().filter(|f| f.subset != "latin" && wanted.contains(&f.subset)) {
            if !files.contains(&f.name.as_str()) {
                files.push(&f.name);
            }
        }
    }
    files.into_iter().map(|f| format!("{base}/{f}")).collect()
}
