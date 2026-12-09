//! Every locale key this crate asks for from Rust, kept in one place by convention. Keys live
//! in the default theme's locale files; `scripts/check` reads every `key!("...")` in this
//! crate and fails if one is missing there.

use plumblog_i18n::{Key, key};

/// A post date in the medium style (`date::DateStyle`): `{month} {day}, {year}`. Named before
/// the other styles existed; a pushed theme's locales may override it under this name.
pub const DATE_SHORT: Key = key!("date.short");

/// The full style, `{month}` one of [`MONTHS_LONG`]: `April 18, 2026`.
pub const DATE_FULL: Key = key!("date.full");

/// The short style, numbers only, `{month}` the month's number: `4/18/2026`.
pub const DATE_NUMERIC: Key = key!("date.numeric");

/// Short month names, January first, filled into [`DATE_SHORT`].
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

/// Visible titles of the tag, series and archive index pages (also the footer links).
pub const BROWSE_TAGS: Key = key!("browse.tags");
pub const BROWSE_SERIES: Key = key!("browse.series");
pub const BROWSE_ARCHIVE: Key = key!("browse.archive");

/// Visible title of a yearly archive page; also its JSON-LD and Open Graph name.
pub const ARCHIVE_TITLE: Key = key!("archive.title");
