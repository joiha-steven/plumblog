//! `GET /api/v1/stats` and `/stats/posts/{id}` (docs/ARCHITECTURE.md, Analytics): finished days
//! come from `stats_daily` (a day the nightly run has not rolled up yet is `pending`); only
//! today (an estimate) is computed live from the Analytics Engine with the rollup's own code and
//! kept in the Cache API for 5 minutes, one entry the site and per-post reads share; the readers of the last 5 minutes for 60 seconds. The plugin
//! off or no secrets: no Analytics Engine call at all, the stored days still answer. A failing
//! live part sets `error` and leaves the stored part whole.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;

use plumblog_model::{PostId, Result};
use plumblog_store::PostStore;
use worker::{Cache, Response, console_error, console_warn};

use super::client::{Client, count, text as col};
use super::merge::{self, Bucket, PostSum, Range, Row, TOP, Totals};
use super::rows::{DailyRow, OTHER};
use super::sql::{self, DIMS, Day, FEED, SEARCH, SEARCH_ZERO};
use super::{StatsError, day_rows};
use crate::api::Ctx;
use crate::d1::{D1Store, int, text as bind};
use crate::pages;

/// The most subrequests a cold site read makes: D1 stored rows 1, today's rows (Cache API
/// get and put 2, 15 queries, 3 D1 lookups), the live count (get, put, 1 query), top posts 1,
/// breakdowns 1, titles 1 = 27.
pub const SITE_BUDGET: u32 = 27;
/// The most a cold per-post read makes: the post 1, stored rows 1, today's rows 20, sources
/// (get, put, settings, redirects, 4 queries) 8 = 30.
pub const POST_BUDGET: u32 = 30;
/// How long a live day, and a post's sources, stay in the Cache API.
const DAY_TTL: u32 = 300;
/// How long the last-5-minutes count stays.
const LIVE_TTL: u32 = 60;
/// The dataset keeps 90 days: per-post sources reach no further back.
const DETAIL_DAYS: i64 = 90;
/// Posts read from `stats_daily` before today's are merged in and the top [`TOP`] kept.
const POST_CANDIDATES: i64 = 40;
/// Dimensions a post's sources cover.
const POST_DIMS: [&str; 4] = ["channel", "ref", "country", "device"];

/// What both answers say first.
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a member of the JSON answer"
)]
pub struct Head {
    pub plugin_on: bool,
    pub connected: bool,
    pub range: Range,
    pub prev: Range,
    pub totals: Totals,
    pub prev_totals: Totals,
    pub days: Vec<Line>,
    pub approximate: bool,
    pub estimate: bool,
    pub pending: Vec<String>,
    /// Past days with no row that the rollup no longer looks back to: never recorded.
    pub unrecorded: Vec<String>,
    /// `stats.token_rejected`, `stats.sql_failed` or `stats.store_failed`: the live part failed.
    pub error: Option<&'static str>,
}

/// One day of the range. `done`: over and its visitors exact.
pub struct Line {
    pub day: String,
    pub visitors: i64,
    pub views: i64,
    pub done: bool,
}

pub struct Report {
    pub head: Head,
    /// Post id, title and figures, most viewed first.
    pub posts: Vec<(i64, Option<String>, PostSum)>,
    pub breakdowns: Vec<(String, Vec<Bucket>)>,
    /// Readers in the last 5 minutes.
    pub live: Option<i64>,
}

pub struct PostReport {
    pub head: Head,
    pub id: i64,
    pub title: String,
    pub breakdowns: Vec<(String, Vec<Bucket>)>,
    pub detail_since: Option<String>,
}

type Packed = (String, String, i64, i64, i64, [i64; 4], Option<i64>);
/// A post's sources as cached: per dimension, `(key, views, visitors)`.
type Sources = Vec<(String, Vec<(String, i64, i64)>)>;

fn pack(rows: &[DailyRow]) -> String {
    let v: Vec<Packed> = rows
        .iter()
        .map(|r| {
            (
                r.kind.to_owned(),
                r.key.clone(),
                r.visitors,
                r.views,
                r.depth_views,
                r.reached,
                r.engaged_ms_median,
            )
        })
        .collect();
    serde_json::to_string(&v).unwrap_or_default()
}

