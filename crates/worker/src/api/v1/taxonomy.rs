//! `/api/v1/tags` and `/api/v1/series`. Lists are keyset-paged like the post list: tags by
//! display name (stored `sort_key`, then id), series by slug; items are addressed by id.

use plumblog_auth::base64url;
use plumblog_model::{Error, ErrorCode, Permission, Result, SeriesId, TagId};
use plumblog_store::{NewSeries, Series, Tag, TagCursor, TaxonomyStore};
use plumblog_syslog::EventKind;

use super::{Input, Principal, invalid};
use crate::api::body::{Out, object};
use crate::api::{Ctx, Reply, fields};

const MAX_NAME: usize = 100;
const MAX_DESCRIPTION: usize = 2000;

/// Not blank, no control characters (newlines only where `multiline`).
fn text(field: &str, v: &str, max: usize, multiline: bool) -> Result<()> {
    if !multiline && v.trim().is_empty() {
        return Err(invalid(field, "empty"));
    }
    if v.chars().count() > max {
        return Err(invalid(field, "too long"));
    }
    let bad = |c: char| c.is_control() && !(multiline && (c == '\n' || c == '\t'));
    if v.chars().any(bad) {
        return Err(invalid(field, "control character"));
    }
    Ok(())
}

fn slug(v: &str) -> Result<()> {
    fields::slug(v).map_err(|e| e.at("slug"))
}

/// A slug another row holds is `Conflict` on `slug`.
fn slug_conflict(e: Error) -> Error {
    if e.code == ErrorCode::Conflict {
        e.at("slug")
    } else {
        e
    }
}

async fn log(ctx: &Ctx, p: &Principal, action: &str, subject: &str, id: i64) {
    ctx.syslog(
        p.event(ctx, EventKind::ContentChanged)
            .subject(subject)
            .field("action", action)
            .field("id", &id.to_string()),
    )
    .await;
}

/// `section` / `section_order`: a section is a tag flagged as one; the order is its place.
fn section_out(order: Option<i64>) -> [(&'static str, Out); 2] {
    [
        ("section", Out::Bool(order.is_some())),
        ("section_order", order.map_or(Out::Null, Out::Int)),
    ]
}

fn tag_json(t: &Tag) -> String {
    let [flag, order] = section_out(t.section_order);
    object(&[
        ("id", Out::Int(t.id.0)),
        ("slug", Out::Str(t.slug.clone())),
        ("name", Out::Str(t.name.clone())),
        flag,
        order,
    ])
}

fn series_json(s: &Series) -> String {
    object(&[
        ("id", Out::Int(s.id.0)),
        ("slug", Out::Str(s.slug.clone())),
        ("title", Out::Str(s.title.clone())),
        ("description", Out::Str(s.description.clone())),
    ])
}

/// A cursor this listing did not hand out (or one from before tags paged by name).
fn bad_cursor() -> Error {
    invalid(
        "cursor",
        "not a cursor of this listing; start again from the first page (no cursor)",
    )
}

/// `limit`, and `cursor` as its decoded text. Shared with the redirect list.
pub(super) fn page_args(input: &Input) -> Result<(u32, Option<String>)> {
    let limit = input.limit()?;
    let after = input
        .str("cursor")
        .map(|c| {
            let raw = base64url::decode(c).ok_or_else(bad_cursor)?;
            String::from_utf8(raw).map_err(|_| bad_cursor())
        })
        .transpose()?;
    Ok((limit, after))
}

/// A series cursor: the base64url of the last slug returned.
fn slug_cursor(c: String) -> Result<String> {
    // Only a slug a row can hold is a cursor, one stored under the old rule included.
    if !plumblog_model::slug::is_legacy_or_valid(&c, plumblog_model::slug::MAX_TAXON) {
        return Err(bad_cursor());
    }
    Ok(c)
}

/// A tag cursor is `<id>:<sort_key>` of the last row returned, base64url. A slug never holds
/// `:`, so a cursor from when tags paged by slug never parses as one.
fn tag_cursor(c: &str) -> Result<TagCursor> {
    let (id, key) = c.split_once(':').ok_or_else(bad_cursor)?;
    let canonical =
        !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) && !id.starts_with('0');
    let id = id
        .parse::<i64>()
        .ok()
        .filter(|_| canonical)
        .ok_or_else(bad_cursor)?;
    // Keys are printable ASCII (plumblog_model::sort_key); anything else was not handed out.
    if !key.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return Err(bad_cursor());
    }
    Ok(TagCursor {
        sort_key: key.to_owned(),
        id: TagId(id),
    })
}

