/**
 * The mock's stats (`GET /api/v1/stats` and `/stats/posts/{id}`): numbers made from the day, so
 * every range has a shape, the previous period differs, and today is an estimate. `?stats=` forces
 * a state on this screen alone: `off` (plugin off), `unconnected` (read token missing), `empty` (nothing
 * counted), `quiet` (nothing in 7 and 30 days, something in 90), `approx` (sampled), `gaps` (pending and unrecorded days and a failed live read), `prevgaps` (days missing before the range), `loading`,
 * `error`, `offline`. `?mock=empty|loading|error|offline` act as everywhere; `?role=writer` sees it too.
 */

import { type JsonBody, type Method, type Result, fail } from "./client";
import type { StatsBucket, StatsDay, StatsFeed, StatsPostReport, StatsReport, StatsTotals } from "./model.gen";

const DAY = 86_400_000;
const LONG_TITLE = "A very long post title that goes on and on to show how a row is cut when it does not fit on one line at any width";

/** id, title (null: deleted), share of views, share of readers who reached the end. */
const POSTS: [number, string | null, number, number][] = [
  [1, "Notes from a slow week", 0.3, 0.42],
  [2, "Why I moved the blog to its own server", 0.22, 0.31],
  [3, LONG_TITLE, 0.14, 0.18],
  [4, "M\u1ED9t ng\u00E0y \u1EDF \u0110\u00E0 L\u1EA1t", 0.1, 0.5],
  [5, null, 0.06, 0.2],
  [6, "Autumn reading list", 0.02, 0],
];

const ymd = (ms: number): string => new Date(ms).toISOString().slice(0, 10);
const at = (d: string): number => Date.parse(`${d}T00:00:00Z`);
const mix = (s: string): number => [...s].reduce((a, c) => (a * 31 + c.charCodeAt(0)) % 9973, 7);

function range(params: URLSearchParams, now: number): { from: string; to: string } | undefined {
  const to = params.get("to") ?? ymd(now);
  const from = params.get("from") ?? ymd(at(to) - 6 * DAY);
  const ok = (d: string): boolean => /^\d{4}-\d\d-\d\d$/.test(d) && !Number.isNaN(at(d));
  return ok(from) && ok(to) && at(from) <= at(to) && at(to) <= at(ymd(now)) && (at(to) - at(from)) / DAY < 400 ? { from, to } : undefined;
}

const zero: StatsTotals = { visitors: 0, views: 0, depth_views: 0, reached_25: 0, reached_50: 0, reached_75: 0, reached_100: 0, engaged_ms_median: null };

function dayRows(from: string, to: string, now: number, scale: number, none: boolean): StatsDay[] {
  const out: StatsDay[] = [];
  for (let ms = at(from); ms <= at(to); ms += DAY) {
    const d = ymd(ms);
    const views = none ? 0 : Math.round((30 + (mix(d) % 70)) * scale);
    out.push({ day: d, visitors: Math.round(views * 0.7), views, final: d !== ymd(now) });
  }
  return out;
}

function totalsOf(days: StatsDay[], reach: number, none: boolean): StatsTotals {
  if (none) return zero;
  const views = days.reduce((a, d) => a + d.views, 0);
  const depth = Math.round(views * 0.92);
  return {
    visitors: days.reduce((a, d) => a + d.visitors, 0),
    views,
    depth_views: depth,
    reached_25: Math.round(depth * Math.min(1, reach + 0.5)),
    reached_50: Math.round(depth * Math.min(1, reach + 0.32)),
    reached_75: Math.round(depth * Math.min(1, reach + 0.15)),
    reached_100: Math.round(depth * reach),
    engaged_ms_median: depth === 0 ? null : 95_000 + (views % 40) * 1000,
  };
}

const buckets = (views: number, rows: [string, number][]): StatsBucket[] => rows.map(([key, w]) => ({ key, views: Math.round(views * w), visitors: key === "(other)" ? null : Math.round(views * w * 0.7) }));

