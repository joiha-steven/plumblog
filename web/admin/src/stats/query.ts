/** What the Stats screen asks for and the arithmetic it shows: the range in the URL, the API path, changes against the previous period. */

import type { StatsTotals } from "../api/model.gen";

export const RANGES = ["7d", "30d", "90d"] as const;
export type Range = (typeof RANGES)[number];
export const DAYS: Record<Range, number> = { "7d": 7, "30d": 30, "90d": 90 };
export const DEFAULT_RANGE: Range = "7d";

/** The range in the address (`?range=30d`); anything else is the default. */
export const rangeOf = (search: string): Range => RANGES.find((r) => r === new URLSearchParams(search).get("range")) ?? DEFAULT_RANGE;

/** A UTC day as the API names it, `YYYY-MM-DD`. The API counts days in UTC and refuses a `to` after its today. */
export const dayOf = (ms: number): string => new Date(ms).toISOString().slice(0, 10);

const DAY_MS = 86_400_000;

/** The first day of the window the chart shows: `range` days ending on the UTC day of `now`, today included. */
export const windowStart = (range: Range, now: number): string => dayOf(now - (DAYS[range] - 1) * DAY_MS);

/**
 * The site report, or one post's, for the finished days of the window: from its first day to yesterday, or to `skip`
 * days before yesterday when the newest ones are not summarised yet. Today is read apart (`todayPath`).
 */
export function statsPath(range: Range, now: number, post?: number, skip = 0): string {
  return `/api/v1/stats${post === undefined ? "" : `/posts/${post}`}?from=${windowStart(range, now)}&to=${dayOf(now - (1 + skip) * DAY_MS)}`;
}

/** Today alone (UTC): its estimate and, on the site report, the readers of the last 5 minutes. */
export const todayPath = (now: number, post?: number): string => `/api/v1/stats${post === undefined ? "" : `/posts/${post}`}?from=${dayOf(now)}&to=${dayOf(now)}`;

/** How many of the newest finished days (yesterday backwards) the nightly summary has not reached: the totals leave them out, so the range must end before them to compare like with like. */
export function pendingTail(pending: readonly string[], now: number): number {
  let n = 0;
  while (pending.includes(dayOf(now - (n + 1) * DAY_MS))) n++;
  return n;
}

/** When the UTC day of `now` began, as a time in the reader's zone. */
export const utcDayStart = (now: number, lang: string): string =>
  new Intl.DateTimeFormat(lang, { hour: "numeric", minute: "2-digit" }).format(Date.parse(`${dayOf(now)}T00:00:00Z`));

/** Whole percent of `part` in `whole`, or null when nothing was measured. */
export const share = (part: number, whole: number): number | null => (whole > 0 ? Math.round((part / whole) * 100) : null);

/** The share of views that read to the end, among those whose depth was measured. */
export const readEnd = (sum: StatsTotals): number | null => share(sum.reached_100, sum.depth_views);

/** A change against the previous period: a signed whole percent, `same`, or `none` when there is nothing to compare with. */
export type Change = { kind: "pct"; n: number } | { kind: "same" } | { kind: "none" };

export function change(cur: number | null, prev: number | null): Change {
  if (cur === null || prev === null || (prev === 0 && cur !== 0)) return { kind: "none" };
  const n = prev === 0 ? 0 : Math.round(((cur - prev) / prev) * 100);
  return n === 0 ? { kind: "same" } : { kind: "pct", n };
}

/** Percentage points between two shares (read to the end). */
export function pointsChange(cur: number | null, prev: number | null): Change {
  if (cur === null || prev === null) return { kind: "none" };
  return cur === prev ? { kind: "same" } : { kind: "pct", n: cur - prev };
}

/** Engaged time as minutes and seconds, rounded to the second. */
export function minSec(ms: number): { m: number; s: number } {
  const total = Math.round(ms / 1000);
  return { m: Math.floor(total / 60), s: total % 60 };
}

/** A UTC day key shown as a date in the reader's language, always the UTC day (not shifted by the time zone). */
export const dayLabel = (day: string, lang: string, long = false): string => dateFormat(lang, long).format(Date.parse(`${day}T00:00:00Z`));

/** Vietnamese dates are day/month ("28/11"); other languages spell the month. */
const dateFormat = (lang: string, weekday = false): Intl.DateTimeFormat =>
  new Intl.DateTimeFormat(lang, { day: "numeric", month: lang.startsWith("vi") ? "numeric" : "short", ...(weekday ? { weekday: "short" } : {}), timeZone: "UTC" });

/** True when no view and no reader was counted in these totals. */
export const noneCounted = (sum: StatsTotals): boolean => sum.views === 0 && sum.visitors === 0;

/** A span of UTC days as one short phrase in the reader's language ("Nov 26 to Dec 2", "26/11 to 2/12"). */
export function spanLabel(from: string, to: string, lang: string): string {
  const fmt = dateFormat(lang);
  const a = Date.parse(`${from}T00:00:00Z`);
  const b = Date.parse(`${to}T00:00:00Z`);
  // formatRange is missing in old browsers: the two dates with a dash then.
  return typeof fmt.formatRange === "function" ? fmt.formatRange(a, b) : `${fmt.format(a)} - ${fmt.format(b)}`;
}

/** The UTC days strictly between `after` and `before`, oldest first (the finished days a range left out). */
export function daysBetween(after: string, before: string): string[] {
  const out: string[] = [];
  for (let ms = Date.parse(`${after}T00:00:00Z`) + DAY_MS; ms < Date.parse(`${before}T00:00:00Z`); ms += DAY_MS) out.push(dayOf(ms));
  return out;
}

/** The days named by either answer, each once, oldest first. */
export const mergeDays = (a: readonly string[], b: readonly string[]): string[] => [...new Set([...a, ...b])].sort();