fn encode_tag_cursor(c: &TagCursor) -> String {
    format!("{}:{}", c.id.0, c.sort_key)
}

/// `next`: the cursor text of the next page, before base64url.
fn list_json(key: &str, items: &[String], next: Option<&str>) -> String {
    let next = next.map_or(Out::Null, |s| Out::Str(base64url::encode(s.as_bytes())));
    object(&[
        (key, Out::Raw(format!("[{}]", items.join(",")))),
        ("next_cursor", next),
    ])
}

async fn tag(ctx: &Ctx, id: i64) -> Result<Tag> {
    ctx.store.get_tag(TagId(id)).await
}

async fn series(ctx: &Ctx, id: i64) -> Result<Series> {
    ctx.store.get_series(SeriesId(id)).await
}

/// `sort` of a list: by name (the default; cursors as before) or by `posts` (offset cursor).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Name,
    Posts,
}

fn sort_arg(input: &Input) -> Result<Sort> {
    match input.str("sort") {
        None | Some("name") => Ok(Sort::Name),
        Some("posts") => Ok(Sort::Posts),
        Some(_) => Err(invalid("sort", "name or posts")),
    }
}

/// The cursor of a `sort=posts` page: `o:<n>`, the rows already returned, base64url like every
/// cursor. Counters move between pages, so an offset is all a page can promise.
fn offset_cursor(c: Option<&str>) -> Result<u32> {
    let Some(c) = c else { return Ok(0) };
    let n = c.strip_prefix("o:").ok_or_else(bad_cursor)?;
    let canonical =
        !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && (n == "0" || !n.starts_with('0'));
    n.parse::<u32>()
        .ok()
        .filter(|_| canonical)
        .ok_or_else(bad_cursor)
}

fn next_offset(offset: u32, rows: usize, more: bool) -> Option<String> {
    let taken = u32::try_from(rows).unwrap_or(u32::MAX);
    more.then(|| format!("o:{}", offset.saturating_add(taken)))
}

/// A list row: the item's fields plus `posts`, the published listed posts using it summed over
/// languages (what readers see; drafts, scheduled and trashed posts are not counted).
fn with_posts(item: &str, posts: i64) -> String {
    let body = item.strip_suffix('}').unwrap_or(item);
    format!("{body},\"posts\":{posts}}}")
}

/// `GET /api/v1/tags?sort=name|posts`: each row carries `posts`. One query per page.
pub async fn tag_list(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let (limit, after) = page_args(input)?;
    let (rows, next) = match sort_arg(input)? {
        Sort::Name => {
            let after = after.as_deref().map(tag_cursor).transpose()?;
            let (rows, next) = ctx.store.tags_page_counted(after.as_ref(), limit).await?;
            (rows, next.as_ref().map(encode_tag_cursor))
        }
        Sort::Posts => {
            let offset = offset_cursor(after.as_deref())?;
            let (rows, more) = ctx.store.tags_by_posts(offset, limit).await?;
            let next = next_offset(offset, rows.len(), more);
            (rows, next)
        }
    };
    let items: Vec<String> = rows
        .iter()
        .map(|(t, n)| with_posts(&tag_json(t), *n))
        .collect();
    Ok(Reply::json(200, list_json("tags", &items, next.as_deref())))
}

/// `GET /api/v1/tags/top`: the admin sidebar's most used tags; bounded reads, see
/// `TaxonomyStore::top_tags`.
pub async fn tag_top(ctx: &Ctx) -> Result<Reply> {
    let (used, more) = ctx.store.top_tags().await?;
    let items: Vec<String> = used
        .iter()
        .map(|u| {
            let [flag, order] = section_out(u.tag.section_order);
            object(&[
                ("id", Out::Int(u.tag.id.0)),
                ("slug", Out::Str(u.tag.slug.clone())),
                ("name", Out::Str(u.tag.name.clone())),
                flag,
                order,
                ("posts", Out::Int(u.posts)),
                ("capped", Out::Bool(u.capped)),
            ])
        })
        .collect();
    Ok(Reply::json(
        200,
        object(&[
            ("tags", Out::Raw(format!("[{}]", items.join(",")))),
            ("more", Out::Bool(more)),
        ]),
    ))
}

pub async fn tag_get(ctx: &Ctx, input: &Input) -> Result<Reply> {
    Ok(Reply::json(200, tag_json(&tag(ctx, input.id()).await?)))
}