fn unpack(text: &str) -> std::result::Result<Vec<Row>, StatsError> {
    let v: Vec<Packed> = serde_json::from_str(text)
        .map_err(|e| StatsError::Store(crate::d1::storage("stats.cache", &e.to_string())))?;
    Ok(v.into_iter()
        .map(
            |(kind, key, visitors, views, depth_views, reached, median)| Row {
                kind,
                key,
                visitors,
                views,
                depth_views,
                reached,
                median,
            },
        )
        .collect())
}

/// The answer cached under `key`, else what `make` gives, stored for `ttl` seconds. A failing
/// cache only costs the saving. Each Cache API call is a subrequest.
async fn cached<E>(
    key: &str,
    ttl: u32,
    make: impl Future<Output = std::result::Result<String, E>>,
) -> std::result::Result<String, E> {
    crate::subrequests::count();
    match Cache::default().get(key, false).await {
        Ok(Some(mut hit)) => match hit.text().await {
            Ok(t) => return Ok(t),
            Err(e) => console_warn!("stats.cache_failed: unreadable copy: {e}"),
        },
        Ok(None) => {}
        Err(e) => console_warn!("stats.cache_failed: lookup: {e}"),
    }
    let body = make.await?;
    let stored = Response::ok(body.clone()).and_then(|mut r| {
        r.headers_mut()
            .set("cache-control", &format!("max-age={ttl}"))?;
        Ok(r)
    });
    match stored {
        Ok(r) => {
            crate::subrequests::count();
            if let Err(e) = Cache::default().put(key, r).await {
                console_warn!("stats.cache_failed: store: {e}");
            }
        }
        Err(e) => console_warn!("stats.cache_failed: response: {e}"),
    }
    Ok(body)
}

/// A cache key no request can reach: the site's host and dataset, then what is cached.
fn cache_key(ctx: &Ctx, client: &Client, what: &str) -> String {
    let host = ctx
        .request_origin
        .split_once("://")
        .map_or(ctx.request_origin.as_str(), |(_, h)| h);
    format!(
        "https://pb-stats.invalid/{host}/{}/{what}",
        client.dataset.name()
    )
}

/// Today's estimate rows from the Analytics Engine (cached, shared by every read).
async fn live_day(
    ctx: &Ctx,
    client: &Client,
    day: Day,
) -> std::result::Result<Vec<Row>, StatsError> {
    let key = cache_key(ctx, client, &format!("est/{day}"));
    let text = cached(&key, DAY_TTL, async {
        let rows = day_rows(client, &ctx.store, day, false).await?;
        Ok::<_, StatsError>(pack(&rows))
    })
    .await?;
    unpack(&text)
}

/// Readers in the last 5 minutes, and whether Analytics Engine sampled the answer.
async fn live_visitors(ctx: &Ctx, client: &Client) -> std::result::Result<(i64, bool), StatsError> {
    let key = cache_key(ctx, client, &format!("live5/{}", Day::from_ms(ctx.now)));
    let text = cached(&key, LIVE_TTL, async {
        let rows = client.query(&sql::live(&client.dataset)).await?;
        let r = rows.first();
        Ok::<_, StatsError>(format!(
            "[{},{}]",
            r.map_or(0, |r| count(r, "visitors")),
            r.is_some_and(|r| count(r, "sample") > 1)
        ))
    })
    .await?;
    serde_json::from_str(&text)
        .map_err(|e| StatsError::Store(crate::d1::storage("stats.cache", &e.to_string())))
}

/// What a stored or live read found for the range and the period before it.
struct Gathered {
    plugin_on: bool,
    connected: bool,
    client: Option<Client>,
    /// The `site` rows of both periods, from D1, and those of the post asked for.
    site: Vec<(Day, Row)>,
    post: Vec<(Day, Row)>,
    /// A `sampled` row in the range itself.
    sampled: bool,
    /// Days with a `site` row: over, rolled up.
    rolled: BTreeSet<Day>,
    /// Today's estimate rows.
    live: BTreeMap<Day, Vec<Row>>,
    error: Option<&'static str>,
}

fn days_json(days: impl Iterator<Item = Day>) -> String {
    let v: Vec<String> = days.map(|d| d.to_string()).collect();
    serde_json::to_string(&v).unwrap_or_default()
}

