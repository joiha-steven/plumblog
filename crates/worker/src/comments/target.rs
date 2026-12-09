//! Which post a comment form posts to, and whether readers may comment on it now.

use crate::pages::reader_db;
use plumblog_store::{PostKind, PostStatus, PostStore, ReaderStore, SettingsStore, comment};

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// The stored post behind the reader page `/<slug>` (`lang` `None`) or `/<lang>/<slug>` and
/// whether readers may comment on it now, for the comment route. Only what the page shows
/// takes comments: a published post, the default language at the root only. While `multilang`
/// is off the root serves each group's representative, in whatever language, and there is no
/// other form. 2 queries.
///
/// # Errors
/// A store read, as a detail for the log.
pub(crate) async fn comment_target<S: PostStore + SettingsStore + ReaderStore>(
    store: &S,
    lang: Option<&str>,
    slug: &str,
) -> std::result::Result<Option<(plumblog_model::PostId, bool)>, String> {
    let settings = reader_db::parse_settings(&store.all_settings().await.map_err(err)?);
    if lang == Some(settings.lang.as_str()) {
        return Ok(None);
    }
    let found = if settings.one_language() {
        match lang {
            Some(_) => None,
            None => store
                .reader_post_rep(&settings.lang, slug)
                .await
                .map_err(err)?
                .map(|r| r.post),
        }
    } else {
        store
            .find_post(lang.unwrap_or(&settings.lang), slug)
            .await
            .map_err(err)?
    };
    let Some(post) = found else {
        return Ok(None);
    };
    if post.status != PostStatus::Published || post.kind != PostKind::Post {
        return Ok(None);
    }
    let site = comment::site_enabled(store).await.map_err(err)?;
    Ok(Some((post.id, comment::is_open(site, &post))))
}