/// `POST /api/v1/tags`: 201; a slug in use is 409 on `slug` (two creates of the same slug at
/// once may both see it free and both get the one tag, which is the same outcome).
pub async fn tag_create(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::WritePost)?;
    let s = input.str("slug").unwrap_or_default();
    let name = input.str("name").unwrap_or_default();
    slug(s)?;
    text("name", name, MAX_NAME, false)?;
    if ctx.store.find_tag(s).await?.is_some() {
        return Err(Error::new(ErrorCode::Conflict, format!("tag {s:?} exists")).at("slug"));
    }
    let id = ctx.store.ensure_tag(s, name).await?;
    let t = tag(ctx, id.0).await?;
    log(ctx, p, "tag.create", &t.name, id.0).await;
    Ok(Reply::json(201, tag_json(&t)))
}

pub async fn tag_update(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::WritePost)?;
    let mut t = tag(ctx, input.id()).await?;
    if let Some(s) = input.str("slug") {
        // An unchanged slug is not re-checked: one stored under the old rule stays.
        if s != t.slug {
            slug(s)?;
        }
        t.slug = s.to_owned();
    }
    if let Some(n) = input.str("name") {
        text("name", n, MAX_NAME, false)?;
        t.name = n.to_owned();
    }
    // A body with only `section` writes no rename (which would move the version again).
    if input.str("slug").is_some() || input.str("name").is_some() {
        ctx.store
            .update_tag(&t, ctx.now)
            .await
            .map_err(slug_conflict)?;
    }
    // After the rename: a refused flag (`section.limit_reached`) leaves the rename done.
    if let Some(on) = input.bool("section") {
        ctx.store.set_tag_section(t.id, on).await?;
    }
    log(ctx, p, "tag.update", &t.name, t.id.0).await;
    Ok(Reply::json(200, tag_json(&tag(ctx, t.id.0).await?)))
}

fn sections_json(all: &[Tag]) -> String {
    let items: Vec<String> = all.iter().map(tag_json).collect();
    object(&[("sections", Out::Raw(format!("[{}]", items.join(","))))])
}

/// `GET /api/v1/tags/sections`: the sections in order, 1 query.
pub async fn section_list(ctx: &Ctx) -> Result<Reply> {
    Ok(Reply::json(
        200,
        sections_json(&ctx.store.list_sections().await?),
    ))
}

/// `PUT /api/v1/tags/sections` `{"ids": [...]}`: exactly these tags are the sections, in this
/// order. An unknown id is 400 on `ids`, a repeat too, over the cap 409 `section.limit_reached`.
pub async fn section_set(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::WritePost)?;
    let ids: Vec<TagId> = input
        .ints("ids")
        .unwrap_or_default()
        .into_iter()
        .map(TagId)
        .collect();
    ctx.store.set_sections(&ids).await.map_err(|e| {
        if e.code == ErrorCode::NotFound {
            invalid("ids", "unknown tag id")
        } else {
            e
        }
    })?;
    log(
        ctx,
        p,
        "tag.sections",
        "sections",
        i64::try_from(ids.len()).unwrap_or(0),
    )
    .await;
    Ok(Reply::json(
        200,
        sections_json(&ctx.store.list_sections().await?),
    ))
}

fn usage_json(posts: i64) -> String {
    object(&[("posts", Out::Int(posts))])
}

/// `into` of a merge; the store refuses itself or an unknown id on `into`.
fn into(input: &Input) -> i64 {
    input.int("into").unwrap_or_default()
}

/// `GET /api/v1/tags/{id}/usage`: exact, unlike `tags/top`.
pub async fn tag_usage(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let n = ctx.store.tag_usage(TagId(input.id())).await?;
    Ok(Reply::json(200, usage_json(n)))
}

/// `POST /api/v1/tags/{id}/merge`: answers the tag merged into.
pub async fn tag_merge(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::WritePost)?;
    let src = tag(ctx, input.id()).await?;
    let to = into(input);
    ctx.store.merge_tags(src.id, TagId(to), ctx.now).await?;
    let t = tag(ctx, to).await?;
    log_merge(ctx, p, "tag.merge", &src.name, src.id.0, to).await;
    Ok(Reply::json(200, tag_json(&t)))
}