/// What D1 holds for the days: whether the plugin is on, the `site` and `sampled` rows, and
/// the rows of post `post_key` (none for ""). One query, one seek per day and kind, so a read's
/// subrequests stay within the Free plan's 50.
struct Stored {
    plugin_on: bool,
    site: Vec<(Day, Row)>,
    post: Vec<(Day, Row)>,
}

async fn stored(store: &D1Store, days: &str, post_key: &str) -> Result<Stored> {
    const COLUMNS: &str = "s.day, s.kind, s.visitors, s.views, s.depth_views, s.reached_25, \
         s.reached_50, s.reached_75, s.reached_100, s.engaged_ms_median";
    let q = store.stmt(
        "stats.read_stored",
        &format!(
            "SELECT '', 'plugin', COALESCE((SELECT enabled FROM plugins WHERE id = ?2), 0), \
             0, 0, 0, 0, 0, 0, NULL \
             UNION ALL SELECT {COLUMNS} FROM json_each(?1) j \
             JOIN stats_daily s ON s.day = j.value AND s.kind IN ('site', 'sampled') AND s.key = '' \
             UNION ALL SELECT {COLUMNS} FROM json_each(?1) j \
             JOIN stats_daily s ON s.day = j.value AND s.kind = 'post' AND s.key = ?3"
        ),
        &[
            bind(days),
            bind(plumblog_model::STATS_PLUGIN),
            bind(post_key),
        ],
    )?;
    let mut out = Stored {
        plugin_on: false,
        site: vec![],
        post: vec![],
    };
    for mut r in store.rows(q).await? {
        let day = r.text()?;
        let kind = r.text()?;
        let row = Row {
            key: if kind == "post" {
                post_key.to_owned()
            } else {
                String::new()
            },
            kind,
            visitors: r.int()?,
            views: r.int()?,
            depth_views: r.int()?,
            reached: [r.int()?, r.int()?, r.int()?, r.int()?],
            median: r.opt_int()?,
        };
        match (row.kind.as_str(), Day::parse(&day)) {
            ("plugin", _) => out.plugin_on = row.visitors != 0,
            ("post", Some(d)) => out.post.push((d, row)),
            (_, Some(d)) => out.site.push((d, row)),
            _ => {}
        }
    }
    Ok(out)
}

async fn gather(ctx: &Ctx, range: Range, prev: Range, post_key: &str) -> Result<Gathered> {
    let today = Day::from_ms(ctx.now);
    let days = days_json(prev.days().chain(range.days()));
    let Stored {
        plugin_on,
        site,
        post,
    } = stored(&ctx.store, &days, post_key).await?;
    let client = Client::from_env(&ctx.env);
    let connected = client.is_ok();
    let client = client.ok().filter(|_| plugin_on);
    let rolled: BTreeSet<Day> = site
        .iter()
        .filter(|(_, r)| r.kind == "site")
        .map(|(d, _)| *d)
        .collect();
    let sampled = site
        .iter()
        .any(|(d, r)| r.kind == "sampled" && range.contains(*d));
    let mut live = BTreeMap::new();
    let mut error = None;
    if let Some(client) = &client {
        for day in [today].into_iter().filter(|d| range.contains(*d)) {
            match live_day(ctx, client, day).await {
                Ok(rows) => {
                    live.insert(day, rows);
                }
                Err(e) => {
                    // A refused token or a failing API fails every call alike.
                    console_error!(
                        "[{}] stats.read day={day} failed: {e}",
                        ctx.request_id.as_str()
                    );
                    error = Some(e.code());
                    break;
                }
            }
        }
    }
    Ok(Gathered {
        plugin_on,
        connected,
        client,
        site,
        post,
        sampled,
        rolled,
        live,
        error,
    })
}

