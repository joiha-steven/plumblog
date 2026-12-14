//! Field rules and the language rule a post must pass before it is saved.

use super::{
    Ctx, Error, ErrorCode, Input, MAX_WORD_GOAL, MULTILANG_KEY, Multilang, Nullable, PostId,
    PostKind, PostStatus, PostStore, RESERVED, Result, SITE_LANG_KEY, SettingsStore, SlugProbe,
    invalid, json_string, parse_settings, slug_clash_error,
};

pub(super) const MAX_TITLE: usize = 300;
pub(super) const MAX_EXCERPT: usize = 1000;
pub(super) const MAX_LANG: usize = 16;

pub(super) fn plain(field: &str, v: &str, max: usize, multiline: bool) -> Result<()> {
    if v.chars().count() > max {
        return Err(invalid(field, "too long"));
    }
    let bad = |c: char| c.is_control() && !(multiline && (c == '\n' || c == '\t'));
    if v.chars().any(bad) {
        return Err(invalid(field, "control character"));
    }
    Ok(())
}

/// [`plumblog_model::slug::is_valid`], up to 100 chars: it is the URL.
pub(super) fn slug(v: &str) -> Result<()> {
    if plumblog_model::slug::is_valid(v, plumblog_model::slug::MAX_POST) {
        Ok(())
    } else {
        Err(invalid(
            "slug",
            "1-100 lowercase letters or digits of any script, joined by single hyphens",
        ))
    }
}

/// Refuses any slug the router owns (`pages::routes::RESERVED`).
pub(super) fn not_router_owned(post_slug: &str) -> Result<()> {
    if RESERVED.contains(&post_slug) {
        return Err(invalid(
            "slug",
            "reserved: the site uses this address for something else",
        ));
    }
    Ok(())
}

/// Refuses a slug the router owns (`pages::routes::RESERVED`) in the site's default language,
/// where posts live at `/<slug>`; another language's posts are at `/<lang>/<slug>`. `search`
/// is refused in every language: `/<lang>/search` is that language's search page. Reads the
/// default language only for such a slug. While multilang is off every listed post is at
/// `/<slug>` whatever its language: see [`update_lang`].
pub(super) async fn not_reserved(ctx: &Ctx, post_lang: &str, post_slug: &str) -> Result<()> {
    if !RESERVED.contains(&post_slug) {
        return Ok(());
    }
    if post_slug == "search" {
        return not_router_owned(post_slug);
    }
    let default = ctx
        .store
        .get_setting(SITE_LANG_KEY)
        .await?
        .and_then(|v| json_string(&v))
        .unwrap_or_else(|| "en".to_owned());
    if post_lang == default {
        return Err(invalid(
            "slug",
            "reserved: the site uses this address for something else",
        ));
    }
    Ok(())
}

/// The language rules of a save (decision 2026-12-01-multilang-switch, "Off: writing posts"):
/// the site's main language, and whether `multilang` is off (the site is in that language
/// only, every listed post at `/<slug>`).
pub(super) struct LangRule {
    pub(super) off: bool,
    pub(super) main: String,
}

/// 1 query: `site_lang` and `multilang`, read as the reader reads them.
pub(super) async fn lang_rule(ctx: &Ctx) -> Result<LangRule> {
    let (rows, _) = ctx
        .store
        .budget_settings(&[SITE_LANG_KEY, MULTILANG_KEY])
        .await?;
    let s = parse_settings(&rows);
    Ok(LangRule {
        off: s.multilang == Multilang::Off,
        main: s.lang,
    })
}

impl LangRule {
    /// The language a new post (or translation) is saved in: `sent`, else the main language.
    /// Any language is allowed while off too: a translation lives at `/<lang>/<slug>` and only
    /// a group's own post is served at `/<slug>` (see `refuse_slug_clash`).
    pub(super) fn for_create(&self, sent: Option<&str>) -> String {
        sent.map_or_else(|| self.main.clone(), str::to_owned)
    }

    /// The language an update saves: `sent`, else the stored one.
    pub(super) fn for_update(sent: Option<&str>, stored: &str) -> String {
        sent.unwrap_or(stored).to_owned()
    }
}

/// Live or going live: what off lists (a scheduled post is checked when scheduled, not when
/// the cron publishes it).
pub(super) const fn goes_live(s: PostStatus) -> bool {
    matches!(s, PostStatus::Published | PostStatus::Scheduled)
}

/// While off a slug is one address for the whole site: refuses a live save of `probe` at a slug
/// another group's live post or page has, in any language (409 `store.conflict` at `slug`, with
/// that post's id as `post_id`). 1 query, bounded by the site's languages
/// (`d1::lang_guard::POST_SLUG_CLASH`).
pub(super) async fn refuse_slug_clash(ctx: &Ctx, probe: SlugProbe<'_>) -> Result<()> {
    let (other, read) = ctx.store.post_slug_clash(probe).await?;
    let Some(other) = other else {
        return Ok(());
    };
    worker::console_log!(
        "[{}] post save refused while multilang is off: post {} ({}) would share /{} with \
         post {other} rows_read={read}",
        ctx.request_id.as_str(),
        probe.id,
        probe.kind,
        probe.slug
    );
    Err(slug_clash_error(probe.slug, other))
}

