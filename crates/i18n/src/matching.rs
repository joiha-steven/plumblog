//! Which of the available languages answers a requested language tag.

/// The entry of `available` that best answers `tag` (`Accept-Language`, a cookie, `LANG`, a page's
/// `lang`): no I/O, case-insensitive, `_` is `-`.
///
/// An exact match wins. Chinese goes by script, else region: `hant`, `tw`, `hk` and `mo` pick
/// `zh-hant`, every other `zh*` picks `zh-hans`. Otherwise trailing subtags drop one at a time
/// (`es-419` -> `es`). There is no fallback between the two Chinese scripts: a reader of one
/// gets English, not the other's wording.
#[must_use]
pub fn best_match<'a>(tag: &str, available: &[&'a str]) -> Option<&'a str> {
    let want = best_match_by(tag, &|c| {
        available.iter().any(|a| a.eq_ignore_ascii_case(c))
    })?;
    available
        .iter()
        .copied()
        .find(|a| a.eq_ignore_ascii_case(&want))
}

/// [`best_match`] for a collection that answers `has(candidate)` (candidates are lowercase):
/// the winning candidate. One copy of the rules, so a lookup in a map needs no list.
#[must_use]
pub fn best_match_by(tag: &str, has: &dyn Fn(&str) -> bool) -> Option<String> {
    let tag = tag.trim().to_ascii_lowercase().replace('_', "-");
    let mut rest = tag.as_str();
    if rest == "zh" || rest.starts_with("zh-") {
        let subtags = || rest.split('-').skip(1);
        let script = subtags().find(|p| p.len() == 4 && p.bytes().all(|b| b.is_ascii_lowercase()));
        let traditional = script.map_or_else(
            || subtags().any(|p| matches!(p, "tw" | "hk" | "mo")),
            |s| s == "hant",
        );
        // Whatever script a Chinese tag names, only that script's catalog answers it.
        let script = if traditional { "zh-hant" } else { "zh-hans" };
        return [rest, script]
            .into_iter()
            .find(|c| has(c))
            .map(str::to_owned);
    }
    loop {
        if has(rest) {
            return Some(rest.to_owned());
        }
        rest = &rest[..rest.rfind('-')?];
    }
}

#[cfg(test)]
mod tests {
    use super::best_match;

    const ALL: &[&str] = &["en", "es", "ja", "ko", "vi", "zh-hans", "zh-hant"];

    fn pick(tag: &str) -> Option<&'static str> {
        best_match(tag, ALL)
    }

    #[test]
    fn exact_case_and_separator() {
        assert_eq!(pick("vi"), Some("vi"));
        assert_eq!(pick("VI"), Some("vi"));
        assert_eq!(pick("ja_JP"), Some("ja"));
        assert_eq!(pick("zh-Hant"), Some("zh-hant"));
        assert_eq!(pick("ZH_hans"), Some("zh-hans"));
    }

    #[test]
    fn subtags_drop_one_at_a_time() {
        assert_eq!(pick("es-419"), Some("es"));
        assert_eq!(pick("ko-KR"), Some("ko"));
        assert_eq!(pick("en-US-x-foo"), Some("en"));
        assert_eq!(best_match("pt-BR", &["pt", "pt-br"]), Some("pt-br"));
        assert_eq!(best_match("pt-BR-x", &["pt"]), Some("pt"));
    }

    #[test]
    fn chinese_goes_by_script_then_region() {
        for t in [
            "zh-TW",
            "zh-HK",
            "zh-MO",
            "zh-Hant",
            "zh-Hant-TW",
            "zh-Hant-CN",
            "zh_tw",
        ] {
            assert_eq!(pick(t), Some("zh-hant"), "{t}");
        }
        for t in [
            "zh",
            "zh-CN",
            "zh-SG",
            "zh-Hans",
            "zh-Hans-CN",
            "zh-Hans-HK",
        ] {
            assert_eq!(pick(t), Some("zh-hans"), "{t}");
        }
    }

    #[test]
    fn no_fallback_between_chinese_scripts() {
        assert_eq!(best_match("zh-TW", &["en", "zh-hans"]), None);
        assert_eq!(best_match("zh-CN", &["en", "zh-hant"]), None);
        assert_eq!(best_match("zh", &["en"]), None);
        assert_eq!(best_match("zh", &["zh"]), Some("zh"));
    }

    #[test]
    fn unknown_or_empty_matches_nothing() {
        assert_eq!(pick("fr-FR"), None);
        assert_eq!(pick(""), None);
        assert_eq!(pick("*"), None);
    }
}
