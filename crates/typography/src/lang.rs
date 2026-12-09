//! Language tags as the engine reads them, and what a set does for each.

use crate::set::Set;

/// The tag the subset and preload tables are keyed by: lower case, `_` read as `-`, the region
/// dropped (`vi-VN` is `vi`), and Chinese kept as its two scripts, `zh-hans` and `zh-hant`
/// (`zh`, `zh-CN`, `zh-SG` are Simplified; `zh-TW`, `zh-HK`, `zh-MO` and `zh-Hant-*` are
/// Traditional), because their fonts differ.
#[must_use]
pub fn normalize_lang(tag: &str) -> String {
    let lower = tag.trim().to_ascii_lowercase().replace('_', "-");
    let mut parts = lower.split('-');
    let primary = parts.next().unwrap_or_default();
    if primary != "zh" {
        return primary.to_owned();
    }
    let rest: Vec<&str> = parts.collect();
    let traditional = rest.contains(&"hant") || rest.iter().any(|p| ["tw", "hk", "mo"].contains(p));
    if traditional && !rest.contains(&"hans") {
        "zh-hant"
    } else {
        "zh-hans"
    }
    .to_owned()
}

/// What a set does for a page language.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Coverage {
    /// The language's own subsets (all must be in the set's `covers` to be served).
    Subsets(Vec<String>),
    /// The reader's own fonts for a script no subset carries.
    System,
    /// Latin: latin, then latin-ext.
    Latin,
}

pub(crate) fn coverage(set: &Set, lang: &str) -> Coverage {
    if let Some(subsets) = set.scripts.by_lang.get(lang) {
        Coverage::Subsets(subsets.clone())
    } else if set.scripts.system.contains_key(lang) {
        Coverage::System
    } else {
        Coverage::Latin
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_lang as n;

    #[test]
    fn tags_fold_to_the_key_the_tables_use() {
        assert_eq!(n("vi-VN"), "vi");
        assert_eq!(n("EN_us"), "en");
        assert_eq!(n("pt-BR"), "pt");
        assert_eq!(n("zh"), "zh-hans");
        assert_eq!(n("zh-CN"), "zh-hans");
        assert_eq!(n("zh-Hans-SG"), "zh-hans");
        assert_eq!(n("zh-Hant"), "zh-hant");
        assert_eq!(n("zh-TW"), "zh-hant");
        assert_eq!(n("zh_HK"), "zh-hant");
        assert_eq!(n("ja-JP"), "ja");
        assert_eq!(n(""), "");
    }
}
