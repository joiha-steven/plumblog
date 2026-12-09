//! A post or comment date as the reader sees it, in the theme option `date_style`'s form. Every
//! language's order and words come from its locale patterns (`[date]` in the default theme's
//! locales), so adding a language never touches this file.

use plumblog_i18n::Key;
use serde_json::Value as Json;

use crate::keys;

/// The theme option that picks the form; a theme without it gets [`DateStyle::Medium`].
pub(crate) const OPTION: &str = "date_style";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DateStyle {
    /// Month spelled out: `April 18, 2026`.
    Full,
    /// Month abbreviated: `Apr 18, 2026`. The default, and the only form before the option.
    Medium,
    /// Numbers only, in the language's order: `4/18/2026`.
    Short,
}

impl DateStyle {
    /// The stored option value; anything unknown (an old or hand-edited value) is the default.
    pub(crate) fn of(value: Option<&Json>) -> Self {
        match value.and_then(Json::as_str) {
            Some("full") => Self::Full,
            Some("short") => Self::Short,
            _ => Self::Medium,
        }
    }
}

/// `date` (year, month, day) in `style`; `text` looks a key up in the page's language.
pub(crate) fn display(
    text: impl Fn(Key, &[(&str, String)]) -> String,
    style: DateStyle,
    (year, month, day): (i32, u32, u32),
) -> String {
    let i = usize::try_from(month.clamp(1, 12) - 1).unwrap_or(0);
    let (pattern, month) = match style {
        DateStyle::Full => (keys::DATE_FULL, text(keys::MONTHS_LONG[i], &[])),
        DateStyle::Medium => (keys::DATE_SHORT, text(keys::MONTHS[i], &[])),
        DateStyle::Short => (keys::DATE_NUMERIC, month.to_string()),
    };
    text(
        pattern,
        &[
            ("day", day.to_string()),
            ("month", month),
            ("year", year.to_string()),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_or_missing_values_are_medium() {
        assert_eq!(DateStyle::of(Some(&json!("full"))), DateStyle::Full);
        assert_eq!(DateStyle::of(Some(&json!("short"))), DateStyle::Short);
        for v in [json!("medium"), json!("FULL"), json!(3), json!(null)] {
            assert_eq!(DateStyle::of(Some(&v)), DateStyle::Medium, "{v}");
        }
        assert_eq!(DateStyle::of(None), DateStyle::Medium);
    }

    #[test]
    fn each_style_fills_its_own_pattern() {
        let text = |k: Key, args: &[(&str, String)]| {
            let args: Vec<String> = args.iter().map(|(n, v)| format!("{n}={v}")).collect();
            format!("{}({})", k.as_str(), args.join(","))
        };
        assert_eq!(
            display(text, DateStyle::Short, (2026, 4, 8)),
            "date.numeric(day=8,month=4,year=2026)"
        );
        assert_eq!(
            display(text, DateStyle::Full, (2026, 12, 31)),
            "date.full(day=31,month=date.month_long_12(),year=2026)"
        );
        assert_eq!(
            display(text, DateStyle::Medium, (2026, 1, 1)),
            "date.short(day=1,month=date.month_1(),year=2026)"
        );
    }
}
