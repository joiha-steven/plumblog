//! Every locale key this crate asks for from Rust, kept in one place by convention. Keys live
//! in the default theme's locale files; `scripts/check` reads every `key!("...")` in this
//! crate and fails if one is missing there.

use plumblog_i18n::{Key, key};

/// A post date in the medium style (`date::DateStyle`), the default: `{month} {day}, {year}`.
/// The short style is ISO (`2026-04-18`) in every language, so it has no pattern.
pub const DATE_MEDIUM: Key = key!("date.medium");

/// The full style, `{month}` one of [`MONTHS_LONG`]: `April 18, 2026`.
pub const DATE_FULL: Key = key!("date.full");

/// Full and medium without the year, for a date in the site's current year (`date_hide_year`);
/// short drops it to `04-18`.
pub const DATE_FULL_NO_YEAR: Key = key!("date.full_no_year");
pub const DATE_MEDIUM_NO_YEAR: Key = key!("date.medium_no_year");

/// Short month names, January first, filled into [`DATE_MEDIUM`].
pub const MONTHS: [Key; 12] = [
    key!("date.month_1"),
    key!("date.month_2"),
    key!("date.month_3"),
    key!("date.month_4"),
    key!("date.month_5"),
    key!("date.month_6"),
    key!("date.month_7"),
    key!("date.month_8"),
    key!("date.month_9"),
    key!("date.month_10"),
    key!("date.month_11"),
    key!("date.month_12"),
];

/// Month names spelled out, January first, filled into [`DATE_FULL`].
pub const MONTHS_LONG: [Key; 12] = [
    key!("date.month_long_1"),
    key!("date.month_long_2"),
    key!("date.month_long_3"),
    key!("date.month_long_4"),
    key!("date.month_long_5"),
    key!("date.month_long_6"),
    key!("date.month_long_7"),
    key!("date.month_long_8"),
    key!("date.month_long_9"),
    key!("date.month_long_10"),
    key!("date.month_long_11"),
    key!("date.month_long_12"),
];

/// Visible title of a tag page; also its JSON-LD and Open Graph name.
pub const TAG_TITLE: Key = key!("tag.title");

/// Visible titles of the tag, series and archive index pages (also their menu items).
pub const BROWSE_TAGS: Key = key!("browse.tags");
pub const BROWSE_SERIES: Key = key!("browse.series");
pub const BROWSE_ARCHIVE: Key = key!("browse.archive");

/// The feed's link in a menu (an `{"index": "feed"}` item).
pub const NAV_FEED: Key = key!("nav.feed");

/// Visible title of a yearly archive page; also its JSON-LD and Open Graph name.
pub const ARCHIVE_TITLE: Key = key!("archive.title");