/// The figures every answer starts with, from `daily`: one row per day of both periods (the
/// site's, or one post's).
fn head(
    g: &Gathered,
    today: Day,
    range: Range,
    prev: Range,
    daily: &[(Day, Row)],
    live_daily: &BTreeMap<Day, Row>,
) -> Head {
    let of = |r: Range| -> Vec<&Row> {
        daily
            .iter()
            .filter(|(d, row)| r.contains(*d) && row.kind != "sampled")
            .map(|(_, row)| row)
            .chain(
                live_daily
                    .iter()
                    .filter(|(d, _)| r.contains(**d))
                    .map(|(_, r)| r),
            )
            .collect()
    };
    let line = |d: Day| {
        let row = daily
            .iter()
            .find(|(dd, r)| *dd == d && r.kind != "sampled")
            .map(|(_, r)| r)
            .or_else(|| live_daily.get(&d));
        Line {
            day: d.to_string(),
            visitors: row.map_or(0, |r| r.visitors),
            views: row.map_or(0, |r| r.views),
            done: g.rolled.contains(&d),
        }
    };
    let live_sampled = g.live.values().flatten().any(|r| r.kind == "sampled");
    let (pending, unrecorded) = merge::missing_days(range.days(), today, |d| {
        g.rolled.contains(&d) || g.live.contains_key(&d)
    });
    let names = |v: Vec<Day>| v.into_iter().map(|d| d.to_string()).collect();
    Head {
        plugin_on: g.plugin_on,
        connected: g.connected,
        range,
        prev,
        totals: Totals::of(&of(range)),
        prev_totals: Totals::of(&of(prev)),
        days: range.days().map(line).collect(),
        approximate: g.sampled || live_sampled,
        estimate: g.live.contains_key(&today),
        pending: names(pending),
        unrecorded: names(unrecorded),
        error: g.error,
    }
}

/// The site's report for `range`.
///
/// # Errors
/// A D1 read failed (the live part's failures are in the answer instead).
pub async fn site(ctx: &Ctx, range: Range) -> Result<Report> {
    let (today, prev) = (Day::from_ms(ctx.now), range.prev());
    let g = gather(ctx, range, prev, "").await?;
    let mut live_site = BTreeMap::new();
    for (d, rows) in &g.live {
        if let Some(r) = rows.iter().find(|r| r.kind == "site") {
            live_site.insert(*d, r.clone());
        }
    }
    let daily: Vec<(Day, Row)> = g.site.clone();
    let mut head = head(&g, today, range, prev, &daily, &live_site);

    let days = days_json(range.days());
    let live_rows = g.live.values().flatten();
    // Breakdowns: stored top keys plus today's.
    let stored = stored_buckets(&ctx.store, &days).await?;
    let mut all: Vec<(&str, &str, i64, i64)> = stored
        .iter()
        .map(|(k, key, v, u)| (k.as_str(), key.as_str(), *v, *u))
        .collect();
    all.extend(
        live_rows
            .clone()
            .filter(|r| !matches!(r.kind.as_str(), "site" | "sampled" | "post"))
            .map(|r| (r.kind.as_str(), r.key.as_str(), r.views, r.visitors)),
    );
    let breakdowns = merge::buckets(all);
    // Posts: stored top candidates plus today's.
    let mut sums = stored_posts(&ctx.store, &days).await?;
    sums.extend(
        live_rows
            .filter(|r| r.kind == "post")
            .filter_map(|r| Some((r.key.parse::<i64>().ok()?, post_sum(r)))),
    );
    let top = merge::top_posts(sums);
    let titles = titles(&ctx.store, top.iter().map(|(id, _)| *id)).await?;
    let posts = merge::with_titles(top, &titles);

    // The readers of the last 5 minutes, only for a range that ends now.
    let mut live = None;
    if let Some(client) = g
        .client
        .as_ref()
        .filter(|_| range.to == today && g.error.is_none())
    {
        match live_visitors(ctx, client).await {
            Ok((n, sampled)) => {
                live = Some(n);
                head.approximate |= sampled;
            }
            Err(e) => {
                console_error!("[{}] stats.read live failed: {e}", ctx.request_id.as_str());
                head.error = Some(e.code());
            }
        }
    }
    Ok(Report {
        head,
        posts,
        breakdowns,
        live,
    })
}

fn post_sum(r: &Row) -> PostSum {
    PostSum {
        views: r.views,
        visitors: r.visitors,
        depth_views: r.depth_views,
        reached_100: r.reached[3],
    }
}

