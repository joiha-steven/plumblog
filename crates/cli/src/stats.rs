//! `blog stats connect`: checks a read-only analytics token and stores it as the Worker secret
//! `STATS_READ_TOKEN`, with the account id as `STATS_ACCOUNT_ID`: what the Worker's stats routes
//! send to the Analytics Engine SQL API (docs/ARCHITECTURE.md, Analytics).
//!
//! The token comes from the environment or `.env`, never from the command line (shell history,
//! process lists). It is never printed, logged or written to `site.local.toml`; every API error
//! hides it.

use crate::admin;
use crate::cloudflare::endpoint::TOKENS_PAGE;
use crate::cloudflare::token::parse_dotenv;
use crate::cloudflare::{ApiErrorKind, ApiToken, Call, Client, Endpoint, TokenError};
use crate::d1::Database;
use crate::deploy::{self, Lock};
use crate::setup::{self, Context, Failure, Run, printable};
use crate::text::Code;
use plumblog_i18n::{Key, key};
use plumblog_model::{STATS_ACCOUNT_ID, STATS_PLUGIN, STATS_READ_TOKEN};
use serde_json::{Map, Value, json};
use std::io::Write;
use std::path::Path;

/// Where the owner puts the token for `blog stats connect`: same name as the Worker secret.
pub const TOKEN_VAR: &str = STATS_READ_TOKEN;
/// The check: any SQL the token may run; this one reads no rows of any dataset.
const CHECK_SQL: &str = "SHOW TABLES";

fn fail(text: &crate::text::Text, code: Code, k: Key, args: &[(&str, String)]) -> Failure {
    Failure::new(code, text, k, args)
}

/// The last non-empty `STATS_READ_TOKEN` line of `.env` in `dir`, if the file exists.
fn from_dotenv(dir: &Path, cx: &Context) -> Result<Option<String>, Failure> {
    let path = dir.join(".env");
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(parse_dotenv(&text)
            .map_err(|line| Failure::token(&TokenError::DotEnvLine(line), cx.text))?
            .into_iter()
            .rev()
            .find(|(k, v)| k == TOKEN_VAR && !v.trim().is_empty())
            .map(|(_, v)| v)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Failure::token(
            &TokenError::DotEnvUnreadable(path.display().to_string(), e.to_string()),
            cx.text,
        )),
    }
}

/// The token from the environment, else `.env` in `dir` (empty counts as unset).
///
/// # Errors
/// `stats.token_missing`, `stats.token_malformed`, or the `.env` errors of the API token.
pub fn read_token(
    dir: &Path,
    env: &dyn Fn(&str) -> Option<String>,
    cx: &Context,
) -> Result<ApiToken, Failure> {
    let args = [
        ("var", TOKEN_VAR.to_string()),
        ("page", TOKENS_PAGE.to_string()),
    ];
    let value = if let Some(v) = env(TOKEN_VAR).filter(|v| !v.trim().is_empty()) {
        Some(v)
    } else {
        from_dotenv(dir, cx)?
    };
    let value = value.ok_or_else(|| {
        fail(
            cx.text,
            Code::StatsTokenMissing,
            key!("cli.error.stats_token_missing"),
            &args,
        )
    })?;
    ApiToken::new(value).map_err(|_| {
        fail(
            cx.text,
            Code::StatsTokenMalformed,
            key!("cli.error.stats_token_malformed"),
            &args,
        )
    })
}

