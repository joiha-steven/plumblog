//! `/api/v1/posts`: list, read, create, update (optimistic `expected_version`), trash,
//! restore and delete. Markdown is rendered here on save; the store keeps the result.

use plumblog_auth::base64url;
use plumblog_model::api::{DEFAULT_LIMIT, MAX_LIMIT, MAX_POST_SEARCH};
use plumblog_model::sizes;
use plumblog_model::{
    Error, ErrorCode, MediaId, Permission, PostId, Result, SeriesId, TagId, UserId,
};
use plumblog_store::{
    MAX_WORD_GOAL, MediaStore, NewRevision, Post, PostCursor, PostKind, PostOrder, PostQuery,
    PostStatus, PostStore, PostSummary, SavePost, Saved, SettingsStore, TaxonomyStore,
    valid_client_id,
};
use plumblog_syslog::EventKind;

use super::{Input, Nullable, Principal};
use super::{media, post_body};
use crate::api::body::{Out, json_string, object, quote};
use crate::api::{Ctx, Reply};
use crate::d1::{PostDelivery, SlugProbe, slug_clash_error};
use crate::pages::reader_db::{MULTILANG_KEY, SITE_LANG_KEY, parse_settings};
use crate::pages::routes::RESERVED;
use crate::webhooks;
use plumblog_model::api::Multilang;
use plumblog_webhook::PostInfo;

const MAX_TITLE: usize = 300;
const MAX_EXCERPT: usize = 1000;
const MAX_LANG: usize = 16;

fn invalid(field: &str, why: &str) -> Error {
    Error::new(ErrorCode::InvalidInput, format!("{field}: {why}")).at(field)
}

