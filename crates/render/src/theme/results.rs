//! A page rendered with what plugins' server parts stored (`plugins.<name>` in page data).

use super::data::{Context, ThemeData, ser};
use super::{Report, Theme, ThemeError, is_rtl, listed, seo};
use crate::data::{PageData, PluginResults};
use crate::{Alternate, Body, PageInfo, Site};

impl Theme {
    /// [`Theme::render_reporting_with`] with what the plugins' server parts stored, as
    /// `plugins.<name>` (and `plugin.results` in that plugin's partials).
    ///
    /// # Errors
    /// A template error, with template name and line.
    pub fn render_with_results(
        &self,
        site: &Site,
        page: &PageInfo,
        body: &Body<'_>,
        home_alternates: &[Alternate],
        results: &PluginResults,
    ) -> Result<Report, ThemeError> {
        let lang = page.lang.as_str();
        let (kind, description, data) = self.body_data(site, body, lang);
        let (base, by_lang) = self.preload_lists();
        let mut preload: Vec<&str> = base.iter().map(String::as_str).collect();
        if let Some(extra) = by_lang.get(lang) {
            preload.extend(extra.iter().map(String::as_str));
        }
        // The not-translated page shows the original's text under another language's chrome:
        // its letters need their subsets up front too, or they swap in late.
        // A list in one language shows another's originals where a group has no translation
        // (the English home listing Vietnamese posts): their titles and excerpts need those
        // subsets as much.
        let other_langs: Vec<&str> = match body {
            Body::Post { post, .. } => vec![post.lang.as_str()],
            _ => listed(body).iter().map(|p| p.lang.as_str()).collect(),
        };
        for other in other_langs.into_iter().filter(|l| *l != lang) {
            for href in by_lang.get(other).into_iter().flatten() {
                if !preload.contains(&href.as_str()) {
                    preload.push(href);
                }
            }
        }
        let list_title = self.list_title(lang, body);
        let seo = seo::build(
            site,
            page,
            body,
            list_title.as_deref(),
            &description,
            home_alternates,
        );
        let languages = self.language_links(site, lang, body, home_alternates);
        let language_name = self.language_name(lang, lang);
        let embeds = matches!(body, Body::Post { post, .. } if post.body.has_embed);
        let mut js = std::borrow::Cow::Borrowed(self.look.js.as_slice());
        if embeds && !self.look.embed_js.is_empty() {
            js.to_mut().extend_from_slice(&self.look.embed_js);
        }
        let ctx = Context {
            site,
            page: PageData {
                kind: kind.as_str(),
                lang,
                language_name,
                languages,
                dir: if is_rtl(lang) { "rtl" } else { "ltr" },
                description: &description,
                canonical: &page.canonical,
                seo,
            },
            theme: ThemeData {
                css: &self.look.css,
                list_css: &self.look.list_css,
                js: &js,
                preload,
                colors: &self.look.colors,
                options: &self.look.options,
                image_sizes: self.image_sizes(),
            },
        };
        self.run(kind, ser(&ctx), data, results, embeds)
    }
}