/// A language tag as used in URLs: `en`, `vi`, `pt-br`, `zh-hant`.
pub(super) fn lang(v: &str) -> Result<()> {
    let mut parts = v.split('-');
    let primary = parts.next().unwrap_or("");
    let ok = v.len() <= MAX_LANG
        && (2..=3).contains(&primary.len())
        && primary.bytes().all(|b| b.is_ascii_lowercase())
        && parts.all(|p| {
            (2..=8).contains(&p.len())
                && p.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        });
    if ok {
        Ok(())
    } else {
        Err(invalid("lang", "language tag like en or pt-br"))
    }
}

pub(super) fn positive(field: &str, v: Option<i64>) -> Result<Option<i64>> {
    match v {
        Some(n) if n <= 0 => Err(invalid(field, "positive id")),
        v => Ok(v),
    }
}

/// 1 to [`MAX_WORD_GOAL`] words, or null to clear the goal.
pub(super) fn word_goal(input: &Input) -> Result<Nullable> {
    let v = input.int_or_null("word_goal");
    match v {
        Nullable::Value(n) if !(1..=MAX_WORD_GOAL).contains(&n) => Err(invalid(
            "word_goal",
            "a whole number of words from 1 to 1000000, or null for no goal",
        )),
        v => Ok(v),
    }
}

pub(super) fn kind(input: &Input) -> Result<Option<PostKind>> {
    input
        .str("kind")
        .map(|k| PostKind::parse(k).ok_or_else(|| invalid("kind", "post or page")))
        .transpose()
}

/// The kind and translation group of a new post. A translation is what it translates, whichever
/// client makes it (the admin's copy names no kind); asking for the other kind is refused.
pub(super) async fn kind_and_group(ctx: &Ctx, input: &Input) -> Result<(PostKind, Option<PostId>)> {
    let asked = kind(input)?;
    let Some(id) = positive("translation_of", input.int("translation_of"))? else {
        return Ok((asked.unwrap_or(PostKind::Post), None));
    };
    let source = ctx.store.get_post(PostId(id)).await.map_err(|e| {
        if e.code == ErrorCode::PostNotFound {
            invalid("translation_of", "no such post")
        } else {
            e
        }
    })?;
    // The group's first row decides, not the member named: one made wrong must not spread. Gone
    // for good, the member stands in.
    let mut kind_of_group = source.kind;
    if source.translation_group != source.id {
        match ctx.store.get_post(source.translation_group).await {
            Ok(root) => kind_of_group = root.kind,
            Err(e) if e.code == ErrorCode::PostNotFound => {}
            Err(e) => return Err(e),
        }
    }
    if asked.is_some_and(|k| k != kind_of_group) {
        return Err(invalid(
            "kind",
            &format!(
                "kind differs from its translation group's first post ({})",
                kind_of_group.as_str()
            ),
        ));
    }
    Ok((kind_of_group, Some(source.translation_group)))
}

/// A status a save may set: never `trashed` (that is the trash route).
pub(super) fn status(input: &Input) -> Result<Option<PostStatus>> {
    input
        .str("status")
        .map(|s| match PostStatus::parse(s) {
            Some(PostStatus::Trashed) | None => {
                Err(invalid("status", "draft, scheduled or published"))
            }
            Some(s) => Ok(s),
        })
        .transpose()
}

/// `published_at` for a save: none for a draft, now when publishing without one (a future
/// time is refused: that is `scheduled`), a future time for scheduling. `checked` is false for an update that leaves both alone, so an old
/// scheduled post can still be edited after its time passed.
pub(super) fn published_at(
    status: PostStatus,
    at: Option<i64>,
    now: i64,
    checked: bool,
) -> Result<Option<i64>> {
    match status {
        PostStatus::Draft if at.is_some() && checked => {
            Err(invalid("published_at", "drafts have none"))
        }
        PostStatus::Draft | PostStatus::Trashed => Ok(None),
        PostStatus::Published => match at {
            // A future date on a published post would hide it while the API says "published".
            Some(t) if checked && t > now => Err(Error::new(
                ErrorCode::PostPublishedInFuture,
                "published_at: in the future; use status scheduled",
            )
            .at("published_at")),
            t => Ok(Some(t.unwrap_or(now))),
        },
        PostStatus::Scheduled => match at {
            None => Err(invalid("published_at", "required to schedule")),
            Some(t) if checked && t <= now => Err(invalid("published_at", "in the past")),
            t => Ok(t),
        },
    }
}
