//! What reader pages read from the store (D1 in the Worker, the in-memory store in host
//! tests): the content version, theme and plugin options, plugin state, comments and search.
//! Posts and site settings are read by `reader_db`.

use super::search::SearchSource;
use super::source::StoredPost;
use super::{err, routes};
use crate::api::body::json_string;
use plumblog_markdown::render_comment;
use plumblog_render::{CommentItem, Comments};
use plumblog_store::{
    CommentStatus, CommentStore, ORIGIN_KEY, PostStore, PostSummary, RenderOptions, SettingsStore,
    SiteStore, TURNSTILE_SITE_KEY, comment,
};

/// Approved comments a post page lists (the newest; paging comes later). Bounds the page's
/// size and the read.
pub const COMMENTS_SHOWN: u32 = 100;

/// Store reads that shape every page.
// Workers are single-threaded, so futures need not be `Send` (see auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait ExtSource {
    /// The theme's stored `(key, value_json)` options and the enabled plugins with theirs, in
    /// id order. One read: pages pay it on every miss.
    async fn render_options(&self, theme: &str, bundled: &[&str]) -> Result<RenderOptions, String>;
    /// The comment section of a post; `None` when the site has comments off. The newest
    /// [`COMMENTS_SHOWN`] approved comments, oldest first, with the HTML stored at submit.
    async fn comments(
        &self,
        post: &StoredPost,
        default_lang: &str,
    ) -> Result<Option<Comments>, String>;
}

/// Any store, for both page data and search.
pub struct Db<'a, S>(pub &'a S);

impl<S: SettingsStore> Db<'_, S> {
    /// The Turnstile site key when it and the site origin are both set, else empty (no widget).
    async fn turnstile_key(&self) -> Result<String, String> {
        let get = |k: &'static str| async move {
            Ok::<_, String>(
                self.0
                    .get_setting(k)
                    .await
                    .map_err(err)?
                    .and_then(|v| json_string(&v))
                    .filter(|v| !v.is_empty()),
            )
        };
        let key = get(TURNSTILE_SITE_KEY).await?;
        Ok(match (key, get(ORIGIN_KEY).await?) {
            (Some(key), Some(_)) => key,
            _ => String::new(),
        })
    }
}

impl<S: SiteStore> Db<'_, S> {
    /// The content version, when the next scheduled post is due (`site.next_due_at`), and when
    /// the stored `this_year` goes stale (ms, `plumblog_model::zone::settled_until`), and
    /// whether that year is live at `now` (ms), for the caller's key and render
    /// (`super::year`): the one clock read a page depends on is the caller's, here.
    /// 1 query; plus 1 R2 read per document the first time an isolate meets an installed
    /// theme or plugin set.
    pub async fn head(&self, now: i64) -> Result<Head, String> {
        // The same row names the installed packages, so choosing them costs no other query.
        let head = self.0.site_head().await.map_err(err)?;
        crate::theme_package::select(
            head.theme_package.as_deref(),
            head.plugin_packages.as_deref(),
        )
        .await;
        let v = head.content_version;
        let version = u64::try_from(v).map_err(|_| format!("negative content version {v}"))?;
        let stale_at = head
            .this_year
            .map(|y| plumblog_model::zone::settled_until(y).saturating_mul(1000));
        Ok(Head {
            version,
            due_at: head.next_due_at,
            stale_at,
            year: super::year::tag_at(head.this_year, now),
        })
    }
}

/// What one read of the site row tells a request ([`Db::head`]).
pub struct Head {
    pub version: u64,
    /// When a scheduled post is next due (`site.next_due_at`).
    pub due_at: Option<i64>,
    /// When the stored `this_year` stops being live (`zone::settled_until`).
    pub stale_at: Option<i64>,
    /// [`super::year::tag_at`] of the stored year at the request's clock.
    pub year: &'static str,
}

impl<S: SettingsStore + SiteStore + PostStore + CommentStore> ExtSource for Db<'_, S> {
    // 1 query.
    async fn render_options(&self, theme: &str, bundled: &[&str]) -> Result<RenderOptions, String> {
        self.0.render_options(theme, bundled).await.map_err(err)
    }

    // 1 query for the site switch, 1 more for the post's approved comments, and 2 for the
    // Turnstile key when both switches are on. The post comes from the page's own read.
    async fn comments(
        &self,
        post: &StoredPost,
        default_lang: &str,
    ) -> Result<Option<Comments>, String> {
        // Site switch off: no form, but the comments already approved stay readable.
        let site = comment::site_enabled(self.0).await.map_err(err)?;
        let switched_on = site && post.comments_enabled;
        let (rows, more) = self
            .0
            .latest_comments(post.id, CommentStatus::Approved, COMMENTS_SHOWN)
            .await
            .map_err(err)?;
        // Closed with nothing approved: no section at all, so an empty "Comments" heading never
        // reads as an open thread (#448).
        if !switched_on && rows.is_empty() {
            return Ok(None);
        }
        // Settings only, never the Worker secret: settings writes bump the content version, so
        // cached pages follow them. A page with a widget but no secret says "unavailable" on
        // send, so the form shows only when the key (and origin) are set. Read only when both
        // switches are on; a read error fails the render, so it is never cached.
        let turnstile_key = if switched_on {
            self.turnstile_key().await?
        } else {
            String::new()
        };
        let open = !turnstile_key.is_empty();
        let items = rows
            .into_iter()
            .map(|c| CommentItem {
                id: c.id.0,
                // Rows from before 0004_comment_html.sql have no stored HTML.
                html: c.body_html.unwrap_or_else(|| render_comment(&c.body).html),
                author: c.author_name,
                owner: false,
                // The store keeps milliseconds; dates are formatted from seconds.
                created_at: c.created_at.div_euclid(1000),
            })
            .collect();
        Ok(Some(Comments {
            open,
            items,
            action_url: routes::comments(&post.lang, default_lang, &post.slug),
            turnstile_key,
            max_length: comment::BODY_MAX,
            name_max_length: comment::NAME_MAX,
            max_links: comment::LINKS_MAX,
            more,
        }))
    }
}

impl<S: PostStore> SearchSource for Db<'_, S> {
    async fn search(
        &self,
        lang: &str,
        query: &str,
        limit: u32,
    ) -> Result<Vec<PostSummary>, String> {
        self.0.search(lang, query, limit).await.map_err(err)
    }

    async fn search_native(
        &self,
        lang: &str,
        query: &str,
        limit: u32,
    ) -> Result<Vec<PostSummary>, String> {
        self.0.search_native(lang, query, limit).await.map_err(err)
    }
}