async fn log_merge(ctx: &Ctx, p: &Principal, action: &str, subject: &str, id: i64, into: i64) {
    ctx.syslog(
        p.event(ctx, EventKind::ContentChanged)
            .subject(subject)
            .field("action", action)
            .field("id", &id.to_string())
            .field("into", &into.to_string()),
    )
    .await;
}

/// Removes the tag from every post (their versions go up).
pub async fn tag_delete(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::WritePost)?;
    let t = tag(ctx, input.id()).await?;
    ctx.store.delete_tag(TagId(t.id.0)).await?;
    log(ctx, p, "tag.delete", &t.name, t.id.0).await;
    Ok(Reply::empty())
}

/// `GET /api/v1/series?sort=name|posts`: each row carries `posts`; the default order is by
/// slug, as before. One query per page.
pub async fn series_list(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let (limit, after) = page_args(input)?;
    let (rows, next) = match sort_arg(input)? {
        Sort::Name => {
            let after = after.map(slug_cursor).transpose()?;
            let (rows, more) = ctx
                .store
                .series_page_counted(after.as_deref(), limit)
                .await?;
            let last = rows.last().filter(|_| more).map(|(s, _)| s.slug.clone());
            (rows, last)
        }
        Sort::Posts => {
            let offset = offset_cursor(after.as_deref())?;
            let (rows, more) = ctx.store.series_by_posts(offset, limit).await?;
            let next = next_offset(offset, rows.len(), more);
            (rows, next)
        }
    };
    let items: Vec<String> = rows
        .iter()
        .map(|(s, n)| with_posts(&series_json(s), *n))
        .collect();
    Ok(Reply::json(
        200,
        list_json("series", &items, next.as_deref()),
    ))
}

pub async fn series_get(ctx: &Ctx, input: &Input) -> Result<Reply> {
    Ok(Reply::json(
        200,
        series_json(&series(ctx, input.id()).await?),
    ))
}

pub async fn series_create(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::WritePost)?;
    let s = input.str("slug").unwrap_or_default();
    let title = input.str("title").unwrap_or_default();
    let description = input.str("description").unwrap_or_default();
    slug(s)?;
    text("title", title, MAX_NAME, false)?;
    text("description", description, MAX_DESCRIPTION, true)?;
    let id = ctx
        .store
        .create_series(NewSeries {
            slug: s.to_owned(),
            title: title.to_owned(),
            description: description.to_owned(),
        })
        .await
        .map_err(slug_conflict)?;
    let made = series(ctx, id.0).await?;
    log(ctx, p, "series.create", &made.title, id.0).await;
    Ok(Reply::json(201, series_json(&made)))
}

pub async fn series_update(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::WritePost)?;
    let mut s = series(ctx, input.id()).await?;
    if let Some(v) = input.str("slug") {
        // As in `tag_update`: an unchanged slug is not re-checked.
        if v != s.slug {
            slug(v)?;
        }
        s.slug = v.to_owned();
    }
    if let Some(v) = input.str("title") {
        text("title", v, MAX_NAME, false)?;
        s.title = v.to_owned();
    }
    if let Some(v) = input.str("description") {
        text("description", v, MAX_DESCRIPTION, true)?;
        s.description = v.to_owned();
    }
    ctx.store
        .update_series(&s, ctx.now)
        .await
        .map_err(slug_conflict)?;
    log(ctx, p, "series.update", &s.title, s.id.0).await;
    Ok(Reply::json(200, series_json(&s)))
}

/// `GET /api/v1/series/{id}/usage`.
pub async fn series_usage(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let n = ctx.store.series_usage(SeriesId(input.id())).await?;
    Ok(Reply::json(200, usage_json(n)))
}

/// `POST /api/v1/series/{id}/merge`: answers the series merged into.
pub async fn series_merge(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::WritePost)?;
    let src = series(ctx, input.id()).await?;
    let to = into(input);
    ctx.store
        .merge_series(src.id, SeriesId(to), ctx.now)
        .await?;
    let made = series(ctx, to).await?;
    log_merge(ctx, p, "series.merge", &src.title, src.id.0, to).await;
    Ok(Reply::json(200, series_json(&made)))
}

/// Its posts leave the series (their versions go up).
pub async fn series_delete(ctx: &Ctx, p: &Principal, input: &Input) -> Result<Reply> {
    p.require(Permission::WritePost)?;
    let s = series(ctx, input.id()).await?;
    ctx.store.delete_series(SeriesId(s.id.0)).await?;
    log(ctx, p, "series.delete", &s.title, s.id.0).await;
    Ok(Reply::empty())
}
