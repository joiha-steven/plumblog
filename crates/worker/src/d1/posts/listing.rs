//! The admin listing's SQL: filters, cursor and order, as fixed fragments plus parameters.

use plumblog_model::Result;
use plumblog_store::{PostCursor, PostOrder, PostQuery, search};
use worker::wasm_bindgen::JsValue;

use super::super::{bound, flag, int, invalid, probe_limit, text};

/// The listing's search filter: a set of FTS hits, so posts are reached by primary key or an
/// index (the plan test below pins it: a search never scans `posts`).
const LIST_TEXT: &str = "posts_fts MATCH ?";
/// `FROM` of a listing: with search text it starts from the FTS hits (CROSS JOIN fixes the loop
/// order), so a status or kind filter cannot make SQLite walk `posts_admin` over every post of
/// that status, which D1 (no ANALYZE) would choose: 132,715 steps per keystroke on 15,000 posts.
const LIST_FROM_TEXT: &str = "posts_fts CROSS JOIN posts p ON p.id = posts_fts.rowid";

/// A listing parameter before it becomes a JS value (which only exists in the Worker), so the
/// SQL a query makes can be checked natively.
pub(in crate::d1) enum Bind {
    Text(String),
    Int(i64),
    Flag(bool),
    Bound(i64),
    Probe(u32),
}

/// `listing_shape` for D1: the same SQL with its parameters as JS values.
pub(super) fn listing_sql(q: &PostQuery) -> Result<(&'static str, String, Vec<JsValue>)> {
    let (from, tail, binds) = listing_shape(q)?;
    let params = binds
        .into_iter()
        .map(|b| match b {
            Bind::Text(s) => Ok(text(&s)),
            Bind::Int(n) => int(n),
            Bind::Flag(f) => Ok(flag(f)),
            Bind::Bound(n) => Ok(bound(n)),
            Bind::Probe(n) => Ok(probe_limit(n)),
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((from, tail, params))
}

/// The filters of a listing on the rows aliased `a` (`p`: the rows listed; `x`: the group's
/// other versions, see [`PostQuery::groups`]), as SQL fragments and their parameters. Search
/// text is not here: the listed rows start from the FTS hits, a sibling probes them by id.
fn filters(q: &PostQuery, a: &str) -> (Vec<String>, Vec<Bind>) {
    let mut wh: Vec<String> = Vec::new();
    let mut params: Vec<Bind> = Vec::new();
    if let Some(k) = q.kind {
        wh.push(format!("{a}.kind = ?"));
        params.push(Bind::Text(k.as_str().into()));
    }
    if let Some(s) = q.status {
        wh.push(format!("{a}.status = ?"));
        params.push(Bind::Text(s.as_str().into()));
    }
    if let Some(l) = &q.lang {
        wh.push(format!("{a}.lang = ?"));
        params.push(Bind::Text(l.clone()));
    }
    if let Some(au) = q.author {
        wh.push(format!("{a}.author_id = ?"));
        params.push(Bind::Int(au.0));
    }
    if let Some(t) = q.tag {
        wh.push(format!(
            "EXISTS (SELECT 1 FROM post_tags pt WHERE pt.post_id = {a}.id AND pt.tag_id = ?)"
        ));
        params.push(Bind::Int(t.0));
    }
    if let Some(x) = q.series {
        wh.push(format!("{a}.series_id = ?"));
        params.push(Bind::Int(x.0));
    }
    if let Some(b) = q.pinned {
        wh.push(format!("{a}.pinned = ?"));
        params.push(Bind::Flag(b));
    }
    (wh, params)
}

/// `WHERE`, `ORDER BY` and parameters of a listing. Only fixed fragments go into the SQL;
/// every value is a parameter.
pub(in crate::d1) fn listing_shape(q: &PostQuery) -> Result<(&'static str, String, Vec<Bind>)> {
    let (own, mut params) = filters(q, "p");
    let mut wh: Vec<String> = own;
    let fts = match &q.text {
        // User text never reaches MATCH raw: to_fts_query keeps only quoted word prefixes.
        // list_posts answers text without a word itself, so None here is a caller's bug.
        Some(t) => Some(
            search::to_fts_query(t)
                .ok_or_else(|| invalid("search text without a word reached the listing SQL"))?,
        ),
        None => None,
    };
    if let Some(f) = &fts {
        wh.push(LIST_TEXT.to_owned());
        params.push(Bind::Text(f.clone()));
    }
    if q.groups {
        // A trashed row stands for itself; a live one only when no live version with a smaller
        // id passes the same filters (`posts_group_lang`: one entry per language).
        let (mut x_wh, x_params) = filters(q, "x");
        x_wh.push("x.translation_group = p.translation_group".to_owned());
        x_wh.push("x.id < p.id".to_owned());
        if q.status.is_none() {
            x_wh.push("x.status <> 'trashed'".to_owned());
        }
        let mut probe_params = x_params;
        if let Some(f) = &fts {
            x_wh.push("x.id IN (SELECT rowid FROM posts_fts WHERE posts_fts MATCH ?)".to_owned());
            probe_params.push(Bind::Text(f.clone()));
        }
        wh.push(format!(
            "(p.status = 'trashed' OR NOT EXISTS (SELECT 1 FROM posts x INDEXED BY \
             posts_group_lang WHERE {}))",
            x_wh.join(" AND ")
        ));
        params.extend(probe_params);
    }
    let order = match q.order {
        PostOrder::PublishedDesc => {
            wh.push("p.published_at IS NOT NULL".to_owned());
            "p.published_at DESC, p.id DESC"
        }
        PostOrder::UpdatedDesc => "p.updated_at DESC, p.id DESC",
        // NULL positions last, like the memory store.
        PostOrder::SeriesAsc => "p.series_position IS NULL, p.series_position, p.id",
    };
    if let Some(PostCursor { key, id }) = q.after {
        match (q.order, key) {
            (PostOrder::PublishedDesc, Some(k)) => {
                wh.push("(p.published_at, p.id) < (?, ?)".to_owned());
                params.extend([Bind::Bound(k), Bind::Bound(id.0)]);
            }
            (PostOrder::UpdatedDesc, Some(k)) => {
                wh.push("(p.updated_at, p.id) < (?, ?)".to_owned());
                params.extend([Bind::Bound(k), Bind::Bound(id.0)]);
            }
            (PostOrder::SeriesAsc, Some(k)) => {
                wh.push(
                    "(p.series_position IS NULL OR p.series_position > ? \
                     OR (p.series_position = ? AND p.id > ?))"
                        .to_owned(),
                );
                params.extend([Bind::Bound(k), Bind::Bound(k), Bind::Bound(id.0)]);
            }
            (PostOrder::SeriesAsc, None) => {
                wh.push("(p.series_position IS NULL AND p.id > ?)".to_owned());
                params.push(Bind::Bound(id.0));
            }
            (order, None) => {
                return Err(invalid(format!(
                    "cursor after post {} has no sort value for {order:?}",
                    id.0
                )));
            }
        }
    }
    if q.status.is_none() && q.text.is_none() && matches!(q.order, PostOrder::UpdatedDesc) {
        let (tail, binds) = super::super::list_arms::per_status(&wh, &params, q.limit);
        return Ok(("posts p", tail, binds));
    }
    let where_sql = if wh.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", wh.join(" AND "))
    };
    params.push(Bind::Probe(q.limit));
    let from = if q.text.is_some() {
        LIST_FROM_TEXT
    } else {
        "posts p"
    };
    Ok((
        from,
        format!("{where_sql} ORDER BY {order} LIMIT ?"),
        params,
    ))
}