/// The top keys of every breakdown over the days, as `(kind, key, views, visitors)`: per kind
/// the [`TOP`] keys by views, and one `(other)` row for the rest and the days' own (1 query).
async fn stored_buckets(store: &D1Store, days: &str) -> Result<Vec<(String, String, i64, i64)>> {
    let kinds: Vec<&str> = DIMS
        .iter()
        .map(|d| d.kind)
        .chain([SEARCH.kind, SEARCH_ZERO.kind, FEED.kind])
        .collect();
    let q = store.stmt(
        "stats.read_breakdowns",
        "WITH g AS (SELECT s.kind AS kind, s.key AS key, SUM(s.views) AS v, \
           CASE WHEN s.kind = 'feed' THEN MAX(s.visitors) ELSE SUM(s.visitors) END AS u \
           FROM json_each(?1) j JOIN json_each(?2) k \
           JOIN stats_daily s ON s.day = j.value AND s.kind = k.value GROUP BY s.kind, s.key), \
         r AS (SELECT kind, key, v, u, ROW_NUMBER() OVER \
           (PARTITION BY kind ORDER BY key = ?4, v DESC, key) AS n FROM g) \
         SELECT kind, key, v, u FROM r WHERE n <= ?3 AND key != ?4 \
         UNION ALL SELECT kind, ?4, SUM(v), 0 FROM r WHERE key = ?4 OR n > ?3 GROUP BY kind",
        &[
            bind(days),
            bind(&serde_json::to_string(&kinds).unwrap_or_default()),
            int(i64::try_from(TOP).unwrap_or(20))?,
            bind(OTHER),
        ],
    )?;
    let mut out = vec![];
    for mut r in store.rows(q).await? {
        out.push((r.text()?, r.text()?, r.int()?, r.int()?));
    }
    Ok(out)
}

/// The most viewed posts over the days (1 query).
async fn stored_posts(store: &D1Store, days: &str) -> Result<Vec<(i64, PostSum)>> {
    let q = store.stmt(
        "stats.read_posts",
        "SELECT s.key, SUM(s.views) AS v, SUM(s.visitors), SUM(s.depth_views), SUM(s.reached_100) \
         FROM json_each(?1) j JOIN stats_daily s ON s.day = j.value AND s.kind = 'post' \
         GROUP BY s.key ORDER BY v DESC, s.key LIMIT ?2",
        &[bind(days), int(POST_CANDIDATES)?],
    )?;
    let mut out = vec![];
    for mut r in store.rows(q).await? {
        let key = r.text()?;
        let sum = PostSum {
            views: r.int()?,
            visitors: r.int()?,
            depth_views: r.int()?,
            reached_100: r.int()?,
        };
        if let Ok(id) = key.parse() {
            out.push((id, sum));
        }
    }
    Ok(out)
}

/// Titles by post id (1 query); a deleted post has none.
async fn titles(store: &D1Store, ids: impl Iterator<Item = i64>) -> Result<BTreeMap<i64, String>> {
    let ids: Vec<i64> = ids.collect();
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let q = store.stmt(
        "stats.read_titles",
        "SELECT id, title FROM posts WHERE id IN (SELECT value FROM json_each(?1))",
        &[bind(&serde_json::to_string(&ids).unwrap_or_default())],
    )?;
    let mut out = BTreeMap::new();
    for mut r in store.rows(q).await? {
        out.insert(r.int()?, r.text()?);
    }
    Ok(out)
}

/// One post's report for `range`.
///
/// # Errors
/// `NotFound` for an unknown post; a D1 read failed.
pub async fn post(ctx: &Ctx, id: PostId, range: Range) -> Result<PostReport> {
    let post = ctx.store.get_post(id).await?;
    let (today, prev) = (Day::from_ms(ctx.now), range.prev());
    let key = id.0.to_string();
    let g = gather(ctx, range, prev, &key).await?;
    // The post's row of each day: stored for rolled-up days, live for the others.
    let daily = g.post.clone();
    let live_post: BTreeMap<Day, Row> = g
        .live
        .iter()
        .filter_map(|(d, rows)| {
            rows.iter()
                .find(|r| r.kind == "post" && r.key == key)
                .map(|r| (*d, r.clone()))
        })
        .collect();
    let mut head = head(&g, today, range, prev, &daily, &live_post);

    // Where its readers came from: Analytics Engine, the last 90 days only.
    let clip = range.from.max(today.minus(DETAIL_DAYS - 1));
    let mut breakdowns = vec![];
    let mut detail_since = None;
    if let Some(client) = g
        .client
        .as_ref()
        .filter(|_| g.error.is_none() && clip <= range.to)
    {
        detail_since = Some(clip.to_string());
        match post_sources(
            ctx,
            client,
            &post,
            Range {
                from: clip,
                to: range.to,
            },
        )
        .await
        {
            Ok(b) => breakdowns = b,
            Err(e) => {
                console_error!("[{}] stats.read post failed: {e}", ctx.request_id.as_str());
                head.error = Some(e.code());
            }
        }
    }
    Ok(PostReport {
        head,
        id: id.0,
        title: post.title.clone(),
        breakdowns,
        detail_since,
    })
}

