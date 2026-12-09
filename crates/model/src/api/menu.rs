//! The main menu's settings and their bounds, re-exported by `crate::api`.

/// Deprecated setting, read while [`SITE_MENU_SETTING`] has no row: the reader's main menu as a
/// JSON array of distinct positive tag ids in menu order, at most [`MAX_MENU_TAGS`]
/// (docs/decisions/2026-12-07-menu-tags.md).
pub const SITE_MENU_TAGS_SETTING: &str = "site_menu_tags";
/// Most tags [`SITE_MENU_TAGS_SETTING`] holds.
pub const MAX_MENU_TAGS: usize = 6;
/// Setting: the reader's main menu (docs/decisions/2026-12-07-menu-items.md), a JSON array of at
/// most [`MAX_MENU_ITEMS`] items in menu order, each `{"tag": id}`, `{"page": id}`,
/// `{"label": "...", "url": "..."}` or `{"index": "tags"|"series"|"archive"|"feed"}` (an index
/// page or the feed, labelled by the theme); `[]` is no menu. Once it has a row, `site_menu_tags` is
/// ignored.
pub const SITE_MENU_SETTING: &str = "site_menu";
/// Most items the main menu holds: more would not fit a reader's header.
pub const MAX_MENU_ITEMS: usize = 8;
/// Most characters of a link's label in the main menu.
pub const MAX_MENU_LABEL: usize = 40;
/// Most bytes of a link's URL in the main menu.
pub const MAX_MENU_URL: usize = 500;
/// Setting: the reader's footer menu (docs/decisions/2026-12-09-footer-menu.md), the same items
/// and bounds as [`SITE_MENU_SETTING`]; while it has no row the footer lists the four index
/// items (tags, series, archive, feed), `[]` is no footer menu.
pub const SITE_FOOTER_MENU_SETTING: &str = "site_footer_menu";
