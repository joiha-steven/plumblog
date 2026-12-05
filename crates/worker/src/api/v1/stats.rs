//! `GET /api/v1/stats` and `/stats/posts/{id}`: key for key as `shape::STATS_REPORT` and
//! `STATS_POST_REPORT`. What is read and how: `crate::stats::read`.

use plumblog_model::{Error, ErrorCode, PostId, Result};

use super::Input;
use crate::api::body::{Out, object};
use crate::api::{Ctx, Reply};
use crate::stats::merge::{Bucket, Range, Totals};
use crate::stats::read::{Head, PostReport, Report};
use crate::stats::rows::OTHER;
use crate::stats::sql::{DIMS, Day, FEED, SEARCH, SEARCH_ZERO};

/// The range the query asks for.
fn range(ctx: &Ctx, input: &Input) -> Result<Range> {
    Range::parse(input.str("from"), input.str("to"), Day::from_ms(ctx.now)).map_err(
        |(field, why)| Error::new(ErrorCode::InvalidInput, format!("{field}: {why}")).at(field),
    )
}

pub async fn get(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let range = range(ctx, input)?;
    let before = calls();
    let r = crate::stats::read::site(ctx, range).await?;
    log_calls(ctx, "site", before);
    Ok(Reply::json(200, report(&r)))
}

pub async fn post(ctx: &Ctx, input: &Input) -> Result<Reply> {
    let range = range(ctx, input)?;
    let before = calls();
    let r = crate::stats::read::post(ctx, PostId(input.id()), range).await?;
    log_calls(ctx, "post", before);
    Ok(Reply::json(200, post_report(&r)))
}

/// Subrequests made so far (test builds; 0 in a release build).
fn calls() -> u32 {
    #[cfg(feature = "contract-tests")]
    return crate::subrequests::total();
    #[cfg(not(feature = "contract-tests"))]
    0
}

/// Test builds log this request's subrequests, so a worker-test holds a cold call to the budget.
fn log_calls(ctx: &Ctx, what: &str, before: u32) {
    let budget = if what == "site" {
        crate::stats::read::SITE_BUDGET
    } else {
        crate::stats::read::POST_BUDGET
    };
    #[cfg(feature = "contract-tests")]
    worker::console_log!(
        "[{}] stats.read.subrequests {what} counted={} budgeted={budget}",
        ctx.request_id.as_str(),
        calls().wrapping_sub(before)
    );
    #[cfg(not(feature = "contract-tests"))]
    let _ = (ctx, before, budget);
}

fn list(items: impl IntoIterator<Item = String>) -> Out {
    Out::Raw(format!(
        "[{}]",
        items.into_iter().collect::<Vec<_>>().join(",")
    ))
}

fn totals(t: &Totals) -> Out {
    Out::Raw(object(&[
        ("visitors", Out::Int(t.visitors)),
        ("views", Out::Int(t.views)),
        ("depth_views", Out::Int(t.depth_views)),
        ("reached_25", Out::Int(t.reached[0])),
        ("reached_50", Out::Int(t.reached[1])),
        ("reached_75", Out::Int(t.reached[2])),
        ("reached_100", Out::Int(t.reached[3])),
        ("engaged_ms_median", t.median.map_or(Out::Null, Out::Int)),
    ]))
}

fn buckets(kind: &str, all: &[(String, Vec<Bucket>)]) -> Out {
    let rows = all
        .iter()
        .find(|(k, _)| k == kind)
        .map_or(&[][..], |(_, b)| b);
    list(rows.iter().map(|b| {
        if kind == FEED.kind {
            object(&[
                ("key", Out::Str(b.key.clone())),
                ("fetches", Out::Int(b.views)),
                ("subscribers", Out::Int(b.visitors.unwrap_or(0))),
            ])
        } else {
            debug_assert!(b.visitors.is_some() || b.key == OTHER);
            object(&[
                ("key", Out::Str(b.key.clone())),
                ("views", Out::Int(b.views)),
                ("visitors", b.visitors.map_or(Out::Null, Out::Int)),
            ])
        }
    }))
}

