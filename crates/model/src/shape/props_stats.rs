//! Property lists of the analytics answers.

use super::{Prop, Ty, list, nullable, p};

/// `GET /api/v1/stats` and `/stats/posts/{id}` (docs/ARCHITECTURE.md, Analytics). Totals add the
/// days' figures: `visitors` is the sum of each day's distinct readers (a reader back on
/// another day counts again); `engaged_ms_median` the views-weighted median of the days'
/// medians, null when no day has one.
pub(super) const STATS_TOTALS: &[Prop] = &[
    p("visitors", Ty::Int),
    p("views", Ty::Int),
    p("depth_views", Ty::Int),
    p("reached_25", Ty::Int),
    p("reached_50", Ty::Int),
    p("reached_75", Ty::Int),
    p("reached_100", Ty::Int),
    nullable("engaged_ms_median", Ty::Int),
];
/// `final`: the day is over and its visitors exact; false for today's estimate and for a day
/// with no numbers yet (listed in `pending_days`).
pub(super) const STATS_DAY: &[Prop] = &[
    p("day", Ty::Str),
    p("visitors", Ty::Int),
    p("views", Ty::Int),
    p("final", Ty::Bool),
];
pub(super) const STATS_POST_ROW: &[Prop] = &[
    p("id", Ty::Int),
    nullable("title", Ty::Str),
    p("views", Ty::Int),
    p("visitors", Ty::Int),
    p("depth_views", Ty::Int),
    p("reached_100", Ty::Int),
];
/// `visitors` is null for the `(other)` key: its readers cannot be told apart.
pub(super) const STATS_BUCKET: &[Prop] = &[
    p("key", Ty::Str),
    p("views", Ty::Int),
    nullable("visitors", Ty::Int),
];
/// A feed reader: `subscribers` is the largest count it claimed on any day of the range.
pub(super) const STATS_FEED: &[Prop] = &[
    p("key", Ty::Str),
    p("fetches", Ty::Int),
    p("subscribers", Ty::Int),
];
pub(super) const STATS_BREAKDOWNS: &[Prop] = &[
    list("channel", Ty::Shape("stats_bucket")),
    list("ref", Ty::Shape("stats_bucket")),
    list("utm_source", Ty::Shape("stats_bucket")),
    list("utm_medium", Ty::Shape("stats_bucket")),
    list("utm_campaign", Ty::Shape("stats_bucket")),
    list("country", Ty::Shape("stats_bucket")),
    list("device", Ty::Shape("stats_bucket")),
    list("os", Ty::Shape("stats_bucket")),
    list("browser", Ty::Shape("stats_bucket")),
    list("lang", Ty::Shape("stats_bucket")),
    list("search", Ty::Shape("stats_bucket")),
    list("search_zero", Ty::Shape("stats_bucket")),
    list("feed", Ty::Shape("stats_feed")),
];
pub(super) const STATS_POST_BREAKDOWNS: &[Prop] = &[
    list("channel", Ty::Shape("stats_bucket")),
    list("ref", Ty::Shape("stats_bucket")),
    list("country", Ty::Shape("stats_bucket")),
    list("device", Ty::Shape("stats_bucket")),
];
pub(super) const STATS_LIVE: &[Prop] = &[p("visitors_5m", Ty::Int)];
/// `live`: only when `to` is today and the stats are connected. `approximate`: Analytics Engine
/// sampled some day or the live count. `estimate`: today is in the range (its visitors are an
/// estimate). `pending_days`: finished days the nightly run will still add; `unrecorded_days`:
/// older ones it never will; `prev_pending_days` and `prev_unrecorded_days` are the same two for the days before the range (`prev_from`..`prev_to`). A post row's `title` is null once the post is deleted. `error`:
/// `stats.token_rejected`, `stats.sql_failed` (Analytics Engine) or `stats.store_failed` (D1,
/// cache) when the live part failed.
pub(super) const STATS_REPORT: &[Prop] = &[
    p("plugin_on", Ty::Bool),
    p("connected", Ty::Bool),
    p("from", Ty::Str),
    p("to", Ty::Str),
    p("prev_from", Ty::Str),
    p("prev_to", Ty::Str),
    p("totals", Ty::Shape("stats_totals")),
    p("prev_totals", Ty::Shape("stats_totals")),
    list("days", Ty::Shape("stats_day")),
    list("posts", Ty::Shape("stats_post_row")),
    p("breakdowns", Ty::Shape("stats_breakdowns")),
    nullable("live", Ty::Shape("stats_live")),
    p("approximate", Ty::Bool),
    p("estimate", Ty::Bool),
    list("pending_days", Ty::Str),
    list("unrecorded_days", Ty::Str),
    list("prev_pending_days", Ty::Str),
    list("prev_unrecorded_days", Ty::Str),
    nullable("error", Ty::Str),
];
pub(super) const STATS_POST_REF: &[Prop] = &[p("id", Ty::Int), p("title", Ty::Str)];
/// `detail_since`: the first day `breakdowns` cover (they come from the 90-day dataset, so a
/// longer range is clipped); null when they were not read.
pub(super) const STATS_POST_REPORT: &[Prop] = &[
    p("plugin_on", Ty::Bool),
    p("connected", Ty::Bool),
    p("from", Ty::Str),
    p("to", Ty::Str),
    p("prev_from", Ty::Str),
    p("prev_to", Ty::Str),
    p("post", Ty::Shape("stats_post_ref")),
    p("totals", Ty::Shape("stats_totals")),
    p("prev_totals", Ty::Shape("stats_totals")),
    list("days", Ty::Shape("stats_day")),
    p("breakdowns", Ty::Shape("stats_post_breakdowns")),
    nullable("detail_since", Ty::Str),
    p("approximate", Ty::Bool),
    p("estimate", Ty::Bool),
    list("pending_days", Ty::Str),
    list("unrecorded_days", Ty::Str),
    list("prev_pending_days", Ty::Str),
    list("prev_unrecorded_days", Ty::Str),
    nullable("error", Ty::Str),
];