function breakdowns(views: number, none: boolean): StatsReport["breakdowns"] {
  const v = none ? 0 : views;
  const list = (rows: [string, number][]): StatsBucket[] => (none ? [] : buckets(v, rows));
  const feed: StatsFeed[] = none ? [] : [{ key: "Feedly", fetches: Math.round(v * 0.4), subscribers: 38 }, { key: "NetNewsWire", fetches: Math.round(v * 0.1), subscribers: 6 }];
  return {
    channel: list([["search", 0.4], ["direct", 0.25], ["social", 0.15], ["other", 0.1], ["ai", 0.06], ["email", 0.03], ["feed", 0.01]]),
    ref: list([["www.google.com", 0.3], ["news.ycombinator.com", 0.1], [`a-very-long-referring-host-name.${"subdomain.".repeat(6)}example.com`, 0.05], ["(other)", 0.1]]),
    utm_source: [],
    utm_medium: [],
    utm_campaign: list([["autumn-newsletter", 0.08], ["launch", 0.04]]),
    country: list([["VN", 0.45], ["US", 0.2], ["DE", 0.08], ["", 0.02], ["(other)", 0.1]]),
    device: list([["desktop", 0.55], ["phone", 0.4], ["tablet", 0.05]]),
    os: [],
    browser: [],
    lang: [],
    search: list([["rss", 0.02], ["c\u00E0 ph\u00EA", 0.01]]),
    search_zero: none ? [] : [{ key: "dark mode", views: 4, visitors: 3 }],
    feed,
  };
}

export function statsMock(params: URLSearchParams): <T>(method: Method, path: string, body?: JsonBody) => Promise<Result<T> | undefined> {
  return async <T>(method: Method, path: string): Promise<Result<T> | undefined> => {
    const m = /^\/api\/v1\/stats(?:\/posts\/(\d+))?(?:\?(.*))?$/.exec(path);
    if (!m || method !== "GET") return undefined;
    const flag = params.get("stats");
    const mode = params.get("mock");
    if (mode === "loading" || flag === "loading") await new Promise(() => undefined);
    await new Promise((r) => setTimeout(r, 250));
    if (mode === "error" || flag === "error") return fail("internal", 500);
    if (mode === "offline" || flag === "offline") return fail("network", 0);
    const now = Date.now();
    const q = new URLSearchParams(m[2] ?? "");
    const r = range(q, now);
    if (!r) return fail("input.invalid", 400, { field: "from" });
    const days = (at(r.to) - at(r.from)) / DAY + 1;
    const prev = { from: ymd(at(r.from) - days * DAY), to: ymd(at(r.from) - DAY) };
    const none = flag === "empty" || mode === "empty" || (flag === "quiet" && days < 85);
    const post = m[1] === undefined ? undefined : POSTS.find((p) => p[0] === Number(m[1]));
    if (m[1] !== undefined && !post) return fail("post.not_found", 404);
    const flags = {
      approximate: flag === "approx",
      estimate: r.to === ymd(now),
      pending_days: flag === "gaps" ? [ymd(now - 2 * DAY), ymd(now - DAY)].filter((d) => d >= r.from && d <= r.to) : [],
      unrecorded_days: flag === "gaps" ? [r.from] : [],
      prev_pending_days: [] as string[],
      prev_unrecorded_days: flag === "prevgaps" ? [prev.from, ymd(at(prev.from) + DAY)] : ([] as string[]),
      error: flag === "gaps" ? "stats.sql_failed" : null,
    };
    const plugin_on = flag !== "off";
    const connected = flag !== "unconnected";
    const off = flag === "off" || flag === "unconnected";
    const share = post ? post[2] : 1;
    const reach = post ? post[3] : 0.3;
    const cur = dayRows(r.from, r.to, now, share, none || off);
    const before = dayRows(prev.from, prev.to, now, share * 0.85, none || off);
    const totals = totalsOf(cur, reach, none || off);
    const prev_totals = totalsOf(before, reach, none || off);
    const all = breakdowns(totals.views, none || off);
    if (post) {
      const report: StatsPostReport = {
        plugin_on,
        connected,
        from: r.from,
        to: r.to,
        prev_from: prev.from,
        prev_to: prev.to,
        post: { id: post[0], title: post[1] ?? "Deleted post" },
        totals,
        prev_totals,
        days: cur,
        breakdowns: { channel: all.channel, ref: all.ref, country: all.country, device: all.device },
        detail_since: ymd(now - 80 * DAY),
        ...flags,
      };
      return { ok: true, value: report as T };
    }
    const report: StatsReport = {
      plugin_on,
      connected,
      from: r.from,
      to: r.to,
      prev_from: prev.from,
      prev_to: prev.to,
      totals,
      prev_totals,
      days: cur,
      posts: none || off ? [] : POSTS.map(([id, title, w, reachP]) => ({ id, title, views: Math.round(totals.views * w), visitors: Math.round(totals.visitors * w), depth_views: reachP === 0 ? 0 : Math.round(totals.views * w * 0.9), reached_100: Math.round(totals.views * w * 0.9 * reachP) })),
      breakdowns: all,
      live: none || off || r.to !== ymd(now) ? null : { visitors_5m: 4 },
      ...flags,
    };
    return { ok: true, value: report as T };
  };
}
