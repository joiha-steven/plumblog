//! Theme runtime: loads a theme (theme.toml as JSON, templates, locales, CSS) and renders reader pages
//! from template data. No I/O: theme files come in through [`ThemeFiles`], so the Worker can
//! feed embedded files today and R2 bundles later, and tests feed plain maps.

mod asset;
mod body;
mod cloud;
pub mod contract;
#[cfg(feature = "toml")]
pub mod convert;
mod core_css;
mod core_js;
mod css;
mod data;
mod date;
mod editor_css;
pub mod face_pool;
pub mod feeds;
mod images;
mod json;
mod keys;
mod option_sheet;
mod option_was;
pub mod options;
mod plugin;
pub mod problem;
pub mod pushed;
pub mod pushed_plugin;
mod seo;
mod theme;
mod theme_css;
mod theme_fonts;

pub use contract::API;
pub use core_css::core_css_names;
pub use core_js::core_js_len;
pub use data::{
    Alternate, AuthorRef, Body, CommentItem, Comments, Image, ImageSource, IndexItem, LanguageLink,
    Link, Logo, NavItem, PageInfo, Paging, PluginResult, PluginResults, Post, PrimaryTag,
    RelatedPost, SectionLink, SeriesRef, Site, SiteIndexes, SiteLanguage, SubscriptionPage,
    UNSET_ORIGIN, YearItem, comments_fields,
};
mod inline_scripts;
pub use images::{ImageVariant, PostImage, safe as safe_file_name};
pub use inline_scripts::{inline_scripts, theme_problems as theme_inline_problems};
/// Labels of a menu's index items (the Worker fills them in, so a theme prints one list).
pub use keys::{BROWSE_ARCHIVE, BROWSE_SERIES, BROWSE_TAGS, NAV_FEED};
pub use plugin::{MAX_HOSTS, Plugin, check_host, check_hosts, package_problems, undeclared_hosts};
pub use plumblog_model::zone::Zone;
pub use problem::{Problem, ProblemKind};
pub use pushed::{PushedTheme, THEME_API, THEME_API_POOL, api_for};
pub use pushed_plugin::{DocumentHead, PushedPlugin};
pub use theme::{
    PluginMeta, PluginServer, Report, SCRIPT_HOSTS_MARK, Theme, ThemeError, ThemeFiles,
    UNTRUSTED_CLOSE, UNTRUSTED_OPEN, is_rtl,
};

/// Flattens a locale file, as the JSON the runtime takes, into `section.key` strings (core `locales/` use the same shape).
///
/// # Errors
/// Invalid JSON or a value that is not text, naming the key.
pub fn parse_locale(src: &str) -> Result<std::collections::HashMap<String, String>, String> {
    plumblog_i18n::parse(src).map_err(|e| e.detail)
}

/// Reader page kinds; each maps to one theme template.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageKind {
    Home,
    Post,
    Tag,
    Series,
    Author,
    Archive,
    TagIndex,
    SeriesIndex,
    ArchiveIndex,
    Search,
    NotFound,
    /// A reply subscription mail link's page (`/comments/subscription/..`): never indexed.
    Subscription,
}

impl PageKind {
    #[must_use]
    pub const fn template(self) -> &'static str {
        match self {
            Self::Home => "home.html",
            Self::Post => "post.html",
            Self::Tag => "tag.html",
            Self::Series => "series.html",
            Self::Author => "author.html",
            Self::Archive => "archive.html",
            Self::TagIndex => "tags.html",
            Self::SeriesIndex => "series-index.html",
            Self::ArchiveIndex => "archive-index.html",
            Self::Search => "search.html",
            Self::NotFound => "404.html",
            Self::Subscription => "subscription.html",
        }
    }

    /// Exposed to templates as `page.kind`, so a shared layout can mark the current page.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Post => "post",
            Self::Tag => "tag",
            Self::Series => "series",
            Self::Author => "author",
            Self::Archive => "archive",
            Self::TagIndex => "tag_index",
            Self::SeriesIndex => "series_index",
            Self::ArchiveIndex => "archive_index",
            Self::Search => "search",
            Self::NotFound => "404",
            Self::Subscription => "subscription",
        }
    }
}

/// Plugin slots a theme exposes with `{{ slot("<name>") }}` (docs/ARCHITECTURE.md, Themes).
pub const SLOTS: &[&str] = &[
    "head",
    "body_start",
    "body_end",
    "before_post",
    "after_post",
    "footer",
];
