//! Which pages may be cached while the reader locale asset is not (or never) loaded: only those
//! in a language whose text the wasm embeds (`reader_locales`).

use super::source::Settings;
use std::cell::{Cell, RefCell};

/// What `route` reports besides the page: whether the theme's templates failed, and the
/// language the page speaks; and, going in, the request's year tag (`pages::Fixed`).
#[derive(Default)]
pub(super) struct Probe {
    pub failed: Cell<bool>,
    pub lang: RefCell<String>,
    pub year: &'static str,
}

/// The language a path's text is in: its first segment when that is a site language, else the
/// site's own (unprefixed pages, feeds, the sitemap).
pub(super) fn page_lang<'a>(path: &str, settings: &'a Settings) -> &'a str {
    let first = path.trim_start_matches('/').split('/').next().unwrap_or("");
    settings
        .languages
        .iter()
        .find(|l| *l == first)
        .unwrap_or(&settings.lang)
}

/// Whether a page in `lang` may be cached: the asset is in (`ready`), or the language is
/// embedded.
pub(super) fn cacheable_in(ready: bool, lang: &str) -> bool {
    ready || crate::reader_locales::embedded_lang(lang)
}
