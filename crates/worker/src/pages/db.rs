//! What reader pages read from the store (D1 in the Worker, the in-memory store in host
//! tests): the content version, theme and plugin options, plugin state, comments and search.
//! Posts and site settings are read by `reader_db`.

use super::search::SearchSource;
use super::source::StoredPost;
use super::{err, routes};
use crate::api::body::json_string;
use crate::d1::subscriptions::{GATE_KEYS, RepliesGate};
use plumblog_comments::{COMMENTS_SHOWN, Comments, ViewInput};
use plumblog_store::{
    CommentStatus, CommentStore, ORIGIN_KEY, PostStore, PostSummary, RenderOptions, SettingsStore,
    SiteStore, TURNSTILE_SITE_KEY, TaxonomyStore, comment,
};

/// Store reads that shape every page.
// Workers are single-threaded, so futures need not be `Send` (see auth::Crypto).
#[allow(async_fn_in_trait)]
pub trait ExtSource {
    /// The theme's stored `(key, value_json)` options and the enabled plugins with theirs, in
    /// id order. One read: pages pay it on every miss.
    async fn render_options(&self, theme: &str, bundled: &[&str]) -> Result<RenderOptions, String>;
    /// The comment section of a post; `None` when the site has comments off. Its `page`th page
    /// (1: the newest) of [`COMMENTS_SHOWN`] approved comments, oldest first, with the HTML
    /// stored at submit.
    async fn comments(
        &self,
        post: &StoredPost,
        default_lang: &str,
        page: usize,
    ) -> Result<Option<Comments>, String>;
}

/// Any store, for both page data and search.
pub struct Db<'a, S>(pub &'a S);

impl<S: SettingsStore> Db<'_, S> {
    /// The comment form's settings, in one query: the Turnstile site key when it and the site
    /// origin are both set (else empty: no widget), and whether readers may subscribe to replies
    /// (docs/architecture/mail.md): the switch on, anonymity off, the paid plan and a sender
    /// address. The Email binding is checked when a reader subscribes and by the job, not here (it
    /// is no setting, so no page would follow it). One query, so a page render (and the
    /// pre-render's per-post budget) pays one call, not one per setting.
    async fn form_settings(&self) -> Result<(String, bool), String> {
        let keys = [
            TURNSTILE_SITE_KEY,
            ORIGIN_KEY,
            GATE_KEYS[0],
            GATE_KEYS[1],
            GATE_KEYS[2],
            GATE_KEYS[3],
        ];
        let v = self.0.get_settings(&keys).await.map_err(err)?;
        let text = |i: usize| {
            v.get(i)
                .cloned()
                .flatten()
                .and_then(|j| json_string(&j))
                .filter(|s| !s.is_empty())
        };
        let key = match (text(0), text(1)) {
            (Some(key), Some(_)) => key,
            _ => String::new(),
        };
        let gate = RepliesGate::from_values(&v[2..]);
        let open = !key.is_empty() && crate::mail::replies_word(&gate, true) == "on";
        Ok((key, open))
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

    // 1 query for the site switch, 1 more for the post's approved comments, 2 for the
    // Turnstile key when both switches are on, and 1 for the reply box when the form shows. The post comes from the page's own read.
    async fn comments(
        &self,
        post: &StoredPost,
        default_lang: &str,
        page: usize,
    ) -> Result<Option<Comments>, String> {
        // Site switch off: no form, but the comments already approved stay readable.
        let site = comment::site_enabled(self.0).await.map_err(err)?;
        let switched_on = site && post.comments_enabled;
        // Pages past the reader offset cap are not reachable (the page links stop there too).
        let skip = u32::try_from(page.saturating_sub(1) * COMMENTS_SHOWN as usize)
            .ok()
            .filter(|s| *s < plumblog_store::READER_MAX_OFFSET)
            .ok_or_else(|| "comments page out of range".to_owned())?;
        let (rows, more) = self
            .0
            .latest_comments(post.id, CommentStatus::Approved, COMMENTS_SHOWN, skip)
            .await
            .map_err(err)?;
        // Closed with nothing approved: `plumblog_comments::view` owns this rule (it returns
        // `None`); the early return only skips the Turnstile key read.
        if !switched_on && rows.is_empty() {
            return Ok(None);
        }
        // Settings only, never the Worker secret: settings writes bump the content version, so
        // cached pages follow them. A page with a widget but no secret says "unavailable" on
        // send, so the form shows only when the key (and origin) are set. Read only when both
        // switches are on; a read error fails the render, so it is never cached.
        let (turnstile_key, subscribe) = if switched_on {
            self.form_settings().await?
        } else {
            (String::new(), false)
        };
        Ok(plumblog_comments::view(ViewInput {
            switched_on,
            turnstile_key,
            subscribe,
            action_url: routes::comments(&post.lang, default_lang, &post.slug),
            rows,
            more,
            page,
        }))
    }
}

impl<S: PostStore + TaxonomyStore> SearchSource for Db<'_, S> {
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

    async fn tags_by_ids(
        &self,
        ids: &[plumblog_model::TagId],
    ) -> Result<Vec<plumblog_store::Tag>, String> {
        self.0.tags_by_ids(ids).await.map_err(err)
    }
}
