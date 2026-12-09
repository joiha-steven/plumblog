//! A post or comment date as the reader sees it, in the theme option `date_style`'s form. Every
//! language's order and words come from its locale patterns (`[date]` in the default theme's
//! locales), so adding a language never touches this file.

use plumblog_i18n::Key;
use plumblog_model::zone::Zone;
use serde_json::Value as Json;

use crate::keys;

/// The theme option that picks the form; a theme without it gets [`DateStyle::Medium`].
pub(crate) const OPTION: &str = "date_style";
/// The theme toggle that drops the year from dates in the site's current year.
pub(crate) const HIDE_YEAR: &str = "date_hide_year";

/// What turns an instant into the date a reader sees: the site's zone, and its current year
/// (`Site::this_year`) while the theme drops that year. Both come from stored settings, never
/// the clock, so a page is the same bytes for as long as its content version.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Calendar {
    pub(crate) zone: Zone,
    pub(crate) hide_year: Option<i32>,
}

impl Calendar {
    pub(crate) fn civil(self, unix: i64) -> (i32, u32, u32) {
        self.zone.civil(unix)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DateStyle {
    /// Month spelled out: `April 18, 2026`.
    Full,
    /// Month abbreviated: `Apr 18, 2026`. The default, and the only form before the option.
    Medium,
    /// ISO `2026-04-18` in every language: numbers in a language's own order are ambiguous
    /// across languages (6/1 in en is 1/6 in vi); ISO reads one way and sorts.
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

/// `date` (year, month, day) in `style`, without its year when that is `hide_year`; `text` looks
/// a key up in the page's language.
pub(crate) fn display(
    text: impl Fn(Key, &[(&str, String)]) -> String,
    style: DateStyle,
    (year, month, day): (i32, u32, u32),
    hide_year: Option<i32>,
) -> String {
    let i = usize::try_from(month.clamp(1, 12) - 1).unwrap_or(0);
    let bare = hide_year == Some(year);
    let (pattern, month) = match style {
        DateStyle::Short if bare => return format!("{month:02}-{day:02}"),
        DateStyle::Short => return format!("{year:04}-{month:02}-{day:02}"),
        DateStyle::Full if bare => (keys::DATE_FULL_NO_YEAR, text(keys::MONTHS_LONG[i], &[])),
        DateStyle::Full => (keys::DATE_FULL, text(keys::MONTHS_LONG[i], &[])),
        DateStyle::Medium if bare => (keys::DATE_MEDIUM_NO_YEAR, text(keys::MONTHS[i], &[])),
        DateStyle::Medium => (keys::DATE_MEDIUM, text(keys::MONTHS[i], &[])),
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
            display(text, DateStyle::Short, (2026, 4, 8), Some(2025)),
            "2026-04-08"
        );
        assert_eq!(
            display(text, DateStyle::Short, (2026, 4, 8), Some(2026)),
            "04-08"
        );
        assert_eq!(
            display(text, DateStyle::Full, (2026, 12, 31), None),
            "date.full(day=31,month=date.month_long_12(),year=2026)"
        );
        assert_eq!(
            display(text, DateStyle::Medium, (2026, 1, 1), None),
            "date.medium(day=1,month=date.month_1(),year=2026)"
        );
        assert_eq!(
            display(text, DateStyle::Medium, (2026, 1, 1), Some(2026)),
            "date.medium_no_year(day=1,month=date.month_1(),year=2026)"
        );
    }
}