/// The paths readers reached `post` by: its own URL, and each redirect into it (with the
/// spelling without the language prefix of the default language). At most [`sql::POST_PATHS`].
async fn post_paths(store: &D1Store, lang: &str, slug: &str) -> Result<Vec<String>> {
    let s = pages::settings(store).await?;
    let enc = plumblog_model::slug::encode_path(slug);
    let prefixed = format!("/{lang}/{enc}");
    let bare = format!("/{enc}");
    let mut paths = vec![prefixed.clone()];
    if lang == s.lang || s.one_language() {
        paths.push(bare.clone());
    }
    let q = store.stmt(
        "stats.read_redirects",
        "SELECT from_path FROM redirects WHERE to_path IN (SELECT value FROM json_each(?1)) \
         ORDER BY created_at DESC LIMIT ?2",
        &[
            bind(&serde_json::to_string(&[&prefixed, &bare]).unwrap_or_default()),
            int(i64::try_from(sql::POST_PATHS).unwrap_or(20))?,
        ],
    )?;
    let default_prefix = format!("/{}/", s.lang);
    for mut r in store.rows(q).await? {
        let from = r.text()?;
        let bare = from
            .strip_prefix(&default_prefix)
            .filter(|r| !r.contains('/'))
            .map(|rest| format!("/{rest}"));
        paths.push(from);
        paths.extend(bare);
    }
    let mut seen = BTreeSet::new();
    paths.retain(|p| seen.insert(p.clone()));
    paths.truncate(sql::POST_PATHS);
    Ok(paths)
}

/// Channel, referrer, country and device of the views of `post` in `range` (4 queries, cached;
/// 2 D1 reads for its paths on a miss).
async fn post_sources(
    ctx: &Ctx,
    client: &Client,
    post: &plumblog_store::Post,
    range: Range,
) -> std::result::Result<Vec<(String, Vec<Bucket>)>, StatsError> {
    let key = cache_key(
        ctx,
        client,
        &format!("post/{}/{}/{}", post.id.0, range.from, range.to),
    );
    let text = cached(&key, DAY_TTL, async {
        let paths: Vec<String> = post_paths(&ctx.store, &post.lang, &post.slug)
            .await?
            .iter()
            .filter_map(|p| sql::quote(p))
            .collect();
        let mut out: Sources = vec![];
        for kind in POST_DIMS {
            let rows =
                match sql::post_breakdown(&client.dataset, range.from, range.to, kind, &paths) {
                    Some(q) => client.query(&q).await?,
                    None => vec![],
                };
            out.push((
                kind.to_owned(),
                rows.iter()
                    .map(|r| {
                        (
                            col(r, "k").to_owned(),
                            count(r, "views"),
                            count(r, "visitors"),
                        )
                    })
                    .collect(),
            ));
        }
        Ok::<_, StatsError>(serde_json::to_string(&out).unwrap_or_default())
    })
    .await?;
    let v: Sources = serde_json::from_str(&text)
        .map_err(|e| StatsError::Store(crate::d1::storage("stats.cache", &e.to_string())))?;
    Ok(v.into_iter()
        .map(|(kind, rows)| {
            let buckets = rows
                .into_iter()
                .map(|(key, views, visitors)| Bucket {
                    key,
                    views,
                    visitors: Some(visitors),
                })
                .collect();
            (kind, buckets)
        })
        .collect())
}