/// Checks `token` with one SQL API request, then stores it as the Worker secret. Nothing is
/// stored unless Cloudflare answered the check with 2xx. Safe to run again: a put replaces it.
///
/// # Errors
/// [`Failure`] with a plain message; the token never appears in it.
pub fn connect(
    client: &mut Client,
    account_id: Option<&str>,
    token: &ApiToken,
    cx: &Context,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let args = |extra: &[(&'static str, String)]| {
        let mut a = vec![
            ("var", TOKEN_VAR.to_string()),
            ("page", TOKENS_PAGE.to_string()),
        ];
        a.extend_from_slice(extra);
        a
    };
    // The Worker would hold a token that can change the whole account.
    if client.is_own_token(token) {
        return Err(fail(
            cx.text,
            Code::StatsTokenIsApiToken,
            key!("cli.error.stats_token_is_api_token"),
            &args(&[]),
        ));
    }
    // Same lock as deploy and setup, so a secret put never races a version upload.
    let _lock = Lock::take(cx)?;
    let (st, site) = deploy::start(client, account_id, cx)?;
    let client: &Client = client;
    let mut run = Run {
        client,
        cx,
        out,
        state: st,
        secrets: Vec::new(),
    };
    // Never put a secret on a Worker of the same name that is not this folder's site.
    let db = Database::new(client, site.db_id.clone());
    admin::check_ours(&run, &site.worker, &db)?;

    let check = Call::new(Endpoint::AnalyticsSql)
        .raw("text/plain", CHECK_SQL.as_bytes().to_vec())
        .stats_token(copy(token, cx)?);
    if let Err(e) = client.status_only(&check) {
        let account = ("account", site.account.clone());
        return Err(match e.kind {
            ApiErrorKind::InvalidToken => fail(
                cx.text,
                Code::StatsTokenInvalid,
                key!("cli.error.stats_token_invalid"),
                &args(&[]),
            ),
            ApiErrorKind::MissingPermission(_) => fail(
                cx.text,
                Code::StatsTokenNoPermission,
                key!("cli.error.stats_token_no_permission"),
                &args(&[account]),
            ),
            ApiErrorKind::Network => fail(
                cx.text,
                Code::StatsTokenUnchecked,
                key!("cli.error.stats_token_unchecked"),
                &args(&[("detail", e.detail.clone())]),
            ),
            _ => run.api(&e),
        });
    }
    run.line(key!("cli.stats.checked"), &[("var", TOKEN_VAR.to_string())]);

    setup::put_secret(&mut run, &site.worker, STATS_READ_TOKEN, token.expose())?;
    // The SQL API's URL names the account; the Worker cannot learn it any other way.
    setup::put_secret(&mut run, &site.worker, STATS_ACCOUNT_ID, &site.account)?;
    run.line(
        key!("cli.stats.connected"),
        &[
            ("name", STATS_READ_TOKEN.to_string()),
            ("worker", site.worker.clone()),
        ],
    );
    run.line(
        key!("cli.stats.remove_hint"),
        &[("var", TOKEN_VAR.to_string())],
    );
    Ok(())
}

/// A second handle on the same value (calls take their secrets by value).
fn copy(token: &ApiToken, cx: &Context) -> Result<ApiToken, Failure> {
    ApiToken::new(token.expose()).map_err(|_| {
        fail(
            cx.text,
            Code::Internal,
            key!("cli.error.internal"),
            &[("detail", format!("{TOKEN_VAR} could not be copied"))],
        )
    })
}

// --- `blog stats show`: finished days from `stats_daily`, read through D1 with the owner's token ---

/// The longest range `show` reads, as the Worker's `GET /api/v1/stats`.
const MAX_DAYS: i64 = 400;
/// Posts and keys listed.
const TOP_POSTS: usize = 10;
const TOP_KEYS: usize = 5;
/// The breakdowns listed, with the locale key of their heading.
const GROUPS: [(&str, Key); 3] = [
    ("channel", key!("cli.stats.group_channel")),
    ("ref", key!("cli.stats.group_ref")),
    ("country", key!("cli.stats.group_country")),
];

/// What `blog stats show` was asked.
#[derive(Clone, Debug, Default)]
pub struct Show {
    pub from: Option<String>,
    pub to: Option<String>,
    pub post: Option<i64>,
    pub json: bool,
}

/// Days since 1970-01-01 of `YYYY-MM-DD` (exactly that form, a real date).
fn parse_day(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let part = |r: std::ops::Range<usize>| -> Option<i64> {
        text.get(r)
            .filter(|t| t.bytes().all(|c| c.is_ascii_digit()))?
            .parse()
            .ok()
    };
    let (year, month, mday) = (part(0..4)?, part(5..7)?, part(8..10)?);
    let shifted = if month <= 2 { year - 1 } else { year };
    let era = shifted.div_euclid(400);
    let yoe = shifted - era * 400;
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + mday - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    (format_day(days) == text).then_some(days)
}

fn format_day(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}

/// The range to read: the last 7 finished days (ending yesterday) unless named. Today is never
/// finished (no `stats_daily` row until the nightly run), so an end of today is cut to
/// yesterday; the flag says so.
fn range(opts: &Show, now_ms: i64) -> Option<(i64, i64, bool)> {
    let today = now_ms.div_euclid(86_400_000);
    let asked = opts.to.as_deref().map_or(Some(today - 1), parse_day)?;
    let from = opts.from.as_deref().map_or(Some(asked - 6), parse_day)?;
    let to = asked.min(today - 1);
    (from <= to && asked <= today && to - from < MAX_DAYS).then_some((from, to, asked > to))
}

fn num(r: &Map<String, Value>, k: &str) -> i64 {
    r.get(k).and_then(Value::as_i64).unwrap_or(0)
}

fn pct(part: i64, whole: i64) -> Option<i64> {
    (whole > 0).then(|| (part * 100 + whole / 2) / whole)
}

/// `42%`, or `na` alone: the percent sign belongs to the number, not to the sentence.
fn shown_pct(p: Option<i64>, na: &str) -> String {
    p.map_or_else(|| na.to_owned(), |p| format!("{p}%"))
}

/// The median of `(value, weight)` as the Worker's reads take it (docs/ARCHITECTURE.md, Analytics).
fn weighted_median(mut v: Vec<(i64, i64)>) -> Option<i64> {
    v.retain(|(_, w)| *w > 0);
    v.sort_unstable();
    let need = (v.iter().map(|(_, w)| w).sum::<i64>() + 1) / 2;
    let mut seen = 0;
    v.into_iter().find_map(|(x, w)| {
        seen += w;
        (seen >= need).then_some(x)
    })
}

/// Prints the statistics of finished days.
///
/// # Errors
/// A bad range or post id (before any request), or the Cloudflare API's error.
pub fn show(
    client: &mut Client,
    account_id: Option<&str>,
    opts: &Show,
    cx: &Context,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let Some((from, to, capped)) =
        range(opts, cx.now_ms).filter(|_| opts.post.is_none_or(|p| p > 0))
    else {
        return Err(fail(
            cx.text,
            Code::ArgsInvalid,
            key!("cli.error.stats_show_args"),
            &[],
        ));
    };
    let (st, site) = deploy::start(client, account_id, cx)?;
    let client: &Client = client;
    let mut run = Run {
        client,
        cx,
        out,
        state: st,
        secrets: Vec::new(),
    };
    let db = Database::new(client, site.db_id.clone());
    admin::check_ours(&run, &site.worker, &db)?;
    show_days(&mut run, &db, opts, (from, to), capped)
}

/// One read of D1 (fixed SQL, bound values).
fn rows(
    run: &Run,
    db: &Database,
    sql: &str,
    v: &[&str],
) -> Result<Vec<Map<String, Value>>, Failure> {
    db.rows(sql, v).map_err(|e| run.api(&e))
}

/// The finished days of a range, summed.
struct Sum {
    days: i64,
    visitors: i64,
    views: i64,
    measured: i64,
    ended: i64,
    median: Option<i64>,
    /// Analytics Engine sampled a day of the range (a `sampled` row): the figures are approximate.
    sampled: bool,
}

fn sum(run: &Run, db: &Database, f: &str, t: &str) -> Result<Sum, Failure> {
    let r = rows(
        run,
        db,
        "SELECT views, visitors, depth_views, reached_100, engaged_ms_median FROM stats_daily \
         WHERE kind = 'site' AND key = '' AND day >= ? AND day <= ?",
        &[f, t],
    )?;
    let total = |k: &str| r.iter().map(|r| num(r, k)).sum::<i64>();
    let sampled = rows(
        run,
        db,
        "SELECT 1 AS n FROM stats_daily WHERE kind = 'sampled' AND key = '' AND day >= ? \
         AND day <= ? LIMIT 1",
        &[f, t],
    )?;
    Ok(Sum {
        sampled: !sampled.is_empty(),
        days: i64::try_from(r.len()).unwrap_or(0),
        visitors: total("visitors"),
        views: total("views"),
        measured: total("depth_views"),
        ended: total("reached_100"),
        median: weighted_median(
            r.iter()
                .filter_map(|r| {
                    Some((
                        r.get("engaged_ms_median")?.as_i64()?,
                        num(r, "views").max(1),
                    ))
                })
                .collect(),
        ),
    })
}

fn show_days(
    run: &mut Run,
    db: &Database,
    opts: &Show,
    (from, to): (i64, i64),
    capped: bool,
) -> Result<(), Failure> {
    let (f, t) = (format_day(from), format_day(to));
    let on = rows(
        run,
        db,
        "SELECT enabled FROM plugins WHERE id = ?",
        &[STATS_PLUGIN],
    )?
    .first()
    .is_some_and(|r| num(r, "enabled") == 1);
    if !on {
        if opts.json {
            run.raw(&json!({"plugin_on": false}).to_string());
        } else {
            run.line(key!("cli.stats.show_off"), &[]);
        }
        return Ok(());
    }
    if capped && !opts.json {
        run.line(key!("cli.stats.show_capped"), &[("to", t.clone())]);
    }
    let total = sum(run, db, &f, &t)?;
    if total.days == 0 {
        if opts.json {
            run.raw(&json!({"plugin_on": true, "from": f, "to": t, "days": 0}).to_string());
        } else {
            run.line(
                key!("cli.stats.show_none"),
                &[("from", f.clone()), ("to", t.clone())],
            );
        }
        return Ok(());
    }
    match opts.post {
        Some(id) => show_post(run, db, opts, id, (&f, &t), &total),
        None => show_site(run, db, opts, (&f, &t), (&total, to - from + 1)),
    }
}

/// The `--json` object of a site range.
fn site_json(
    (f, t): (&str, &str),
    sum: &Sum,
    posts: &[Map<String, Value>],
    groups: &[Vec<Map<String, Value>>],
) -> Value {
    let mut o = json!({
        "plugin_on": true, "from": f, "to": t, "days": sum.days,
        "visitors": sum.visitors, "views": sum.views, "depth_views": sum.measured,
        "reached_100": sum.ended, "approximate": sum.sampled,
        "depth_measured_pct": pct(sum.measured, sum.views),
        "read_to_end_pct": pct(sum.ended, sum.measured),
        "engaged_ms_median": sum.median,
        "posts": posts.iter().map(|r| json!({
            "id": r.get("key").and_then(Value::as_str).and_then(|k| k.parse::<i64>().ok()),
            "title": r.get("title").and_then(Value::as_str),
            "views": num(r, "views"),
            "read_to_end_pct": pct(num(r, "ended"), num(r, "depth")),
        })).collect::<Vec<_>>(),
    });
    for ((kind, _), g) in GROUPS.iter().zip(groups) {
        o[*kind] = g
            .iter()
            .map(|r| json!({"key": r.get("key").and_then(Value::as_str), "views": num(r, "views")}))
            .collect();
    }
    o
}

/// Totals, top posts and top keys.
fn show_site(
    run: &mut Run,
    db: &Database,
    opts: &Show,
    (f, t): (&str, &str),
    (sum, span): (&Sum, i64),
) -> Result<(), Failure> {
    let posts = rows(
        run,
        db,
        "SELECT s.key AS key, p.title AS title, SUM(s.views) AS views, SUM(s.depth_views) AS depth, \
         SUM(s.reached_100) AS ended FROM stats_daily s \
         LEFT JOIN posts p ON p.id = CAST(s.key AS INTEGER) \
         WHERE s.kind = 'post' AND s.day >= ? AND s.day <= ? \
         GROUP BY s.key ORDER BY views DESC, s.key LIMIT 10",
        &[f, t],
    )?;
    let mut groups = vec![];
    for (kind, _) in GROUPS {
        groups.push(rows(
            run,
            db,
            "SELECT key, SUM(views) AS views FROM stats_daily WHERE kind = ? AND key != '(other)' \
             AND day >= ? AND day <= ? GROUP BY key ORDER BY views DESC, key LIMIT 5",
            &[kind, f, t],
        )?);
    }
    if opts.json {
        let o = site_json((f, t), sum, &posts, &groups);
        run.raw(&o.to_string());
        return Ok(());
    }
    let na = run.t(key!("cli.stats.show_na"), &[]);
    let secs = sum.median.map_or_else(
        || na.clone(),
        |m| format!("{}.{} s", m / 1000, m % 1000 / 100),
    );
    run.line(
        key!("cli.stats.show_range"),
        &[
            ("from", f.to_owned()),
            ("to", t.to_owned()),
            ("days", sum.days.to_string()),
            ("of", span.to_string()),
        ],
    );
    run.line(
        key!("cli.stats.show_totals"),
        &[
            ("visitors", sum.visitors.to_string()),
            ("views", sum.views.to_string()),
            ("measured", shown_pct(pct(sum.measured, sum.views), &na)),
            ("ended", shown_pct(pct(sum.ended, sum.measured), &na)),
            ("median", secs),
        ],
    );
    if sum.sampled {
        run.line(key!("cli.stats.show_approximate"), &[]);
    }
    if !posts.is_empty() {
        run.line(key!("cli.stats.show_posts"), &[]);
    }
    for r in posts.iter().take(TOP_POSTS) {
        let key = r.get("key").and_then(Value::as_str).unwrap_or_default();
        let title = r
            .get("title")
            .and_then(Value::as_str)
            .map_or_else(|| format!("#{key}"), printable);
        run.line(
            key!("cli.stats.show_post_row"),
            &[
                ("title", title),
                ("views", num(r, "views").to_string()),
                (
                    "ended",
                    shown_pct(pct(num(r, "ended"), num(r, "depth")), &na),
                ),
            ],
        );
    }
    for ((_, heading), g) in GROUPS.iter().zip(&groups) {
        if g.is_empty() {
            continue;
        }
        run.line(*heading, &[]);
        for r in g.iter().take(TOP_KEYS) {
            let key = r.get("key").and_then(Value::as_str).unwrap_or_default();
            run.line(
                key!("cli.stats.show_key_row"),
                &[
                    ("key", printable(key)),
                    ("views", num(r, "views").to_string()),
                ],
            );
        }
    }
    run.line(key!("cli.stats.show_today"), &[]);
    Ok(())
}

/// One post's days and read-through over the range.
fn show_post(
    run: &mut Run,
    db: &Database,
    opts: &Show,
    id: i64,
    (f, t): (&str, &str),
    total_sum: &Sum,
) -> Result<(), Failure> {
    let sid = id.to_string();
    let title = db
        .rows("SELECT title FROM posts WHERE id = ?", &[&sid])
        .map_err(|e| run.api(&e))?;
    let Some(title) = title
        .first()
        .and_then(|r| r.get("title").and_then(Value::as_str).map(printable))
    else {
        if opts.json {
            run.raw(&json!({"plugin_on": true, "post": null}).to_string());
        } else {
            run.line(key!("cli.stats.show_no_post"), &[("id", sid)]);
        }
        return Ok(());
    };
    let days = db
        .rows(
            "SELECT day, views, visitors, depth_views, reached_25, reached_50, reached_75, reached_100 \
             FROM stats_daily WHERE kind = 'post' AND key = ? AND day >= ? AND day <= ? ORDER BY day",
            &[&sid, f, t],
        )
        .map_err(|e| run.api(&e))?;
    let total = |k: &str| days.iter().map(|r| num(r, k)).sum::<i64>();
    let (views, measured) = (total("views"), total("depth_views"));
    let steps =
        ["reached_25", "reached_50", "reached_75", "reached_100"].map(|k| pct(total(k), measured));
    if opts.json {
        let o = json!({
            "plugin_on": true, "from": f, "to": t, "days_rolled_up": total_sum.days,
            "approximate": total_sum.sampled,
            "post": {"id": id, "title": title},
            "views": views, "visitors": total("visitors"), "depth_views": measured,
            "read_through_pct": {"25": steps[0], "50": steps[1], "75": steps[2], "100": steps[3]},
            "days": days.iter().map(|r| json!({
                "day": r.get("day").and_then(Value::as_str), "views": num(r, "views"), "visitors": num(r, "visitors"),
            })).collect::<Vec<_>>(),
        });
        run.raw(&o.to_string());
        return Ok(());
    }
    let na = run.t(key!("cli.stats.show_na"), &[]);
    run.line(
        key!("cli.stats.show_post_head"),
        &[
            ("id", sid),
            ("title", title),
            ("from", f.to_owned()),
            ("to", t.to_owned()),
            ("views", views.to_string()),
            ("visitors", total("visitors").to_string()),
        ],
    );
    if total_sum.sampled {
        run.line(key!("cli.stats.show_approximate"), &[]);
    }
    for r in &days {
        run.line(
            key!("cli.stats.show_day_row"),
            &[
                (
                    "day",
                    r.get("day")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                ),
                ("views", num(r, "views").to_string()),
                ("visitors", num(r, "visitors").to_string()),
            ],
        );
    }
    run.line(
        key!("cli.stats.show_depth"),
        &[
            ("measured", measured.to_string()),
            ("p25", shown_pct(steps[0], &na)),
            ("p50", shown_pct(steps[1], &na)),
            ("p75", shown_pct(steps[2], &na)),
            ("p100", shown_pct(steps[3], &na)),
        ],
    );
    run.line(key!("cli.stats.show_today"), &[]);
    Ok(())
}