fn plain(field: &str, v: &str, max: usize, multiline: bool) -> Result<()> {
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
fn slug(v: &str) -> Result<()> {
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
fn not_router_owned(post_slug: &str) -> Result<()> {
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
async fn not_reserved(ctx: &Ctx, post_lang: &str, post_slug: &str) -> Result<()> {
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
struct LangRule {
    off: bool,
    main: String,
}

/// 1 query: `site_lang` and `multilang`, read as the reader reads them.
async fn lang_rule(ctx: &Ctx) -> Result<LangRule> {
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
    fn for_create(&self, sent: Option<&str>) -> String {
        sent.map_or_else(|| self.main.clone(), str::to_owned)
    }

    /// The language an update saves: `sent`, else the stored one.
    fn for_update(sent: Option<&str>, stored: &str) -> String {
        sent.unwrap_or(stored).to_owned()
    }
}

/// Live or going live: what off lists (a scheduled post is checked when scheduled, not when
/// the cron publishes it).
const fn goes_live(s: PostStatus) -> bool {
    matches!(s, PostStatus::Published | PostStatus::Scheduled)
}

/// While off a slug is one address for the whole site: refuses a live save of `probe` at a slug
/// another group's live post or page has, in any language (409 `store.conflict` at `slug`, with
/// that post's id as `post_id`). 1 query, bounded by the site's languages
/// (`d1::lang_budget::POST_SLUG_CLASH`).
async fn refuse_slug_clash(ctx: &Ctx, probe: SlugProbe<'_>) -> Result<()> {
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
fn lang(v: &str) -> Result<()> {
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

fn positive(field: &str, v: Option<i64>) -> Result<Option<i64>> {
    match v {
        Some(n) if n <= 0 => Err(invalid(field, "positive id")),
        v => Ok(v),
    }
}

/// 1 to [`MAX_WORD_GOAL`] words, or null to clear the goal.
fn word_goal(input: &Input) -> Result<Nullable> {
    let v = input.int_or_null("word_goal");
    match v {
        Nullable::Value(n) if !(1..=MAX_WORD_GOAL).contains(&n) => Err(invalid(
            "word_goal",
            "a whole number of words from 1 to 1000000, or null for no goal",
        )),
        v => Ok(v),
    }
}

fn kind(input: &Input) -> Result<Option<PostKind>> {
    input
        .str("kind")
        .map(|k| PostKind::parse(k).ok_or_else(|| invalid("kind", "post or page")))
        .transpose()
}

/// A status a save may set: never `trashed` (that is the trash route).
fn status(input: &Input) -> Result<Option<PostStatus>> {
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
fn published_at(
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

fn ids_json(ids: impl Iterator<Item = i64>) -> Out {
    Out::Raw(format!(
        "[{}]",
        ids.map(|i| i.to_string()).collect::<Vec<_>>().join(",")
    ))
}

fn opt_int(v: Option<i64>) -> Out {
    v.map_or(Out::Null, Out::Int)
}

fn summary_fields(p: &PostSummary) -> Vec<(&'static str, Out)> {
    vec![
        ("id", Out::Int(p.id.0)),
        ("kind", Out::Str(p.kind.as_str().to_owned())),
        ("translation_group", Out::Int(p.translation_group.0)),
        ("lang", Out::Str(p.lang.clone())),
        ("slug", Out::Str(p.slug.clone())),
        ("status", Out::Str(p.status.as_str().to_owned())),
        (
            "trashed_from",
            p.trashed_from
                .map_or(Out::Null, |s| Out::Str(s.as_str().to_owned())),
        ),
        ("published_at", opt_int(p.published_at)),
        ("author_id", Out::Int(p.author_id.0)),
        ("title", Out::Str(p.title.clone())),
        ("excerpt", Out::Str(p.excerpt.clone())),
        // Unknown (a row not yet decided) reads as written: the admin then shows the text as
        // the author's, never as a placeholder it may replace.
        ("excerpt_auto", Out::Bool(p.excerpt_auto.unwrap_or(false))),
        ("word_count", Out::Int(p.word_count)),
        ("reading_minutes", Out::Int(p.reading_minutes)),
        ("pinned", Out::Bool(p.pinned)),
        ("comments_enabled", Out::Bool(p.comments_enabled)),
        ("cover_media_id", opt_int(p.cover_media_id.map(|m| m.0))),
        ("series_id", opt_int(p.series_id.map(|s| s.0))),
        ("series_position", opt_int(p.series_position)),
        ("created_at", Out::Int(p.created_at)),
        ("updated_at", Out::Int(p.updated_at)),
        ("version", Out::Int(p.version)),
        ("tags", ids_json(p.tag_ids.iter().map(|t| t.0))),
    ]
}

/// A whole post: the summary plus its tag names (in `tags` order, so the editor draws its chips
/// at once), Markdown, HTML and the media its body uses, with the ids of shown media that lack
/// sizes (the `notices` list).
fn post_json_with(
    p: &Post,
    tag_names: &[String],
    warnings: &[&str],
    unsized_media: &[i64],
) -> String {
    object(&post_fields(p, tag_names, warnings, unsized_media))
}

/// The fields of [`post_json_with`], for a reader that adds its own.
fn post_fields(
    p: &Post,
    tag_names: &[String],
    warnings: &[&str],
    unsized_media: &[i64],
) -> Vec<(&'static str, Out)> {
    let mut out = summary_fields(&PostSummary::from(p));
    out.push((
        "tag_names",
        Out::Raw(format!(
            "[{}]",
            tag_names
                .iter()
                .map(|n| quote(n))
                .collect::<Vec<_>>()
                .join(",")
        )),
    ));
    out.push(("word_goal", opt_int(p.word_goal)));
    out.push(("markdown", Out::Str(p.markdown.clone())));
    out.push(("html", Out::Str(p.html.clone())));
    out.push((
        "media_ids",
        ids_json(post_body::media_ids(&p.html).into_iter()),
    ));
    out.push((
        "warnings",
        Out::Raw(format!(
            "[{}]",
            warnings
                .iter()
                .map(|w| quote(w))
                .collect::<Vec<_>>()
                .join(",")
        )),
    ));
    let notices = if unsized_media.is_empty() {
        String::new()
    } else {
        format!(
            "{{\"code\":{},\"ids\":[{}]}}",
            quote(sizes::NOTICE_MISSING_SIZES),
            unsized_media
                .iter()
                .map(i64::to_string)
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    out.push(("notices", Out::Raw(format!("[{notices}]"))));
    out
}

/// The answer to a save: the post, its render warnings and its notices; a real write logs
/// the notice too (`log_missing_sizes`).
async fn answer(
    ctx: &Ctx,
    p: &Principal,
    status: u16,
    (post, tag_names): (&Post, &[String]),
    warnings: &[&str],
) -> Result<Reply> {
    let unsized_media = missing_sizes(ctx, post).await;
    if !unsized_media.is_empty() {
        log_missing_sizes(ctx, p, post, &unsized_media).await;
    }
    Ok(Reply::json(
        status,
        post_json_with(post, tag_names, warnings, &unsized_media),
    ))
}

/// The answer to a read or a replay of a save: the post with its notices computed again, never
/// logged (the real write did that).
async fn answer_again(
    ctx: &Ctx,
    status: u16,
    (post, tag_names): (&Post, &[String]),
    warnings: &[&str],
) -> Reply {
    let unsized_media = missing_sizes(ctx, post).await;
    Reply::json(
        status,
        post_json_with(post, tag_names, warnings, &unsized_media),
    )
}

/// The media a reader sees on a saved post: its body images and its cover, ascending.
fn shown_media(p: &Post) -> Vec<i64> {
    let mut ids = post_body::media_ids(&p.html);
    ids.extend(p.cover_media_id.map(|m| m.0));
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Ids of media a live (published or scheduled) post shows that lack sizes: readers would get
/// the heavy original. One read, only for a live post with media; none otherwise. Pure: the
/// caller decides whether to log. A failed read is logged and means no notice.
async fn missing_sizes(ctx: &Ctx, post: &Post) -> Vec<i64> {
    match unsized_shown(&ctx.store, post).await {
        Ok(ids) => ids,
        Err(e) => {
            worker::console_error!(
                "[{}] post {}: could not check media sizes: {e}",
                ctx.request_id.as_str(),
                post.id.0
            );
            Vec::new()
        }
    }
}

/// [`missing_sizes`] over any store.
async fn unsized_shown<S: MediaStore>(store: &S, post: &Post) -> Result<Vec<i64>> {
    if !matches!(post.status, PostStatus::Published | PostStatus::Scheduled) {
        return Ok(Vec::new());
    }
    media::missing_sizes_of(store, &shown_media(post)).await
}

/// One `media.missing_sizes` log line, written by the save that stored the post.
async fn log_missing_sizes(ctx: &Ctx, p: &Principal, post: &Post, ids: &[i64]) {
    ctx.syslog(
        p.event(ctx, EventKind::MediaMissingSizes)
            .subject(&post.title)
            .field("post", &post.id.0.to_string())
            .field(
                "ids",
                &ids.iter().map(i64::to_string).collect::<Vec<_>>().join(","),
            ),
    )
    .await;
}

fn order_code(o: PostOrder) -> &'static str {
    match o {
        PostOrder::PublishedDesc => "published",
        PostOrder::UpdatedDesc => "updated",
        PostOrder::SeriesAsc => "series",
    }
}

/// Opaque to clients: base64url of `<order>.<key or ->.<id>`.
fn encode_cursor(order: PostOrder, c: PostCursor) -> String {
    let key = c.key.map_or_else(|| "-".to_owned(), |k| k.to_string());
    base64url::encode(format!("{}.{key}.{}", order_code(order), c.id.0).as_bytes())
}

fn decode_cursor(order: PostOrder, text: &str) -> Result<PostCursor> {
    let bad = || invalid("cursor", "not a cursor of this listing");
    let raw = base64url::decode(text).ok_or_else(bad)?;
    let raw = String::from_utf8(raw).map_err(|_| bad())?;
    let mut parts = raw.split('.');
    let (Some(o), Some(k), Some(id), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(bad());
    };
    if o != order_code(order) {
        return Err(bad());
    }
    let key = if k == "-" {
        None
    } else {
        Some(k.parse::<i64>().map_err(|_| bad())?)
    };
    let id: i64 = id.parse().map_err(|_| bad())?;
    if id <= 0 || (key.is_none() && order != PostOrder::SeriesAsc) {
        return Err(bad());
    }
    Ok(PostCursor {
        key,
        id: PostId(id),
    })
}

/// `GET /api/v1/posts`: one page, any status (drafts and trash included: every caller here
/// is signed in), keyset-paged. `next_cursor` is `null` on the last page.
///
/// `counts` (posts per status, each stopping at `cap`, for the admin's sidebar and filter
/// pills) is sent on the first page only
/// (no `cursor`), `null` after. It follows `kind` and `lang` like the list, and nothing
/// else: `status`, `tag`, `series`, `author` and `q` do not narrow it, because the pills show
/// every status. It needs no filter of its own: the list already shows every status to any
/// caller this route admits.
pub async fn list(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let order = match input.str("order").unwrap_or("updated") {
        "updated" => PostOrder::UpdatedDesc,
        "published" => PostOrder::PublishedDesc,
        "series" => PostOrder::SeriesAsc,
        _ => return Err(invalid("order", "updated, published or series")),
    };
    let limit = input.int("limit").unwrap_or(i64::from(DEFAULT_LIMIT));
    let limit = u32::try_from(limit)
        .ok()
        .filter(|l| (1..=MAX_LIMIT).contains(l))
        .ok_or_else(|| invalid("limit", "1-100"))?;
    // One more row than asked says whether another page exists without an empty last page.
    let mut q = PostQuery::new(order, limit + 1);
    // One row per translation group (the trash one per version): `langs` names the rest.
    q.groups = true;
    q.kind = kind(input)?;
    q.status = input
        .str("status")
        .map(|s| PostStatus::parse(s).ok_or_else(|| invalid("status", "a post status")))
        .transpose()?;
    if let Some(l) = input.str("lang") {
        lang(l)?;
        q.lang = Some(l.to_owned());
    }
    q.tag = positive("tag", input.int("tag"))?.map(TagId);
    q.series = positive("series", input.int("series"))?.map(SeriesId);
    q.author = positive("author", input.int("author"))?.map(UserId);
    if let Some(t) = input.str("q") {
        let t = t.trim();
        if !(1..=MAX_POST_SEARCH).contains(&t.chars().count()) {
            return Err(invalid("q", "1-100 characters"));
        }
        q.text = Some(t.to_owned());
    }
    q.after = input
        .str("cursor")
        .map(|c| decode_cursor(order, c))
        .transpose()?;
    let counts = if q.after.is_none() {
        let c = ctx
            .store
            .count_posts_by_status(q.kind, q.lang.as_deref(), true)
            .await?;
        Out::Raw(object(&[
            ("draft", Out::Int(c.draft)),
            ("scheduled", Out::Int(c.scheduled)),
            ("published", Out::Int(c.published)),
            ("trashed", Out::Int(c.trashed)),
            ("cap", Out::Int(plumblog_store::COUNT_CAP)),
        ]))
    } else {
        Out::Null
    };
    let mut rows = ctx.store.list_posts(&q).await?;
    let more = rows.len() > limit as usize;
    rows.truncate(limit as usize);
    let next = match rows.last() {
        Some(last) if more => Out::Str(encode_cursor(order, order.cursor(last))),
        _ => Out::Null,
    };
    let mut groups: Vec<PostId> = rows.iter().map(|p| p.translation_group).collect();
    groups.sort_unstable();
    groups.dedup();
    let versions = ctx.store.list_group_langs(&groups).await?;
    let items: Vec<String> = rows
        .iter()
        .map(|p| {
            let mut fields = summary_fields(p);
            fields.push((
                "langs",
                Out::Raw(format!(
                    "[{}]",
                    versions
                        .iter()
                        .filter(|v| v.group == p.translation_group)
                        .map(|v| {
                            object(&[
                                ("id", Out::Int(v.id.0)),
                                ("lang", Out::Str(v.lang.clone())),
                                ("status", Out::Str(v.status.as_str().to_owned())),
                            ])
                        })
                        .collect::<Vec<_>>()
                        .join(",")
                )),
            ));
            object(&fields)
        })
        .collect();
    Ok(Reply::json(
        200,
        object(&[
            ("posts", Out::Raw(format!("[{}]", items.join(",")))),
            ("next_cursor", next),
            ("counts", counts),
        ]),
    ))
}

/// `GET /api/v1/posts/<id>`, any status. The read the editor opens a post with, so it never
/// answers an unknown `excerpt_auto`: an undecided row is decided here by the rule an update
/// uses and written back (self-heal, once per post: one render and one write).
pub async fn get(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let (mut post, names) = ctx
        .store
        .get_post_with_tag_names(PostId(input.id()))
        .await?;
    decide_on_read(ctx, &mut post).await;
    // Every version of the post's group, itself included, any status: the editor's language
    // switch and the list of what is missing. 1 query by `posts_group_lang`.
    let versions = ctx.store.list_translations(post.translation_group).await?;
    let unsized_media = missing_sizes(ctx, &post).await;
    let mut fields = post_fields(&post, &names, &[], &unsized_media);
    fields.push((
        "translations",
        Out::Raw(format!(
            "[{}]",
            versions
                .iter()
                .map(|v| {
                    object(&[
                        ("id", Out::Int(v.id.0)),
                        ("lang", Out::Str(v.lang.clone())),
                        ("title", Out::Str(v.title.clone())),
                        ("status", Out::Str(v.status.as_str().to_owned())),
                        ("slug", Out::Str(v.slug.clone())),
                    ])
                })
                .collect::<Vec<_>>()
                .join(",")
        )),
    ));
    Ok(Reply::json(200, object(&fields)))
}

/// Decides an undecided excerpt for the answer and stores it if the row is still the one read.
/// A failed or lost write is not the reader's problem: the answer holds the decision of the
/// version it carries, and the row stays undecided for the next read, update or `blog` run.
async fn decide_on_read(ctx: &Ctx, post: &mut Post) {
    if post.excerpt_auto.is_some() {
        return;
    }
    let auto = stored_is_auto(post, || render(&post.markdown).excerpt);
    post.excerpt_auto = Some(auto);
    match ctx
        .store
        .decide_excerpt_auto(post.id, post.version, auto)
        .await
    {
        Ok(true) => worker::console_log!(
            "[{}] post {}: undecided excerpt decided on read: {}",
            ctx.request_id.as_str(),
            post.id.0,
            if auto { "automatic" } else { "written" }
        ),
        Ok(false) => {}
        Err(e) => worker::console_error!(
            "[{}] post {}: could not store the excerpt decision: {e}",
            ctx.request_id.as_str(),
            post.id.0
        ),
    }
}

/// The fields a create and an update share, checked.
struct Common {
    title: Option<String>,
    excerpt: Option<String>,
    tags: Option<Vec<TagId>>,
    cover: Nullable,
    series: Nullable,
    series_position: Nullable,
    word_goal: Nullable,
}

fn common(input: &Input) -> Result<Common> {
    if let Some(l) = input.str("lang") {
        lang(l)?;
    }
    // The shape a stored slug can have; a new or changed one is checked in full by the
    // caller (`create`, `update`), so an unchanged old-rule slug can be sent back.
    if let Some(s) = input.str("slug")
        && !plumblog_model::slug::is_legacy_or_valid(s, plumblog_model::slug::MAX_POST)
    {
        slug(s)?;
    }
    if let Some(t) = input.str("title") {
        plain("title", t, MAX_TITLE, false)?;
    }
    if let Some(e) = input.str("excerpt") {
        plain("excerpt", e, MAX_EXCERPT, true)?;
    }
    let tags = input
        .ints("tags")
        .map(|ids| {
            ids.into_iter()
                .map(|i| positive("tags", Some(i)).map(|_| TagId(i)))
                .collect::<Result<Vec<_>>>()
        })
        .transpose()?;
    let id_or_null = |name: &str| -> Result<Nullable> {
        let v = input.int_or_null(name);
        if let Nullable::Value(n) = v {
            positive(name, Some(n))?;
        }
        Ok(v)
    };
    Ok(Common {
        title: input.str("title").map(str::to_owned),
        excerpt: input.str("excerpt").map(str::to_owned),
        tags,
        cover: id_or_null("cover_media_id")?,
        series: id_or_null("series_id")?,
        series_position: input.int_or_null("series_position"),
        word_goal: word_goal(input)?,
    })
}

fn render(markdown: &str) -> plumblog_markdown::Rendered {
    plumblog_markdown::render(markdown, plumblog_markdown::Options::default())
}

/// Saves and maps a refused save: `Conflict` names `slug` or `lang` (the pair another post
/// holds), and a bad reference (tag, series, cover, body media) stays `InvalidInput`, naming
/// `series_id`, `cover_media_id` or `tags` when one of those is gone (deleted elsewhere while
/// an editor held its id), so the admin can say which field to fix.
/// The post's webhook events go in the same batch: built first from `before` (the post as
/// read, `None` for a create) and the save.
async fn save(ctx: &Ctx, mut post: SavePost, before: Option<&Post>) -> Result<Saved> {
    drop_dead_links(ctx, &mut post).await?;
    let (lang_v, slug_v, id) = (post.lang.clone(), post.slug.clone(), post.id);
    let group_v = post.translation_group;
    let refs = (post.series_id, post.cover_media_id, post.tag_ids.clone());
    cover_is_picture(ctx, &post, before).await?;
    let deliveries = save_deliveries(ctx, &post, before).await?;
    match ctx.store.save_post_queued(post, &deliveries).await {
        Err(e) if e.code == ErrorCode::InvalidInput && e.field.is_none() => {
            Err(match missing_ref(ctx, refs).await {
                Some(field) => e.at(field),
                None => e,
            })
        }
        Err(e) if e.code == ErrorCode::Conflict => {
            // The unique pair that failed: `lang` + `slug` (another post has this address) or
            // the group's `lang` (it already has a version in this language). Either way the
            // client learns which post is in the way.
            // A failed read only loses the `post_id` hint: the 409 still stands, but the log
            // must say why the hint is missing.
            let other = match ctx.store.find_post(&lang_v, &slug_v).await {
                Ok(o) => o,
                Err(read) => {
                    conflict_read_failed(ctx, "find_post", &read);
                    None
                }
            };
            if let Some(o) = other.filter(|o| Some(o.id) != id) {
                return Err(e.at("slug").with_number("post_id", o.id.0));
            }
            let group = group_v.or_else(|| before.map(|b| b.translation_group));
            let taken = match group {
                Some(g) => match ctx.store.list_translations(g).await {
                    Ok(v) => v
                        .into_iter()
                        .find(|t| t.lang == lang_v && Some(t.id) != id)
                        .map(|t| t.id.0),
                    Err(read) => {
                        conflict_read_failed(ctx, "list_translations", &read);
                        None
                    }
                },
                None => None,
            };
            let e = e.at("lang");
            Err(match taken {
                Some(n) => e.with_number("post_id", n),
                None => e,
            })
        }
        r => r,
    }
}

/// A store read behind a 409's `post_id` hint failed; the 409 goes out without the hint.
fn conflict_read_failed(ctx: &Ctx, what: &str, e: &Error) {
    worker::console_error!(
        "[{}] post save 409: {what} for the post_id hint failed: {e}",
        ctx.request_id.as_str()
    );
}

/// A cover has a size and sizes, so only a picture may be one (a file or video row holds 1 x 1).
/// One read, only when the cover is new or changed; a gone item is left to the save, which names it.
async fn cover_is_picture(ctx: &Ctx, post: &SavePost, before: Option<&Post>) -> Result<()> {
    let Some(cover) = post.cover_media_id else {
        return Ok(());
    };
    if before.and_then(|b| b.cover_media_id) == Some(cover) {
        return Ok(());
    }
    match ctx.store.get_media(cover).await {
        Ok(m)
            if plumblog_model::media_types::kind_of(&m.mime)
                != plumblog_model::media_types::Kind::Picture =>
        {
            Err(
                Error::new(ErrorCode::InvalidInput, "cover_media_id: not a picture")
                    .at("cover_media_id"),
            )
        }
        Ok(_) => Ok(()),
        // Gone: the save names it. Any other failure (D1 down) is the caller's to see.
        Err(e) if e.code == ErrorCode::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// A link to a media item that no longer exists (deleted back when a link held nothing, or a
/// typo) stays in the body but is not recorded as media: the `post_media` foreign key would fail
/// the whole save, on every autosave, with no field to name. An embedded image keeps the strict
/// rule. One read, only when the body links media it does not embed.
async fn drop_dead_links(ctx: &Ctx, post: &mut SavePost) -> Result<()> {
    let linked: Vec<MediaId> = post_body::linked_only_ids(&post.html)
        .into_iter()
        .map(MediaId)
        .collect();
    if linked.is_empty() {
        return Ok(());
    }
    let alive: Vec<MediaId> = ctx
        .store
        .media_by_ids(&linked)
        .await?
        .into_iter()
        .map(|m| m.id)
        .collect();
    post.media_ids
        .retain(|m| !linked.contains(m) || alive.contains(m));
    Ok(())
}

/// What a webhook payload says about the post as `p` saves it (the URL is added later). A
/// create's id is not known yet: 0, which the store replaces in the same batch.
fn saved_info(p: &SavePost) -> PostInfo {
    PostInfo {
        post_id: p.id.unwrap_or(PostId(0)),
        slug: p.slug.clone(),
        lang: p.lang.clone(),
        title: p.title.clone(),
        url: String::new(),
        status: p.status,
        published_at: p.published_at,
        updated_at: p.now,
        previous_url: None,
    }
}

/// The deliveries a save queues. An update builds them only when it edits the stored
/// version: otherwise the store writes nothing (a replay, or `Conflict`).
async fn save_deliveries(
    ctx: &Ctx,
    p: &SavePost,
    before: Option<&Post>,
) -> Result<Vec<PostDelivery>> {
    if let Some(old) = before
        && p.expected_version != Some(old.version)
    {
        return Ok(Vec::new());
    }
    let body_changed = before.is_some_and(|old| old.markdown != p.markdown);
    webhooks::post_write_deliveries(
        &ctx.store,
        before.map(|old| PostInfo::from_post(old, String::new())),
        Some(saved_info(p)),
        body_changed,
        ctx.now,
    )
    .await
}

/// Tags read to find a deleted one after a refused save; past them the error names no field
/// (the plain message), so a post with many tags stays inside the subrequest cap.
const PROBE_TAGS: usize = 20;

/// Which of a refused save's references no longer exists. Only on that failure path, so a save
/// that goes through spends no read; reads stop at the first one found gone.
async fn missing_ref(
    ctx: &Ctx,
    (series, cover, tags): (Option<SeriesId>, Option<MediaId>, Vec<TagId>),
) -> Option<&'static str> {
    let gone = |r: Result<()>| matches!(r, Err(e) if e.code == ErrorCode::NotFound);
    if let Some(s) = series
        && gone(ctx.store.get_series(s).await.map(drop))
    {
        return Some("series_id");
    }
    if let Some(m) = cover
        && gone(ctx.store.get_media(m).await.map(drop))
    {
        return Some("cover_media_id");
    }
    for t in tags.into_iter().take(PROBE_TAGS) {
        if gone(ctx.store.get_tag(t).await.map(drop)) {
            return Some("tags");
        }
    }
    None
}

fn warning_codes(r: &plumblog_markdown::Rendered) -> Vec<&'static str> {
    r.warnings.iter().map(|w| w.code).collect()
}

async fn log(ctx: &Ctx, p: &Principal, action: &str, post: &Post) {
    ctx.syslog(
        p.event(ctx, EventKind::ContentChanged)
            .subject(&post.title)
            .field("action", action)
            .field("post", &post.id.0.to_string())
            .field("status", post.status.as_str()),
    )
    .await;
}

/// A new post's language ([`LangRule::for_create`]) once its address passes: not reserved,
/// and while off, when it goes live, not router-owned and not another group's live `/<slug>`.
async fn create_lang(
    ctx: &Ctx,
    input: &Input,
    status: PostStatus,
    kind: PostKind,
    group: Option<PostId>,
) -> Result<String> {
    let rule = lang_rule(ctx).await?;
    let lang = rule.for_create(input.str("lang"));
    let slug = input.str("slug").unwrap_or_default();
    not_reserved(ctx, &lang, slug).await?;
    if rule.off && goes_live(status) {
        not_router_owned(slug)?;
        let probe = SlugProbe {
            id: 0,
            group: group.map_or(0, |g| g.0),
            kind: kind.as_str(),
            slug,
        };
        refuse_slug_clash(ctx, probe).await?;
    }
    Ok(lang)
}

/// An updated post's language ([`LangRule::for_update`]), and while off the checks that it does
/// not go live at a router-owned slug or at another listed post's `/<slug>`. Reads the settings only when the update can
/// change either: a new language, going live, or a live post's slug or kind; a body edit reads
/// nothing more.
async fn update_lang(
    ctx: &Ctx,
    input: &Input,
    old: &Post,
    status: PostStatus,
    kind: PostKind,
    slug: &str,
) -> Result<String> {
    let lang_moves = input.str("lang").is_some_and(|l| l != old.lang);
    let moves = goes_live(status)
        && (!goes_live(old.status) || slug != old.slug || lang_moves || kind != old.kind);
    if !(lang_moves || moves) {
        return Ok(old.lang.clone());
    }
    let rule = lang_rule(ctx).await?;
    let lang = LangRule::for_update(input.str("lang"), &old.lang);
    if rule.off && moves {
        // Off serves a stored post of any language at `/<slug>` (a new one is in the main
        // language, where `not_reserved` already refuses these). Every live one, not only its
        // group's listed one: a sibling taken down later makes it the listed one.
        not_router_owned(slug)?;
        let probe = SlugProbe {
            id: old.id.0,
            group: old.translation_group.0,
            kind: kind.as_str(),
            slug,
        };
        refuse_slug_clash(ctx, probe).await?;
    }
    Ok(lang)
}

/// `POST /api/v1/posts`: 201 with the saved post and the renderer's warnings. With a
/// `client_id` this user already created a post with, the same 201 with that post as stored
/// now, whatever the body says, and nothing written or logged: the client retried a create
/// whose answer it lost, and may have edited the text since (its next PATCH sends that).
pub async fn create(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let user = p.require(Permission::WritePost)?;
    let status = status(input)?.unwrap_or(PostStatus::Draft);
    if status != PostStatus::Draft {
        p.require(Permission::PublishPost)?;
    }
    let client_id = input.str("client_id");
    if let Some(k) = client_id {
        if !valid_client_id(k) {
            return Err(invalid("client_id", "1-64 of A-Z, a-z, 0-9, - and _"));
        }
        if let Some(id) = ctx.store.find_client_post(user.id, k).await? {
            return replay(ctx, id, input.str("title")).await;
        }
    }
    let c = common(input)?;
    if let Some(s) = input.str("slug") {
        slug(s)?;
    }
    let at = published_at(
        status,
        input.int_or_null("published_at").or(None),
        ctx.now,
        true,
    )?;
    let post_kind = kind(input)?.unwrap_or(PostKind::Post);
    let translation_group = match positive("translation_of", input.int("translation_of"))? {
        Some(id) => Some(
            ctx.store
                .get_post(PostId(id))
                .await
                .map_err(|e| {
                    if e.code == ErrorCode::PostNotFound {
                        invalid("translation_of", "no such post")
                    } else {
                        e
                    }
                })?
                .translation_group,
        ),
        None => None,
    };
    let markdown = input.str("markdown").unwrap_or_default().to_owned();
    let r = render(&markdown);
    let text = post_body::plain_text(&r.html);
    let written = c.excerpt.filter(|e| !e.is_empty());
    let excerpt_auto = Some(written.is_none());
    let excerpt = written.unwrap_or_else(|| r.excerpt.clone());
    let post_slug = input.str("slug").unwrap_or_default();
    let post_lang = create_lang(ctx, input, status, post_kind, translation_group).await?;
    let saved = save(
        ctx,
        SavePost {
            id: None,
            expected_version: None,
            translation_group,
            kind: post_kind,
            lang: post_lang.clone(),
            slug: post_slug.to_owned(),
            status,
            published_at: at,
            author_id: user.id,
            title: c.title.unwrap_or_default(),
            markdown,
            toc_json: post_body::toc_json(&r.toc),
            excerpt,
            excerpt_auto,
            word_count: post_body::word_count(&text),
            reading_minutes: i64::from(r.reading_minutes),
            pinned: input.bool("pinned").unwrap_or(false),
            comments_enabled: input.bool("comments_enabled").unwrap_or(false),
            cover_media_id: c.cover.or(None).map(MediaId),
            series_id: c.series.or(None).map(SeriesId),
            series_position: c.series_position.or(None),
            word_goal: c.word_goal.or(None),
            tag_ids: c.tags.unwrap_or_default(),
            media_ids: post_body::media_ids(&r.html)
                .into_iter()
                .map(MediaId)
                .collect(),
            search_text: text,
            html: r.html.clone(),
            revision: Some(NewRevision {
                author_id: Some(user.id),
                created_at: ctx.now,
            }),
            client_id: client_id.map(str::to_owned),
            now: ctx.now,
        },
        None,
    )
    .await?;
    // Not inserted by this request: it lost a race to a create with the same client id, and
    // the store returned the winner.
    if !saved.wrote {
        return replay(ctx, saved.id, input.str("title")).await;
    }
    let (post, names) = ctx.store.get_post_with_tag_names(saved.id).await?;
    log(ctx, p, "post.create", &post).await;
    answer(ctx, p, 201, (&post, &names), &warning_codes(&r)).await
}

/// The answer to a repeated `client_id`: the post as the first create's 201 would show it
/// now, its warnings from its stored Markdown. `title`: the request's, to spot a client that
/// reused an id for another post (it gets the old post back, never a new one).
async fn replay(ctx: &Ctx, id: PostId, title: Option<&str>) -> Result<Reply> {
    let (post, names) = ctx.store.get_post_with_tag_names(id).await?;
    if title.is_some_and(|t| t != post.title) {
        worker::console_warn!(
            "[{}] POST post: client_id repeated with another title; answering post {} \
             (version {}) as stored. A client reusing an id for a new post gets this one back",
            ctx.request_id.as_str(),
            id.0,
            post.version
        );
    } else {
        worker::console_log!(
            "[{}] POST post: client_id repeated, answering post {} (version {})",
            ctx.request_id.as_str(),
            id.0,
            post.version
        );
    }
    let r = render(&post.markdown);
    Ok(answer_again(ctx, 201, (&post, &names), &warning_codes(&r)).await)
}

/// The derived body of an updated post.
struct Body {
    html: String,
    toc_json: String,
    word_count: i64,
    reading_minutes: i64,
    excerpt: String,
    excerpt_auto: Option<bool>,
    warnings: Vec<&'static str>,
}

/// Whether a stored excerpt is automatic. A row not yet decided (`None`, from before migration
/// 0017) is automatic iff it equals the automatic excerpt of its stored Markdown, the rule
/// `blog` backfills with; `auto_of_old` renders that Markdown only when it is asked for.
fn stored_is_auto(old: &Post, auto_of_old: impl FnOnce() -> String) -> bool {
    old.excerpt_auto
        .unwrap_or_else(|| old.excerpt == auto_of_old())
}

/// A new Markdown body is rendered; without one the stored rendering stays (it may not come
/// from this renderer, e.g. imported HTML). `excerpt`: `""` is the automatic excerpt, any other
/// text a written one; absent keeps what the post has, so a written excerpt survives a new body
/// (the admin's autosave sends only the body) and an automatic one follows it.
fn body_for_update(old: &Post, markdown: Option<&str>, excerpt: Option<&str>) -> Body {
    let Some(md) = markdown else {
        let (excerpt, excerpt_auto) = match excerpt {
            Some("") => (render(&old.markdown).excerpt, Some(true)),
            Some(e) => (e.to_owned(), Some(false)),
            // Neither the body nor the excerpt changes: an undecided row stays undecided
            // rather than spend a render on it (Workers Free allows 10 ms of CPU).
            None => (old.excerpt.clone(), old.excerpt_auto),
        };
        return Body {
            html: old.html.clone(),
            toc_json: old.toc_json.clone(),
            word_count: old.word_count,
            reading_minutes: old.reading_minutes,
            excerpt,
            excerpt_auto,
            warnings: Vec::new(),
        };
    };
    let r = render(md);
    let (excerpt, excerpt_auto) = match excerpt {
        Some("") => (r.excerpt.clone(), true),
        Some(e) => (e.to_owned(), false),
        None => {
            // An unchanged body needs no second render.
            let auto = stored_is_auto(old, || {
                if md == old.markdown {
                    r.excerpt.clone()
                } else {
                    render(&old.markdown).excerpt
                }
            });
            if auto {
                (r.excerpt.clone(), true)
            } else {
                (old.excerpt.clone(), false)
            }
        }
    };
    Body {
        toc_json: post_body::toc_json(&r.toc),
        word_count: post_body::word_count(&post_body::plain_text(&r.html)),
        reading_minutes: i64::from(r.reading_minutes),
        excerpt,
        excerpt_auto: Some(excerpt_auto),
        warnings: warning_codes(&r),
        html: r.html,
    }
}

/// [`not_reserved`] for an update that changes the address; an old post stays editable.
async fn not_reserved_if_moved(ctx: &Ctx, input: &Input, old: &Post) -> Result<()> {
    if !(input.has("lang") || input.has("slug")) {
        return Ok(());
    }
    let lang = input.str("lang").unwrap_or(&old.lang);
    let slug = input.str("slug").unwrap_or(&old.slug);
    not_reserved(ctx, lang, slug).await
}

/// The `published_at` an update saves. Publishing a scheduled post without a date means now,
/// not its scheduled time.
fn update_published_at(
    input: &Input,
    old: &Post,
    status: PostStatus,
    status_sent: bool,
    now: i64,
) -> Result<Option<i64>> {
    let publish_now = status == PostStatus::Published
        && old.status == PostStatus::Scheduled
        && !input.has("published_at");
    let at = input
        .int_or_null("published_at")
        .or(old.published_at.filter(|_| !publish_now));
    let checked = status_sent || input.has("published_at");
    published_at(status, at, now, checked)
}

/// `PATCH /api/v1/posts/<id>`: changes only the fields given. `expected_version` must be
/// the stored one, else 409 `store.conflict` with the current `version`, so a client never
/// overwrites changes it did not see. Another author's post needs `post.edit_any`; making
/// or keeping a post live needs `post.publish`.
pub async fn update(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let user = p.require(Permission::WritePost)?;
    let c = common(input)?;
    let id = PostId(input.id());
    let expected = input.int("expected_version").unwrap_or(0);
    let old = ctx.store.get_post(id).await?;
    if old.author_id != user.id {
        p.require(Permission::EditAnyPost)?;
    }
    if let Some(s) = input.str("slug").filter(|s| *s != old.slug) {
        slug(s)?;
    }
    let new_status = status(input)?;
    let status = new_status.unwrap_or(old.status);
    if status != PostStatus::Draft
        || matches!(old.status, PostStatus::Published | PostStatus::Scheduled)
    {
        p.require(Permission::PublishPost)?;
    }
    let at = update_published_at(input, &old, status, new_status.is_some(), ctx.now)?;
    not_reserved_if_moved(ctx, input, &old).await?;
    let post_kind = kind(input)?.unwrap_or(old.kind);
    let post_slug = input.str("slug").unwrap_or(&old.slug).to_owned();
    let post_lang = update_lang(ctx, input, &old, status, post_kind, &post_slug).await?;
    let new_markdown = input.str("markdown");
    let Body {
        html,
        toc_json,
        word_count,
        reading_minutes,
        excerpt,
        excerpt_auto,
        warnings,
    } = body_for_update(&old, new_markdown, c.excerpt.as_deref());
    let title = c.title.unwrap_or_else(|| old.title.clone());
    let markdown = new_markdown.map_or_else(|| old.markdown.clone(), str::to_owned);
    let revised = title != old.title || markdown != old.markdown;
    let text = post_body::plain_text(&html);
    let save_post = SavePost {
        id: Some(id),
        expected_version: Some(expected),
        translation_group: None,
        kind: post_kind,
        lang: post_lang,
        slug: post_slug,
        status,
        published_at: at,
        author_id: old.author_id,
        title,
        markdown,
        media_ids: post_body::media_ids(&html)
            .into_iter()
            .map(MediaId)
            .collect(),
        search_text: text,
        html,
        toc_json,
        excerpt,
        excerpt_auto,
        word_count,
        reading_minutes,
        pinned: input.bool("pinned").unwrap_or(old.pinned),
        comments_enabled: input
            .bool("comments_enabled")
            .unwrap_or(old.comments_enabled),
        cover_media_id: c.cover.or(old.cover_media_id.map(|m| m.0)).map(MediaId),
        series_id: c.series.or(old.series_id.map(|s| s.0)).map(SeriesId),
        series_position: c.series_position.or(old.series_position),
        word_goal: c.word_goal.or(old.word_goal),
        tag_ids: c.tags.unwrap_or_else(|| old.tag_ids.clone()),
        revision: revised.then_some(NewRevision {
            author_id: Some(user.id),
            created_at: ctx.now,
        }),
        client_id: None,
        now: ctx.now,
    };
    if goal_only(&save_post, &old) {
        return set_goal(ctx, p, (id, expected), save_post.word_goal, &warnings).await;
    }
    match save(ctx, save_post, Some(&old)).await {
        // Stale but equal: this same update landed before and its answer was lost (or another
        // save of the same content won meanwhile); the store wrote nothing, so nothing to log.
        Ok(s) if !s.wrote => {
            worker::console_log!(
                "[{}] PATCH post {}: version {expected} is stale, but the stored post already \
                 holds this update",
                ctx.request_id.as_str(),
                id.0
            );
            let (post, names) = ctx.store.get_post_with_tag_names(id).await?;
            return Ok(answer_again(ctx, 200, (&post, &names), &warnings).await);
        }
        Ok(_) => {}
        Err(e) if e.code == ErrorCode::Conflict => return conflict(ctx, id, expected, e).await,
        Err(e) => return Err(e),
    }
    let (post, names) = ctx.store.get_post_with_tag_names(id).await?;
    log_update(ctx, p, old.status, &post).await;
    answer(ctx, p, 200, (&post, &names), &warnings).await
}

/// The editor's autosave of a draft arrives every few seconds; a log row each (5 D1 rows) would
/// drown the log and spend the Free plan's writes. So a browser session saving its own post,
/// draft to draft, is not logged. Everything else is: going live, edits to a live post,
/// unpublishing, and any save through an API token or MCP or by another user, so an agent
/// changing someone's draft leaves a trace (issue #251).
async fn log_update(ctx: &Ctx, p: &Principal, was: PostStatus, post: &Post) {
    let own_session_draft = matches!(p, Principal::Session { user, .. } if user.id == post.author_id)
        && was == PostStatus::Draft
        && post.status == PostStatus::Draft;
    if !own_session_draft {
        log(ctx, p, "post.update", post).await;
    }
}

/// True when an update changes only the word goal.
fn goal_only(save_post: &SavePost, old: &Post) -> bool {
    save_post.word_goal != old.word_goal
        && SavePost {
            word_goal: old.word_goal,
            ..save_post.clone()
        }
        .matches(old)
}

/// Sets only the goal: one row by id, so the post keeps its `updated_at` (readers see no edit)
/// and the listing, search index and media rows are not rewritten.
async fn set_goal(
    ctx: &Ctx,
    p: &Principal,
    (id, expected): (PostId, i64),
    goal: Option<i64>,
    warnings: &[&str],
) -> Result<Reply> {
    match ctx.store.set_word_goal(id, expected, goal).await {
        Ok(()) => {}
        Err(e) if e.code == ErrorCode::Conflict => return conflict(ctx, id, expected, e).await,
        Err(e) => return Err(e),
    }
    let (post, names) = ctx.store.get_post_with_tag_names(id).await?;
    // A goal change keeps the status: the post was what it is now.
    log_update(ctx, p, post.status, &post).await;
    answer(ctx, p, 200, (&post, &names), warnings).await
}

/// A refused update: a stale version (another save won, maybe at the same moment) is a 409
/// with the version to merge against; otherwise the slug or lang is taken (`e`).
async fn conflict(ctx: &Ctx, id: PostId, expected: i64, e: Error) -> Result<Reply> {
    let current = ctx.store.get_post(id).await?;
    if current.version == expected {
        return Err(e);
    }
    worker::console_warn!(
        "[{}] PATCH post {}: version {expected} is stale, stored {}",
        ctx.request_id.as_str(),
        id.0,
        current.version
    );
    Ok(Reply::json(
        409,
        object(&[
            ("error", Out::Str(ErrorCode::Conflict.as_str().to_owned())),
            ("field", Out::Str("expected_version".to_owned())),
            ("version", Out::Int(current.version)),
        ]),
    ))
}

/// The post a trash, restore or delete acts on; another author's needs `post.delete_any`.
async fn owned_or_any(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Post> {
    let user = p.require(Permission::WritePost)?;
    let post = ctx.store.get_post(PostId(input.id())).await?;
    if post.author_id != user.id {
        p.require(Permission::DeleteAnyPost)?;
    }
    Ok(post)
}

/// While off, restoring a post to a live status (published or scheduled) is a save like going
/// live: the same router-owned (400) and clash (409) refusals, the post staying in the trash.
async fn check_restore(ctx: &Ctx, post: &Post) -> Result<()> {
    let after = post.trashed_from.unwrap_or(PostStatus::Draft);
    if !goes_live(after) || !lang_rule(ctx).await?.off {
        return Ok(());
    }
    not_router_owned(&post.slug)?;
    let probe = SlugProbe {
        id: post.id.0,
        group: post.translation_group.0,
        kind: post.kind.as_str(),
        slug: &post.slug,
    };
    refuse_slug_clash(ctx, probe).await
}

/// Reads and tries of a trash or restore racing other writes to the same post.
const MOVE_TRIES: u32 = 3;

/// `POST /api/v1/posts/<id>/trash` and `.../restore`: the post afterwards.
pub async fn trash(ctx: &Ctx, p: &Principal, input: &Input, to_trash: bool) -> Result<Reply> {
    let mut post = owned_or_any(ctx, p, input).await?;
    // The move is made from the version read, with the event built from it; a post changed
    // in between is read again (it may have been published or unpublished meanwhile).
    for attempt in 1..=MOVE_TRIES {
        // Each read is checked: a post read again may have been trashed from another status.
        if !to_trash {
            check_restore(ctx, &post).await?;
        }
        let after = if to_trash {
            PostStatus::Trashed
        } else {
            post.trashed_from.unwrap_or(PostStatus::Draft)
        };
        let before = PostInfo::from_post(&post, String::new());
        let deliveries = webhooks::post_write_deliveries(
            &ctx.store,
            Some(before.clone()),
            Some(PostInfo {
                status: after,
                updated_at: ctx.now,
                ..before
            }),
            false,
            ctx.now,
        )
        .await?;
        // Back to a live status, the write checks the address again (issue #304).
        let probe = (!to_trash && goes_live(after)).then(|| SlugProbe {
            id: post.id.0,
            group: post.translation_group.0,
            kind: post.kind.as_str(),
            slug: &post.slug,
        });
        let moved = if to_trash {
            ctx.store
                .trash_post_queued(post.id, ctx.now, Some(post.version), &deliveries)
                .await
        } else {
            ctx.store
                .restore_post_queued(post.id, ctx.now, Some(post.version), &deliveries, probe)
                .await
        };
        match moved {
            Ok(()) => break,
            Err(e) if e.code == ErrorCode::Conflict && attempt < MOVE_TRIES => {
                // Checked again: the post may have been given to another author meanwhile.
                post = owned_or_any(ctx, p, input).await?;
            }
            Err(e) => return Err(e),
        }
    }
    let (post, names) = ctx.store.get_post_with_tag_names(post.id).await?;
    let action = if to_trash {
        "post.trash"
    } else {
        "post.restore"
    };
    log(ctx, p, action, &post).await;
    Ok(answer_again(ctx, 200, (&post, &names), &[]).await)
}

/// `DELETE /api/v1/posts/<id>`: permanent, only from the trash.
pub async fn delete(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    let post = owned_or_any(ctx, p, input).await?;
    if post.status != PostStatus::Trashed {
        return Err(invalid("status", "only a trashed post can be deleted"));
    }
    ctx.store.delete_post(post.id).await?;
    log(ctx, p, "post.delete", &post).await;
    Ok(Reply::empty())
}

#[cfg(test)]
mod tests {
    use super::{
        LangRule, body_for_update, decode_cursor, encode_cursor, goes_live, lang, not_router_owned,
        post_json_with, published_at, render, slug, unsized_shown,
    };
    use plumblog_model::ErrorCode;
    use plumblog_model::PostId;
    use plumblog_store::memory::MemoryStore;
    use plumblog_store::{MediaStore, NewMedia, Post, PostKind};
    use plumblog_store::{PostCursor, PostOrder, PostStatus};

    #[test]
    fn cursors_round_trip_and_refuse_others() {
        for (o, key) in [
            (PostOrder::UpdatedDesc, Some(5)),
            (PostOrder::PublishedDesc, Some(-1)),
            (PostOrder::SeriesAsc, None),
        ] {
            let c = PostCursor { key, id: PostId(9) };
            assert_eq!(decode_cursor(o, &encode_cursor(o, c)).unwrap(), c);
        }
        let upd = encode_cursor(
            PostOrder::UpdatedDesc,
            PostCursor {
                key: Some(1),
                id: PostId(2),
            },
        );
        let e = decode_cursor(PostOrder::PublishedDesc, &upd).unwrap_err();
        assert_eq!(e.field.as_deref(), Some("cursor"));
        for bad in ["", "!!", "dXBkYXRlZA", "dXBkYXRlZC4tLjE"] {
            assert!(decode_cursor(PostOrder::UpdatedDesc, bad).is_err(), "{bad}");
        }
    }

    fn rule(off: bool) -> LangRule {
        LangRule {
            off,
            main: "en".to_owned(),
        }
    }

    /// Any language is allowed while off, as under `by_lang`: without `lang` a new post takes
    /// the main one, an update keeps the stored one.
    #[test]
    fn lang_is_free_while_off() {
        for off in [true, false] {
            let r = rule(off);
            assert_eq!(r.for_create(None), "en");
            assert_eq!(r.for_create(Some("vi")), "vi");
            assert_eq!(LangRule::for_update(None, "vi"), "vi");
            assert_eq!(LangRule::for_update(Some("fr"), "vi"), "fr");
        }
    }

    /// While off a live post of any language is at `/<slug>`: every router-owned word is
    /// refused, not only `search`.
    #[test]
    fn router_owned_slugs_are_refused() {
        for s in ["tag", "series", "page", "search", "admin", "api"] {
            let e = not_router_owned(s).unwrap_err();
            assert_eq!(
                (e.code, e.field.as_deref()),
                (ErrorCode::InvalidInput, Some("slug"))
            );
        }
        assert!(not_router_owned("tags").is_ok());
    }

    #[test]
    fn scheduled_and_published_go_live() {
        assert!(goes_live(PostStatus::Published) && goes_live(PostStatus::Scheduled));
        assert!(!goes_live(PostStatus::Draft) && !goes_live(PostStatus::Trashed));
    }

    #[test]
    fn field_rules() {
        assert!(slug("2026-11-hello").is_ok());
        assert!(slug("Hello").is_err());
        for ok in [
            "\u{65e5}\u{672c}\u{8a9e}",
            "\u{43f}\u{440}\u{438}\u{432}\u{435}\u{442}-\u{43c}\u{438}\u{440}",
            "\u{928}\u{92e}\u{938}\u{94d}\u{924}\u{947}",
            &"\u{8a9e}".repeat(100),
        ] {
            assert!(slug(ok).is_ok(), "{ok:?}");
        }
        for bad in ["a--b", "e\u{301}", "\u{1f389}", &"a".repeat(101)] {
            assert!(slug(bad).is_err(), "{bad:?}");
        }
        for ok in ["en", "vi", "pt-br", "zh-hant"] {
            assert!(lang(ok).is_ok(), "{ok}");
        }
        for bad in ["", "e", "EN", "en-", "en_us", "english"] {
            assert!(lang(bad).is_err(), "{bad}");
        }
        assert_eq!(
            published_at(PostStatus::Published, None, 7, true).unwrap(),
            Some(7)
        );
        // Published in the future is refused with its own code, not silently scheduled.
        let early = published_at(PostStatus::Published, Some(9), 7, true).unwrap_err();
        assert_eq!(early.code, ErrorCode::PostPublishedInFuture);
        assert_eq!(early.field.as_deref(), Some("published_at"));
        assert_eq!(
            published_at(PostStatus::Published, Some(7), 7, true).unwrap(),
            Some(7)
        );
        assert!(published_at(PostStatus::Scheduled, Some(5), 7, true).is_err());
        assert_eq!(
            published_at(PostStatus::Scheduled, Some(5), 7, false).unwrap(),
            Some(5)
        );
        assert!(published_at(PostStatus::Draft, Some(5), 7, true).is_err());
        assert_eq!(
            published_at(PostStatus::Draft, Some(5), 7, false).unwrap(),
            None
        );
    }

    fn post_with(status: PostStatus, html: &str, cover: Option<i64>) -> Post {
        Post {
            id: PostId(1),
            kind: PostKind::Post,
            translation_group: PostId(1),
            lang: "en".to_owned(),
            slug: "p".to_owned(),
            status,
            trashed_from: None,
            published_at: None,
            author_id: plumblog_model::UserId(1),
            title: "P".to_owned(),
            markdown: String::new(),
            html: html.to_owned(),
            toc_json: "[]".to_owned(),
            excerpt: String::new(),
            excerpt_auto: Some(true),
            word_count: 0,
            reading_minutes: 0,
            pinned: false,
            comments_enabled: true,
            cover_media_id: cover.map(plumblog_model::MediaId),
            series_id: None,
            series_position: None,
            word_goal: None,
            created_at: 1,
            updated_at: 1,
            version: 1,
            tag_ids: Vec::new(),
        }
    }

    /// A stored post whose excerpt is `excerpt` and whose flag is `auto`.
    fn with_excerpt(markdown: &str, excerpt: &str, auto: Option<bool>) -> Post {
        let mut p = post_with(PostStatus::Draft, "<p>old</p>", None);
        p.markdown = markdown.to_owned();
        p.excerpt = excerpt.to_owned();
        p.excerpt_auto = auto;
        p
    }

    fn excerpt_after(
        old: &Post,
        md: Option<&str>,
        excerpt: Option<&str>,
    ) -> (String, Option<bool>) {
        let b = body_for_update(old, md, excerpt);
        (b.excerpt, b.excerpt_auto)
    }

    #[test]
    fn update_keeps_a_written_excerpt_and_lets_an_automatic_one_follow() {
        let auto_old = render("Old body.").excerpt;
        let written = with_excerpt("Old body.", "Mine.", Some(false));
        let auto = with_excerpt("Old body.", &auto_old, Some(true));
        let new = Some("New body.");
        let w = |s: &str| (s.to_owned(), Some(false));
        let a = |s: &str| (s.to_owned(), Some(true));

        // Markdown only (the admin's autosave): written survives, automatic follows.
        assert_eq!(excerpt_after(&written, new, None), w("Mine."));
        assert_eq!(excerpt_after(&auto, new, None), a("New body."));
        // "" is automatic, from the new body or else the stored one.
        assert_eq!(excerpt_after(&written, new, Some("")), a("New body."));
        assert_eq!(excerpt_after(&written, None, Some("")), a("Old body."));
        // Text is written, whatever the post had.
        assert_eq!(excerpt_after(&auto, new, Some("X.")), w("X."));
        assert_eq!(excerpt_after(&auto, None, Some("X.")), w("X."));
        // Neither given: nothing about the excerpt changes.
        assert_eq!(excerpt_after(&written, None, None), w("Mine."));
        assert_eq!(excerpt_after(&auto, None, None), a(&auto_old));
    }

    #[test]
    fn an_undecided_row_is_decided_against_its_stored_markdown() {
        let auto_old = render("Old body.").excerpt;
        let was_auto = with_excerpt("Old body.", &auto_old, None);
        let was_written = with_excerpt("Old body.", "Mine.", None);
        // A new body: decided and written back (self-heal).
        assert_eq!(
            excerpt_after(&was_auto, Some("New body."), None),
            ("New body.".to_owned(), Some(true))
        );
        assert_eq!(
            excerpt_after(&was_written, Some("New body."), None),
            ("Mine.".to_owned(), Some(false))
        );
        // The same body again: decided from the one render.
        assert_eq!(
            excerpt_after(&was_written, Some("Old body."), None),
            ("Mine.".to_owned(), Some(false))
        );
        assert_eq!(
            excerpt_after(&was_auto, Some("Old body."), None),
            (auto_old.clone(), Some(true))
        );
        // Nothing about the excerpt changes: stays undecided, no render spent.
        assert_eq!(
            excerpt_after(&was_written, None, None),
            ("Mine.".to_owned(), None)
        );
        // An explicit excerpt decides it without looking at the old one.
        assert_eq!(
            excerpt_after(&was_written, None, Some("")),
            (auto_old, Some(true))
        );
    }

    #[test]
    fn json_reads_an_undecided_excerpt_as_written() {
        for (stored, shown) in [(Some(true), true), (Some(false), false), (None, false)] {
            let p = with_excerpt("x", "x", stored);
            let fields = super::summary_fields(&plumblog_store::PostSummary::from(&p));
            let got = fields
                .iter()
                .find(|(k, _)| *k == "excerpt_auto")
                .map(|(_, v)| v);
            assert!(
                matches!(got, Some(super::Out::Bool(b)) if *b == shown),
                "{stored:?}"
            );
        }
    }

    fn png(id: i64, alt: &str) -> String {
        format!(r#"<img src="/media/{id}/x.png" alt="{alt}">"#)
    }

    fn new_media(key: &str) -> NewMedia {
        NewMedia {
            r2_key: key.to_owned(),
            mime: "image/png".to_owned(),
            bytes: 1,
            width: 1000,
            height: 700,
            alt: String::new(),
            variants_json: "[]".to_owned(),
            uploaded_by: None,
            created_at: 1,
            sha256: None,
            stripped: false,
        }
    }

    fn run<F: std::future::Future>(f: F) -> F::Output {
        use std::task::{Context, Poll, Waker};
        match std::pin::pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(v) => v,
            Poll::Pending => panic!("memory store future was pending"),
        }
    }

    /// The one rule behind a fresh save, its replays, the stale-but-equal answer and GET: a
    /// live post's body and cover media without sizes; drafts and trash are never checked.
    #[test]
    fn a_live_posts_unsized_media_are_found_for_every_answer() {
        let db = MemoryStore::default();
        let a = run(db.create_media(new_media("a.png"))).unwrap().0;
        let b = run(db.create_media(new_media("b.png"))).unwrap().0;
        let html = format!("{}{}", png(a, ""), png(a, "again"));
        for (status, want) in [
            (PostStatus::Published, vec![a, b]),
            (PostStatus::Scheduled, vec![a, b]),
            (PostStatus::Draft, vec![]),
            (PostStatus::Trashed, vec![]),
        ] {
            let post = post_with(status, &html, Some(b));
            assert_eq!(run(unsized_shown(&db, &post)).unwrap(), want, "{status:?}");
        }
        let none = post_with(PostStatus::Published, "<p>text</p>", None);
        assert!(run(unsized_shown(&db, &none)).unwrap().is_empty());
    }

    /// An answer that names the notice is the same JSON on every path; none means `[]`.
    #[test]
    fn notices_are_in_the_json_when_there_are_any() {
        let post = post_with(PostStatus::Published, "", None);
        assert!(post_json_with(&post, &[], &[], &[]).contains(r#""notices":[]"#));
        assert!(
            post_json_with(&post, &[], &[], &[3, 5])
                .contains(r#""notices":[{"code":"media.missing_sizes","ids":[3,5]}]"#)
        );
    }
}