/// The members both answers share before their own: plugin, range, totals.
fn head_start(h: &Head) -> Vec<(&'static str, Out)> {
    vec![
        ("plugin_on", Out::Bool(h.plugin_on)),
        ("connected", Out::Bool(h.connected)),
        ("from", Out::Str(h.range.from.to_string())),
        ("to", Out::Str(h.range.to.to_string())),
        ("prev_from", Out::Str(h.prev.from.to_string())),
        ("prev_to", Out::Str(h.prev.to.to_string())),
    ]
}

fn days(h: &Head) -> Out {
    list(h.days.iter().map(|d| {
        object(&[
            ("day", Out::Str(d.day.clone())),
            ("visitors", Out::Int(d.visitors)),
            ("views", Out::Int(d.views)),
            ("final", Out::Bool(d.done)),
        ])
    }))
}

fn head_end(h: &Head) -> Vec<(&'static str, Out)> {
    vec![
        ("approximate", Out::Bool(h.approximate)),
        ("estimate", Out::Bool(h.estimate)),
        (
            "pending_days",
            list(h.pending.iter().map(|d| crate::api::body::quote(d))),
        ),
        (
            "unrecorded_days",
            list(h.unrecorded.iter().map(|d| crate::api::body::quote(d))),
        ),
        (
            "prev_pending_days",
            list(h.prev_pending.iter().map(|d| crate::api::body::quote(d))),
        ),
        (
            "prev_unrecorded_days",
            list(h.prev_unrecorded.iter().map(|d| crate::api::body::quote(d))),
        ),
        (
            "error",
            h.error.map_or(Out::Null, |e| Out::Str(e.to_owned())),
        ),
    ]
}

fn report(r: &Report) -> String {
    let h = &r.head;
    let mut m = head_start(h);
    m.push(("totals", totals(&h.totals)));
    m.push(("prev_totals", totals(&h.prev_totals)));
    m.push(("days", days(h)));
    m.push((
        "posts",
        list(r.posts.iter().map(|(id, title, s)| {
            object(&[
                ("id", Out::Int(*id)),
                ("title", title.clone().map_or(Out::Null, Out::Str)),
                ("views", Out::Int(s.views)),
                ("visitors", Out::Int(s.visitors)),
                ("depth_views", Out::Int(s.depth_views)),
                ("reached_100", Out::Int(s.reached_100)),
            ])
        })),
    ));
    let kinds = DIMS
        .iter()
        .map(|d| d.kind)
        .chain([SEARCH.kind, SEARCH_ZERO.kind, FEED.kind]);
    let b: Vec<(&str, Out)> = kinds.map(|k| (k, buckets(k, &r.breakdowns))).collect();
    m.push(("breakdowns", Out::Raw(object(&b))));
    m.push((
        "live",
        r.live.map_or(Out::Null, |n| {
            Out::Raw(object(&[("visitors_5m", Out::Int(n))]))
        }),
    ));
    m.extend(head_end(h));
    object(&m)
}

fn post_report(r: &PostReport) -> String {
    let h = &r.head;
    let mut m = head_start(h);
    m.push((
        "post",
        Out::Raw(object(&[
            ("id", Out::Int(r.id)),
            ("title", Out::Str(r.title.clone())),
        ])),
    ));
    m.push(("totals", totals(&h.totals)));
    m.push(("prev_totals", totals(&h.prev_totals)));
    m.push(("days", days(h)));
    let b: Vec<(&str, Out)> = ["channel", "ref", "country", "device"]
        .into_iter()
        .map(|k| (k, buckets(k, &r.breakdowns)))
        .collect();
    m.push(("breakdowns", Out::Raw(object(&b))));
    m.push((
        "detail_since",
        r.detail_since.clone().map_or(Out::Null, Out::Str),
    ));
    m.extend(head_end(h));
    object(&m)
}
